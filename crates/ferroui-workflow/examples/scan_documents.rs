use ferroui_workflow::*;
use serde_json::{json, Value};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut capture = StepDefinition::activity("capture", "Capture a document", "scan.capture")
        .instruction("Capture or import pages, then check their order.");
    if let StepKind::Activity { mode, .. } = &mut capture.operation {
        *mode = ActivityMode::Manual;
    }
    capture.retry.max_attempts = 3;
    capture.resources.push("document".into());
    let review = StepDefinition::review("review", "Review all pages")
        .after("capture")
        .instruction("Confirm page order, crop, orientation and document boundaries.");
    let mut export =
        StepDefinition::activity("export", "Save the document", "document.export").after("review");
    if let StepKind::Activity { bindings, .. } = &mut export.operation {
        bindings.push(InputBinding {
            field: "page_ids".into(),
            source: DataSource::Output {
                step_id: "capture".into(),
                pointer: "/page_ids".into(),
            },
            required: true,
        });
    }
    export.resources.push("document".into());
    let definition = WorkflowDefinition::new(
        "scan-document",
        "Scan and organize a document",
        vec![capture, review, export],
    );
    let mut run = WorkflowMachine::new(
        definition,
        "example-run-001",
        "example-document:revision-1",
        Value::Null,
    )?;
    let env = Environment {
        now_ms: 1,
        ..Default::default()
    };
    let first = run.handle(
        EngineCommand::Start {
            step_id: "capture".into(),
        },
        &env,
    )?;
    // Real hosts must persist this checkpoint before dispatching the effect.
    let _persist_before_capture = serde_json::to_string(&run.checkpoint())?;
    let Effect::Activity(capture) = &first.effects[0] else {
        unreachable!()
    };
    // The sample host supplies a real-operation-shaped receipt; no camera is
    // invoked by this command-line example.
    run.handle(
        EngineCommand::Complete {
            ticket: capture.ticket.clone(),
            outcome: ActivityOutcome::Succeeded {
                output: json!({"page_ids":["page-1", "page-2"]}),
            },
        },
        &env,
    )?;
    let reviewed = run.handle(
        EngineCommand::Acknowledge {
            step_id: "review".into(),
            output: json!({"accepted":2}),
        },
        &env,
    )?;
    let _persist_before_export = serde_json::to_string(&run.checkpoint())?;
    let Effect::Activity(export) = &reviewed.effects[0] else {
        unreachable!()
    };
    assert_eq!(export.input["page_ids"], json!(["page-1", "page-2"]));
    run.handle(
        EngineCommand::Complete {
            ticket: export.ticket.clone(),
            outcome: ActivityOutcome::Succeeded {
                output: json!({"artifact":"example.pdf"}),
            },
        },
        &env,
    )?;
    println!("{}", serde_json::to_string_pretty(&run.report(&env))?);
    Ok(())
}
