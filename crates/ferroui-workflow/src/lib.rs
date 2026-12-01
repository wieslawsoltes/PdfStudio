//! Deterministic workflow orchestration, independent of UI, I/O and async runtime.
//!
//! A host persists the checkpoint before dispatching returned effects and sends
//! scoped receipts afterwards. Completed effects are retained; interrupted effects
//! require either an explicit retry-safe contract or host reconciliation. This is
//! an orchestration engine, not a transactional storage or exactly-once I/O system.

mod definition;
mod engine;
mod model;

pub use definition::*;
pub use engine::WorkflowMachine;
pub use model::*;

pub type WorkflowRun = WorkflowMachine;
