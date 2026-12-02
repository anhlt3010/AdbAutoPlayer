use std::fmt;

use ::image::codecs::png::PngEncoder;
use ::image::{DynamicImage, ExtendedColorType, ImageEncoder};
use tb_core::{BoxRegion, Result, TbError};

#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Image({}x{} BGR8)", self.width, self.height)
    }
}

impl Image {
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Result<Self> {
        let expected = width as usize * height as usize * 3;
        if data.len() != expected {
            return Err(TbError::Image(format!(
                "BGR8 buffer of {width}x{height} needs {expected} bytes, got {}",
                data.len()
            )));
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn from_bgra(width: u32, height: u32, raw: &[u8]) -> Result<Self> {
        Self::from_four_channel(width, height, raw, [0, 1, 2], "BGRA")
    }

    pub fn from_rgba(width: u32, height: u32, raw: &[u8]) -> Result<Self> {
        Self::from_four_channel(width, height, raw, [2, 1, 0], "RGBA")
    }

    fn from_four_channel(
        width: u32,
        height: u32,
        raw: &[u8],
        order: [usize; 3],
        name: &str,
    ) -> Result<Self> {
        let expected = width as usize * height as usize * 4;
        if width == 0 || height == 0 || raw.len() != expected {
            return Err(TbError::Image(format!(
                "{name} buffer of {width}x{height} needs {expected} bytes, got {}",
                raw.len()
            )));
        }
        let data = raw
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[order[0]], p[order[1]], p[order[2]]])
            .collect();
        Self::new(width, height, data)
    }

    pub fn from_png(bytes: &[u8]) -> Result<Self> {
        let decoded = ::image::load_from_memory_with_format(bytes, ::image::ImageFormat::Png)
            .map_err(|e| TbError::Image(format!("cannot decode PNG: {e}")))?;
        let (width, height) = (decoded.width(), decoded.height());
        let pixels = width as usize * height as usize;
        let mut data = Vec::with_capacity(pixels * 3);
        match decoded {
            DynamicImage::ImageRgb8(img) => {
                for p in img.as_raw().as_chunks::<3>().0 {
                    data.extend_from_slice(&[p[2], p[1], p[0]]);
                }
            }
            DynamicImage::ImageRgba8(img) => {
                for p in img.as_raw().as_chunks::<4>().0 {
                    data.extend_from_slice(&[p[2], p[1], p[0]]);
                }
            }
            DynamicImage::ImageLuma8(img) => {
                for &g in img.as_raw() {
                    data.extend_from_slice(&[g, g, g]);
                }
            }
            DynamicImage::ImageLumaA8(img) => {
                for p in img.as_raw().as_chunks::<2>().0 {
                    data.extend_from_slice(&[p[0], p[0], p[0]]);
                }
            }
            DynamicImage::ImageRgb16(img) => {
                for p in img.as_raw().as_chunks::<3>().0 {
                    data.extend_from_slice(&[high(p[2]), high(p[1]), high(p[0])]);
                }
            }
            DynamicImage::ImageRgba16(img) => {
                for p in img.as_raw().as_chunks::<4>().0 {
                    data.extend_from_slice(&[high(p[2]), high(p[1]), high(p[0])]);
                }
            }
            DynamicImage::ImageLuma16(img) => {
                for &g in img.as_raw() {
                    let g = high(g);
                    data.extend_from_slice(&[g, g, g]);
                }
            }
            DynamicImage::ImageLumaA16(img) => {
                for p in img.as_raw().as_chunks::<2>().0 {
                    let g = high(p[0]);
                    data.extend_from_slice(&[g, g, g]);
                }
            }
            other => {
                return Err(TbError::Image(format!(
                    "unsupported PNG colour type {:?}",
                    other.color()
                )))
            }
        }
        Self::new(width, height, data)
    }

    pub fn to_png(&self) -> Result<Vec<u8>> {
        let rgb: Vec<u8> = self
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(&rgb, self.width, self.height, ExtendedColorType::Rgb8)
            .map_err(|e| TbError::Image(format!("cannot encode PNG: {e}")))?;
        Ok(out)
    }

    pub fn crop(&self, region: BoxRegion) -> Result<Self> {
        let BoxRegion {
            top_left,
            width,
            height,
        } = region;
        let inside = width > 0
            && height > 0
            && top_left.x >= 0
            && top_left.y >= 0
            && i64::from(top_left.x) + i64::from(width) <= i64::from(self.width)
            && i64::from(top_left.y) + i64::from(height) <= i64::from(self.height);
        if !inside {
            return Err(TbError::InvalidInput(format!(
                "crop {region:?} is empty or outside the {}x{} image",
                self.width, self.height
            )));
        }
        let (x, y, w, h) = (
            top_left.x as usize,
            top_left.y as usize,
            width as usize,
            height as usize,
        );
        let stride = self.width as usize * 3;
        let mut data = Vec::with_capacity(w * h * 3);
        for row in y..y + h {
            let start = row * stride + x * 3;
            data.extend_from_slice(&self.data[start..start + w * 3]);
        }
        Self::new(width as u32, height as u32, data)
    }

    pub fn to_gray(&self) -> Vec<u8> {
        self.data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| {
                let v = GRAY_B * u32::from(p[0])
                    + GRAY_G * u32::from(p[1])
                    + GRAY_R * u32::from(p[2])
                    + (1 << (GRAY_SHIFT - 1));
                (v >> GRAY_SHIFT) as u8
            })
            .collect()
    }
}

const GRAY_B: u32 = 3735;
const GRAY_G: u32 = 19235;
const GRAY_R: u32 = 9798;
const GRAY_SHIFT: u32 = 15;

fn high(sample: u16) -> u8 {
    (sample >> 8) as u8
}
