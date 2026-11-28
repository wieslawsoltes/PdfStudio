use crate::{DocumentError, Result};
use miniz_oxide::deflate::compress_to_vec_zlib;
use pdf_writer::{Filter, Finish, Pdf, Ref};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "bytes", rename_all = "snake_case")]
pub enum ImageData {
    Rgb(Vec<u8>),
    Rgba(Vec<u8>),
    Gray(Vec<u8>),
    Jpeg(Vec<u8>),
}

/// Pixels after crop/warp/adjustments, before the Page's quarter-turn rotation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageImage {
    pub page_id: u64,
    pub width: u32,
    pub height: u32,
    pub data: ImageData,
}

impl PageImage {
    pub(crate) fn fingerprint(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.width.hash(&mut hasher);
        self.height.hash(&mut hasher);
        std::mem::discriminant(&self.data).hash(&mut hasher);
        match &self.data {
            ImageData::Rgb(v) | ImageData::Rgba(v) | ImageData::Gray(v) | ImageData::Jpeg(v) => {
                v.hash(&mut hasher)
            }
        }
        Hasher::finish(&hasher)
    }

    pub fn validate(&self) -> Result<()> {
        let pixels = u64::from(self.width) * u64::from(self.height);
        if self.width == 0 || self.height == 0 || pixels > 100_000_000 {
            return Err(DocumentError::InvalidImage(
                "dimensions must be positive and at most 100 megapixels".into(),
            ));
        }
        let (actual, channels) = match &self.data {
            ImageData::Rgb(b) => (b.len(), 3),
            ImageData::Rgba(b) => (b.len(), 4),
            ImageData::Gray(b) => (b.len(), 1),
            ImageData::Jpeg(b) => {
                let (w, h, _) = jpeg_dimensions(b)?;
                if w != self.width || h != self.height {
                    return Err(DocumentError::InvalidImage(
                        "JPEG dimensions do not match page image".into(),
                    ));
                }
                return Ok(());
            }
        };
        if actual as u64 != pixels * channels {
            return Err(DocumentError::InvalidImage(
                "pixel buffer length does not match dimensions".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn write(&self, pdf: &mut Pdf, image: Ref, mask: Ref, level: u8) -> Result<()> {
        let (encoded, filter, gray, alpha) = match &self.data {
            ImageData::Rgb(bytes) => (
                Cow::Owned(compress_to_vec_zlib(bytes, level)),
                Filter::FlateDecode,
                false,
                None,
            ),
            ImageData::Gray(bytes) => (
                Cow::Owned(compress_to_vec_zlib(bytes, level)),
                Filter::FlateDecode,
                true,
                None,
            ),
            ImageData::Jpeg(bytes) => (
                Cow::Borrowed(bytes.as_slice()),
                Filter::DctDecode,
                jpeg_dimensions(bytes)?.2 == 1,
                None,
            ),
            ImageData::Rgba(bytes) => {
                let mut rgb = Vec::with_capacity(bytes.len() / 4 * 3);
                let transparent = bytes.chunks_exact(4).any(|p| p[3] != 255);
                let mut alpha = transparent.then(|| Vec::with_capacity(bytes.len() / 4));
                for pixel in bytes.chunks_exact(4) {
                    rgb.extend_from_slice(&pixel[..3]);
                    if let Some(a) = &mut alpha {
                        a.push(pixel[3]);
                    }
                }
                (
                    Cow::Owned(compress_to_vec_zlib(&rgb, level)),
                    Filter::FlateDecode,
                    false,
                    alpha.map(|a| compress_to_vec_zlib(&a, level)),
                )
            }
        };
        let mut object = pdf.image_xobject(image, &encoded);
        object
            .width(self.width as i32)
            .height(self.height as i32)
            .bits_per_component(8)
            .filter(filter);
        if gray {
            object.color_space().device_gray();
        } else {
            object.color_space().device_rgb();
        }
        if alpha.is_some() {
            object.s_mask(mask);
        }
        object.finish();
        if let Some(alpha) = alpha {
            let mut object = pdf.image_xobject(mask, &alpha);
            object
                .width(self.width as i32)
                .height(self.height as i32)
                .bits_per_component(8);
            object.filter(Filter::FlateDecode);
            object.color_space().device_gray();
        }
        Ok(())
    }
}

fn jpeg_dimensions(data: &[u8]) -> Result<(u32, u32, u8)> {
    let invalid = || {
        DocumentError::InvalidImage(
            "unsupported or malformed JPEG (8-bit grayscale/RGB required)".into(),
        )
    };
    if data.len() < 4
        || data[..2] != [0xff, 0xd8]
        || data[data.len() - 2..] != [0xff, 0xd9]
        || data.len() > 512 * 1024 * 1024
    {
        return Err(invalid());
    }
    let mut at = 2;
    while at + 3 < data.len() {
        if data[at] != 0xff {
            return Err(invalid());
        }
        while at < data.len() && data[at] == 0xff {
            at += 1;
        }
        let marker = *data.get(at).ok_or_else(invalid)?;
        at += 1;
        if marker == 0xd9 || marker == 0xda {
            break;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        let size = u16::from_be_bytes([
            *data.get(at).ok_or_else(invalid)?,
            *data.get(at + 1).ok_or_else(invalid)?,
        ]) as usize;
        if size < 2 || at + size > data.len() {
            return Err(invalid());
        }
        if matches!(marker, 0xc0 | 0xc1 | 0xc2) {
            if size < 8 || data[at + 2] != 8 {
                return Err(invalid());
            }
            let height = u16::from_be_bytes([data[at + 3], data[at + 4]]) as u32;
            let width = u16::from_be_bytes([data[at + 5], data[at + 6]]) as u32;
            let components = data[at + 7];
            if width == 0
                || height == 0
                || ![1, 3].contains(&components)
                || size < 8 + 3 * components as usize
            {
                return Err(invalid());
            }
            return Ok((width, height, components));
        }
        at += size;
    }
    Err(invalid())
}
