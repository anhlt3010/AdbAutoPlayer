//! Gate of milestone 0: the Rust OCR reads exactly what the Python bot's
//! `RapidOCRBackend().extract_text` read on every golden crop (`golden/data/ocr.json`).

use std::path::{Path, PathBuf};

use serde::Deserialize;
use tb_core::TbError;
use tb_ocr::OcrEngine;
use tb_vision::Image;

#[derive(Debug, Deserialize)]
struct Case {
    id: String,
    crop_png: String,
    text: String,
}

fn tatabot_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The model folder; panics with the fix when the models were not fetched.
fn models_dir() -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("models");
    for name in tb_ocr::MODEL_FILES {
        assert!(
            dir.join(name).is_file(),
            "OCR model {} is missing: run `python tatabot/scripts/fetch_ocr_models.py` \
             from the repo root (models are not committed to git)",
            dir.join(name).display()
        );
    }
    dir
}

fn cases() -> Vec<Case> {
    let path = tatabot_dir().join("golden/data/ocr.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn load(rel: &str) -> Image {
    let path = tatabot_dir().join("golden/data").join(rel);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    Image::from_png(&bytes).unwrap()
}

#[test]
fn every_crop_matches_exactly() {
    let engine = OcrEngine::new(&models_dir()).unwrap();
    let cases = cases();
    assert_eq!(cases.len(), 19, "golden OCR cases");
    let mut failures = Vec::new();
    for case in &cases {
        let got = engine.extract_text(&load(&case.crop_png)).unwrap();
        if got != case.text {
            failures.push(format!(
                "{}: rust {got:?} != python {:?}",
                case.id, case.text
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{}/{} crops differ:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

#[test]
fn engine_loads_lazily() {
    let engine = OcrEngine::new(&models_dir()).unwrap();
    assert_eq!(
        engine.loaded_sessions(),
        0,
        "no session before the first call"
    );
    let image = load("crops/stage_label__prep_screen_cleared.png");
    assert_eq!(engine.extract_text(&image).unwrap(), "15-50");
    assert_eq!(
        engine.loaded_sessions(),
        3,
        "det, cls and rec after extract_text"
    );
}

#[test]
fn recognize_line_loads_only_the_recognizer() {
    let engine = OcrEngine::new(&models_dir()).unwrap();
    let image = load("crops/stage_label__prep_screen_cleared.png");
    let text = engine.recognize_line(&image).unwrap();
    assert_eq!(engine.loaded_sessions(), 1, "rec only");
    assert_eq!(text, "15-50");
}

#[test]
fn missing_models_dir_is_an_error() {
    let err = OcrEngine::new(Path::new("does/not/exist")).unwrap_err();
    assert!(err.to_string().contains("fetch_ocr_models.py"), "{err}");
}

#[test]
fn engine_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<OcrEngine>();
}

#[test]
fn empty_images_are_rejected_without_poisoning_the_engine() {
    let engine = OcrEngine::new(&models_dir()).unwrap();
    for (w, h) in [(0, 40), (40, 0), (0, 0)] {
        let empty = Image {
            width: w,
            height: h,
            data: Vec::new(),
        };
        let err = engine.extract_text(&empty).unwrap_err();
        assert!(matches!(err, TbError::InvalidInput(_)), "{w}x{h}: {err}");
        assert_eq!(engine.recognize_line(&empty).unwrap(), "", "{w}x{h}");
    }
    let image = load("crops/stage_label__prep_screen_cleared.png");
    assert_eq!(engine.recognize_line(&image).unwrap(), "15-50");
    assert_eq!(engine.extract_text(&image).unwrap(), "15-50");
}
