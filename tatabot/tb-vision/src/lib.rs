mod area;
mod color;
mod correlate;
mod flood;
mod image;
mod raster;
mod resize;
mod template;

pub use crate::image::Image;
pub use area::{resize_area, resize_area_f32};
pub use color::{bgr_to_hsv, hsv_of};
pub use correlate::{match_template_f32, match_template_masked};
pub use flood::flood_fill_mask;
pub use raster::Raster;
pub use resize::resize_bilinear;
pub use template::{find_all, find_template, match_template, MatchMode, MatchResult, ScoreMap};
