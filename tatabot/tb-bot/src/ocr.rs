use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tb_core::Result;
use tb_ocr::OcrEngine;
use tb_vision::Image;

#[derive(Debug, Clone)]
pub struct OcrHandle {
    models_dir: Arc<PathBuf>,
    engine: Arc<Mutex<Option<Arc<OcrEngine>>>>,
}

impl OcrHandle {
    pub fn new(models_dir: impl Into<PathBuf>) -> Self {
        Self {
            models_dir: Arc::new(models_dir.into()),
            engine: Arc::new(Mutex::new(None)),
        }
    }

    pub fn models_dir(&self) -> &Path {
        &self.models_dir
    }

    pub fn is_loaded(&self) -> bool {
        self.engine
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    pub fn engine(&self) -> Result<Arc<OcrEngine>> {
        let mut slot = self.engine.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(engine) = slot.as_ref() {
            return Ok(Arc::clone(engine));
        }
        let engine = Arc::new(OcrEngine::new(&self.models_dir)?);
        *slot = Some(Arc::clone(&engine));
        Ok(engine)
    }

    pub fn extract_text(&self, image: &Image) -> Result<String> {
        self.engine()?.extract_text(image)
    }

    pub fn recognize_line(&self, image: &Image) -> Result<String> {
        self.engine()?.recognize_line(image)
    }
}
