//! SliceNP core: non-planar slicing, toolpaths, G-code, and strength analysis.

pub mod field;
pub mod geom;
pub mod mesh;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Mesh(String),
    #[error("{0}")]
    Config(String),
    #[error("Template error: {0}")]
    Template(String),
    #[error("{0}")]
    Slice(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Json(#[from] serde_json::Error),
}
pub type Result<T> = std::result::Result<T, Error>;
