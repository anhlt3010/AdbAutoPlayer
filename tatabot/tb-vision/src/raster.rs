use ::image::DynamicImage;
use tb_core::{Result, TbError};

use crate::image::Image;

#[derive(Debug, Clone, PartialEq)]
pub struct Raster<T> {
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    pub data: Vec<T>,
}

impl<T: Copy> Raster<T> {
    pub fn new(width: usize, height: usize, channels: usize, data: Vec<T>) -> Result<Self> {
        let expected = width * height * channels;
        if channels == 0 || data.len() != expected {
            return Err(TbError::Image(format!(
                "raster of {width}x{height}x{channels} needs {expected} samples, got {}",
                data.len()
            )));
        }
        Ok(Self {
            width,
            height,
            channels,
            data,
        })
    }

    pub fn filled(width: usize, height: usize, channels: usize, value: T) -> Self {
        Self {
            width,
            height,
            channels,
            data: vec![value; width * height * channels],
        }
    }

    pub fn at(&self, x: usize, y: usize, c: usize) -> T {
        self.data[(y * self.width + x) * self.channels + c]
    }

    pub fn pixel(&self, x: usize, y: usize) -> &[T] {
        let start = (y * self.width + x) * self.channels;
        &self.data[start..start + self.channels]
    }

    pub fn pad_replicate(&self, top: usize, bottom: usize, left: usize, right: usize) -> Self {
        self.pad_with(
            top,
            bottom,
            left,
            right,
            |x, y| {
                let sx = x.clamp(0, self.width as i64 - 1) as usize;
                let sy = y.clamp(0, self.height as i64 - 1) as usize;
                Some((sx, sy))
            },
            None,
        )
    }

    pub fn pad_constant(
        &self,
        top: usize,
        bottom: usize,
        left: usize,
        right: usize,
        value: T,
    ) -> Self {
        self.pad_with(
            top,
            bottom,
            left,
            right,
            |x, y| {
                let inside = x >= 0 && y >= 0 && x < self.width as i64 && y < self.height as i64;
                inside.then_some((x as usize, y as usize))
            },
            Some(value),
        )
    }

    fn pad_with(
        &self,
        top: usize,
        bottom: usize,
        left: usize,
        right: usize,
        source: impl Fn(i64, i64) -> Option<(usize, usize)>,
        fill: Option<T>,
    ) -> Self {
        let width = self.width + left + right;
        let height = self.height + top + bottom;
        let mut data = Vec::with_capacity(width * height * self.channels);
        for y in 0..height {
            for x in 0..width {
                match source(x as i64 - left as i64, y as i64 - top as i64) {
                    Some((sx, sy)) => data.extend_from_slice(self.pixel(sx, sy)),
                    None => {
                        if let Some(value) = fill {
                            data.extend(std::iter::repeat_n(value, self.channels));
                        }
                    }
                }
            }
        }
        Self {
            width,
            height,
            channels: self.channels,
            data,
        }
    }
}

impl Raster<u8> {
    pub fn from_image(image: &Image) -> Self {
        Self {
            width: image.width as usize,
            height: image.height as usize,
            channels: 3,
            data: image.data.clone(),
        }
    }

    pub fn from_png_unchanged(bytes: &[u8]) -> Result<Self> {
        let decoded = ::image::load_from_memory_with_format(bytes, ::image::ImageFormat::Png)
            .map_err(|e| TbError::Image(format!("cannot decode PNG: {e}")))?;
        let (width, height) = (decoded.width() as usize, decoded.height() as usize);
        let (channels, data): (usize, Vec<u8>) = match decoded {
            DynamicImage::ImageLuma8(img) => (1, img.into_raw()),
            DynamicImage::ImageLumaA8(img) => (
                4,
                img.as_raw()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .flat_map(|p| [p[0], p[0], p[0], p[1]])
                    .collect(),
            ),
            DynamicImage::ImageRgb8(img) => (
                3,
                img.as_raw()
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .flat_map(|p| [p[2], p[1], p[0]])
                    .collect(),
            ),
            DynamicImage::ImageRgba8(img) => (
                4,
                img.as_raw()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[2], p[1], p[0], p[3]])
                    .collect(),
            ),
            other => {
                let rgba = other.to_rgba16();
                let opaque = !other.color().has_alpha();
                let gray = !other.color().has_color();
                let pixels = rgba.as_raw().as_chunks::<4>().0;
                let high = |v: u16| (v >> 8) as u8;
                match (gray, opaque) {
                    (true, true) => (1, pixels.iter().map(|p| high(p[0])).collect()),
                    (false, true) => (
                        3,
                        pixels
                            .iter()
                            .flat_map(|p| [high(p[2]), high(p[1]), high(p[0])])
                            .collect(),
                    ),
                    _ => (
                        4,
                        pixels
                            .iter()
                            .flat_map(|p| [high(p[2]), high(p[1]), high(p[0]), high(p[3])])
                            .collect(),
                    ),
                }
            }
        };
        Self::new(width, height, channels, data)
    }

    pub fn to_image(&self) -> Result<Image> {
        if self.channels != 3 {
            return Err(TbError::Image(format!(
                "a BGR image needs 3 channels, the raster has {}",
                self.channels
            )));
        }
        Image::new(self.width as u32, self.height as u32, self.data.clone())
    }
}
