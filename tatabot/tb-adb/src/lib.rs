mod client;
mod device;
mod input;
mod screen;
mod screencap;
mod stream;

pub use client::{AdbClient, AdbConfig, DeviceInfo, DEFAULT_ADDR};
pub use device::{parse_display_target, Device, DisplayTarget};
pub use screen::{AdbScreen, AdbScreenOptions};
pub use screencap::{
    decode_png_capture, decode_raw_capture, fit_to_base_resolution, BASE_HEIGHT, BASE_WIDTH,
};
pub use stream::{yuv420_to_bgr, DeviceStream, Frame, StreamOptions};
