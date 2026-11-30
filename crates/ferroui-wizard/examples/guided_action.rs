//! A complete synchronous host integration. Replace the stdout write with the
//! application's real command, keeping the receipt after its actual result.
use ferroui_wizard::{ActionOutcome, StepDefinition, WizardDefinition, WizardSession};
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let definition = WizardDefinition::new(
        "export-note",
        "Export a note",
        vec![
            StepDefinition::condition(
                "prepare",
                "Prepare the note",
                "Enter the note text.",
                "has-text",
            ),
            StepDefinition::action(
                "write",
                "Write the note",
                "Send the note to the selected output.",
                "note.write",
            )
            .requires("has-text", "Enter some text before exporting."),
            StepDefinition::acknowledge("review", "Review the output", "Check the exported text."),
        ],
    );
    let mut guide = WizardSession::start(definition, "example-note")?;
    let note = "A real host operation completed before the guide accepted its receipt.\n";
    guide.set_condition("has-text", !note.trim().is_empty());
    guide.next()?;

    let ticket = guide.begin_action("note.write")?;
    let result = {
        let mut output = std::io::stdout().lock();
        output
            .write_all(note.as_bytes())
            .and_then(|_| output.flush())
    };
    let outcome = match result {
        Ok(()) => ActionOutcome::Succeeded,
        Err(error) => ActionOutcome::Failed(error.to_string()),
    };
    guide.resolve_action(ticket.token(), outcome)?;
    if guide.can_advance() {
        guide.next()?;
        guide.next()?;
    }
    eprintln!("Guide status: {:?}", guide.status());
    Ok(())
}
