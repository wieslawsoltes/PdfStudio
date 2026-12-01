//! Validate a host-generated JSON catalog against the actual Rust contract.
use ferroui_workflow::{WorkflowDefinition, WorkflowMachine};
use serde_json::Value;
use std::{env, fs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = env::args()
        .nth(1)
        .ok_or("Usage: validate_definitions catalog.json")?;
    let bytes = fs::read(path)?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("Catalog exceeds 32 MiB".into());
    }
    let definitions: Vec<WorkflowDefinition> = serde_json::from_slice(&bytes)?;
    for (index, definition) in definitions.iter().enumerate() {
        WorkflowMachine::new(
            definition.clone(),
            format!("validation-{index}"),
            "validation-scope",
            Value::Null,
        )
        .map_err(|error| format!("{}: {error}", definition.id))?;
    }
    println!("Validated {} workflow definitions", definitions.len());
    Ok(())
}
