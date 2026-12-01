//! Thin browser boundary around the reusable workflow state machine. The host
//! persists checkpoints before executing effects and owns all document I/O.

use ferroui_workflow::{EngineCommand, Environment, WorkflowDefinition, WorkflowMachine};
use wasm_bindgen::prelude::*;

const MAX_JSON: usize = 4 * 1024 * 1024;

fn decode<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, JsValue> {
    if json.len() > MAX_JSON {
        return Err(JsValue::from_str("Workflow metadata exceeds the 4 MiB limit."));
    }
    serde_json::from_str(json).map_err(|error| JsValue::from_str(&error.to_string()))
}

fn encode(value: &impl serde::Serialize) -> Result<String, JsValue> {
    serde_json::to_string(value).map_err(|error| JsValue::from_str(&error.to_string()))
}

#[wasm_bindgen]
pub struct StudioWorkflowEngine {
    machine: WorkflowMachine,
}

#[wasm_bindgen]
impl StudioWorkflowEngine {
    #[wasm_bindgen(constructor)]
    pub fn new(definition: &str, run_id: &str, scope: &str, input: &str) -> Result<Self, JsValue> {
        Ok(Self {
            machine: WorkflowMachine::new(
                decode::<WorkflowDefinition>(definition)?,
                run_id,
                scope,
                decode(input)?,
            )
            .map_err(|error| JsValue::from_str(&error.to_string()))?,
        })
    }

    pub fn restore(definition: &str, checkpoint: &str, scope: &str) -> Result<Self, JsValue> {
        Ok(Self {
            machine: WorkflowMachine::restore(decode(definition)?, decode(checkpoint)?, scope)
                .map_err(|error| JsValue::from_str(&error.to_string()))?,
        })
    }

    pub fn send(&mut self, command: &str, environment: &str) -> Result<String, JsValue> {
        let transition = self
            .machine
            .handle(decode::<EngineCommand>(command)?, &decode::<Environment>(environment)?)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        encode(&transition)
    }

    pub fn snapshot(&self, environment: &str) -> Result<String, JsValue> {
        encode(&self.machine.snapshot(&decode::<Environment>(environment)?))
    }

    pub fn checkpoint(&self) -> Result<String, JsValue> {
        encode(&self.machine.checkpoint())
    }

    pub fn report(&self, environment: &str) -> Result<String, JsValue> {
        encode(&self.machine.report(&decode::<Environment>(environment)?))
    }
}

#[wasm_bindgen(js_name = studioWorkflowMatches)]
pub fn matches_action(id: &str, command: &str) -> Result<bool, JsValue> {
    Ok(pdf_studio_ui::workflow_matches_action(id, &decode(command)?))
}
