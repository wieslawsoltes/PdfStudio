use super::*;

impl WorkflowMachine {
    pub(super) fn validate_environment(
        &self,
        environment: &Environment,
    ) -> Result<(), WorkflowError> {
        if environment.now_ms < self.checkpoint.clock_ms
            || environment.now_ms > MAX_SAFE_INTEGER
            || environment.capabilities.len() > 1024
            || environment.conditions.len() > 4096
        {
            return Err(WorkflowError::InvalidEnvironment(
                "Clock must be monotonic and environment maps must remain bounded".into(),
            ));
        }
        for k in environment
            .capabilities
            .iter()
            .chain(environment.conditions.keys())
        {
            key(k, "environment key")?;
        }
        Ok(())
    }

    pub(super) fn validate_output(&self, i: usize, output: &Value) -> Result<(), WorkflowError> {
        payload(output)?;
        let size = self
            .checkpoint
            .steps
            .iter()
            .enumerate()
            .map(|(j, s)| {
                serde_json::to_vec(if i == j { output } else { &s.output })
                    .map(|bytes| bytes.len())
                    .unwrap_or(MAX_OUTPUT_BYTES + 1)
            })
            .sum::<usize>();
        if size > MAX_OUTPUT_BYTES {
            return Err(WorkflowError::InvalidPayload(
                "Combined step outputs exceed 512 KiB; retain document data in the host store"
                    .into(),
            ));
        }
        Ok(())
    }

    pub(super) fn validate_outcome(
        &self,
        i: usize,
        outcome: &ActivityOutcome,
    ) -> Result<(), WorkflowError> {
        match outcome {
            ActivityOutcome::Succeeded { output } => self.validate_output(i, output),
            ActivityOutcome::Failed { message, .. } => text(message, "failure message", 512, false),
            ActivityOutcome::Cancelled { message } => {
                text(message, "cancellation message", 512, true)
            }
        }
    }
}

pub(super) fn idempotency_key(run_id: &str, scope: &str, definition: &str, step: &str) -> String {
    // JSON tuple is injectively encoded; no hash collisions in operation keys.
    serde_json::to_string(&(run_id, scope, definition, step)).expect("serializable identities")
}
pub(super) fn validate_progress(
    completed: u64,
    total: Option<u64>,
    message: &str,
) -> Result<(), WorkflowError> {
    text(message, "progress message", 256, true)?;
    if completed > MAX_SAFE_INTEGER
        || total.is_some_and(|total| total > MAX_SAFE_INTEGER || completed > total)
    {
        return Err(WorkflowError::InvalidPayload(
            "Invalid progress counters".into(),
        ));
    }
    Ok(())
}

pub(super) fn validate_checkpoint(
    def: &WorkflowDefinition,
    cp: &WorkflowCheckpoint,
    scope: &str,
    index: &DefinitionIndex,
) -> Result<(), WorkflowError> {
    if cp.schema_version != 1
        || cp.definition_id != def.id
        || cp.definition_revision != def.revision
        || cp.definition_fingerprint != def.fingerprint()
        || cp.scope != scope
    {
        return Err(WorkflowError::IncompatibleCheckpoint);
    }
    let bad = |message: &str| WorkflowError::InvalidCheckpoint(message.into());
    if cp.generation == 0
        || cp.clock_ms > MAX_SAFE_INTEGER
        || cp.steps.len() != def.steps.len()
        || cp.events.len() > MAX_EVENTS
    {
        return Err(bad("Invalid generation, clock, step count, or event count"));
    }
    key(&cp.run_id, "run identity")?;
    key(&cp.scope, "scope")?;
    payload(&cp.input)?;
    if serde_json::to_vec(cp)
        .map_err(|e| bad(&e.to_string()))?
        .len()
        > MAX_CHECKPOINT_BYTES
    {
        return Err(bad("Checkpoint exceeds four MiB"));
    }
    let mut output_size = 0;
    let mut active_count = 0;
    let mut active_resources = std::collections::BTreeSet::new();
    for (i, step) in cp.steps.iter().enumerate() {
        let definition = &def.steps[i];
        if step.id != definition.id
            || step.attempt > definition.retry.max_attempts
            || step.idempotency_key
                != idempotency_key(&cp.run_id, &cp.scope, &cp.definition_fingerprint, &step.id)
        {
            return Err(bad("Step identity, attempt, or operation key mismatch"));
        }
        payload(&step.output)?;
        text(&step.message, "step message", 512, true)?;
        validate_progress(
            step.progress.completed,
            step.progress.total,
            &step.progress.message,
        )?;
        output_size += serde_json::to_vec(&step.output)
            .map_err(|e| bad(&e.to_string()))?
            .len();
        if [
            step.retry_at_ms,
            step.started_at_ms,
            step.finished_at_ms,
            step.deadline_ms,
        ]
        .into_iter()
        .flatten()
        .any(|t| t > MAX_SAFE_INTEGER)
        {
            return Err(bad("Invalid step time"));
        }
        if [step.started_at_ms, step.finished_at_ms]
            .into_iter()
            .flatten()
            .any(|t| t > cp.clock_ms)
        {
            return Err(bad("Recorded work is newer than the checkpoint"));
        }
        if step.deadline_ms.is_some() && !step.status.is_in_flight() {
            return Err(bad("Only an in-flight activity may have a deadline"));
        }
        if step.retry_at_ms.is_some() && step.status != StepStatus::WaitingRetry {
            return Err(bad("Only a waiting retry may have a retry timer"));
        }
        if step.status == StepStatus::Succeeded
            && matches!(definition.operation, StepKind::Activity { .. })
            && step.attempt == 0
        {
            return Err(bad("Successful activity has no attempt"));
        }
        if step.status == StepStatus::NeedsAttention
            && (step.attempt == 0 || !matches!(definition.operation, StepKind::Activity { .. }))
        {
            return Err(bad("Only an attempted activity may need reconciliation"));
        }
        if step.status == StepStatus::Skipped && !definition.skippable && definition.when.is_none()
        {
            return Err(bad("Required unconditional step cannot be skipped"));
        }
        if step.status.is_in_flight()
            && (step.attempt == 0 || !matches!(definition.operation, StepKind::Activity { .. }))
        {
            return Err(bad("Only an attempted activity may be in flight"));
        }
        if step.status.is_in_flight() {
            active_count += 1;
            if active_count > def.max_parallel
                || step.finished_at_ms.is_some()
                || step.started_at_ms.is_none()
            {
                return Err(bad("Invalid active concurrency or timing"));
            }
            for resource in &definition.resources {
                if !active_resources.insert(resource) {
                    return Err(bad("Concurrent activities share an exclusive resource"));
                }
            }
        }
        if step.status == StepStatus::WaitingRetry
            && (step.retry_at_ms.is_none()
                || step.attempt == 0
                || step.attempt >= definition.retry.max_attempts)
        {
            return Err(bad("Invalid scheduled retry"));
        }
        if step.status == StepStatus::Cancelled && !cp.cancel_requested {
            return Err(bad("Cancelled step without workflow cancellation"));
        }
        if step.status == StepStatus::Cancelling && !cp.cancel_requested {
            return Err(bad("Cancelling step without workflow cancellation"));
        }
        if step.status.is_complete()
            || step.status.is_in_flight()
            || step.status == StepStatus::WaitingRetry
            || step.status == StepStatus::NeedsAttention
        {
            if definition
                .dependencies
                .iter()
                .any(|id| !cp.steps[index.by_id[id]].status.is_complete())
            {
                return Err(bad("Step evidence precedes its dependencies"));
            }
        }
        if step.status != StepStatus::Succeeded && !step.output.is_null() {
            return Err(bad("Only a successful step can retain output"));
        }
    }
    if output_size > MAX_OUTPUT_BYTES {
        return Err(bad("Combined outputs exceed their budget"));
    }
    let mut previous = 0;
    for event in &cp.events {
        if event.sequence <= previous
            || event.sequence > cp.sequence
            || event.at_ms > cp.clock_ms
            || event
                .step_id
                .as_ref()
                .is_some_and(|id| !index.by_id.contains_key(id))
        {
            return Err(bad("Invalid event sequence or identity"));
        }
        text(&event.message, "event message", 512, true)?;
        previous = event.sequence;
    }
    Ok(())
}
