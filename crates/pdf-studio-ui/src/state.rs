//! Serializable view state. The host owns documents; the view never duplicates image sources.

use serde::{Deserialize, Serialize};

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
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct UiSnapshot {
    pub title: String,
    pub status: String,
    pub busy: bool,
    pub progress: f64,
    pub pages: Vec<PageSummary>,
    pub selected_id: Option<String>,
    pub tool: String,
    pub zoom: f64,
    pub crop: Option<[[f64; 2]; 4]>,
    pub crop_aspect: String,
    pub adjustments: Adjustments,
    pub export: ExportOptions,
    pub can_undo: bool,
    pub can_redo: bool,
    pub camera_open: bool,
    pub camera_status: String,
    pub compare_original: bool,
    pub annotation_text: String,
    pub annotation_size: f64,
    pub annotation_color: String,
    pub ocr_language: String,
    pub ocr_text: String,
    pub selection_count: usize,
    pub error: Option<String>,
}

impl Default for UiSnapshot {
    fn default() -> Self {
        Self {
            title: "Untitled document".into(),
            status: "Your documents stay on this device".into(),
            busy: false,
            progress: 0.0,
            pages: Vec::new(),
            selected_id: None,
            tool: "select".into(),
            zoom: 1.0,
            crop: None,
            crop_aspect: "auto".into(),
            adjustments: Adjustments::default(),
            export: ExportOptions::default(),
            can_undo: false,
            can_redo: false,
            camera_open: false,
            camera_status: String::new(),
            compare_original: false,
            annotation_text: "Text".into(),
            annotation_size: 16.0,
            annotation_color: "#1a1a1a".into(),
            ocr_language: "eng".into(),
            ocr_text: String::new(),
            selection_count: 0,
            error: None,
        }
    }
}
