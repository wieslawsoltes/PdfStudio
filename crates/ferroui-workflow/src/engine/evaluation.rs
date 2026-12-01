use super::*;

impl WorkflowMachine {
    pub(super) fn activity_input(&self, i: usize) -> Result<Value, WorkflowError> {
        let StepKind::Activity {
            input, bindings, ..
        } = &self.definition.steps[i].operation
        else {
            return Err(WorkflowError::WrongStepKind);
        };
        let mut value = input.clone();
        if !bindings.is_empty() {
            if value.is_null() {
                value = Value::Object(Map::new());
            }
            let object = value.as_object_mut().ok_or_else(|| {
                WorkflowError::InvalidPayload("Bindings require an object input".into())
            })?;
            for binding in bindings {
                if let Some(source) = self.data(&binding.source) {
                    object.insert(binding.field.clone(), source.clone());
                } else if binding.required {
                    return Err(WorkflowError::Blocked(format!(
                        "Waiting for input {}",
                        binding.field
                    )));
                }
            }
        }
        payload(&value)?;
        Ok(value)
    }

    pub(super) fn data(&self, source: &DataSource) -> Option<&Value> {
        match source {
            DataSource::Input { pointer } => self.checkpoint.input.pointer(pointer),
            DataSource::Output { step_id, pointer } => {
                self.index.by_id.get(step_id).and_then(|&i| {
                    let step = &self.checkpoint.steps[i];
                    if step.status == StepStatus::Succeeded {
                        step.output.pointer(pointer)
                    } else {
                        None
                    }
                })
            }
        }
    }

    pub(super) fn evaluate(
        &self,
        predicate: &Predicate,
        environment: &Environment,
    ) -> Option<bool> {
        match predicate {
            Predicate::Always => Some(true),
            Predicate::Flag { key } => environment.conditions.get(key).copied(),
            Predicate::Capability { key } => Some(environment.capabilities.contains(key)),
            Predicate::Equals { source, value } => self.data(source).map(|data| data == value),
            Predicate::Exists { source } => Some(self.data(source).is_some()),
            Predicate::Not { predicate } => self.evaluate(predicate, environment).map(|b| !b),
            Predicate::All { items } => {
                let mut unknown = false;
                for p in items {
                    match self.evaluate(p, environment) {
                        Some(false) => return Some(false),
                        None => unknown = true,
                        _ => {}
                    }
                }
                if unknown {
                    None
                } else {
                    Some(true)
                }
            }
            Predicate::Any { items } => {
                let mut unknown = false;
                for p in items {
                    match self.evaluate(p, environment) {
                        Some(true) => return Some(true),
                        None => unknown = true,
                        _ => {}
                    }
                }
                if unknown {
                    None
                } else {
                    Some(false)
                }
            }
        }
    }

    pub(super) fn blockers(&self, i: usize, environment: &Environment) -> Vec<String> {
        let step = &self.definition.steps[i];
        let record = &self.checkpoint.steps[i];
        if record.status.is_terminal() || record.status.is_in_flight() {
            return vec![];
        }
        let mut blocked = vec![];
        if !self.dependencies_complete(i) {
            blocked.push("Complete the preceding steps first.".into());
        }
        if step
            .when
            .as_ref()
            .is_some_and(|p| self.evaluate(p, environment) != Some(true))
        {
            blocked.push(
                "Waiting for the workflow options to determine whether this step is needed.".into(),
            );
        }
        for requirement in &step.requirements {
            if self.evaluate(&requirement.condition, environment) != Some(true) {
                blocked.push(requirement.message.clone());
            }
        }
        if let StepKind::Activity { bindings, .. } = &step.operation {
            for binding in bindings {
                if binding.required && self.data(&binding.source).is_none() {
                    blocked.push(format!("Waiting for input {}.", binding.field));
                }
            }
        }
        if let StepKind::Wait { condition } = &step.operation {
            if self.evaluate(condition, environment) != Some(true) {
                blocked.push(step.instruction.clone());
            }
        }
        blocked
    }

    pub(super) fn dependencies_complete(&self, i: usize) -> bool {
        self.definition.steps[i].dependencies.iter().all(|id| {
            self.checkpoint.steps[self.index.by_id[id]]
                .status
                .is_complete()
        })
    }

    pub(super) fn failed_or_uncertain(&self) -> bool {
        self.checkpoint
            .steps
            .iter()
            .any(|s| matches!(s.status, StepStatus::Failed | StepStatus::NeedsAttention))
    }

    pub(super) fn capacity_available(&self, i: usize) -> bool {
        self.tickets.len() < self.definition.max_parallel
            && self.tickets.values().all(|&other| {
                !self.definition.steps[i]
                    .resources
                    .iter()
                    .any(|r| self.definition.steps[other].resources.contains(r))
            })
    }

    pub(super) fn ensure_capacity(&self, i: usize) -> Result<(), WorkflowError> {
        if self.capacity_available(i) {
            Ok(())
        } else {
            Err(WorkflowError::Blocked(
                "Wait for the current operation using this resource to finish.".into(),
            ))
        }
    }

    pub(super) fn ensure_ready(
        &self,
        i: usize,
        environment: &Environment,
    ) -> Result<(), WorkflowError> {
        if !matches!(
            self.checkpoint.steps[i].status,
            StepStatus::Pending | StepStatus::Ready
        ) {
            return Err(WorkflowError::Blocked(
                "This step is not ready to run.".into(),
            ));
        }
        let blockers = self.blockers(i, environment);
        if blockers.is_empty() {
            Ok(())
        } else {
            Err(WorkflowError::Blocked(blockers.join(" ")))
        }
    }

    pub(super) fn ensure_open(&self) -> Result<(), WorkflowError> {
        if self.checkpoint.steps.iter().all(|s| s.status.is_terminal()) {
            Err(WorkflowError::NotActive)
        } else {
            Ok(())
        }
    }

    pub(super) fn ensure_schedulable(&self) -> Result<(), WorkflowError> {
        self.ensure_open()?;
        if self.checkpoint.cancel_requested {
            Err(WorkflowError::NotActive)
        } else if self.checkpoint.paused || self.failed_or_uncertain() {
            Err(WorkflowError::NotRunning)
        } else {
            Ok(())
        }
    }

    pub(super) fn step_index(&self, id: &str) -> Result<usize, WorkflowError> {
        self.index
            .by_id
            .get(id)
            .copied()
            .ok_or_else(|| WorkflowError::UnknownStep(id.into()))
    }

    pub(super) fn ticket_index(&self, ticket: &str) -> Result<usize, WorkflowError> {
        self.tickets
            .get(ticket)
            .copied()
            .filter(|&i| self.checkpoint.steps[i].status.is_in_flight())
            .ok_or(WorkflowError::StaleTicket)
    }
}
