use crate::{WorkflowDefinition, MAX_EVENTS};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Live host facts and a monotonic wall-clock value (milliseconds). Time advances
/// only when a command arrives; the engine starts no threads and owns no timers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Environment {
    pub now_ms: u64,
    pub capabilities: BTreeSet<String>,
    pub conditions: BTreeMap<String, bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Ready,
    Running,
    Waiting,
    Paused,
    Failed,
    NeedsAttention,
    Cancelling,
    Cancelled,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Ready,
    Running,
    WaitingRetry,
    Succeeded,
    Failed,
    Skipped,
    NeedsAttention,
    Cancelling,
    Cancelled,
}
impl StepStatus {
    pub fn is_complete(self) -> bool {
        matches!(self, Self::Succeeded | Self::Skipped)
    }
    pub fn is_terminal(self) -> bool {
        self.is_complete() || self == Self::Cancelled
    }
    pub fn is_in_flight(self) -> bool {
        matches!(self, Self::Running | Self::Cancelling)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    pub completed: u64,
    pub total: Option<u64>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActivityOutcome {
    Succeeded {
        #[serde(default)]
        output: Value,
    },
    Failed {
        message: String,
        #[serde(default)]
        retryable: bool,
        /// True when a side effect may have committed before the failure.
        #[serde(default)]
        uncertain: bool,
    },
    Cancelled {
        #[serde(default)]
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reconciliation {
    Succeeded {
        #[serde(default)]
        output: Value,
    },
    /// A host has established that replay is safe; no completion is invented.
    Retry,
    Failed {
        message: String,
    },
    Cancelled {
        #[serde(default)]
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum EngineCommand {
    #[serde(rename = "poll", alias = "tick")]
    Tick,
    Start {
        step_id: String,
    },
    Acknowledge {
        step_id: String,
        #[serde(default)]
        output: Value,
    },
    Complete {
        ticket: String,
        outcome: ActivityOutcome,
    },
    Progress {
        ticket: String,
        completed: u64,
        #[serde(default)]
        total: Option<u64>,
        #[serde(default)]
        message: String,
    },
    Pause,
    Resume,
    Cancel,
    Retry {
        step_id: String,
    },
    Skip {
        step_id: String,
        reason: String,
    },
    Reconcile {
        step_id: String,
        outcome: Reconciliation,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityEffect {
    pub ticket: String,
    pub run_id: String,
    pub scope: String,
    pub step_id: String,
    pub activity: String,
    /// Stable across attempts and checkpoint restore. Hosts must bind their
    /// deduplication/reconciliation records to the scope as well as this key.
    pub idempotency_key: String,
    pub attempt: u32,
    pub input: Value,
    pub deadline_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Effect {
    Activity(ActivityEffect),
    CancelActivity {
        ticket: String,
        step_id: String,
        idempotency_key: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepRecord {
    pub id: String,
    pub status: StepStatus,
    pub attempt: u32,
    pub progress: Progress,
    pub output: Value,
    pub message: String,
    pub retry_at_ms: Option<u64>,
    pub started_at_ms: Option<u64>,
    pub finished_at_ms: Option<u64>,
    pub deadline_ms: Option<u64>,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Created,
    Started,
    Progress,
    Succeeded,
    Failed,
    RetryScheduled,
    Retried,
    Skipped,
    Paused,
    Resumed,
    CancelRequested,
    Cancelled,
    Restored,
    Reconciled,
    NeedsAttention,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowEvent {
    pub sequence: u32,
    pub at_ms: u64,
    pub step_id: Option<String>,
    pub kind: EventKind,
    pub message: String,
}

/// Checkpoints are trusted host data, not a proof of an external operation.
/// Store atomically before effects; validate document revisions on restore.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowCheckpoint {
    pub schema_version: u32,
    pub definition_id: String,
    pub definition_revision: u32,
    pub definition_fingerprint: String,
    pub run_id: String,
    pub scope: String,
    pub generation: u32,
    pub input: Value,
    pub paused: bool,
    pub cancel_requested: bool,
    pub started: bool,
    pub clock_ms: u64,
    pub sequence: u32,
    pub steps: Vec<StepRecord>,
    pub events: Vec<WorkflowEvent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepView {
    pub id: String,
    pub title: String,
    pub instruction: String,
    pub target: Option<String>,
    /// activity, review, or wait.
    pub kind: String,
    pub manual: bool,
    pub status: StepStatus,
    pub attempt: u32,
    pub progress: Progress,
    pub message: String,
    pub blocked: Vec<String>,
    pub can_start: bool,
    pub can_acknowledge: bool,
    pub can_retry: bool,
    pub can_skip: bool,
    pub retry_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowSnapshot {
    pub run_id: String,
    pub definition_id: String,
    pub definition_revision: u32,
    pub title: String,
    pub summary: String,
    pub scope: String,
    pub status: RunStatus,
    pub completed_steps: usize,
    pub total_steps: usize,
    /// Weighted completed work, in 0..=1. Unknown-total active work contributes 0.
    pub progress: f64,
    pub active_steps: Vec<String>,
    pub current_step: Option<String>,
    pub next_wake_ms: Option<u64>,
    pub steps: Vec<StepView>,
    pub events: Vec<WorkflowEvent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub effects: Vec<Effect>,
    pub snapshot: WorkflowSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowReport {
    pub run_id: String,
    pub definition_id: String,
    pub definition_revision: u32,
    pub scope: String,
    pub status: RunStatus,
    pub steps: Vec<StepRecord>,
    /// Bounded recent events. Persist transitions externally for a complete log.
    pub recent_events: Vec<WorkflowEvent>,
    pub event_capacity: usize,
}
impl WorkflowReport {
    pub(crate) fn new(
        def: &WorkflowDefinition,
        checkpoint: WorkflowCheckpoint,
        status: RunStatus,
    ) -> Self {
        Self {
            run_id: checkpoint.run_id,
            definition_id: def.id.clone(),
            definition_revision: def.revision,
            scope: checkpoint.scope,
            status,
            steps: checkpoint.steps,
            recent_events: checkpoint.events,
            event_capacity: MAX_EVENTS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "message", rename_all = "snake_case")]
pub enum WorkflowError {
    InvalidDefinition(String),
    InvalidPayload(String),
    InvalidEnvironment(String),
    InvalidCheckpoint(String),
    IncompatibleCheckpoint,
    UnknownStep(String),
    Blocked(String),
    NotActive,
    NotRunning,
    WrongStepKind,
    StaleTicket,
    RetryLimit,
    ReconciliationRequired,
    IdentityExhausted,
}
impl fmt::Display for WorkflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDefinition(s) => write!(f, "Invalid workflow: {s}"),
            Self::InvalidPayload(s) => write!(f, "Invalid workflow data: {s}"),
            Self::InvalidEnvironment(s) => write!(f, "Invalid workflow environment: {s}"),
            Self::InvalidCheckpoint(s) => write!(f, "Invalid workflow checkpoint: {s}"),
            Self::IncompatibleCheckpoint => f.write_str(
                "The saved workflow belongs to another definition or document revision.",
            ),
            Self::UnknownStep(s) => write!(f, "Unknown workflow step: {s}"),
            Self::Blocked(s) => write!(f, "{s}"),
            Self::NotActive => f.write_str("This workflow is not active."),
            Self::NotRunning => f.write_str("This workflow is paused or waiting for recovery."),
            Self::WrongStepKind => f.write_str("This action is not available for this step."),
            Self::StaleTicket => f.write_str("This activity receipt is no longer current."),
            Self::RetryLimit => f.write_str("The configured attempt limit has been reached."),
            Self::ReconciliationRequired => {
                f.write_str("Check the interrupted operation's result before continuing.")
            }
            Self::IdentityExhausted => f.write_str("The workflow identity counter is exhausted."),
        }
    }
}
impl std::error::Error for WorkflowError {}
