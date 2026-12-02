mod cls;
pub mod cv;
mod det;
mod rec;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use tb_core::{Result, TbError};
use tb_vision::{resize_bilinear, Image};

pub const DET_MODEL: &str = "PP-OCRv6_det_small.onnx";
pub const CLS_MODEL: &str = "ch_ppocr_mobile_v2.0_cls_mobile.onnx";
pub const REC_MODEL: &str = "PP-OCRv6_rec_small.onnx";
#[cfg(windows)]
pub const RUNTIME_LIBRARY: &str = "onnxruntime.dll";
#[cfg(target_os = "macos")]
pub const RUNTIME_LIBRARY: &str = "libonnxruntime.dylib";
#[cfg(all(unix, not(target_os = "macos")))]
pub const RUNTIME_LIBRARY: &str = "libonnxruntime.so";
pub const MODEL_FILES: [&str; 4] = [DET_MODEL, CLS_MODEL, REC_MODEL, RUNTIME_LIBRARY];

const TEXT_SCORE: f64 = 0.5;
const MIN_SIDE_LEN: u32 = 30;
const MAX_SIDE_LEN: u32 = 2000;
const MIN_HEIGHT: u32 = 30;
const WIDTH_HEIGHT_RATIO: u32 = 8;

struct Recognizer {
    session: Session,
    chars: Vec<String>,
}

pub struct OcrEngine {
    models_dir: PathBuf,
    det: OnceLock<Mutex<Session>>,
    cls: OnceLock<Mutex<Session>>,
    rec: OnceLock<Mutex<Recognizer>>,
}

impl std::fmt::Debug for OcrEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OcrEngine")
            .field("models_dir", &self.models_dir)
            .field("loaded_sessions", &self.loaded_sessions())
            .finish()
    }
}

fn ocr_err(e: impl std::fmt::Display) -> TbError {
    TbError::Ocr(e.to_string())
}

fn poisoned<T>(_: T) -> TbError {
    TbError::Ocr("an earlier OCR call panicked".into())
}

fn environment(models_dir: &Path) -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<ort::environment::Environment> = OnceLock::new();
    static INIT: Mutex<()> = Mutex::new(());
    let _guard = INIT.lock().map_err(poisoned)?;
    if let Some(env) = ENV.get() {
        return Ok(env);
    }
    let library = models_dir.join(RUNTIME_LIBRARY);
    let env = ort::init_from(&library)
        .map_err(|e| TbError::Ocr(format!("cannot load {}: {e}", library.display())))?
        .with_name("tatabot-ocr")
        .build()
        .map_err(ocr_err)?;
    Ok(ENV.get_or_init(|| env))
}

fn load_session(models_dir: &Path, model: &str) -> Result<Session> {
    let path = models_dir.join(model);
    let fail =
        |e: &dyn std::fmt::Display| TbError::Ocr(format!("cannot load {}: {e}", path.display()));
    let builder = Session::builder(environment(models_dir)?).map_err(|e| fail(&e))?;
    let builder = builder
        .with_optimization_level(GraphOptimizationLevel::All)
        .map_err(|e| fail(&e))?;
    let mut builder = builder
        .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])
        .map_err(|e| fail(&e))?;
    builder.commit_from_file(&path).map_err(|e| fail(&e))
}

fn lazy<T>(cell: &OnceLock<Mutex<T>>, init: impl FnOnce() -> Result<T>) -> Result<&Mutex<T>> {
    if let Some(v) = cell.get() {
        return Ok(v);
    }
    let value = init()?;
    Ok(cell.get_or_init(|| Mutex::new(value)))
}

fn run(session: &mut Session, shape: [usize; 4], data: Vec<f32>) -> Result<(Vec<usize>, Vec<f32>)> {
    let input = Tensor::from_array((shape, data)).map_err(ocr_err)?;
    let outputs = session.run(ort::inputs![input]).map_err(ocr_err)?;
    let (out_shape, values) = outputs[0].try_extract_tensor::<f32>().map_err(ocr_err)?;
    let dims = out_shape.iter().map(|&d| d as usize).collect();
    Ok((dims, values.to_vec()))
}

fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

fn py_splitlines(s: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                lines.push(std::mem::take(&mut cur));
            }
            '\n' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}'
            | '\u{2029}' => lines.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn rescale_side(img: &Image, side: u32, grow: bool) -> Image {
    let (w, h) = (f64::from(img.width), f64::from(img.height));
    let by_height = if grow {
        img.height < img.width
    } else {
        img.height > img.width
    };
    let ratio = if by_height {
        f64::from(side) / h
    } else {
        f64::from(side) / w
    };
    let rh = (((h * ratio) as i64) as f64 / 32.0).round_ties_even() as i64 * 32;
    let rw = (((w * ratio) as i64) as f64 / 32.0).round_ties_even() as i64 * 32;
    if rw <= 0 || rh <= 0 {
        return img.clone();
    }
    resize_bilinear(img, rw as u32, rh as u32)
}

fn bound_size(image: &Image) -> Image {
    let mut img = image.clone();
    if img.width.max(img.height) > MAX_SIDE_LEN {
        img = rescale_side(&img, MAX_SIDE_LEN, false);
    }
    if img.width.min(img.height) < MIN_SIDE_LEN {
        img = rescale_side(&img, MIN_SIDE_LEN, true);
    }
    img
}

fn vertical_padding(image: &Image) -> Image {
    let (w, h) = (image.width, image.height);
    let too_wide = f64::from(w) / f64::from(h) > f64::from(WIDTH_HEIGHT_RATIO);
    if h > MIN_HEIGHT && !too_wide {
        return image.clone();
    }
    let new_h = ((f64::from(w) / f64::from(WIDTH_HEIGHT_RATIO)) as u32).max(MIN_HEIGHT) * 2;
    let pad = (new_h.abs_diff(h) / 2) as usize;
    let row = w as usize * 3;
    let mut data = vec![0u8; pad * row];
    data.extend_from_slice(&image.data);
    data.extend(std::iter::repeat_n(0u8, pad * row));
    Image {
        width: w,
        height: h + 2 * pad as u32,
        data,
    }
}

fn ratio_order(images: &[Image]) -> Vec<usize> {
    let ratios: Vec<f64> = images
        .iter()
        .map(|i| f64::from(i.width) / f64::from(i.height))
        .collect();
    let mut order: Vec<usize> = (0..images.len()).collect();
    order.sort_by(|&a, &b| ratios[a].total_cmp(&ratios[b]));
    order
}

impl OcrEngine {
    pub fn new(models_dir: &Path) -> Result<Self> {
        for name in MODEL_FILES {
            let path = models_dir.join(name);
            if !path.is_file() {
                return Err(TbError::Ocr(format!(
                    "OCR model {} is missing: run `python tatabot/scripts/fetch_ocr_models.py`",
                    path.display()
                )));
            }
        }
        Ok(Self {
            models_dir: models_dir.to_path_buf(),
            det: OnceLock::new(),
            cls: OnceLock::new(),
            rec: OnceLock::new(),
        })
    }

    pub fn loaded_sessions(&self) -> usize {
        usize::from(self.det.get().is_some())
            + usize::from(self.cls.get().is_some())
            + usize::from(self.rec.get().is_some())
    }

    fn det(&self) -> Result<&Mutex<Session>> {
        lazy(&self.det, || load_session(&self.models_dir, DET_MODEL))
    }

    fn cls(&self) -> Result<&Mutex<Session>> {
        lazy(&self.cls, || load_session(&self.models_dir, CLS_MODEL))
    }

    fn rec(&self) -> Result<&Mutex<Recognizer>> {
        lazy(&self.rec, || {
            let session = load_session(&self.models_dir, REC_MODEL)?;
            let text = session
                .metadata()
                .map_err(ocr_err)?
                .custom("character")
                .ok_or_else(|| TbError::Ocr(format!("{REC_MODEL} has no character metadata")))?;
            let mut chars = vec!["blank".to_string()];
            chars.extend(py_splitlines(&text));
            chars.push(" ".to_string());
            Ok(Recognizer { session, chars })
        })
    }

    pub fn extract_text(&self, image: &Image) -> Result<String> {
        if image.width == 0 || image.height == 0 {
            return Err(TbError::InvalidInput(format!(
                "cannot OCR an empty {}x{} image",
                image.width, image.height
            )));
        }
        let lines = self.read_lines(image)?;
        Ok(py_strip(&lines.join(" ")).to_string())
    }

    fn read_lines(&self, image: &Image) -> Result<Vec<String>> {
        let img = vertical_padding(&bound_size(image));
        let Some((dw, dh)) = det::input_size(img.width, img.height) else {
            return Ok(Vec::new());
        };
        let input = det::preprocess(&img, dw, dh);
        let shape = [1, 3, dh as usize, dw as usize];
        let (out_shape, pred) = run(&mut *self.det()?.lock().map_err(poisoned)?, shape, input)?;
        let (map_h, map_w) = (out_shape[2], out_shape[3]);
        let quads = det::postprocess(&pred, map_w, map_h, img.width, img.height);
        if quads.is_empty() {
            return Ok(Vec::new());
        }
        let mut crops = Vec::with_capacity(quads.len());
        for quad in &quads {
            crops.push(
                cv::rotate_crop_image(&img, quad)
                    .ok_or_else(|| TbError::Ocr("degenerate text box".into()))?,
            );
        }
        self.classify(&mut crops)?;
        let results = self.recognize(&crops)?;
        Ok(results
            .into_iter()
            .filter(|(text, score)| !py_strip(text).is_empty() && *score >= TEXT_SCORE)
            .map(|(text, _)| text)
            .collect())
    }

    fn classify(&self, crops: &mut [Image]) -> Result<()> {
        let mut session = self.cls()?.lock().map_err(poisoned)?;
        let order = ratio_order(crops);
        for batch in order.chunks(cls::BATCH) {
            let mut input = Vec::new();
            for &i in batch {
                input.extend(cls::normalize(&crops[i]));
            }
            let shape = [batch.len(), 3, cls::HEIGHT as usize, cls::WIDTH as usize];
            let (out_shape, probs) = run(&mut session, shape, input)?;
            let labels = out_shape[1];
            for (row, &i) in batch.iter().enumerate() {
                let p = &probs[row * labels..(row + 1) * labels];
                let mut best = 0;
                for (k, &v) in p.iter().enumerate() {
                    if v > p[best] {
                        best = k;
                    }
                }
                if best == 1 && p[best] > cls::THRESH {
                    crops[i] = cls::rotate_180(&crops[i]);
                }
            }
        }
        Ok(())
    }

    fn recognize(&self, crops: &[Image]) -> Result<Vec<(String, f64)>> {
        let mut rec = self.rec()?.lock().map_err(poisoned)?;
        let Recognizer { session, chars } = &mut *rec;
        let mut results = vec![(String::new(), 0.0); crops.len()];
        let order = ratio_order(crops);
        for batch in order.chunks(rec::BATCH) {
            let mut max_ratio = f64::from(rec::WIDTH) / f64::from(rec::HEIGHT);
            for &i in batch {
                max_ratio = max_ratio.max(f64::from(crops[i].width) / f64::from(crops[i].height));
            }
            let width = (f64::from(rec::HEIGHT) * max_ratio) as usize;
            let mut input = Vec::new();
            for &i in batch {
                input.extend(rec::normalize(&crops[i], max_ratio));
            }
            let shape = [batch.len(), 3, rec::HEIGHT as usize, width];
            let (out_shape, probs) = run(session, shape, input)?;
            let (steps, classes) = (out_shape[1], out_shape[2]);
            for (row, &i) in batch.iter().enumerate() {
                let seq = &probs[row * steps * classes..(row + 1) * steps * classes];
                results[i] = rec::ctc_decode(seq, steps, classes, chars);
            }
        }
        Ok(results)
    }

    pub fn recognize_line(&self, image: &Image) -> Result<String> {
        if image.width == 0 || image.height == 0 {
            return Ok(String::new());
        }
        self.rec()?;
        let img = bound_size(image);
        match self.recognize(std::slice::from_ref(&img)) {
            Ok(results) => Ok(py_strip(&results[0].0).to_string()),
            Err(_) => Ok(String::new()),
        }
    }
}
