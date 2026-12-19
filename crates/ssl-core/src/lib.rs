//! Everything in Silhouette Studio Libre that isn't GUI: the document
//! model, geometry, file formats and cut planning. Units are millimetres
//! throughout -- what eventually gets sent to the cutter.

pub mod color;
pub mod cut;
pub mod device;
pub mod document;
pub mod dxf_io;
pub mod edit;
pub mod geom;
pub mod i18n;
pub mod line_type;
pub mod materials;
pub mod media;
pub mod shape;
pub mod studio3;
pub mod svg_io;
pub mod text;
pub mod tracing;
pub mod undo;
pub mod user_data;

pub use color::Rgba;
pub use document::Document;
pub use line_type::LineType;
pub use shape::{Geometry, Shape, ShapeId, TextData, TextStyle};
