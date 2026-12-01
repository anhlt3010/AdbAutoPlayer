//! Core types shared by the Tatabot crates.

mod confidence;
mod error;
mod geometry;

pub use confidence::Confidence;
pub use error::{Result, TbError};
pub use geometry::{BoxRegion, Point};
