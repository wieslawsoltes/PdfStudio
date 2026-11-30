// The JSON state protocol has no platform dependency. Exercise its native
// decoder alongside the storage state contracts without loading the renderer.
#[path = "../../pdf-studio-ui/src/state.rs"]
mod ui_state;

#[test]
fn complete_ui_snapshot_clone_shares_geometry_and_public_serialization_remains_complete() {
    let full = serde_json::json!({"pdfEditing":{
        "loaded":true,"documentId":"doc","modelPageId":"page","sourceId":"source","pageIndex":0,
        "objectRevision":"revision","objectViewGeometryKey":"projection","objectInventoryKey":"key",
        "objects":[{"id":"object","viewHit":{"path":[{"type":"line","to":[1,2]}]}}],
        "objectClips":[],"selectedObjectIds":[]
    }});
    let canonical: ui_state::UiSnapshot = serde_json::from_value(full.clone()).unwrap();
    let copy = canonical.clone();
    assert!(std::ptr::eq(
        &canonical.pdf_editing["objects"],
        &copy.pdf_editing["objects"]
    ));
    assert_eq!(copy, canonical);
    let mut reference = full;
    let editing = reference["pdfEditing"].as_object_mut().unwrap();
    editing.remove("objects");
    editing.remove("objectClips");
    editing.insert("selectedObjectIds".into(), serde_json::json!(["object"]));
    let mut updated: ui_state::UiSnapshot = serde_json::from_value(reference).unwrap();
    updated
        .pdf_editing
        .resolve_inventory(&canonical.pdf_editing)
        .unwrap();
    assert!(std::ptr::eq(
        &canonical.pdf_editing["objects"],
        &updated.pdf_editing["objects"]
    ));
    let public = serde_json::to_value(&updated).unwrap();
    assert_eq!(
        public["pdfEditing"]["objects"][0]["viewHit"]["path"][0]["to"],
        serde_json::json!([1, 2])
    );
    assert_eq!(
        public["pdfEditing"]["selectedObjectIds"],
        serde_json::json!(["object"])
    );
}

#[test]
fn staged_run_callbacks_reject_old_page_offsets_and_font_choices_after_model_reconciliation() {
    let source = serde_json::json!({"pdfEditing":{
        "loaded":true,"documentId":"doc","modelPageId":"page","sourceId":"source","pageIndex":0,
        "objectRevision":"revision","objectViewGeometryKey":"projection","objectInventoryKey":"key",
        "objectSelectionRevision":7,"objectIsolationId":null,
        "objects":[],"objectClips":[],"draft":{"objectRunIndex":"127","objectRunFont":"font-a"}
    }});
    let initial: ui_state::UiSnapshot = serde_json::from_value(source.clone()).unwrap();
    let run_choice = initial.pdf_editing.object_ui_binding(&["objectRunIndex"]);
    let font_choice = initial
        .pdf_editing
        .object_ui_binding(&["objectRunIndex", "objectRunFont"]);
    assert!(run_choice.matches(&initial.pdf_editing));
    assert!(font_choice.matches(&initial.pdf_editing));
    let mut next_page = source.clone();
    next_page["pdfEditing"]["draft"]["objectRunIndex"] = serde_json::json!("128");
    let next_page: ui_state::UiSnapshot = serde_json::from_value(next_page).unwrap();
    // Both controls can report selected_index=0 during this update. That index
    // belonged to run0 in the old callback, but now represents run128.
    assert!(!run_choice.matches(&next_page.pdf_editing));
    assert!(!font_choice.matches(&next_page.pdf_editing));
    let mut next_font = source.clone();
    next_font["pdfEditing"]["draft"]["objectRunFont"] = serde_json::json!("font-b");
    let next_font: ui_state::UiSnapshot = serde_json::from_value(next_font).unwrap();
    assert!(!font_choice.matches(&next_font.pdf_editing));
    let mut reselected = source.clone();
    reselected["pdfEditing"]["objectSelectionRevision"] = serde_json::json!(8);
    let reselected: ui_state::UiSnapshot = serde_json::from_value(reselected).unwrap();
    assert!(!run_choice.matches(&reselected.pdf_editing));
    let mut progress = source;
    progress["progress"] = serde_json::json!(45);
    let progress: ui_state::UiSnapshot = serde_json::from_value(progress).unwrap();
    assert!(run_choice.matches(&progress.pdf_editing));
}

#[test]
fn original_content_selectors_reject_stale_selected_values_without_losing_live_context() {
    let source = serde_json::json!({"pdfEditing":{
        "loaded":true,"documentId":"doc","modelPageId":"page","sourceId":"source","pageIndex":0,
        "objectRevision":"revision","objectViewGeometryKey":"projection","objectInventoryKey":"key",
        "objectSelectionRevision":2,"objects":[],"objectClips":[],
        "draft":{"selectedRun":"2","selectedImage":"Image1","fieldName":"Name"}
    }});
    let initial: ui_state::UiSnapshot = serde_json::from_value(source.clone()).unwrap();
    for (key, next) in [
        ("selectedRun", "0"),
        ("selectedImage", "Image2"),
        ("fieldName", "Address"),
    ] {
        let binding = initial.pdf_editing.object_ui_binding(&[key]);
        assert!(binding.matches(&initial.pdf_editing));
        let mut current = source.clone();
        current["pdfEditing"]["draft"][key] = serde_json::json!(next);
        let current: ui_state::UiSnapshot = serde_json::from_value(current).unwrap();
        assert!(!binding.matches(&current.pdf_editing), "{key}");
    }
}
