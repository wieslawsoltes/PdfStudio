use super::*;

impl WorkflowMachine {
    pub(super) fn poll(
        &mut self,
        environment: &Environment,
        effects: &mut Vec<Effect>,
    ) -> Result<(), WorkflowError> {
        let now = environment.now_ms;
        // Timeouts are evaluated even while paused, but pause never starts work.
        let timed_out: Vec<_> = self
            .tickets
            .iter()
            .filter(|(_, &i)| {
                self.checkpoint.steps[i]
                    .deadline_ms
                    .is_some_and(|deadline| now >= deadline)
            })
            .map(|(ticket, &i)| (ticket.clone(), i))
            .collect();
        for (ticket, i) in timed_out {
            effects.push(Effect::CancelActivity {
                ticket: ticket.clone(),
                step_id: self.definition.steps[i].id.clone(),
                idempotency_key: self.checkpoint.steps[i].idempotency_key.clone(),
            });
            let safe = matches!(
                self.definition.steps[i].operation,
                StepKind::Activity {
                    recovery: RecoveryPolicy::RetrySafe,
                    ..
                }
            );
            self.finish(
                i,
                ActivityOutcome::Failed {
                    message:
                        "Operation timed out; its result must be checked before unsafe replay."
                            .into(),
                    retryable: safe,
                    uncertain: true,
                },
                now,
            )?;
            self.tickets.remove(&ticket);
        }
        if self.checkpoint.paused || self.checkpoint.cancel_requested || self.failed_or_uncertain()
        {
            return Ok(());
        }
        // Topological order lets completed wait/branch steps unlock successors in
        // the same transition, with at most one visit per step.
        for i in self.index.order.clone() {
            if self.checkpoint.steps[i].status == StepStatus::WaitingRetry {
                if self.checkpoint.steps[i]
                    .retry_at_ms
                    .is_some_and(|at| now >= at)
                {
                    self.prepare_retry(i, now)?;
                } else {
                    continue;
                }
            }
            if !matches!(
                self.checkpoint.steps[i].status,
                StepStatus::Pending | StepStatus::Ready
            ) {
                continue;
            }
            if !self.dependencies_complete(i) {
                continue;
            }
            if self.definition.steps[i]
                .when
                .as_ref()
                .and_then(|p| self.evaluate(p, environment))
                == Some(false)
            {
                self.skip_step(i, "Not required for the selected options".into(), now)?;
                continue;
            }
            if !self.blockers(i, environment).is_empty() {
                self.checkpoint.steps[i].status = StepStatus::Pending;
                continue;
            }
            self.checkpoint.steps[i].status = StepStatus::Ready;
            match &self.definition.steps[i].operation {
                StepKind::Wait { condition }
                    if self.evaluate(condition, environment) == Some(true) =>
                {
                    self.succeed(i, Value::Null, "Required condition satisfied", now)?
                }
                StepKind::Activity {
                    mode: ActivityMode::Automatic,
                    ..
                } if self.capacity_available(i) => {
                    match self.dispatch(i, environment) {
                        Ok(effect) => effects.push(effect),
                        Err(error) => {
                            // Earlier effects in this transition must still be
                            // delivered. A bad dynamic input is a failed step,
                            // not a lost transition containing running work.
                            let message = error.to_string();
                            self.checkpoint.steps[i].status = StepStatus::Failed;
                            self.checkpoint.steps[i].message = message.clone();
                            self.checkpoint.steps[i].finished_at_ms = Some(now);
                            self.event(Some(i), EventKind::Failed, &message, now)?;
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn dispatch(
        &mut self,
        i: usize,
        environment: &Environment,
    ) -> Result<Effect, WorkflowError> {
        let (activity, input, timeout_ms) = match &self.definition.steps[i].operation {
            StepKind::Activity {
                key, timeout_ms, ..
            } => (key.clone(), self.activity_input(i)?, *timeout_ms),
            _ => return Err(WorkflowError::WrongStepKind),
        };
        if self.checkpoint.steps[i].attempt >= self.definition.steps[i].retry.max_attempts {
            return Err(WorkflowError::RetryLimit);
        }
        let sequence = self
            .next_ticket
            .checked_add(1)
            .ok_or(WorkflowError::IdentityExhausted)?;
        let ticket = serde_json::to_string(&(
            &self.checkpoint.run_id,
            &self.checkpoint.scope,
            &self.checkpoint.definition_fingerprint,
            self.checkpoint.generation,
            self.instance,
            sequence,
            &self.definition.steps[i].id,
        ))
        .expect("serializable activity identity");
        self.next_ticket = sequence;
        let step = &mut self.checkpoint.steps[i];
        step.attempt += 1;
        step.status = StepStatus::Running;
        step.started_at_ms = Some(environment.now_ms);
        step.finished_at_ms = None;
        step.deadline_ms =
            timeout_ms.map(|ms| environment.now_ms.saturating_add(ms).min(MAX_SAFE_INTEGER));
        step.retry_at_ms = None;
        step.message.clear();
        step.progress = Progress::default();
        self.checkpoint.started = true;
        self.tickets.insert(ticket.clone(), i);
        let effect = Effect::Activity(ActivityEffect {
            ticket,
            run_id: self.checkpoint.run_id.clone(),
            scope: self.checkpoint.scope.clone(),
            step_id: step.id.clone(),
            activity,
            idempotency_key: step.idempotency_key.clone(),
            attempt: step.attempt,
            input,
            deadline_ms: step.deadline_ms,
        });
        self.event(
            Some(i),
            EventKind::Started,
            "Operation started",
            environment.now_ms,
        )?;
        Ok(effect)
    }

    pub(super) fn finish(
        &mut self,
        i: usize,
        outcome: ActivityOutcome,
        now: u64,
    ) -> Result<(), WorkflowError> {
        self.checkpoint.steps[i].deadline_ms = None;
        match outcome {
            ActivityOutcome::Succeeded { output } => {
                self.succeed(i, output, "Operation completed", now)
            }
            ActivityOutcome::Cancelled { message } => {
                let automatic = matches!(
                    self.definition.steps[i].operation,
                    StepKind::Activity {
                        mode: ActivityMode::Automatic,
                        ..
                    }
                );
                let step = &mut self.checkpoint.steps[i];
                step.message = message.clone();
                step.finished_at_ms = Some(now);
                step.retry_at_ms = None;
                if self.checkpoint.cancel_requested {
                    step.status = StepStatus::Cancelled;
                } else {
                    // A confirmed cancellation means no effect was committed.
                    // It may be a dismissed picker, so it consumes no retry.
                    // Uncertain/partial effects must instead report Failed
                    // with uncertain=true and require reconciliation.
                    step.status = StepStatus::Pending;
                    step.attempt = step.attempt.saturating_sub(1);
                    step.progress = Progress::default();
                    // A cancelled automatic activity must not immediately be
                    // re-dispatched by the scheduler in this same transition.
                    if automatic {
                        self.checkpoint.paused = true;
                    }
                }
                self.event(Some(i), EventKind::Cancelled, &message, now)
            }
            ActivityOutcome::Failed {
                message,
                retryable,
                uncertain,
            } => {
                let policy = &self.definition.steps[i].retry;
                let retry_safe = matches!(
                    self.definition.steps[i].operation,
                    StepKind::Activity {
                        recovery: RecoveryPolicy::RetrySafe,
                        ..
                    }
                );
                let step = &mut self.checkpoint.steps[i];
                step.message = message.clone();
                step.finished_at_ms = Some(now);
                let kind = if uncertain
                    && (!retry_safe
                        || !retryable
                        || step.attempt >= policy.max_attempts
                        || self.checkpoint.cancel_requested)
                {
                    step.status = StepStatus::NeedsAttention;
                    EventKind::NeedsAttention
                } else if self.checkpoint.cancel_requested {
                    step.status = StepStatus::Cancelled;
                    EventKind::Cancelled
                } else if retryable && step.attempt < policy.max_attempts {
                    step.status = StepStatus::WaitingRetry;
                    step.retry_at_ms = Some(
                        now.saturating_add(policy.delay(step.attempt))
                            .min(MAX_SAFE_INTEGER),
                    );
                    EventKind::RetryScheduled
                } else {
                    step.status = StepStatus::Failed;
                    EventKind::Failed
                };
                self.event(Some(i), kind, &message, now)
            }
        }
    }

    pub(super) fn succeed(
        &mut self,
        i: usize,
        output: Value,
        message: &str,
        now: u64,
    ) -> Result<(), WorkflowError> {
        let step = &mut self.checkpoint.steps[i];
        step.status = StepStatus::Succeeded;
        step.output = output;
        step.message = message.into();
        step.finished_at_ms = Some(now);
        step.deadline_ms = None;
        step.retry_at_ms = None;
        if let Some(total) = step.progress.total {
            step.progress.completed = total;
        }
        self.event(Some(i), EventKind::Succeeded, message, now)
    }

    pub(super) fn skip_step(
        &mut self,
        i: usize,
        reason: String,
        now: u64,
    ) -> Result<(), WorkflowError> {
        let step = &mut self.checkpoint.steps[i];
        step.status = StepStatus::Skipped;
        step.message = reason.clone();
        step.finished_at_ms = Some(now);
        step.retry_at_ms = None;
        step.deadline_ms = None;
        self.event(Some(i), EventKind::Skipped, &reason, now)
    }

    pub(super) fn prepare_retry(&mut self, i: usize, now: u64) -> Result<(), WorkflowError> {
        if self.checkpoint.steps[i].attempt >= self.definition.steps[i].retry.max_attempts {
            return Err(WorkflowError::RetryLimit);
        }
        let step = &mut self.checkpoint.steps[i];
        step.status = StepStatus::Pending;
        step.retry_at_ms = None;
        step.deadline_ms = None;
        step.finished_at_ms = None;
        step.progress = Progress::default();
        self.event(
            Some(i),
            EventKind::Retried,
            "Ready for another attempt",
            now,
        )
    }

    pub(super) fn event(
        &mut self,
        index: Option<usize>,
        kind: EventKind,
        message: &str,
        now: u64,
    ) -> Result<(), WorkflowError> {
        self.checkpoint.sequence = self
            .checkpoint
            .sequence
            .checked_add(1)
            .ok_or(WorkflowError::IdentityExhausted)?;
        if self.checkpoint.events.len() == MAX_EVENTS {
            self.checkpoint.events.remove(0);
        }
        self.checkpoint.events.push(WorkflowEvent {
            sequence: self.checkpoint.sequence,
            at_ms: now,
            step_id: index.map(|i| self.definition.steps[i].id.clone()),
            kind,
            message: message.into(),
        });
        Ok(())
    }
}
