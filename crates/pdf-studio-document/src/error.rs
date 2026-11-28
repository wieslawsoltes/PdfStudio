use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum DocumentError {
    InvalidDocument(String),
    InvalidLayout(String),
    InvalidImage(String),
    InvalidAnnotation(String),
    MissingPage(u64),
    MissingImage(u64),
    InvalidFont(String),
    EmptyDocument,
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDocument(s) => write!(f, "Invalid document: {s}"),
            Self::InvalidLayout(s) => write!(f, "Invalid page layout: {s}"),
            Self::InvalidImage(s) => write!(f, "Invalid image: {s}"),
            Self::InvalidAnnotation(s) => write!(f, "Invalid annotation: {s}"),
            Self::MissingPage(id) => write!(f, "Page {id} does not exist"),
            Self::MissingImage(id) => write!(f, "Processed image for page {id} is missing"),
            Self::InvalidFont(s) => write!(f, "Invalid font: {s}"),
            Self::EmptyDocument => write!(f, "Add at least one page before exporting"),
        }
    }
}

impl std::error::Error for DocumentError {}

pub type Result<T> = std::result::Result<T, DocumentError>;
