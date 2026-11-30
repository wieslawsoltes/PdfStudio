//! Reusable guided workflows with explicit completion evidence.
//!
//! The engine is independent of documents, commands, async runtimes and UI.
//! A host supplies live conditions and acknowledges the result of an actual
//! operation through a scoped action ticket. Advancing a guide never executes
//! an operation or invents its successful completion.
//!
//! The optional `ui` feature adds composable native FerroUI header, instruction,
//! footer and frame functions. The caller supplies its existing editor content.

mod definition;
mod session;

pub use definition::{CompletionRule, Requirement, StepDefinition, WizardDefinition};
pub use session::{
    ActionOutcome, ActionTicket, Advance, StepReadiness, WizardCheckpoint, WizardError,
    WizardSession, WizardStatus,
};

#[cfg(feature = "ui")]
pub mod ui;
