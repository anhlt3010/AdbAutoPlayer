use tb_core::{Result, TbError};
use tb_vision::{resize_bilinear, Image};

use crate::device::Device;

pub const BASE_WIDTH: u32 = 1080;
pub const BASE_HEIGHT: u32 = 1920;

const PNG_HEADER: &[u8] = b"\x89PNG\r\n\x1a\n";
const RAW_HEADER: usize = 12;
const RAW_HEADER_WITH_COLORSPACE: usize = 16;
const FORMAT_RGBA_8888: u32 = 1;
const FORMAT_RGBX_8888: u32 = 2;
const FORMAT_BGRA_8888: u32 = 5;

pub fn decode_png_capture(bytes: &[u8]) -> Result<Image> {
    let start = bytes
        .windows(PNG_HEADER.len())
        .position(|w| w == PNG_HEADER)
        .unwrap_or(0);
    let png = &bytes[start..];
    if png.is_empty() {
        return Err(TbError::Image("screencap returned no data".into()));
    }
    Image::from_png(png)
}

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let chunk: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(chunk))
}

pub fn decode_raw_capture(bytes: &[u8]) -> Result<Image> {
    let (Some(width), Some(height), Some(format)) =
        (le_u32(bytes, 0), le_u32(bytes, 4), le_u32(bytes, 8))
    else {
        return Err(TbError::Image(format!(
            "raw screencap of {} bytes has no header",
            bytes.len()
        )));
    };
    let pixels = width as usize * height as usize * 4;
    let header = [RAW_HEADER, RAW_HEADER_WITH_COLORSPACE]
        .into_iter()
        .find(|h| bytes.len() == h + pixels)
        .ok_or_else(|| {
            TbError::Image(format!(
                "raw screencap {width}x{height} needs {pixels} pixel bytes, got {} bytes",
                bytes.len()
            ))
        })?;
    let raw = &bytes[header..];
    match format {
        FORMAT_RGBA_8888 | FORMAT_RGBX_8888 => Image::from_rgba(width, height, raw),
        FORMAT_BGRA_8888 => Image::from_bgra(width, height, raw),
        other => Err(TbError::Image(format!(
            "unsupported raw screencap pixel format {other}"
        ))),
    }
}

pub fn fit_to_base_resolution(image: Image) -> Result<Image> {
    if (image.width, image.height) == (BASE_WIDTH, BASE_HEIGHT) {
        return Ok(image);
    }
    let same_ratio = image.width > 0
        && u64::from(image.width) * u64::from(BASE_HEIGHT)
            == u64::from(image.height) * u64::from(BASE_WIDTH);
    if !same_ratio {
        return Err(TbError::Resolution {
            width: image.width,
            height: image.height,
            expected_width: BASE_WIDTH,
            expected_height: BASE_HEIGHT,
        });
    }
    Ok(resize_bilinear(&image, BASE_WIDTH, BASE_HEIGHT))
}

fn screencap_command(png: bool, display_id: Option<u64>) -> String {
    let mut cmd = String::from("screencap");
    if png {
        cmd.push_str(" -p");
    }
    if let Some(id) = display_id {
        cmd.push_str(&format!(" -d {id}"));
    }
    cmd
}

impl Device {
    pub fn screencap(&self, display_id: Option<u64>) -> Result<Image> {
        decode_png_capture(&self.shell_raw(&screencap_command(true, display_id))?)
    }

    pub fn screencap_raw(&self, display_id: Option<u64>) -> Result<Image> {
        decode_raw_capture(&self.shell_raw(&screencap_command(false, display_id))?)
    }
}
