//! Shared immutable PDF stream bytes, detached only when mutated.
//!
//! Parsed streams may be views of one owned source buffer. Cloning a document
//! therefore copies its object graph without copying every image and font.
use std::{
    borrow::Borrow,
    ops::{Deref, DerefMut, Range},
    sync::Arc,
};

#[derive(Clone, Debug)]
pub struct StreamData {
    bytes: Arc<Vec<u8>>,
    range: Range<usize>,
}

impl StreamData {
    pub fn from_shared(bytes: Arc<Vec<u8>>, range: Range<usize>) -> Self {
        assert!(range.start <= range.end && range.end <= bytes.len());
        Self { bytes, range }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[self.range.clone()]
    }

    /// Retain allocation identity when comparing an unchanged checkpoint.
    pub fn shares_storage(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.bytes, &other.bytes) && self.range == other.range
    }

    pub fn into_vec(self) -> Vec<u8> {
        if self.range.start == 0 && self.range.end == self.bytes.len() {
            Arc::try_unwrap(self.bytes).unwrap_or_else(|bytes| bytes.as_ref().clone())
        } else {
            self.as_slice().to_vec()
        }
    }

    fn to_mut(&mut self) -> &mut Vec<u8> {
        if self.range.start != 0 || self.range.end != self.bytes.len() {
            self.bytes = Arc::new(self.as_slice().to_vec());
            self.range = 0..self.bytes.len();
        }
        Arc::make_mut(&mut self.bytes)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn truncate(&mut self, len: usize) {
        self.range.end = self.range.start + self.len().min(len);
    }

    pub fn extend_from_slice(&mut self, bytes: &[u8]) {
        let data = self.to_mut();
        data.extend_from_slice(bytes);
        self.range.end = data.len();
    }
}

impl Default for StreamData {
    fn default() -> Self {
        Vec::new().into()
    }
}
impl From<Vec<u8>> for StreamData {
    fn from(bytes: Vec<u8>) -> Self {
        let len = bytes.len();
        Self {
            bytes: Arc::new(bytes),
            range: 0..len,
        }
    }
}
impl From<StreamData> for Vec<u8> {
    fn from(bytes: StreamData) -> Self {
        bytes.into_vec()
    }
}
impl Deref for StreamData {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}
impl DerefMut for StreamData {
    fn deref_mut(&mut self) -> &mut [u8] {
        self.to_mut().as_mut_slice()
    }
}
impl AsRef<[u8]> for StreamData {
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}
impl Borrow<[u8]> for StreamData {
    fn borrow(&self) -> &[u8] {
        self.as_slice()
    }
}
impl<T: AsRef<[u8]> + ?Sized> PartialEq<T> for StreamData {
    fn eq(&self, other: &T) -> bool {
        let left = self.as_slice();
        let right = other.as_ref();
        left.len() == right.len() && (left.as_ptr() == right.as_ptr() || left == right)
    }
}
impl Eq for StreamData {}

#[cfg(feature = "serde")]
impl serde::Serialize for StreamData {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(self.as_slice(), serializer)
    }
}
#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for StreamData {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <Vec<u8> as serde::Deserialize>::deserialize(deserializer).map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_slice_clones_share_and_mutations_detach() {
        let source = Arc::new(b"prefix-payload-suffix".to_vec());
        let original = StreamData::from_shared(source.clone(), 7..14);
        let mut edited = original.clone();
        assert!(edited.shares_storage(&original));
        edited[0] = b'P';
        assert_eq!(edited, b"Payload");
        assert_eq!(original, b"payload");
        assert_eq!(source.as_slice(), b"prefix-payload-suffix");
        assert!(!edited.shares_storage(&original));
        edited.extend_from_slice(b"!");
        assert_eq!(edited.into_vec(), b"Payload!");
    }
}
