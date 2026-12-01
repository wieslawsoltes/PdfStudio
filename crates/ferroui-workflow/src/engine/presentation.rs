use super::*;

impl WorkflowMachine {
    pub fn snapshot(&self, environment: &Environment) -> WorkflowSnapshot {
        let status = self.status(environment);
        let schedulable = !self.checkpoint.paused
            && !self.checkpoint.cancel_requested
            && !self.failed_or_uncertain();
        let mut total_weight = 0.0;
        let mut completed_weight = 0.0;
        let mut views = Vec::with_capacity(self.definition.steps.len());
        for (i, definition) in self.definition.steps.iter().enumerate() {
            let record = &self.checkpoint.steps[i];
            let blocked = self.blockers(i, environment);
            let ready = matches!(record.status, StepStatus::Pending | StepStatus::Ready)
                && blocked.is_empty();
            let (kind, manual) = match definition.operation {
                StepKind::Activity { mode, .. } => ("activity", mode == ActivityMode::Manual),
                StepKind::Review => ("review", true),
                StepKind::Wait { .. } => ("wait", false),
            };
            let weight = f64::from(definition.weight);
            total_weight += weight;
            if record.status.is_complete() {
                completed_weight += weight;
            } else if record.status.is_in_flight() {
                if let Some(total) = record.progress.total.filter(|&t| t > 0) {
                    completed_weight +=
                        weight * (record.progress.completed as f64 / total as f64).min(1.0);
                }
            }
            views.push(StepView {
                id: definition.id.clone(),
                title: definition.title.clone(),
                instruction: definition.instruction.clone(),
                target: definition.target.clone(),
                kind: kind.into(),
                manual,
                status: if ready {
                    StepStatus::Ready
                } else {
                    record.status
                },
                attempt: record.attempt,
                progress: record.progress.clone(),
                message: record.message.clone(),
                blocked,
                can_start: schedulable && ready && kind == "activity" && self.capacity_available(i),
                can_acknowledge: schedulable && ready && kind == "review",
                can_retry: !self.checkpoint.cancel_requested
                    && matches!(record.status, StepStatus::Failed | StepStatus::WaitingRetry)
                    && record.attempt < definition.retry.max_attempts,
                can_skip: !self.checkpoint.cancel_requested
                    && definition.skippable
                    && self.dependencies_complete(i)
                    && !record.status.is_terminal()
                    && !record.status.is_in_flight()
                    && record.status != StepStatus::NeedsAttention,
                retry_at_ms: record.retry_at_ms,
            });
        }
        let active_steps = views
            .iter()
            .filter(|s| s.status.is_in_flight())
            .map(|s| s.id.clone())
            .collect();
        let current_step =
            self.index
                .order
                .iter()
                .map(|&i| &views[i])
                .find(|s| s.status.is_in_flight())
                .or_else(|| {
                    self.index.order.iter().map(|&i| &views[i]).find(|s| {
                        matches!(s.status, StepStatus::NeedsAttention | StepStatus::Failed)
                    })
                })
                .or_else(|| {
                    self.index
                        .order
                        .iter()
                        .map(|&i| &views[i])
                        .find(|s| s.status == StepStatus::Ready)
                })
                .or_else(|| {
                    self.index
                        .order
                        .iter()
                        .map(|&i| &views[i])
                        .find(|s| !s.status.is_terminal())
                })
                .map(|s| s.id.clone());
        let next_wake_ms = self
            .checkpoint
            .steps
            .iter()
            .flat_map(|s| [s.retry_at_ms, s.deadline_ms])
            .flatten()
            .min();
        WorkflowSnapshot {
            run_id: self.checkpoint.run_id.clone(),
            definition_id: self.definition.id.clone(),
            definition_revision: self.definition.revision,
            title: self.definition.title.clone(),
            summary: self.definition.summary.clone(),
            scope: self.checkpoint.scope.clone(),
            status,
            completed_steps: views.iter().filter(|s| s.status.is_complete()).count(),
            total_steps: views.len(),
            progress: (completed_weight / total_weight).clamp(0.0, 1.0),
            active_steps,
            current_step,
            next_wake_ms,
            steps: views,
            events: self.checkpoint.events.clone(),
        }
    }

    pub(super) fn status(&self, environment: &Environment) -> RunStatus {
        let steps = &self.checkpoint.steps;
        if self.checkpoint.cancel_requested {
            return if steps.iter().all(|s| s.status.is_terminal()) {
                RunStatus::Cancelled
            } else {
                RunStatus::Cancelling
            };
        }
        if steps.iter().all(|s| s.status.is_complete()) {
            return RunStatus::Completed;
        }
        if self.checkpoint.paused {
            return RunStatus::Paused;
        }
        if steps.iter().any(|s| s.status == StepStatus::NeedsAttention) {
            return RunStatus::NeedsAttention;
        }
        if steps.iter().any(|s| s.status == StepStatus::Failed) {
            return RunStatus::Failed;
        }
        if steps.iter().any(|s| s.status.is_in_flight()) {
            return RunStatus::Running;
        }
        if !self.checkpoint.started {
            return RunStatus::Ready;
        }
        if steps.iter().enumerate().any(|(i, s)| {
            matches!(s.status, StepStatus::Pending | StepStatus::Ready)
                && self.blockers(i, environment).is_empty()
                && matches!(
                    self.definition.steps[i].operation,
                    StepKind::Activity {
                        mode: ActivityMode::Automatic,
                        ..
                    }
                )
        }) {
            RunStatus::Running
        } else {
            RunStatus::Waiting
        }
    }
}
