//! The error type shared by all Tatabot crates.

/// Errors of Tatabot.
#[derive(Debug, thiserror::Error)]
pub enum TbError {
    /// An argument is outside its valid range or malformed.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// An image could not be decoded or has an unsupported layout.
    #[error("image error: {0}")]
    Image(String),
    /// The OCR engine could not load its models or run inference.
    #[error("ocr error: {0}")]
    Ocr(String),
    /// A template is larger than the image it is searched in.
    #[error(
        "template must be smaller than the base image: base {base_width}x{base_height}, \
         template {template_width}x{template_height}"
    )]
    TemplateTooLarge {
        /// Width of the searched image.
        base_width: u32,
        /// Height of the searched image.
        base_height: u32,
        /// Width of the template.
        template_width: u32,
        /// Height of the template.
        template_height: u32,
    },
}

/// Result with [`TbError`].
pub type Result<T> = std::result::Result<T, TbError>;
