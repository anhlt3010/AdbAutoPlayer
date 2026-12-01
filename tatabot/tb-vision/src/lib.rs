//! Images and template matching for Tatabot (pure Rust, no OpenCV).

mod image;
mod template;

pub use crate::image::Image;
pub use template::{find_all, find_template, match_template, MatchMode, MatchResult, ScoreMap};
