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
}

pub type Result<T> = std::result::Result<T, TbError>;
