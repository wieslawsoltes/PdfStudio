use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A stable indirect-object identity within the open document. Merging remaps IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ObjectId {
    pub number: u32,
    pub generation: u16,
}
impl From<lopdf::ObjectId> for ObjectId {
    fn from(value: lopdf::ObjectId) -> Self {
        Self {
            number: value.0,
            generation: value.1,
        }
    }
}
impl From<ObjectId> for lopdf::ObjectId {
    fn from(value: ObjectId) -> Self {
        (value.number, value.generation)
    }
}

/// Unrotated PDF default-user-space coordinates: [left, bottom, right, top].
/// /UserUnit is exposed separately; these coordinates are not viewport pixels.
pub type Rect = [f32; 4];
pub type Point = [f32; 2];
pub type Color = [f32; 3];

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OpenOptions {
    pub password: Option<String>,
    pub strict: bool,
    pub allow_invalidate_signatures: bool,
    pub allow_decrypted_output: bool,
    pub max_input_bytes: usize,
    pub max_objects: usize,
    pub max_pages: usize,
    pub max_stream_bytes: usize,
    pub max_commands: usize,
}
impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            password: None,
            strict: true,
            allow_invalidate_signatures: false,
            allow_decrypted_output: false,
            max_input_bytes: 256 * 1024 * 1024,
            max_objects: 1_000_000,
            max_pages: 10_000,
            max_stream_bytes: 32 * 1024 * 1024,
            max_commands: 10_000,
        }
    }
}
// Passwords must never appear in logs, panic output, or the inspection JSON.
impl std::fmt::Debug for OpenOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenOptions")
            .field("password", &self.password.as_ref().map(|_| "[redacted]"))
            .field("strict", &self.strict)
            .field(
                "allow_invalidate_signatures",
                &self.allow_invalidate_signatures,
            )
            .field("allow_decrypted_output", &self.allow_decrypted_output)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocumentInfo {
    pub version: String,
    pub original_bytes: usize,
    pub dirty: bool,
    pub encrypted_input: bool,
    pub has_signatures: bool,
    pub has_xfa: bool,
    pub tagged: bool,
    pub metadata: BTreeMap<String, String>,
    pub pages: Vec<PageInfo>,
    pub fields: Vec<FieldInfo>,
    pub bookmarks: Vec<BookmarkInfo>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageInfo {
    pub index: usize,
    pub object_id: ObjectId,
    pub media_box: Rect,
    pub crop_box: Rect,
    pub rotation: i32,
    pub user_unit: f32,
    pub annotations: Vec<AnnotationInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnnotationInfo {
    pub index: usize,
    pub object_id: Option<ObjectId>,
    pub subtype: String,
    pub name: Option<String>,
    pub rect: Option<Rect>,
    pub contents: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub color: Vec<f32>,
    pub opacity: Option<f32>,
    pub flags: i64,
    pub reply_to: Option<ObjectId>,
    pub state: Option<String>,
    pub uri: Option<String>,
    pub has_appearance: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FieldInfo {
    pub name: String,
    pub object_id: ObjectId,
    pub field_type: String,
    pub flags: i64,
    pub read_only: bool,
    pub required: bool,
    pub value: FieldValue,
    pub options: Vec<ChoiceOption>,
    pub widgets: Vec<WidgetInfo>,
    pub editable: bool,
    pub unsupported_reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WidgetInfo {
    pub object_id: ObjectId,
    pub page: Option<usize>,
    pub rect: Option<Rect>,
    pub appearance_states: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum FieldValue {
    Empty,
    Text(String),
    Checked(bool),
    Name(String),
    Choices(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub export: String,
    pub display: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BookmarkInfo {
    pub object_id: ObjectId,
    pub title: String,
    pub page: Option<usize>,
    pub children: Vec<BookmarkInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bookmark {
    pub title: String,
    pub page: usize,
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub children: Vec<Bookmark>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MetadataPatch {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Note,
    FreeText,
    Highlight,
    Underline,
    StrikeOut,
    Squiggly,
    Ink,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Polygon,
    Polyline,
    Link,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Annotation {
    pub kind: AnnotationKind,
    pub rect: Rect,
    pub name: Option<String>,
    pub contents: String,
    pub author: String,
    pub subject: String,
    pub color: Color,
    pub fill: Option<Color>,
    pub opacity: f32,
    pub width: f32,
    pub font_size: f32,
    pub points: Vec<Point>,
    pub ink: Vec<Vec<Point>>,
    /// QuadPoints in PDF annotation order: top-left, top-right, bottom-left, bottom-right.
    pub quads: Vec<[f32; 8]>,
    pub uri: Option<String>,
    pub reply_to: Option<ObjectId>,
}
impl Default for Annotation {
    fn default() -> Self {
        Self {
            kind: AnnotationKind::Note,
            rect: [0., 0., 24., 24.],
            name: None,
            contents: String::new(),
            author: String::new(),
            subject: String::new(),
            color: [1., 0.75, 0.1],
            fill: None,
            opacity: 1.,
            width: 1.5,
            font_size: 12.,
            points: vec![],
            ink: vec![],
            quads: vec![],
            uri: None,
            reply_to: None,
        }
    }
}

/// Patches preserve every unknown key and the existing appearance. Appearance-affecting
/// geometry/style edits use ReplaceAnnotation instead, so a stale AP is never retained.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AnnotationPatch {
    pub contents: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub flags: Option<i64>,
    pub state: Option<ReviewState>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    None,
    Accepted,
    Rejected,
    Cancelled,
    Completed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NewFieldKind {
    Text {
        #[serde(default)]
        multiline: bool,
        #[serde(default)]
        value: String,
    },
    Checkbox {
        #[serde(default)]
        checked: bool,
    },
    Choice {
        options: Vec<ChoiceOption>,
        #[serde(default)]
        selected: Vec<String>,
        #[serde(default)]
        multi_select: bool,
        #[serde(default)]
        combo: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewField {
    pub name: String,
    pub rect: Rect,
    pub kind: NewFieldKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
}
fn default_font_size() -> f32 {
    12.
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextRun {
    pub index: usize,
    pub operator: String,
    pub font: Option<String>,
    pub font_size: Option<f32>,
    pub text: Option<String>,
    pub editable: bool,
    pub unsupported_reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImageInfo {
    pub resource_name: String,
    pub object_id: Option<ObjectId>,
    pub width: i64,
    pub height: i64,
    pub bits_per_component: Option<i64>,
    pub has_soft_mask: bool,
}

/// A direct image-paint operator. Matrix maps its unit square into unrotated
/// page user space; /Rotate and /UserUnit are intentionally reported separately.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImagePlacement {
    pub operation: usize,
    pub resource_name: String,
    pub matrix: [f32; 6],
}

/// Demand-loaded picking geometry. The legacy `objects` API intentionally
/// omits this data; `object_scene` gathers it once for an active editing page.
/// Coordinates remain in unrotated PDF user space, including glyph quads.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ObjectScene {
    pub objects: Vec<PageObject>,
    /// Persistent intersections: each entry intersects its path with `parent`.
    /// Objects reference one entry instead of copying every ancestral clip.
    pub clips: Vec<ObjectClipPath>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ObjectClipPath {
    pub parent: Option<u32>,
    pub segments: Vec<crate::PathSegment>,
    pub even_odd: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ObjectHitGeometry {
    /// Image unit-square or text glyph-metric quadrilaterals, in page space.
    /// Ordinary text excludes whitespace and positioning gaps. Managed text
    /// frames intentionally expose their semantic editing frame instead.
    pub quads: Vec<[[f32; 2]; 4]>,
    pub fill: bool,
    pub stroke: Option<ObjectHitStroke>,
    pub clip_id: Option<u32>,
    /// Metrics, masks, text clips or a bounded metadata fallback prevent an
    /// exact painted-coverage claim. A picker must retain this distinction.
    pub approximate: bool,
    /// Coverage is incomplete because of a metadata budget or unsupported
    /// path geometry. Use conservative bounds instead of partial geometry.
    pub truncated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ObjectHitStroke {
    /// Stroke metrics are in this paint-time CTM's local coordinate space.
    /// Inverse-transform the page-space path before applying width/dashes.
    pub matrix: [f32; 6],
    pub width: f32,
    /// PDF line-cap values: 0 butt, 1 round, 2 projecting square.
    pub cap: u8,
    /// PDF line-join values: 0 miter, 1 round, 2 bevel.
    pub join: u8,
    pub miter_limit: f32,
    pub dash: Vec<f32>,
    pub dash_phase: f32,
}

/// A paint occurrence, rather than an indirect resource shared by many pages.
/// Geometry is in unrotated default PDF user space; the host applies CropBox,
/// Rotate and UserUnit when mapping to a displayed page.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageObject {
    pub id: String,
    pub fingerprint: String,
    pub kind: String,
    pub bounds: Rect,
    pub matrix: [f32; 6],
    pub text: Option<String>,
    pub font_size: Option<f32>,
    pub fill: Option<Color>,
    pub stroke: Option<Color>,
    pub stroke_width: f32,
    pub opacity: f32,
    pub depth: usize,
    pub parent_id: Option<String>,
    pub resource_name: Option<String>,
    pub editable: bool,
    pub visible: bool,
    #[serde(default)]
    pub clipped: bool,
    pub capabilities: ObjectCapabilities,
    pub unsupported_reason: Option<String>,
    #[serde(default)]
    pub path: Option<crate::PathGeometry>,
    #[serde(default)]
    pub text_runs: Vec<crate::RichTextRun>,
    #[serde(default)]
    pub text_frame: Option<crate::TextFrame>,
    #[serde(default)]
    pub text_frame_matrix: Option<[f32; 6]>,
    #[serde(default)]
    pub text_basis: Option<[f32; 6]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit: Option<ObjectHitGeometry>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ObjectCapabilities {
    pub transform: bool,
    pub delete: bool,
    pub duplicate: bool,
    pub arrange: bool,
    pub style: bool,
    pub replace_text: bool,
    pub replace_image: bool,
    pub clip: bool,
    pub copy: bool,
    #[serde(default)]
    pub group: bool,
    #[serde(default)]
    pub ungroup: bool,
    #[serde(default)]
    pub edit_path: bool,
    #[serde(default)]
    pub promote_inline_image: bool,
    #[serde(default)]
    pub reflow_text: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectTarget {
    pub id: String,
    pub fingerprint: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectOrder {
    Front,
    Back,
    Forward,
    Backward,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ObjectEdit {
    /// Add optional-content membership without removing inherited memberships.
    AssignLayer {
        id: String,
    },
    ReplaceTextFrame {
        frame: crate::TextFrame,
        #[serde(default)]
        matrix: Option<[f32; 6]>,
    },
    Group,
    Ungroup,
    ReplacePath {
        path: crate::PathGeometry,
    },
    PromoteInlineImage,
    /// A delta in page space, not a replacement of an object's local CTM.
    Transform {
        matrix: [f32; 6],
    },
    TransformEach {
        transforms: Vec<ObjectTransform>,
    },
    Delete,
    Duplicate {
        matrix: [f32; 6],
    },
    Arrange {
        position: ObjectOrder,
    },
    Style {
        #[serde(default)]
        fill: Option<Color>,
        #[serde(default)]
        stroke: Option<Color>,
        #[serde(default)]
        stroke_width: Option<f32>,
        #[serde(default)]
        opacity: Option<f32>,
    },
    ReplaceText {
        text: String,
        size: f32,
        color: Color,
    },
    Clip {
        rect: Rect,
    },
    CopyToPage {
        page: usize,
        matrix: [f32; 6],
        #[serde(default)]
        remove_original: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectTransform {
    pub id: String,
    pub matrix: [f32; 6],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    FormWorkflow {
        command: crate::FormWorkflowCommand,
    },
    Accessibility {
        command: crate::AccessibilityCommand,
    },
    ApplyTextStory {
        story: crate::TextStory,
    },
    Production {
        command: crate::ProductionCommand,
    },
    Layers {
        command: crate::LayerCommand,
    },
    AddTextFrame {
        page: usize,
        frame: crate::TextFrame,
    },
    SelectPages {
        pages: Vec<usize>,
    },
    EditObjects {
        page: usize,
        targets: Vec<ObjectTarget>,
        edit: ObjectEdit,
    },
    SetRotation {
        page: usize,
        degrees: i32,
    },
    SetCropBox {
        page: usize,
        rect: Rect,
    },
    ResetCropBox {
        page: usize,
    },
    ReorderPages {
        order: Vec<usize>,
    },
    DeletePages {
        pages: Vec<usize>,
    },
    InsertBlankPage {
        index: usize,
        width: f32,
        height: f32,
    },
    SetMetadata {
        metadata: MetadataPatch,
    },
    AddAnnotation {
        page: usize,
        annotation: Annotation,
    },
    UpdateAnnotation {
        page: usize,
        index: usize,
        #[serde(default)]
        expected_id: Option<ObjectId>,
        patch: AnnotationPatch,
    },
    ReplaceAnnotation {
        page: usize,
        index: usize,
        #[serde(default)]
        expected_id: Option<ObjectId>,
        annotation: Annotation,
    },
    DeleteAnnotation {
        page: usize,
        index: usize,
        #[serde(default)]
        expected_id: Option<ObjectId>,
    },
    SetFieldValue {
        name: String,
        value: FieldValue,
    },
    AddField {
        page: usize,
        field: NewField,
    },
    SetBookmarks {
        bookmarks: Vec<Bookmark>,
    },
    /// Append a new top-level bookmark/subtree without rebuilding existing outlines.
    AddBookmark {
        bookmark: Bookmark,
    },
    AddText {
        page: usize,
        at: Point,
        text: String,
        size: f32,
        color: Color,
    },
    ReplaceTextRun {
        page: usize,
        run: usize,
        expected_text: String,
        text: String,
    },
    SetImageTransform {
        page: usize,
        operation: usize,
        expected_resource: String,
        expected_matrix: [f32; 6],
        matrix: [f32; 6],
    },
    DeleteImage {
        page: usize,
        operation: usize,
        expected_resource: String,
        expected_matrix: [f32; 6],
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EditOutcome {
    pub object_id: Option<ObjectId>,
    pub warnings: Vec<String>,
    /// Exact selected paint occurrences after the transaction, including copies.
    #[serde(default)]
    pub object_ids: Vec<String>,
}
