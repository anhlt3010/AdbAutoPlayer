use std::path::Path;

use tb_bot::OcrHandle;
use tb_core::TbError;
use tb_vision::Image;

#[test]
fn ocr_handle_is_lazy_and_reports_missing_models_on_first_use() {
    let handle = OcrHandle::new(std::env::temp_dir().join("tb-bot-no-ocr-models-here"));
    assert!(!handle.is_loaded());
    let image = Image::new(4, 4, vec![255; 48]).unwrap();
    let err = handle.extract_text(&image).unwrap_err();
    assert!(matches!(err, TbError::Ocr(_)), "{err:?}");
    assert!(!handle.is_loaded());
}

#[test]
fn ocr_handle_clones_share_one_engine() {
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tb-ocr/models");
    if !tb_ocr::MODEL_FILES.iter().all(|f| models.join(f).is_file()) {
        eprintln!("OCR models missing: run scripts/fetch_ocr_models.py");
        return;
    }
    let handle = OcrHandle::new(&models);
    let clone = handle.clone();
    assert!(!handle.is_loaded());
    let engine = clone.engine().unwrap();
    assert!(handle.is_loaded());
    assert!(std::sync::Arc::ptr_eq(&engine, &handle.engine().unwrap()));
    assert_eq!(engine.loaded_sessions(), 0);
}
