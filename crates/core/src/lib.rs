//! SliceNP core: non-planar slicing, toolpaths, G-code, and strength analysis.

pub mod calibrate;
pub mod collide;
pub mod cut;
pub mod estimate;
pub mod field;
pub mod gcode;
pub mod geom;
pub mod infill;
pub mod materials;
pub mod lines;
pub mod mesh;
pub mod native;
pub mod plan;
pub mod profiles;
pub mod region;
pub mod render;
pub mod send;
pub mod session;
pub mod settings;
pub mod slice;
pub mod startvars;
pub mod strength;
pub mod support;
pub mod template;
pub mod threemf;
pub mod user;
pub mod walls;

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
