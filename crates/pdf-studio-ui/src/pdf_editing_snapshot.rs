//! Persistent original-content inventory for the host/native snapshot bridge.
//!
//! Ordinary JSON helpers dereference to the small dynamic record. Inventory
//! consumers must retain this type and index `objects`/`objectClips` directly;
//! those arrays are shared across selection updates and snapshot clones.

use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::HashMap;
use std::ops::{Deref, Index};
use std::rc::Rc;

const INVENTORY_FIELDS: [&str; 2] = ["objects", "objectClips"];
const BINDING_FIELDS: [&str; 6] = [
    "documentId",
    "modelPageId",
    "sourceId",
    "pageIndex",
    "objectRevision",
    "objectViewGeometryKey",
];
const OBJECT_UI_FIELDS: [&str; 4] = [
    "objectInventoryKey",
    "objectSelectionRevision",
    "objectIsolationId",
    "loaded",
];

/// A control callback belongs to the inventory and selection that produced its
/// item indices. Reconciliation can update selected_index before replacing the
/// callback/children; an older callback must never reinterpret the new index.
#[derive(Clone, Debug)]
pub struct ObjectUiBinding {
    inventory: [Value; BINDING_FIELDS.len()],
    context: [Value; OBJECT_UI_FIELDS.len()],
    draft: Vec<(&'static str, Value)>,
}

impl ObjectUiBinding {
    pub fn matches(&self, current: &PdfEditingSnapshot) -> bool {
        BINDING_FIELDS
            .iter()
            .zip(&self.inventory)
            .all(|(key, value)| current[*key] == *value)
            && OBJECT_UI_FIELDS
                .iter()
                .zip(&self.context)
                .all(|(key, value)| current[*key] == *value)
            && self
                .draft
                .iter()
                .all(|(key, value)| current["draft"][*key] == *value)
    }
}

#[derive(Debug, PartialEq)]
struct ObjectInventory {
    objects: Value,
    clips: Value,
    indices: HashMap<String, usize>,
}

#[derive(Clone, Debug, Default)]
pub struct PdfEditingSnapshot {
    dynamic: Value,
    inventory: Option<Rc<ObjectInventory>>,
    reference_only: bool,
}

impl PdfEditingSnapshot {
    pub fn object_ui_binding(&self, options: &[&'static str]) -> ObjectUiBinding {
        ObjectUiBinding {
            inventory: BINDING_FIELDS.map(|key| self[key].clone()),
            context: OBJECT_UI_FIELDS.map(|key| self[key].clone()),
            draft: options
                .iter()
                .map(|&key| (key, self["draft"][key].clone()))
                .collect(),
        }
    }

    /// Resolve only the immediately preceding canonical inventory. A replay
    /// across another source, page, revision, or projection never borrows its
    /// geometry merely because an opaque reference string happens to match.
    pub fn resolve_inventory(&mut self, previous: &Self) -> Result<(), String> {
        if !self.reference_only {
            return Ok(());
        }
        let key = self.dynamic["objectInventoryKey"].as_str();
        if key.is_none_or(str::is_empty)
            || key != previous.dynamic["objectInventoryKey"].as_str()
            || self.dynamic["loaded"].as_bool() != Some(true)
            || previous.dynamic["loaded"].as_bool() != Some(true)
            || previous.reference_only
            || previous.inventory.is_none()
            || BINDING_FIELDS
                .iter()
                .any(|field| self.dynamic[*field] != previous.dynamic[*field])
        {
            return Err(
                "The native PDF object inventory changed; send a complete state snapshot.".into(),
            );
        }
        self.inventory = previous.inventory.clone();
        self.reference_only = false;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        match (key, &self.inventory) {
            ("objects", Some(inventory)) => Some(&inventory.objects),
            ("objectClips", Some(inventory)) => Some(&inventory.clips),
            _ => self.dynamic.get(key),
        }
    }

    /// Paint-order lookup is built once with the immutable inventory and
    /// shared by every inspector/selection update that refers to it.
    pub fn object_index(&self, id: &str) -> Option<usize> {
        self.inventory.as_ref()?.indices.get(id).copied()
    }

    pub fn object_by_id(&self, id: &str) -> Option<&Value> {
        self.inventory
            .as_ref()?
            .objects
            .as_array()?
            .get(self.object_index(id)?)
    }
}

impl Deref for PdfEditingSnapshot {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        &self.dynamic
    }
}

impl Index<&str> for PdfEditingSnapshot {
    type Output = Value;

    fn index(&self, key: &str) -> &Self::Output {
        self.get(key).unwrap_or(&Value::Null)
    }
}

impl PartialEq for PdfEditingSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.dynamic == other.dynamic
            && self.reference_only == other.reference_only
            && match (&self.inventory, &other.inventory) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
                (None, None) => true,
                _ => false,
            }
    }
}

impl<'de> Deserialize<'de> for PdfEditingSnapshot {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut dynamic = Value::deserialize(deserializer)?;
        let Some(record) = dynamic.as_object_mut() else {
            return Ok(Self {
                dynamic,
                ..Self::default()
            });
        };
        let referenced = record
            .get("objectInventoryKey")
            .is_some_and(|key| !key.is_null());
        if referenced
            && !record["objectInventoryKey"]
                .as_str()
                .is_some_and(|key| !key.is_empty())
        {
            return Err(serde::de::Error::custom(
                "Invalid PDF object inventory reference.",
            ));
        }
        let objects = record.remove("objects");
        let clips = record.remove("objectClips");
        let reference_only = referenced && objects.is_none() && clips.is_none();
        if referenced && !reference_only && (objects.is_none() || clips.is_none()) {
            return Err(serde::de::Error::custom(
                "A complete PDF object inventory requires objects and clips.",
            ));
        }
        if referenced && objects.as_ref().is_some_and(|value| !value.is_array())
            || referenced && clips.as_ref().is_some_and(|value| !value.is_array())
        {
            return Err(serde::de::Error::custom(
                "PDF object inventory fields must be arrays.",
            ));
        }
        let inventory = if objects.is_some() || clips.is_some() {
            let objects = objects.unwrap_or(Value::Null);
            let indices = objects
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(|(index, object)| {
                    object["id"].as_str().map(|id| (id.to_owned(), index))
                })
                .collect();
            Some(Rc::new(ObjectInventory {
                objects,
                clips: clips.unwrap_or(Value::Null),
                indices,
            }))
        } else {
            None
        };
        Ok(Self {
            dynamic,
            inventory,
            reference_only,
        })
    }
}

impl Serialize for PdfEditingSnapshot {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(record) = self.dynamic.as_object() else {
            return self.dynamic.serialize(serializer);
        };
        let extra = if self.inventory.is_some() {
            INVENTORY_FIELDS.len()
        } else {
            0
        };
        let mut output = serializer.serialize_map(Some(record.len() + extra))?;
        for (key, value) in record {
            output.serialize_entry(key, value)?;
        }
        if let Some(inventory) = &self.inventory {
            output.serialize_entry("objects", &inventory.objects)?;
            output.serialize_entry("objectClips", &inventory.clips)?;
        }
        output.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn full() -> Value {
        json!({
            "loaded":true,"documentId":"doc","modelPageId":"page","sourceId":"source","pageIndex":0,
            "objectRevision":"source:1","objectViewGeometryKey":"[1,0,0,1,0,0]","objectInventoryKey":"inventory:1",
            "objects":[{"id":"path","viewHit":{"path":[{"type":"move","to":[0,0]}]}}],
            "objectClips":[{"segments":[],"parent":null}],"selectedObjectIds":[],"draft":{"objectSnap":"true"}
        })
    }
    fn reference() -> Value {
        let mut value = full();
        for field in INVENTORY_FIELDS {
            value.as_object_mut().unwrap().remove(field);
        }
        value
    }
    fn parsed(value: Value) -> PdfEditingSnapshot {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn object_control_callbacks_cannot_reinterpret_indices_after_a_binding_change() {
        let mut original = full();
        original["objectSelectionRevision"] = json!(7);
        original["objectIsolationId"] = json!("group");
        original["draft"]["objectListPage"] = json!("0");
        original["draft"]["objectSelectionFilter"] = json!("all");
        let current = parsed(original.clone());
        let binding = current.object_ui_binding(&["objectListPage", "objectSelectionFilter"]);
        assert!(binding.matches(&current));

        // The real regression changed page 0's 64th selected index into page
        // 32's 64th index before replacing the old page-0 callback.
        let mut later = original.clone();
        later["draft"]["objectListPage"] = json!("32");
        assert!(!binding.matches(&parsed(later)));

        for field in BINDING_FIELDS.into_iter().chain(OBJECT_UI_FIELDS) {
            let mut later = original.clone();
            later[field] = json!("different");
            assert!(!binding.matches(&parsed(later)), "{field}");
        }
        let mut later = original.clone();
        later["draft"]["objectSelectionFilter"] = json!("text");
        assert!(!binding.matches(&parsed(later)));

        // An unrelated option or status publication does not invalidate real
        // input against the same object-list generation.
        let mut later = original;
        later["draft"]["objectSnap"] = json!("false");
        later["status"] = json!("Ready");
        assert!(binding.matches(&parsed(later)));
    }

    #[test]
    fn paged_node_callbacks_reject_a_new_active_handle_without_an_object_edit() {
        let mut original = full();
        original["draft"]["objectNodeSegment"] = json!("3");
        original["draft"]["objectNodeHandle"] = json!("anchor");
        let current = parsed(original.clone());
        let binding = current.object_ui_binding(&["objectNodeSegment", "objectNodeHandle"]);
        for (key, value) in [
            ("objectNodeSegment", "259"),
            ("objectNodeHandle", "control1"),
        ] {
            let mut later = original.clone();
            later["draft"][key] = json!(value);
            assert!(!binding.matches(&parsed(later)));
        }
        assert!(binding.matches(&current));
    }

    #[test]
    fn references_and_snapshot_clones_share_inventory_without_copying_json_trees() {
        let canonical = parsed(full());
        let mut next = parsed(reference());
        next.dynamic["selectedObjectIds"] = json!(["path"]);
        next.resolve_inventory(&canonical).unwrap();
        assert!(Rc::ptr_eq(
            canonical.inventory.as_ref().unwrap(),
            next.inventory.as_ref().unwrap()
        ));
        let copy = next.clone();
        assert!(Rc::ptr_eq(
            next.inventory.as_ref().unwrap(),
            copy.inventory.as_ref().unwrap()
        ));
        assert_eq!(copy, next);
        assert_ne!(canonical, next);
        assert_eq!(next["objects"][0]["id"], "path");
        assert_eq!(next["draft"]["objectSnap"], "true");
        assert_eq!(next.object_index("path"), Some(0));
        assert!(std::ptr::eq(
            next.object_by_id("path").unwrap(),
            copy.object_by_id("path").unwrap()
        ));
        assert_eq!(copy.object_by_id("missing"), None);
    }

    #[test]
    fn public_serialization_restores_complete_arrays_after_reference_updates() {
        let canonical = parsed(full());
        let mut next = parsed(reference());
        next.resolve_inventory(&canonical).unwrap();
        assert_eq!(serde_json::to_value(&next).unwrap(), full());
        let roundtrip = parsed(serde_json::to_value(&next).unwrap());
        assert_eq!(roundtrip, next);
    }

    #[test]
    fn unmatched_reference_or_binding_replay_is_rejected_without_changing_canonical_state() {
        let canonical = parsed(full());
        for field in [
            "objectInventoryKey",
            "documentId",
            "modelPageId",
            "sourceId",
            "pageIndex",
            "objectRevision",
            "objectViewGeometryKey",
            "loaded",
        ] {
            let mut input = reference();
            input[field] = match field {
                "loaded" => json!(false),
                "pageIndex" => json!(1),
                _ => json!("changed"),
            };
            let mut next = parsed(input);
            assert!(next.resolve_inventory(&canonical).is_err(), "{field}");
            assert!(next.inventory.is_none());
            assert_eq!(serde_json::to_value(&canonical).unwrap(), full());
        }
        let mut pending = parsed(reference());
        assert!(pending
            .resolve_inventory(&PdfEditingSnapshot::default())
            .is_err());
        let unloaded = parsed(json!({"loaded":false,"objects":[],"objectClips":[]}));
        assert!(pending.resolve_inventory(&unloaded).is_err());
    }

    #[test]
    fn full_replacements_can_restore_an_older_revision_and_clear_previous_content() {
        let canonical = parsed(full());
        let mut replacement = full();
        replacement["objectInventoryKey"] = json!("restored:1");
        replacement["objectRevision"] = json!("source:0");
        replacement["objects"] = json!([{ "id":"restored-object" }]);
        replacement["objectClips"] = json!([]);
        let mut restored = parsed(replacement);
        restored.resolve_inventory(&canonical).unwrap();
        assert!(!Rc::ptr_eq(
            canonical.inventory.as_ref().unwrap(),
            restored.inventory.as_ref().unwrap()
        ));
        assert_eq!(restored.object_index("path"), None);
        assert_eq!(restored.object_index("restored-object"), Some(0));
        let mut old_reference = parsed(reference());
        assert!(old_reference.resolve_inventory(&restored).is_err());
        let mut empty = parsed(json!({"loaded":false,"objects":[],"objectClips":[]}));
        empty.resolve_inventory(&restored).unwrap();
        assert_eq!(empty["objects"], json!([]));
    }

    #[test]
    fn malformed_partial_or_nonarray_inventories_do_not_deserialize() {
        for patch in [
            json!({"objects":[]}),
            json!({"objects":null,"objectClips":[]}),
            json!({"objects":[],"objectClips":{}}),
            json!({"objectInventoryKey":42}),
            json!({"objectInventoryKey":""}),
        ] {
            let mut input = reference();
            input
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            assert!(serde_json::from_value::<PdfEditingSnapshot>(input).is_err());
        }
        assert_eq!(
            serde_json::to_value(parsed(Value::Null)).unwrap(),
            Value::Null
        );
        let legacy = json!({"loaded":true,"objects":[],"objectClips":[]});
        assert_eq!(
            serde_json::to_value(parsed(legacy.clone())).unwrap(),
            legacy
        );
    }
}
