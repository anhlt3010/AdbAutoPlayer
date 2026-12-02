pub mod deployer;
pub mod gameinfo;
pub mod luabc;
pub mod luastate;
pub mod mapping;
pub mod memory;
pub mod patcher;

use std::fmt;

use tracing::{debug, info, warn};

pub use deployer::{cell_for, cell_for_layout, QuickDeployOutcome, QuickDeployer, QuickLayout};
pub use gameinfo::{GameVersion, VERIFIED_VERSIONS};
pub use mapping::TatariMap;
pub use memory::{DeviceMemory, PACKAGE};

pub trait RootShell {
    fn shell(&self, cmd: &str) -> tb_core::Result<Vec<u8>>;
}

impl<T: RootShell + ?Sized> RootShell for &T {
    fn shell(&self, cmd: &str) -> tb_core::Result<Vec<u8>> {
        (**self).shell(cmd)
    }
}

impl RootShell for tb_adb::Device {
    fn shell(&self, cmd: &str) -> tb_core::Result<Vec<u8>> {
        tb_adb::Device::shell(self, cmd)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickDeployError {
    General(String),
    GameNotRunning(String),
    RootUnavailable(String),
    UnsupportedBuild(String),
    UnsupportedLayout(String),
    UnknownTatari(String),
    CellOutsideField(String),
    Interaction(String),
    Device(String),
    Internal(String),
}

impl QuickDeployError {
    pub fn message(&self) -> &str {
        match self {
            Self::General(m)
            | Self::GameNotRunning(m)
            | Self::RootUnavailable(m)
            | Self::UnsupportedBuild(m)
            | Self::UnsupportedLayout(m)
            | Self::UnknownTatari(m)
            | Self::CellOutsideField(m)
            | Self::Interaction(m)
            | Self::Device(m)
            | Self::Internal(m) => m,
        }
    }

    pub fn python_class(&self) -> &'static str {
        match self {
            Self::General(_) => "QuickDeployError",
            Self::GameNotRunning(_) => "GameNotRunning",
            Self::RootUnavailable(_) => "RootUnavailable",
            Self::UnsupportedBuild(_) => "UnsupportedBuild",
            Self::UnsupportedLayout(_) => "UnsupportedLayout",
            Self::UnknownTatari(_) => "UnknownTatari",
            Self::CellOutsideField(_) => "ValueError",
            Self::Interaction(_) => "Interaction",
            Self::Device(_) => "AdbError",
            Self::Internal(_) => "Internal",
        }
    }

    pub fn is_fallback(&self) -> bool {
        matches!(
            self,
            Self::General(_)
                | Self::GameNotRunning(_)
                | Self::RootUnavailable(_)
                | Self::UnsupportedBuild(_)
                | Self::UnsupportedLayout(_)
                | Self::UnknownTatari(_)
        )
    }

    pub fn repr(&self) -> String {
        format!("{}({})", self.python_class(), py_repr_str(self.message()))
    }
}

impl fmt::Display for QuickDeployError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for QuickDeployError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyClass {
    RuntimeError,
    ValueError,
    KeyError,
    StructError,
    IndexError,
    TypeError,
    OsError,
    StopIteration,
}

impl PyClass {
    pub fn name(self) -> &'static str {
        match self {
            Self::RuntimeError => "RuntimeError",
            Self::ValueError => "ValueError",
            Self::KeyError => "KeyError",
            Self::StructError => "error",
            Self::IndexError => "IndexError",
            Self::TypeError => "TypeError",
            Self::OsError => "OSError",
            Self::StopIteration => "StopIteration",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    Quick(QuickDeployError),
    Unexpected { class: PyClass, arg: String },
    Device(String),
}

impl Fault {
    pub fn runtime(message: impl AsRef<str>) -> Self {
        Self::unexpected(PyClass::RuntimeError, message)
    }

    pub fn value(message: impl AsRef<str>) -> Self {
        Self::unexpected(PyClass::ValueError, message)
    }

    pub fn structure(message: impl AsRef<str>) -> Self {
        Self::unexpected(PyClass::StructError, message)
    }

    pub fn key(key: impl AsRef<str>) -> Self {
        Self::unexpected(PyClass::KeyError, key)
    }

    pub fn type_error(message: impl AsRef<str>) -> Self {
        Self::unexpected(PyClass::TypeError, message)
    }

    pub fn unexpected(class: PyClass, message: impl AsRef<str>) -> Self {
        Self::Unexpected {
            class,
            arg: py_repr_str(message.as_ref()),
        }
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::Quick(QuickDeployError::UnsupportedBuild(message.into()))
    }

    pub fn is_class(&self, classes: &[PyClass]) -> bool {
        matches!(self, Self::Unexpected { class, .. } if classes.contains(class))
    }

    pub fn is_unsupported(&self) -> bool {
        matches!(self, Self::Quick(QuickDeployError::UnsupportedBuild(_)))
    }

    pub fn repr(&self) -> String {
        match self {
            Self::Quick(error) => error.repr(),
            Self::Unexpected { class, arg } => format!("{}({arg})", class.name()),
            Self::Device(message) => format!("AdbError({})", py_repr_str(message)),
        }
    }

    pub fn into_error(self) -> QuickDeployError {
        match self {
            Self::Quick(error) => error,
            Self::Device(message) => QuickDeployError::Device(message),
            other => QuickDeployError::Internal(other.repr()),
        }
    }
}

impl From<QuickDeployError> for Fault {
    fn from(error: QuickDeployError) -> Self {
        Self::Quick(error)
    }
}

pub(crate) const READ_ERRORS: [PyClass; 2] = [PyClass::RuntimeError, PyClass::ValueError];

pub fn py_repr_str(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

pub fn py_repr_float(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    let magnitude = value.abs();
    if magnitude != 0.0 && !(1e-4..1e16).contains(&magnitude) {
        let text = format!("{value:e}");
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let (sign, digits) = match exponent.strip_prefix('-') {
            Some(rest) => ('-', rest),
            None => ('+', exponent),
        };
        return format!("{mantissa}e{sign}{digits:0>2}");
    }
    let text = format!("{value}");
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

const ROOT_GUIDE: &str = "Bot xếp bằng kéo thả (chậm hơn). Cách bật: bật root của giả lập, mở \
KernelSU > Superuser > Shell (com.android.shell) và bật công tắc Superuser, rồi kiểm tra adb \
shell \"su -c id\" ra uid=0(root). Hướng dẫn có ảnh: mục 'Xếp đội hình nhanh' trên trang chủ \
CocAutoPlayer.";

#[derive(Debug, Clone, Default)]
pub struct FallbackNotices {
    unsupported_told: bool,
    root_told: bool,
}

impl FallbackNotices {
    pub fn report(&mut self, error: &QuickDeployError) -> bool {
        match error {
            QuickDeployError::UnsupportedBuild(_) => {
                let message = format!(
                    "Quick deploy không dùng được: {error}. Bot xếp đội hình bằng kéo thả; hãy \
                     cập nhật AdbAutoPlayer khi có bản hỗ trợ phiên bản game mới."
                );
                if self.unsupported_told {
                    debug!("{message}");
                } else {
                    info!("{message}");
                }
                self.unsupported_told = true;
                true
            }
            QuickDeployError::RootUnavailable(_) => {
                let message = format!(
                    "Xếp đội hình nhanh cần root nhưng adb shell chưa có quyền root ({error}). \
                     {ROOT_GUIDE}"
                );
                if self.root_told {
                    debug!("{message}");
                } else {
                    warn!("{message}");
                }
                self.root_told = true;
                true
            }
            other if other.is_fallback() => {
                warn!("Quick deploy is not available ({other}), deploying by drag and drop.");
                true
            }
            _ => false,
        }
    }

    pub fn report_unverified(&mut self) {
        warn!("Quick deploy could not be confirmed by the counter, deploying by drag and drop.");
    }
}
