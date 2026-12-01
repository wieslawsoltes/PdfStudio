use crate::definition::{key, payload, text, DefinitionIndex, MAX_SAFE_INTEGER};
use crate::*;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

static NEXT_INSTANCE: AtomicUsize = AtomicUsize::new(1);
const MAX_OUTPUT_BYTES: usize = 512 * 1024;

/// One authoritative execution. Effects are returned, never executed by the
/// engine. The host must persist `.checkpoint()` before dispatching effects and
/// after receipts. It must not continue competing copies of the same run.
#[derive(Debug)]
pub struct WorkflowMachine {
    definition: Arc<WorkflowDefinition>,
    index: DefinitionIndex,
    checkpoint: WorkflowCheckpoint,
    instance: usize,
    next_ticket: u32,
    tickets: BTreeMap<String, usize>,
}

mod evaluation;
mod execution;
mod presentation;
mod validation;

use validation::{idempotency_key, validate_checkpoint, validate_progress};

impl WorkflowMachine {
    pub fn new(
        definition: WorkflowDefinition,
        run_id: impl Into<String>,
        scope: impl Into<String>,
        input: Value,
    ) -> Result<Self, WorkflowError> {
        let index = definition.index()?;
        let run_id = run_id.into();
        let scope = scope.into();
        key(&run_id, "run identity")?;
        key(&scope, "scope identity")?;
        payload(&input)?;
        let fingerprint = definition.fingerprint();
        let steps = definition
            .steps
            .iter()
            .map(|step| StepRecord {
                id: step.id.clone(),
                status: StepStatus::Pending,
                attempt: 0,
                progress: Progress::default(),
                output: Value::Null,
                message: String::new(),
                retry_at_ms: None,
                started_at_ms: None,
                finished_at_ms: None,
                deadline_ms: None,
                idempotency_key: idempotency_key(&run_id, &scope, &fingerprint, &step.id),
            })
            .collect();
        let checkpoint = WorkflowCheckpoint {
            schema_version: 1,
            definition_id: definition.id.clone(),
            definition_revision: definition.revision,
            definition_fingerprint: fingerprint,
            run_id,
            scope,
            generation: 1,
            input,
            paused: false,
            cancel_requested: false,
            started: false,
            clock_ms: 0,
            sequence: 0,
            steps,
            events: vec![],
        };
        let mut engine = Self {
            definition: Arc::new(definition),
            index,
            checkpoint,
            instance: instance()?,
            next_ticket: 0,
            tickets: BTreeMap::new(),
        };
        engine.event(None, EventKind::Created, "Workflow created", 0)?;
        Ok(engine)
    }

    /// Restore trusted, version-compatible host data. In-flight tickets are never
    /// restored. A retry-safe interruption becomes pending; other interruptions
    /// require reconciliation. Every restored active run starts paused.
    pub fn restore(
        definition: WorkflowDefinition,
        checkpoint: WorkflowCheckpoint,
        expected_scope: &str,
    ) -> Result<Self, WorkflowError> {
        let index = definition.index()?;
        validate_checkpoint(&definition, &checkpoint, expected_scope, &index)?;
        let mut engine = Self {
            definition: Arc::new(definition),
            index,
            checkpoint,
            instance: instance()?,
            next_ticket: 0,
            tickets: BTreeMap::new(),
        };
        engine.checkpoint.generation = engine
            .checkpoint
            .generation
            .checked_add(1)
            .ok_or(WorkflowError::IdentityExhausted)?;
        let mut attention = vec![];
        for (i, step) in engine.checkpoint.steps.iter_mut().enumerate() {
            if step.status.is_in_flight() {
                step.deadline_ms = None;
                step.retry_at_ms = None;
                let retry_safe = matches!(
                    engine.definition.steps[i].operation,
                    StepKind::Activity {
                        recovery: RecoveryPolicy::RetrySafe,
                        ..
                    }
                );
                if retry_safe
                    && !engine.checkpoint.cancel_requested
                    && step.attempt < engine.definition.steps[i].retry.max_attempts
                {
                    step.status = StepStatus::Pending;
                    step.message =
                        "Interrupted; ready to retry with the same idempotency key.".into();
                } else {
                    step.status = StepStatus::NeedsAttention;
                    step.message =
                        "Check whether the interrupted operation completed before continuing."
                            .into();
                    attention.push(i);
                }
            } else if step.status == StepStatus::Ready {
                step.status = StepStatus::Pending;
            }
        }
        if !engine
            .checkpoint
            .steps
            .iter()
            .all(|s| s.status.is_terminal())
        {
            engine.checkpoint.paused = true;
        }
        let now = engine.checkpoint.clock_ms;
        engine.event(
            None,
            EventKind::Restored,
            "Saved workflow restored; live prerequisites will be checked again",
            now,
        )?;
        for i in attention {
            engine.event(
                Some(i),
                EventKind::NeedsAttention,
                "Interrupted operation requires reconciliation",
                now,
            )?;
        }
        Ok(engine)
    }
    pub fn definition(&self) -> &WorkflowDefinition {
        &self.definition
    }
    pub fn checkpoint(&self) -> WorkflowCheckpoint {
        self.checkpoint.clone()
    }
    pub fn report(&self, environment: &Environment) -> WorkflowReport {
        WorkflowReport::new(
            &self.definition,
            self.checkpoint(),
            self.status(environment),
        )
    }

    /// Apply one command, then schedule newly ready automatic work. JSON facades
    /// can deserialize EngineCommand/Environment and serialize the Transition.
    pub fn handle(
        &mut self,
        command: EngineCommand,
        environment: &Environment,
    ) -> Result<Transition, WorkflowError> {
        self.validate_environment(environment)?;
        // Reserve event space before any transition; counters never wrap.
        if self.checkpoint.sequence > u32::MAX - (MAX_STEPS as u32 * 4 + 8)
            || self.next_ticket > u32::MAX - MAX_STEPS as u32 - 1
        {
            return Err(WorkflowError::IdentityExhausted);
        }
        let now = environment.now_ms;
        let mut effects = vec![];
        match command {
            EngineCommand::Tick => {}
            EngineCommand::Start { step_id } => {
                let i = self.step_index(&step_id)?;
                self.ensure_schedulable()?;
                if !matches!(
                    self.definition.steps[i].operation,
                    StepKind::Activity { .. }
                ) {
                    return Err(WorkflowError::WrongStepKind);
                }
                self.ensure_ready(i, environment)?;
                self.ensure_capacity(i)?;
                effects.push(self.dispatch(i, environment)?);
            }
            EngineCommand::Acknowledge { step_id, output } => {
                let i = self.step_index(&step_id)?;
                self.ensure_schedulable()?;
                if !matches!(self.definition.steps[i].operation, StepKind::Review) {
                    return Err(WorkflowError::WrongStepKind);
                }
                self.ensure_ready(i, environment)?;
                self.validate_output(i, &output)?;
                self.checkpoint.started = true;
                self.succeed(i, output, "Review confirmed", now)?;
            }
            EngineCommand::Complete { ticket, outcome } => {
                let i = self.ticket_index(&ticket)?;
                self.validate_outcome(i, &outcome)?;
                self.finish(i, outcome, now)?;
                self.tickets.remove(&ticket);
            }
            EngineCommand::Progress {
                ticket,
                completed,
                total,
                message,
            } => {
                let i = self.ticket_index(&ticket)?;
                validate_progress(completed, total, &message)?;
                let old = &self.checkpoint.steps[i].progress;
                if completed < old.completed || (old.total.is_some() && total != old.total) {
                    return Err(WorkflowError::InvalidPayload(
                        "Progress must be monotonic within an attempt; a known total cannot change"
                            .into(),
                    ));
                }
                self.checkpoint.steps[i].progress = Progress {
                    completed,
                    total,
                    message: message.clone(),
                };
                // Coalesce consecutive heartbeats: a long batch cannot fill the
                // event ring with thousands of redundant progress events.
                let last = self.checkpoint.events.last_mut();
                if let Some(last) = last.filter(|e| {
                    e.kind == EventKind::Progress
                        && e.step_id.as_deref() == Some(&self.definition.steps[i].id)
                }) {
                    last.at_ms = now;
                    last.message = message;
                } else {
                    self.event(Some(i), EventKind::Progress, &message, now)?;
                }
            }
            EngineCommand::Pause => {
                self.ensure_open()?;
                if self.checkpoint.cancel_requested {
                    return Err(WorkflowError::NotActive);
                }
                if !self.checkpoint.paused {
                    self.checkpoint.paused = true;
                    self.event(
                        None,
                        EventKind::Paused,
                        "Paused; current operations may finish",
                        now,
                    )?;
                }
            }
            EngineCommand::Resume => {
                self.ensure_open()?;
                if self.checkpoint.cancel_requested {
                    return Err(WorkflowError::NotActive);
                }
                self.checkpoint.paused = false;
                self.event(None, EventKind::Resumed, "Workflow resumed", now)?;
            }
            EngineCommand::Cancel => {
                if !self.checkpoint.cancel_requested {
                    self.ensure_open()?;
                    self.checkpoint.cancel_requested = true;
                    self.checkpoint.paused = false;
                    for i in 0..self.checkpoint.steps.len() {
                        if self.checkpoint.steps[i].status.is_in_flight() {
                            self.checkpoint.steps[i].status = StepStatus::Cancelling;
                            if let Some((ticket, _)) =
                                self.tickets.iter().find(|(_, index)| **index == i)
                            {
                                effects.push(Effect::CancelActivity {
                                    ticket: ticket.clone(),
                                    step_id: self.definition.steps[i].id.clone(),
                                    idempotency_key: self.checkpoint.steps[i]
                                        .idempotency_key
                                        .clone(),
                                });
                            }
                        } else if !self.checkpoint.steps[i].status.is_terminal()
                            && self.checkpoint.steps[i].status != StepStatus::NeedsAttention
                        {
                            let step = &mut self.checkpoint.steps[i];
                            step.status = StepStatus::Cancelled;
                            step.finished_at_ms = Some(now);
                            step.retry_at_ms = None;
                            step.deadline_ms = None;
                        }
                    }
                    self.event(
                        None,
                        EventKind::CancelRequested,
                        "Cancellation requested; completed work is retained",
                        now,
                    )?;
                }
            }
            EngineCommand::Retry { step_id } => {
                let i = self.step_index(&step_id)?;
                self.ensure_open()?;
                if self.checkpoint.cancel_requested {
                    return Err(WorkflowError::NotActive);
                }
                if self.checkpoint.steps[i].status == StepStatus::NeedsAttention {
                    return Err(WorkflowError::ReconciliationRequired);
                }
                if !matches!(
                    self.checkpoint.steps[i].status,
                    StepStatus::Failed | StepStatus::WaitingRetry
                ) {
                    return Err(WorkflowError::Blocked(
                        "Only failed or waiting-retry steps can be retried".into(),
                    ));
                }
                self.prepare_retry(i, now)?;
            }
            EngineCommand::Skip { step_id, reason } => {
                let i = self.step_index(&step_id)?;
                self.ensure_open()?;
                text(&reason, "skip reason", 512, false)?;
                if self.checkpoint.cancel_requested
                    || !self.definition.steps[i].skippable
                    || self.checkpoint.steps[i].status.is_terminal()
                    || self.checkpoint.steps[i].status.is_in_flight()
                {
                    return Err(WorkflowError::Blocked("This step cannot be skipped".into()));
                }
                if self.checkpoint.steps[i].status == StepStatus::NeedsAttention {
                    return Err(WorkflowError::ReconciliationRequired);
                }
                if !self.dependencies_complete(i) {
                    return Err(WorkflowError::Blocked(
                        "Complete the preceding steps before skipping this step.".into(),
                    ));
                }
                self.skip_step(i, reason, now)?;
            }
            EngineCommand::Reconcile { step_id, outcome } => {
                let i = self.step_index(&step_id)?;
                if self.checkpoint.steps[i].status != StepStatus::NeedsAttention {
                    return Err(WorkflowError::WrongStepKind);
                }
                match outcome {
                    Reconciliation::Succeeded { output } => {
                        self.validate_output(i, &output)?;
                        self.succeed(i, output, "Host verified the operation completed", now)?;
                    }
                    Reconciliation::Retry => {
                        if self.checkpoint.cancel_requested {
                            return Err(WorkflowError::NotActive);
                        }
                        self.prepare_retry(i, now)?;
                    }
                    Reconciliation::Failed { message } => {
                        text(&message, "failure message", 512, false)?;
                        let step = &mut self.checkpoint.steps[i];
                        step.status = if self.checkpoint.cancel_requested {
                            StepStatus::Cancelled
                        } else {
                            StepStatus::Failed
                        };
                        step.message = message;
                        step.finished_at_ms = Some(now);
                    }
                    Reconciliation::Cancelled { message } => {
                        text(&message, "cancellation message", 512, true)?;
                        if !self.checkpoint.cancel_requested {
                            return Err(WorkflowError::Blocked("Cancel the workflow before confirming cancellation of uncertain work".into()));
                        }
                        let step = &mut self.checkpoint.steps[i];
                        step.status = StepStatus::Cancelled;
                        step.message = message;
                        step.finished_at_ms = Some(now);
                    }
                }
                self.event(
                    Some(i),
                    EventKind::Reconciled,
                    "Interrupted activity reconciled",
                    now,
                )?;
            }
        }
        self.checkpoint.clock_ms = now;
        self.poll(environment, &mut effects)?;
        Ok(Transition {
            effects,
            snapshot: self.snapshot(environment),
        })
    }
}

fn instance() -> Result<usize, WorkflowError> {
    let mut value = NEXT_INSTANCE.load(Ordering::Relaxed);
    loop {
        let next = value
            .checked_add(1)
            .ok_or(WorkflowError::IdentityExhausted)?;
        match NEXT_INSTANCE.compare_exchange_weak(value, next, Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => return Ok(value),
            Err(current) => value = current,
        }
    }
}
