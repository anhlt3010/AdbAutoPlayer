//! Text angle classifier of rapidocr (`ch_ppocr_cls`, PP-OCRv4 shape `3x48x192`,
//! batches of 6, label `180` with score above 0.9 turns the crop by 180 degrees).

use tb_vision::Image;

/// `Cls.cls_batch_num`.
pub const BATCH: usize = 6;
/// Input height.
pub const HEIGHT: u32 = 48;
/// Input width (crops are padded with zeros up to it).
pub const WIDTH: u32 = 192;
/// `Cls.cls_thresh`.
pub const THRESH: f32 = 0.9;

/// `TextClassifier.resize_norm_img`: `HEIGHT x WIDTH` CHW tensor of one crop.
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

/// Rotates a BGR image by 180 degrees (`cv2.rotate(img, cv2.ROTATE_180)`).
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
