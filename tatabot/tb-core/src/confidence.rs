//! Match confidence on the 0-1 scale of the Python `ConfidenceValue`.

use crate::error::{Result, TbError};

/// A confidence (or threshold) between 0.0 and 1.0, as `ConfidenceValue.cv2_format`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Confidence(pub f32);

impl Confidence {
    /// Checks that `value` lies in `0.0..=1.0`.
    ///
    /// # Errors
    ///
    /// [`TbError::InvalidInput`] when out of range or NaN.
    pub fn new(value: f32) -> Result<Self> {
        if (0.0..=1.0).contains(&value) {
            Ok(Self(value))
        } else {
            Err(TbError::InvalidInput(format!(
                "confidence must be between 0.0 and 1.0, got {value}"
            )))
        }
    }

    /// Parses a percentage string such as `"90%"` (surrounding blanks allowed),
    /// as `ConfidenceValue("90%")`.
    ///
    /// # Errors
    ///
    /// [`TbError::InvalidInput`] when the `%` is missing, the number does not parse or
    /// it is outside 0-100.
    pub fn from_percent(text: &str) -> Result<Self> {
        let number = text
            .trim()
            .strip_suffix('%')
            .ok_or_else(|| TbError::InvalidInput(format!("not a percentage: {text:?}")))?
            .trim();
        let percent: f64 = number
            .parse()
            .map_err(|_| TbError::InvalidInput(format!("invalid percentage format: {text:?}")))?;
        if !(0.0..=100.0).contains(&percent) {
            return Err(TbError::InvalidInput(format!(
                "percentage must be between 0% and 100%, got {text:?}"
            )));
        }
        // Divide in f64 as Python does, then narrow.
        Ok(Self((percent / 100.0) as f32))
    }

    /// The value on the 0-1 scale.
    pub const fn value(self) -> f32 {
        self.0
    }
}
