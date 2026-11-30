//! PDF-specific content shared by guides, contextual help and discovery.
//! The reusable engines have no dependency on this application catalog.

use ferroui_context_help::{HelpCatalog, HelpTopic};
use ferroui_wizard::{StepDefinition, WizardDefinition};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Action {
    pub id: String,
    pub title: String,
    pub command: String,
    pub anchor: String,
    #[serde(default)]
    pub operation: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub instruction: Option<String>,
}

impl Action {
    pub fn matches(&self, command: &Value) -> bool {
        command["type"].as_str() == Some(&self.command)
            && self
                .operation
                .as_deref()
                .is_none_or(|operation| command["command"]["type"].as_str() == Some(operation))
            && self
                .kind
                .as_deref()
                .is_none_or(|kind| command["kind"].as_str() == Some(kind))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Feature {
    pub id: String,
    pub title: String,
    pub category: String,
    pub destination: String,
    pub requires: String,
    pub primary: String,
    pub anchor: String,
    pub summary: String,
    pub prepare: String,
    pub perform: String,
    pub review: String,
    pub aliases: Vec<String>,
    pub actions: Vec<Action>,
}

pub struct Catalog {
    pub features: Vec<Feature>,
    pub help: HelpCatalog,
}

pub static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    let features: Vec<Feature> = serde_json::from_str(include_str!("guidance_catalog.json"))
        .expect("validated embedded guidance catalog");
    let mut topics = Vec::new();
    let mut anchors = HashSet::new();
    // Specific command topics own exact button anchors before broader feature
    // regions. Shared controls belong to one topic; context fallback handles
    // their use in another pane without duplicate anchor identities.
    for feature in &features {
        for action in &feature.actions {
            let id = format!("{}/{}", feature.id, action.id);
            let mut topic = HelpTopic::new(
                &id,
                &action.title,
                format!("{} — {}", feature.title, feature.summary),
            )
            .category(&feature.category)
            .keywords([feature.title.as_str(), action.command.as_str()])
            .section("Before you begin", &feature.prepare)
            .section("Use this action", action_instruction(feature, action))
            .section("Check the result", &feature.review)
            .shortcut("F1", "Help for the focused control")
            .shortcut("Escape", "Close help and return to your work")
            .related(&feature.id);
            if !matches!(
                action.anchor.as_str(),
                "document-canvas" | "inspector-scroll" | "inspector-pane" | "workspace-surface"
            ) && anchors.insert(action.anchor.clone())
            {
                topic = topic.anchor(&action.anchor);
            }
            topics.push(topic);
        }
    }
    for feature in &features {
        let mut topic = HelpTopic::new(&feature.id, &feature.title, &feature.summary)
            .category(&feature.category)
            .keywords([feature.destination.as_str()])
            .section("Before you begin", &feature.prepare)
            .section("Work with this tool", &feature.perform)
            .section("Check the result", &feature.review)
            .shortcut("F1", "Help for the focused control")
            .shortcut("Shift + F1", "Choose a control to explain")
            .shortcut("Escape", "Close help or leave a guide");
        for anchor in std::iter::once(&feature.anchor).chain(&feature.aliases) {
            if anchors.insert(anchor.clone()) {
                topic = topic.anchor(anchor);
            }
        }
        for action in &feature.actions {
            topic = topic.related(format!("{}/{}", feature.id, action.id));
        }
        topics.push(topic);
    }
    let help = HelpCatalog::new(topics).expect("valid guidance identities and links");
    Catalog { features, help }
});

pub fn resolve(id: &str) -> Option<(&'static Feature, &'static Action)> {
    let (feature_id, action_id) = id.split_once('/').unwrap_or((id, ""));
    let feature = CATALOG.features.iter().find(|f| f.id == feature_id)?;
    let action = feature
        .actions
        .iter()
        .find(|action| {
            action.id
                == if action_id.is_empty() {
                    &feature.primary
                } else {
                    action_id
                }
        })
        .or_else(|| {
            feature.actions.iter().find(|action| {
                if action_id.is_empty() {
                    action.command == feature.primary
                } else {
                    action.id == action_id
                }
            })
        })?;
    Some((feature, action))
}

pub fn for_destination(key: &str) -> &'static str {
    match key {
        "home" => "open",
        "tools" => "edit",
        "adjust" => "scan",
        "protect" => "protection",
        "compare-pdf" => "compare",
        "find-text" => "find",
        "convert" => "conversion",
        "sign" => "signing",
        "text-stories" => "text-stories",
        "edit" => "edit",
        "annotate" => "annotate",
        "comments" => "comments",
        "forms" => "forms",
        "ocr" => "ocr",
        "pages" => "pages",
        "view" => "view",
        "export" => "export",
        "layers" => "layers",
        "accessibility" => "accessibility",
        "production" => "production",
        "attachments" => "attachments",
        "files" => "files",
        "projects" => "projects",
        "settings" => "settings",
        "document" => "document",
        _ => "open",
    }
}

pub fn action_instruction(feature: &Feature, action: &Action) -> String {
    if let Some(instruction) = &action.instruction {
        return format!("{instruction} The guide waits for this action to finish successfully before you can continue.");
    }
    format!(
        "For this step, use {} in the tool panel. {} The guide waits for this action to finish successfully before you can continue.",
        action.title, feature.perform
    )
}

pub fn definition(id: &str) -> Option<WizardDefinition> {
    let (feature, action) = resolve(id)?;
    let prepare = StepDefinition::condition("prepare", "Get ready", &feature.prepare, "ready")
        .with_target(&feature.anchor)
        .requires(
            "ready",
            match feature.requires.as_str() {
                "pdf" => "Open an original PDF page to use this tool.",
                "page" => "Open a file or add a page to begin.",
                _ => "Wait for the current operation to finish.",
            },
        );
    let perform = StepDefinition::action(
        "perform",
        &action.title,
        action_instruction(feature, action),
        "perform",
    )
    .with_target(&action.anchor)
    .requires("idle", "Wait for the current operation to finish.");
    let review = StepDefinition::acknowledge("review", "Review the result", &feature.review)
        .with_target(&feature.anchor);
    Some(
        WizardDefinition::new(
            id,
            if id.contains('/') {
                &action.title
            } else {
                &feature.title
            },
            vec![prepare, perform, review],
        )
        .with_summary(&feature.summary),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_feature_and_action_has_a_valid_guide_and_help_topic() {
        assert!(CATALOG.features.len() >= 32);
        let mut ids = HashSet::new();
        for feature in &CATALOG.features {
            assert!(ids.insert(feature.id.clone()));
            definition(&feature.id).unwrap().validate().unwrap();
            assert!(CATALOG.help.get(&feature.id).is_some());
            for action in &feature.actions {
                let id = format!("{}/{}", feature.id, action.id);
                assert!(ids.insert(id.clone()), "duplicate {id}");
                definition(&id).unwrap().validate().unwrap();
                assert!(CATALOG.help.get(&id).is_some());
            }
        }
    }

    #[test]
    fn semantic_operation_and_annotation_kind_must_match() {
        let (_, action) = resolve("layers/layer-create-apply").unwrap();
        assert!(
            action.matches(&serde_json::json!({"type":"doc-layer","command":{"type":"create"}}))
        );
        assert!(
            !action.matches(&serde_json::json!({"type":"doc-layer","command":{"type":"rename"}}))
        );
        let (_, action) = resolve("annotate/draw-note").unwrap();
        assert!(!action.matches(&serde_json::json!({"type":"tool","tool":"note"})));
        assert!(!action.matches(&serde_json::json!({"type":"annotate","kind":"ink"})));
        assert!(action.matches(&serde_json::json!({"type":"annotate","kind":"note"})));
    }
}
