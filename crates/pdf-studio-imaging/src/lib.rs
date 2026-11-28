//! A portable, deterministic document scanning pipeline.
//!
//! Image decoding and encoding belong to the host. This crate takes validated
//! straight-alpha RGBA pixels and uses no filesystem, threads, browser APIs,
//! native vision dependencies, or machine-learning model downloads.
#![forbid(unsafe_code)]

mod detection;
mod filters;
mod geometry;
mod image;
mod mesh;
mod pipeline;
mod skew;

pub use detection::{DetectionOptions, DocumentDetection, detect_document};
pub use filters::{
    Adjustments, FilterMode, SauvolaOptions, adjust, normalize_illumination, sauvola,
};
pub use geometry::{
    CropRect, LensCorrection, Point, Quad, correct_lens, crop, resize, rotate, rotate_quarters,
    warp_perspective,
};
pub use image::{ImageError, MAX_DIMENSION, MAX_PIXELS, RgbaImage};
pub use mesh::{MeshWarp, warp_mesh};
pub use pipeline::{PipelineSettings, process};
pub use skew::{SkewEstimate, estimate_skew};
