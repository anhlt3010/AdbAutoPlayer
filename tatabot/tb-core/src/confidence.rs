use crate::error::{Result, TbError};

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Confidence(pub f32);

impl Confidence {
    pub fn new(value: f32) -> Result<Self> {
        if (0.0..=1.0).contains(&value) {
            Ok(Self(value))
        } else {
            Err(TbError::InvalidInput(format!(
                "confidence must be between 0.0 and 1.0, got {value}"
            )))
        }
    }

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
        Ok(Self((percent / 100.0) as f32))
    }

    pub const fn value(self) -> f32 {
        self.0
    }
}
