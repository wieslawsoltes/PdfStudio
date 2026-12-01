use crate::WorkflowError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const MAX_STEPS: usize = 1024;
pub const MAX_PARALLEL: usize = 32;
pub const MAX_PAYLOAD_BYTES: usize = 256 * 1024;
pub const MAX_CHECKPOINT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_EVENTS: usize = 256;
pub(crate) const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DataSource {
    Input {
        #[serde(default)]
        pointer: String,
    },
    Output {
        step_id: String,
        #[serde(default)]
        pointer: String,
    },
}

/// Bind one top-level activity input field to workflow input or an ancestor's
/// output. Payloads should contain durable references, never images/PDF bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputBinding {
    pub field: String,
    pub source: DataSource,
    #[serde(default = "yes")]
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Predicate {
    Always,
    Flag { key: String },
    Capability { key: String },
    Equals { source: DataSource, value: Value },
    Exists { source: DataSource },
    All { items: Vec<Predicate> },
    Any { items: Vec<Predicate> },
    Not { predicate: Box<Predicate> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub condition: Predicate,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActivityMode {
    #[default]
    Automatic,
    Manual,
}

/// RetrySafe means replaying with the stable idempotency key is safe. Reconcile
/// means the host must determine whether an interrupted effect already happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryPolicy {
    RetrySafe,
    #[default]
    Reconcile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StepKind {
    Activity {
        key: String,
        #[serde(default)]
        input: Value,
        #[serde(default)]
        bindings: Vec<InputBinding>,
        #[serde(default)]
        mode: ActivityMode,
        #[serde(default)]
        recovery: RecoveryPolicy,
        #[serde(default)]
        timeout_ms: Option<u64>,
    },
    Review,
    Wait {
        condition: Predicate,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetryPolicy {
    /// Total attempts, including the first; always bounded to 1..=64.
    #[serde(default = "one")]
    pub max_attempts: u32,
    #[serde(default)]
    pub initial_delay_ms: u64,
    #[serde(default = "two")]
    pub multiplier: u32,
    #[serde(default = "default_delay")]
    pub max_delay_ms: u64,
}
impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 1,
            initial_delay_ms: 0,
            multiplier: 2,
            max_delay_ms: 60_000,
        }
    }
}
impl RetryPolicy {
    pub(crate) fn delay(&self, attempt: u32) -> u64 {
        let mut delay = self.initial_delay_ms;
        for _ in 1..attempt {
            delay = delay
                .saturating_mul(u64::from(self.multiplier))
                .min(self.max_delay_ms);
        }
        delay.min(self.max_delay_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepDefinition {
    pub id: String,
    pub title: String,
    pub instruction: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub requirements: Vec<Requirement>,
    #[serde(default)]
    pub when: Option<Predicate>,
    pub operation: StepKind,
    #[serde(default)]
    pub retry: RetryPolicy,
    #[serde(default)]
    pub skippable: bool,
    /// Steps sharing a resource cannot execute concurrently (e.g. "document").
    #[serde(default)]
    pub resources: Vec<String>,
    #[serde(default = "one")]
    pub weight: u32,
}
impl StepDefinition {
    pub fn activity(
        id: impl Into<String>,
        title: impl Into<String>,
        key: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            instruction: String::new(),
            target: None,
            dependencies: vec![],
            requirements: vec![],
            when: None,
            operation: StepKind::Activity {
                key: key.into(),
                input: Value::Null,
                bindings: vec![],
                mode: ActivityMode::Automatic,
                recovery: RecoveryPolicy::Reconcile,
                timeout_ms: None,
            },
            retry: RetryPolicy::default(),
            skippable: false,
            resources: vec![],
            weight: 1,
        }
    }
    pub fn review(id: impl Into<String>, title: impl Into<String>) -> Self {
        let mut step = Self::activity(id, title, "review");
        step.operation = StepKind::Review;
        step
    }
    pub fn after(mut self, id: impl Into<String>) -> Self {
        self.dependencies.push(id.into());
        self
    }
    pub fn instruction(mut self, text: impl Into<String>) -> Self {
        self.instruction = text.into();
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDefinition {
    pub id: String,
    #[serde(default = "one")]
    pub revision: u32,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "one_usize")]
    pub max_parallel: usize,
    pub steps: Vec<StepDefinition>,
}
impl WorkflowDefinition {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        steps: Vec<StepDefinition>,
    ) -> Self {
        Self {
            id: id.into(),
            revision: 1,
            title: title.into(),
            summary: String::new(),
            max_parallel: 1,
            steps,
        }
    }
    pub fn validate(&self) -> Result<(), WorkflowError> {
        self.index().map(|_| ())
    }
    pub fn fingerprint(&self) -> String {
        // Stable serialization (struct field order and BTree-backed JSON objects).
        // Compatibility check only; not an authentication or integrity signature.
        let bytes = serde_json::to_vec(self).expect("finite JSON workflow");
        let mut hash = 0xcbf29ce484222325u64;
        for byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        format!("{:016x}", hash)
    }
    pub(crate) fn index(&self) -> Result<DefinitionIndex, WorkflowError> {
        key(&self.id, "workflow identity")?;
        text(&self.title, "workflow title", 256, false)?;
        text(&self.summary, "workflow summary", 8192, true)?;
        if self.revision == 0
            || !(1..=MAX_PARALLEL).contains(&self.max_parallel)
            || self.steps.is_empty()
            || self.steps.len() > MAX_STEPS
        {
            return invalid("Invalid revision, concurrency, or step count");
        }
        let mut by_id = BTreeMap::new();
        for (i, step) in self.steps.iter().enumerate() {
            key(&step.id, "step identity")?;
            if by_id.insert(step.id.clone(), i).is_some() {
                return invalid("Duplicate step identity");
            }
        }
        let mut children = vec![vec![]; self.steps.len()];
        let mut indegree = vec![0; self.steps.len()];
        for (i, step) in self.steps.iter().enumerate() {
            text(&step.title, "step title", 256, false)?;
            text(&step.instruction, "step instruction", 8192, true)?;
            if let Some(target) = &step.target {
                key(target, "target")?;
            }
            if step.dependencies.len() > MAX_STEPS
                || step.requirements.len() > 64
                || step.resources.len() > 32
                || step.weight == 0
                || step.weight > 1_000_000
            {
                return invalid("Invalid step limits or weight");
            }
            if !(1..=64).contains(&step.retry.max_attempts)
                || !(1..=16).contains(&step.retry.multiplier)
                || step.retry.initial_delay_ms > step.retry.max_delay_ms
                || step.retry.max_delay_ms > 86_400_000
            {
                return invalid("Invalid bounded retry policy");
            }
            let mut seen = BTreeSet::new();
            for id in &step.dependencies {
                let parent = *by_id.get(id).ok_or_else(|| {
                    WorkflowError::InvalidDefinition(format!("Unknown dependency {id}"))
                })?;
                if parent == i || !seen.insert(parent) {
                    return invalid("Self or duplicate dependency");
                }
                children[parent].push(i);
                indegree[i] += 1;
            }
            seen.clear();
            let mut resources = BTreeSet::new();
            for resource in &step.resources {
                key(resource, "resource")?;
                if !resources.insert(resource) {
                    return invalid("Duplicate resource");
                }
            }
            for requirement in &step.requirements {
                text(&requirement.message, "requirement message", 2048, false)?;
                predicate(&requirement.condition)?;
            }
            if let Some(when) = &step.when {
                predicate(when)?;
            }
            match &step.operation {
                StepKind::Activity {
                    key: activity,
                    input,
                    bindings,
                    timeout_ms,
                    ..
                } => {
                    key(activity, "activity identity")?;
                    payload(input)?;
                    if bindings.len() > 64
                        || (!bindings.is_empty() && !input.is_null() && !input.is_object())
                    {
                        return invalid("Bindings require an object input and at most 64 fields");
                    }
                    let mut fields = BTreeSet::new();
                    for binding in bindings {
                        key(&binding.field, "binding field")?;
                        source(&binding.source)?;
                        if !fields.insert(&binding.field) {
                            return invalid("Duplicate input binding");
                        }
                    }
                    if timeout_ms.is_some_and(|ms| ms == 0 || ms > 604_800_000) {
                        return invalid("Activity timeout must be at most seven days");
                    }
                }
                StepKind::Wait { condition } => predicate(condition)?,
                StepKind::Review => {}
            }
        }
        let mut queue: VecDeque<_> = indegree
            .iter()
            .enumerate()
            .filter(|(_, n)| **n == 0)
            .map(|(i, _)| i)
            .collect();
        let mut order = vec![];
        while let Some(i) = queue.pop_front() {
            order.push(i);
            for &child in &children[i] {
                indegree[child] -= 1;
                if indegree[child] == 0 {
                    queue.push_back(child);
                }
            }
        }
        if order.len() != self.steps.len() {
            return invalid("Workflow dependencies contain a cycle");
        }
        for step in &self.steps {
            let mut ancestors = BTreeSet::new();
            let mut pending = step.dependencies.clone();
            while let Some(id) = pending.pop() {
                if ancestors.insert(id.clone()) {
                    pending.extend(self.steps[by_id[&id]].dependencies.iter().cloned());
                }
            }
            let mut sources = vec![];
            if let Some(p) = &step.when {
                sources_in(p, &mut sources);
            }
            for r in &step.requirements {
                sources_in(&r.condition, &mut sources);
            }
            match &step.operation {
                StepKind::Activity { bindings, .. } => {
                    sources.extend(bindings.iter().map(|b| &b.source))
                }
                StepKind::Wait { condition } => sources_in(condition, &mut sources),
                _ => {}
            }
            for value in sources {
                if let DataSource::Output { step_id, .. } = value {
                    if !ancestors.contains(step_id) {
                        return invalid(format!(
                            "Output {step_id} is not a dependency ancestor of {}",
                            step.id
                        ));
                    }
                }
            }
        }
        if serde_json::to_vec(self)
            .map_err(|e| WorkflowError::InvalidDefinition(e.to_string()))?
            .len()
            > MAX_CHECKPOINT_BYTES
        {
            return invalid("Workflow definition exceeds the size limit");
        }
        Ok(DefinitionIndex { by_id, order })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DefinitionIndex {
    pub by_id: BTreeMap<String, usize>,
    pub order: Vec<usize>,
}
fn sources_in<'a>(p: &'a Predicate, output: &mut Vec<&'a DataSource>) {
    match p {
        Predicate::Equals { source, .. } | Predicate::Exists { source } => output.push(source),
        Predicate::All { items } | Predicate::Any { items } => {
            for p in items {
                sources_in(p, output);
            }
        }
        Predicate::Not { predicate } => sources_in(predicate, output),
        _ => {}
    }
}
fn predicate(value: &Predicate) -> Result<(), WorkflowError> {
    let mut pending = vec![(value, 0)];
    let mut count = 0;
    while let Some((p, depth)) = pending.pop() {
        count += 1;
        if depth > 16 || count > 256 {
            return invalid("Predicate exceeds depth or node budget");
        }
        match p {
            Predicate::Always => {}
            Predicate::Flag { key: k } | Predicate::Capability { key: k } => {
                key(k, "condition key")?
            }
            Predicate::Equals { source: s, value } => {
                source(s)?;
                payload(value)?;
            }
            Predicate::Exists { source: s } => source(s)?,
            Predicate::All { items } | Predicate::Any { items } => {
                if items.is_empty() {
                    return invalid("Compound predicates must not be empty");
                }
                pending.extend(items.iter().map(|p| (p, depth + 1)));
            }
            Predicate::Not { predicate } => pending.push((predicate, depth + 1)),
        }
    }
    Ok(())
}
fn source(value: &DataSource) -> Result<(), WorkflowError> {
    let pointer = match value {
        DataSource::Input { pointer } => pointer,
        DataSource::Output { step_id, pointer } => {
            key(step_id, "output step")?;
            pointer
        }
    };
    if pointer.len() > 2048 || (!pointer.is_empty() && !pointer.starts_with('/')) {
        return invalid("Invalid JSON pointer");
    }
    // RFC 6901 permits only ~0 and ~1 escape sequences.
    let mut chars = pointer.chars();
    while let Some(c) = chars.next() {
        if c == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return invalid("Invalid JSON pointer escape");
        }
    }
    Ok(())
}
pub(crate) fn payload(value: &Value) -> Result<(), WorkflowError> {
    if serde_json::to_vec(value)
        .map_err(|e| WorkflowError::InvalidPayload(e.to_string()))?
        .len()
        > MAX_PAYLOAD_BYTES
    {
        return Err(WorkflowError::InvalidPayload(
            "Payload exceeds 256 KiB; pass durable references instead".into(),
        ));
    }
    Ok(())
}
pub(crate) fn key(value: &str, name: &str) -> Result<(), WorkflowError> {
    if value.trim().is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        invalid(format!("Invalid {name}"))
    } else {
        Ok(())
    }
}
pub(crate) fn text(
    value: &str,
    name: &str,
    limit: usize,
    empty: bool,
) -> Result<(), WorkflowError> {
    if value.len() > limit
        || (!empty && value.trim().is_empty())
        || value
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t' && c != '\r')
    {
        invalid(format!("Invalid {name}"))
    } else {
        Ok(())
    }
}
pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T, WorkflowError> {
    Err(WorkflowError::InvalidDefinition(message.into()))
}
fn yes() -> bool {
    true
}
fn one() -> u32 {
    1
}
fn two() -> u32 {
    2
}
fn one_usize() -> usize {
    1
}
fn default_delay() -> u64 {
    60_000
}
