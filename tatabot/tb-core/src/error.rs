#[derive(Debug, thiserror::Error)]
pub enum TbError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("image error: {0}")]
    Image(String),
    #[error("ocr error: {0}")]
    Ocr(String),
    #[error(
        "template must be smaller than the base image: base {base_width}x{base_height}, \
         template {template_width}x{template_height}"
    )]
    TemplateTooLarge {
        base_width: u32,
        base_height: u32,
        template_width: u32,
        template_height: u32,
    },
    #[error("adb error: {0}")]
    Adb(String),
    #[error("device streaming is not supported: {0}")]
    StreamingNotSupported(String),
    #[error(
        "capture is {width}x{height}, expected {expected_width}x{expected_height} \
         or the same aspect ratio"
    )]
    Resolution {
        width: u32,
        height: u32,
        expected_width: u32,
        expected_height: u32,
    },
    #[error("{0}")]
    Timeout(String),
    #[error("task was cancelled")]
    Cancelled,
    #[error("{0}")]
    GameNotRunning(String),
    #[error("{0}")]
    GameStart(String),
}

pub type Result<T> = std::result::Result<T, TbError>;
