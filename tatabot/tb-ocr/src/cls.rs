use tb_vision::Image;

pub const BATCH: usize = 6;
pub const HEIGHT: u32 = 48;
pub const WIDTH: u32 = 192;
pub const THRESH: f32 = 0.9;

pub fn normalize(image: &Image) -> Vec<f32> {
    let ratio = f64::from(image.width) / f64::from(image.height);
    let wanted = (f64::from(HEIGHT) * ratio).ceil();
    let resized_w = if wanted > f64::from(WIDTH) {
        WIDTH
    } else {
        wanted as u32
    };
    crate::rec::normalize_padded(image, resized_w, HEIGHT, WIDTH)
}

pub fn rotate_180(image: &Image) -> Image {
    let mut data = Vec::with_capacity(image.data.len());
    for px in image.data.as_chunks::<3>().0.iter().rev() {
        data.extend_from_slice(px);
    }
    Image {
        width: image.width,
        height: image.height,
        data,
    }
}
