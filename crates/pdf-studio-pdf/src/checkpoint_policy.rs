use crate::{
    AccessibilityCommand, Command, FieldValue, FormWorkflowCommand, LayerCommand, ObjectEdit,
    ProductionCommand,
};

// Working revisions may retain ordinary edit history. Operations that promise
// removal, sanitization, or optimization must erase obsolete source bytes now.
// Keep this exhaustive so a new command must explicitly choose its policy.
pub(crate) fn requires_rewrite(
    command: &Command,
    document: &lopdf::Document,
    pages: &[lopdf::ObjectId],
    max_bytes: usize,
) -> bool {
    match command {
        Command::SelectPages { .. }
        | Command::DeletePages { .. }
        | Command::DeleteAnnotation { .. }
        | Command::DeleteImage { .. }
        | Command::SetBookmarks { .. } => true,
        Command::SetMetadata { metadata } => [
            &metadata.title,
            &metadata.author,
            &metadata.subject,
            &metadata.keywords,
            &metadata.creator,
            &metadata.producer,
        ]
        .iter()
        .any(|value| value.as_ref().is_some_and(String::is_empty)),
        Command::Production { command } => match command {
            ProductionCommand::Sanitize { .. }
            | ProductionCommand::RemoveAttachment { .. }
            | ProductionCommand::RemoveSignatures
            | ProductionCommand::Optimize { .. } => true,
            ProductionCommand::SetPageLabels { ranges } => ranges.is_empty(),
            ProductionCommand::RenameAttachment { description, .. } => empty_text(description),
            ProductionCommand::SetPageBoxes { .. }
            | ProductionCommand::SetXmp { .. }
            | ProductionCommand::SetViewerPreferences { .. } => false,
        },
        Command::FormWorkflow { command } => match command {
            FormWorkflowCommand::DeleteField { .. }
            | FormWorkflowCommand::RemoveCalculation { .. }
            | FormWorkflowCommand::ResetValues { .. }
            | FormWorkflowCommand::ClearFieldValues { .. }
            // Dataset import replaces an entire XML packet; omitted values as
            // well as explicit empty values can remove previously stored data.
            | FormWorkflowCommand::ImportXfaDatasets { .. }
            | FormWorkflowCommand::ConvertXfa { .. } => true,
            FormWorkflowCommand::PatchField { patch, .. } => {
                !patch.clear.is_empty()
                    || empty_text(&patch.tooltip)
                    || empty_text(&patch.mapping_name)
                    || patch.default_value.as_ref().is_some_and(value_clears)
                    || patch.options.as_ref().is_some_and(Vec::is_empty)
            }
            FormWorkflowCommand::ImportValues { format, data, .. } => {
                crate::form_workflows::import_clears_values(*format, data, max_bytes)
            }
            FormWorkflowCommand::RenameField { .. }
            | FormWorkflowCommand::AddSignatureField { .. }
            | FormWorkflowCommand::AddRadioGroup { .. }
            | FormWorkflowCommand::SetCalculation { .. }
            | FormWorkflowCommand::Recalculate => false,
        },
        Command::Accessibility { command } => match command {
            AccessibilityCommand::DeleteNode { .. } => true,
            AccessibilityCommand::SetLanguage { language } => {
                language.is_none() || empty_text(language)
            }
            AccessibilityCommand::PatchNode { patch, .. } => {
                !patch.clear.is_empty()
                    || [
                        &patch.alt_text,
                        &patch.actual_text,
                        &patch.language,
                        &patch.title,
                    ]
                    .into_iter()
                    .any(empty_text)
            }
            AccessibilityCommand::CreateNode { .. }
            | AccessibilityCommand::MoveNode { .. }
            | AccessibilityCommand::ReorderChildren { .. }
            | AccessibilityCommand::AutoTag { .. }
            | AccessibilityCommand::RebuildParentTree => false,
        },
        Command::Layers { command } => match command {
            LayerCommand::DeleteConfiguration { .. } | LayerCommand::DeleteUnused { .. } => true,
            LayerCommand::Create { .. }
            | LayerCommand::Rename { .. }
            | LayerCommand::SetVisibility { .. }
            | LayerCommand::SetLocked { .. }
            | LayerCommand::SetUsage { .. }
            | LayerCommand::SetOrder { .. }
            | LayerCommand::SaveConfiguration { .. }
            | LayerCommand::ActivateConfiguration { .. }
            | LayerCommand::AssignPages { .. } => false,
        },
        Command::EditObjects { edit, .. } => match edit {
            ObjectEdit::Delete => true,
            ObjectEdit::CopyToPage {
                remove_original, ..
            } => *remove_original,
            ObjectEdit::ReplaceText { text, .. } => text.is_empty(),
            ObjectEdit::ReplaceTextFrame { frame, .. } => {
                frame.runs.iter().all(|run| run.text.is_empty())
            }
            ObjectEdit::AssignLayer { .. }
            | ObjectEdit::Group
            | ObjectEdit::Ungroup
            | ObjectEdit::ReplacePath { .. }
            | ObjectEdit::PromoteInlineImage
            | ObjectEdit::Transform { .. }
            | ObjectEdit::TransformEach { .. }
            | ObjectEdit::Duplicate { .. }
            | ObjectEdit::Arrange { .. }
            | ObjectEdit::Style { .. }
            | ObjectEdit::Clip { .. } => false,
        },
        Command::ApplyTextStory { story } => story.runs.iter().all(|run| run.text.is_empty()),
        Command::ReplaceTextRun { text, .. } => text.is_empty(),
        Command::SetFieldValue { value, .. } => value_clears(value),
        Command::UpdateAnnotation { patch, .. } => [&patch.contents, &patch.author, &patch.subject]
            .into_iter()
            .any(empty_text),
        Command::ReplaceAnnotation {
            page,
            index,
            annotation,
            ..
        } => pages.get(*page).is_none_or(|page| {
            crate::annotations::replacement_removes_data(document, *page, *index, annotation)
                .unwrap_or(true)
        }),
        Command::AddTextFrame { .. }
        | Command::SetRotation { .. }
        | Command::SetCropBox { .. }
        | Command::ResetCropBox { .. }
        | Command::ReorderPages { .. }
        | Command::InsertBlankPage { .. }
        | Command::AddAnnotation { .. }
        | Command::AddField { .. }
        | Command::AddBookmark { .. }
        | Command::AddText { .. }
        | Command::SetImageTransform { .. } => false,
    }
}

fn empty_text(value: &Option<String>) -> bool {
    value.as_ref().is_some_and(String::is_empty)
}

fn value_clears(value: &FieldValue) -> bool {
    match value {
        FieldValue::Empty | FieldValue::Checked(false) => true,
        FieldValue::Text(value) => value.is_empty(),
        FieldValue::Name(value) => value.is_empty() || value == "Off",
        FieldValue::Choices(values) => values.is_empty() || values.iter().any(String::is_empty),
        FieldValue::Checked(true) => false,
    }
}
