use pdf_studio_document::review::*;
use serde_json::json;

fn id(value: &str) -> ReviewId {
    ReviewId::new(value).unwrap()
}
fn created() -> ReviewTimestamp {
    ReviewTimestamp::new("2026-11-28T09:00:00Z").unwrap()
}
fn edited() -> ReviewTimestamp {
    ReviewTimestamp::new("2026-11-29T10:00:00Z").unwrap()
}

fn fixture() -> ReviewLayer {
    let mut annotation = ReviewAnnotation::new(
        id("root"),
        ReviewKind::Note,
        ReviewGeometry {
            point: Some([0.3, 0.4]),
            ..Default::default()
        },
        created(),
    )
    .unwrap();
    let mut reply = ReviewReply::new(id("reply"), id("root"), "Original reply", created());
    reply.author = "Original author".into();
    reply.source_annotation_id = Some("18 0 R".into());
    reply.extensions.insert(
        "providerProvenance".into(),
        json!({"revision":"r12","tags":["reviewed",3]}),
    );
    annotation.replies = vec![
        reply,
        ReviewReply::new(id("child"), id("reply"), "Nested reply", created()),
    ];
    ReviewLayer {
        version: 1,
        pages: vec![ReviewPage {
            id: id("page"),
            annotations: vec![annotation],
        }],
    }
}

#[test]
fn reply_patch_preserves_identity_creation_ancestry_and_opaque_provenance() {
    let mut layer = fixture();
    let before = layer.annotation(&id("root")).unwrap().clone();
    let command: ReviewCommand = serde_json::from_value(json!({
        "type":"update-reply", "id":"root", "replyId":"reply",
        "patch":{"author":"Wiesław", "contents":"Poprawiona odpowiedź — Ελληνικά"}
    }))
    .unwrap();
    assert!(layer.apply(command, edited()).unwrap());
    let after = layer.annotation(&id("root")).unwrap();
    let reply = &after.replies[0];
    assert_eq!(reply.id, before.replies[0].id);
    assert_eq!(reply.created_at, before.replies[0].created_at);
    assert_eq!(reply.in_reply_to, before.replies[0].in_reply_to);
    assert_eq!(
        reply.source_annotation_id,
        before.replies[0].source_annotation_id
    );
    assert_eq!(reply.extensions, before.replies[0].extensions);
    assert_eq!(reply.modified_at, edited());
    assert_eq!(after.modified_at, edited());
    assert_eq!(after.replies[1], before.replies[1]);
    let roundtrip: ReviewLayer =
        serde_json::from_value(serde_json::to_value(&layer).unwrap()).unwrap();
    assert_eq!(roundtrip, layer);
    let json = serde_json::to_value(reply).unwrap();
    assert_eq!(json["sourceAnnotationId"], "18 0 R");
    assert_eq!(json["providerProvenance"]["revision"], "r12");
    assert!(json.get("extensions").is_none());
}

#[test]
fn imported_reply_provenance_roundtrips_and_cannot_shadow_standard_fields() {
    let mut reply: ReviewReply = serde_json::from_value(json!({
        "id":"reply", "inReplyTo":"root", "author":"Imported", "contents":"From PDF",
        "createdAt":created(),"modifiedAt":created(),"sourceAnnotationId":"31 0 R",
        "vendor":{"nested":{"value":7}},"providerVersion":2
    }))
    .unwrap();
    reply.validate().unwrap();
    let updated = reply
        .patched(
            &ReplyPatch {
                contents: Some("Revised".into()),
                ..Default::default()
            },
            edited(),
        )
        .unwrap();
    assert_eq!(
        serde_json::to_value(&updated).unwrap()["vendor"],
        json!({"nested":{"value":7}})
    );
    reply.extensions.insert("id".into(), json!("spoof"));
    assert!(reply.validate().is_err());
}

#[test]
fn no_op_reply_edit_does_not_change_timestamps_or_history() {
    let layer = fixture();
    let mut editor = ReviewEditor::new(layer.clone(), 8).unwrap();
    assert!(!editor
        .execute(
            ReviewCommand::UpdateReply {
                id: id("root"),
                reply_id: id("reply"),
                patch: ReplyPatch {
                    contents: Some("Original reply".into()),
                    ..Default::default()
                }
            },
            edited()
        )
        .unwrap());
    assert_eq!(editor.layer(), &layer);
    assert!(!editor.can_undo());
}

#[test]
fn update_reply_is_atomic_undoable_and_allowed_on_locked_threads() {
    let mut layer = fixture();
    layer.pages[0].annotations[0].locked = true;
    let before = layer.clone();
    let mut editor = ReviewEditor::new(layer, 8).unwrap();
    assert!(editor
        .execute(
            ReviewCommand::UpdateReply {
                id: id("root"),
                reply_id: id("reply"),
                patch: ReplyPatch {
                    author: Some("Updated".into()),
                    contents: Some("Edited while locked".into())
                }
            },
            edited()
        )
        .unwrap());
    let after = editor.layer().clone();
    assert!(editor.undo());
    assert_eq!(editor.layer(), &before);
    assert!(editor.redo());
    assert_eq!(editor.layer(), &after);
    assert!(editor
        .execute(
            ReviewCommand::Batch {
                commands: vec![
                    ReviewCommand::UpdateReply {
                        id: id("root"),
                        reply_id: id("reply"),
                        patch: ReplyPatch {
                            contents: Some("Must roll back".into()),
                            ..Default::default()
                        }
                    },
                    ReviewCommand::UpdateReply {
                        id: id("root"),
                        reply_id: id("missing"),
                        patch: ReplyPatch::default()
                    },
                ]
            },
            edited()
        )
        .is_err());
    assert_eq!(editor.layer(), &after);
}

#[test]
fn reply_patch_rejects_protected_fields_invalid_text_and_null_without_changes() {
    for value in [
        json!({"id":"other"}),
        json!({"inReplyTo":"other"}),
        json!({"createdAt":edited()}),
        json!({"sourceAnnotationId":"42 0 R"}),
        json!({"contents":null}),
        json!({"author":false}),
    ] {
        assert!(serde_json::from_value::<ReplyPatch>(value).is_err());
    }
    let original = fixture();
    for contents in [
        " \n\t".to_string(),
        "bad\0text".to_string(),
        "x".repeat(100_001),
    ] {
        let mut layer = original.clone();
        assert!(layer
            .apply(
                ReviewCommand::UpdateReply {
                    id: id("root"),
                    reply_id: id("reply"),
                    patch: ReplyPatch {
                        contents: Some(contents),
                        ..Default::default()
                    }
                },
                edited()
            )
            .is_err());
        assert_eq!(layer, original);
    }
}
