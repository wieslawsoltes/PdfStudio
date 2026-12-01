//! Serializable view state. The host owns documents; the view never duplicates image sources.

use serde::{Deserialize, Serialize};

#[path = "pdf_editing_snapshot.rs"]
mod pdf_editing_snapshot;
pub use pdf_editing_snapshot::PdfEditingSnapshot;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct PageSummary {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub selected: bool,
}

impl Default for PageSummary {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Untitled page".into(),
            width: 0,
            height: 0,
            selected: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Adjustments {
    pub preset: String,
    pub brightness: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub sharpen: f64,
    pub denoise: f64,
    pub shadow: f64,
    pub deskew: f64,
    pub exposure: f64,
    pub gamma: f64,
    pub temperature: f64,
    pub tint: f64,
    pub highlights: f64,
    pub shadows: f64,
    pub lens: f64,
    pub local_contrast: f64,
    pub white_balance: f64,
}

impl Default for Adjustments {
    fn default() -> Self {
        Self {
            preset: "original".into(),
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            sharpen: 0.0,
            denoise: 0.0,
            shadow: 0.0,
            deskew: 0.0,
            exposure: 0.0,
            gamma: 100.0,
            temperature: 0.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            lens: 0.0,
            local_contrast: 0.0,
            white_balance: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ExportOptions {
    pub paper: String,
    pub quality: f64,
    pub dpi: f64,
    pub margins: f64,
    pub orientation: String,
    pub page_numbers: bool,
    pub author: String,
    pub subject: String,
    pub watermark: String,
    pub format: String,
    pub flatten_annotations: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            paper: "A4".into(),
            quality: 90.0,
            dpi: 200.0,
            margins: 10.0,
            orientation: "auto".into(),
            page_numbers: false,
            author: String::new(),
            subject: String::new(),
            watermark: String::new(),
            format: "jpeg".into(),
            flatten_annotations: false,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct AnnotationReply {
    pub id: String,
    pub author: String,
    pub contents: String,
    pub created_at: String,
    pub modified_at: String,
}

/// Geometry is normalized in the displayed, processed page coordinate system.
/// Bounds are supplied by the document core so rotated text and native PDF
/// annotations use the same selection frame as their export representation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Annotation {
    pub id: String,
    pub kind: String,
    pub point: Option<[f64; 2]>,
    pub points: Vec<[f64; 2]>,
    pub paths: Vec<Vec<[f64; 2]>>,
    pub callout: Vec<[f64; 2]>,
    pub quads: Vec<[[f64; 2]; 4]>,
    pub bounds: [f64; 4],
    pub text: String,
    pub color: String,
    pub fill: Option<String>,
    pub opacity: f64,
    pub width: f64,
    pub size: f64,
    pub size_axis: String,
    pub rotation: f64,
    pub author: String,
    pub subject: String,
    pub contents: String,
    pub status: String,
    pub resolved: bool,
    pub locked: bool,
    pub hidden: bool,
    pub created_at: String,
    pub modified_at: String,
    pub start_ending: String,
    pub end_ending: String,
    pub border_style: String,
    pub align: String,
    pub replies: Vec<AnnotationReply>,
    pub page_id: String,
    pub page_name: String,
    pub page_index: usize,
}

impl Default for Annotation {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: "note".into(),
            point: None,
            points: Vec::new(),
            paths: Vec::new(),
            callout: Vec::new(),
            quads: Vec::new(),
            bounds: [0.0; 4],
            text: String::new(),
            color: "#1a1a1a".into(),
            fill: None,
            opacity: 1.0,
            width: 0.003,
            size: 0.03,
            size_axis: "width".into(),
            rotation: 0.0,
            author: String::new(),
            subject: String::new(),
            contents: String::new(),
            status: "none".into(),
            resolved: false,
            locked: false,
            hidden: false,
            created_at: String::new(),
            modified_at: String::new(),
            start_ending: "none".into(),
            end_ending: "none".into(),
            border_style: "solid".into(),
            align: "left".into(),
            replies: Vec::new(),
            page_id: String::new(),
            page_name: String::new(),
            page_index: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct StorageCapabilities {
    pub list: bool,
    pub search: bool,
    pub read: bool,
    pub write: bool,
    pub create_folder: bool,
    pub rename: bool,
    pub r#move: bool,
    pub delete: bool,
    pub conditional_write: bool,
    pub resumable_upload: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct StorageProvider {
    pub id: String,
    pub label: String,
    pub configured: bool,
    pub connected: bool,
    pub mode: String,
    pub capabilities: StorageCapabilities,
    pub message: String,
    pub client_id: String,
    pub tenant: String,
    #[serde(default = "provider_available")]
    pub available: bool,
    pub permission: String,
    pub remembered_name: String,
    pub auth_status: String,
    pub configured_by_deployment: bool,
}

fn provider_available() -> bool {
    true
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct StorageItem {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub mime_type: String,
    pub size: Option<u64>,
    pub modified_time: Option<String>,
    pub revision: Option<String>,
    pub parent_id: Option<String>,
    pub provider_id: String,
    pub web_url: Option<String>,
    pub favorite: bool,
    pub trashed_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct StorageFolder {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct StorageSnapshot {
    pub providers: Vec<StorageProvider>,
    pub active_provider: String,
    pub folder: StorageFolder,
    pub breadcrumbs: Vec<StorageFolder>,
    pub items: Vec<StorageItem>,
    pub selected_id: Option<String>,
    pub query: String,
    pub view: String,
    pub can_load_more: bool,
    pub busy: bool,
    pub progress: f64,
    pub status: String,
    pub error: Option<String>,
}

pub use pdf_studio_storage::ProjectLibrarySnapshot;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ScanReport {
    pub summary: String,
    pub warnings: Vec<String>,
    pub confidence: f64,
    pub skew_degrees: f64,
    pub shadow_range: f64,
    pub paper_brightness: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct UiSnapshot {
    pub document_id: String,
    pub title: String,
    pub status: String,
    pub busy: bool,
    pub progress: f64,
    pub pages: Vec<PageSummary>,
    pub selected_id: Option<String>,
    pub tool: String,
    pub zoom: f64,
    pub page_layout: String,
    pub show_cover: bool,
    pub preview_revision: u64,
    /// Cached pixels survive only when the native view has this exact base.
    pub preview_base_revision: Option<u64>,
    pub preview_invalidated_pages: Vec<String>,
    pub crop: Option<[[f64; 2]; 4]>,
    pub crop_aspect: String,
    pub adjustments: Adjustments,
    pub export: ExportOptions,
    pub export_notices: Vec<String>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub camera_open: bool,
    pub camera_status: String,
    pub compare_original: bool,
    pub annotation_text: String,
    pub annotation_contents: String,
    pub annotation_size: f64,
    pub annotation_color: String,
    pub annotation_opacity: f64,
    pub annotation_width: f64,
    pub annotation_fill: String,
    pub annotation_author: String,
    pub annotation_stamp: String,
    pub annotations: Vec<Annotation>,
    pub comments: Vec<Annotation>,
    pub selected_annotation_id: Option<String>,
    pub can_paste_annotation: bool,
    pub workspace_mode: String,
    pub storage: StorageSnapshot,
    pub project_library: ProjectLibrarySnapshot,
    pub pdf_editing: PdfEditingSnapshot,
    pub document_tools: serde_json::Value,
    pub signing: serde_json::Value,
    /// Small workflow presentation state. Documents and source bytes stay in the host.
    pub workflow: serde_json::Value,
    pub scan_report: Option<ScanReport>,
    pub preview_includes_annotations: bool,
    pub ocr_language: String,
    pub ocr_text: String,
    pub selection_count: usize,
    pub error: Option<String>,
}

impl Default for UiSnapshot {
    fn default() -> Self {
        Self {
            document_id: String::new(),
            title: "Untitled document".into(),
            status: "Your documents stay on this device".into(),
            busy: false,
            progress: 0.0,
            pages: Vec::new(),
            selected_id: None,
            tool: "select".into(),
            zoom: 1.0,
            page_layout: "single".into(),
            show_cover: false,
            preview_revision: 0,
            preview_base_revision: None,
            preview_invalidated_pages: Vec::new(),
            crop: None,
            crop_aspect: "auto".into(),
            adjustments: Adjustments::default(),
            export: ExportOptions::default(),
            export_notices: Vec::new(),
            can_undo: false,
            can_redo: false,
            camera_open: false,
            camera_status: String::new(),
            compare_original: false,
            annotation_text: "Text".into(),
            annotation_contents: String::new(),
            annotation_size: 16.0,
            annotation_color: "#1a1a1a".into(),
            annotation_opacity: 1.0,
            annotation_width: 2.0,
            annotation_fill: "none".into(),
            annotation_author: "You".into(),
            annotation_stamp: "APPROVED".into(),
            annotations: Vec::new(),
            comments: Vec::new(),
            selected_annotation_id: None,
            can_paste_annotation: false,
            workspace_mode: "guided".into(),
            storage: StorageSnapshot::default(),
            project_library: ProjectLibrarySnapshot::default(),
            pdf_editing: PdfEditingSnapshot::default(),
            document_tools: serde_json::Value::Null,
            signing: serde_json::Value::Null,
            workflow: serde_json::Value::Null,
            scan_report: None,
            preview_includes_annotations: true,
            ocr_language: "eng".into(),
            ocr_text: String::new(),
            selection_count: 0,
            error: None,
        }
    }
}
