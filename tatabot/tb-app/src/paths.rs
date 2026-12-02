use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

pub const CONFIG_DIR_NAME: &str = "config";
pub const TEMPLATES_DIR_NAME: &str = "templates";
pub const MODELS_DIR_NAME: &str = "models";
pub const DATA_DIR_NAME: &str = "data";
pub const ADB_BIN_DIR_NAME: &str = "binaries";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimePaths {
    pub app_dir: PathBuf,
    pub config_dir: PathBuf,
    pub templates_dir: PathBuf,
    pub models_dir: PathBuf,
    pub data_dir: PathBuf,
    pub adb_bin_dir: PathBuf,
}

impl RuntimePaths {
    pub fn from_app_dir(app_dir: impl Into<PathBuf>) -> Self {
        let app_dir = app_dir.into();
        Self {
            config_dir: app_dir.join(CONFIG_DIR_NAME),
            templates_dir: app_dir.join(TEMPLATES_DIR_NAME),
            models_dir: app_dir.join(MODELS_DIR_NAME),
            data_dir: app_dir.join(DATA_DIR_NAME),
            adb_bin_dir: app_dir.join(ADB_BIN_DIR_NAME),
            app_dir,
        }
    }

    pub fn from_current_exe() -> io::Result<Self> {
        let exe = std::env::current_exe()?;
        let dir = exe.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} has no parent directory", exe.display()),
            )
        })?;
        Ok(Self::from_app_dir(dir))
    }

    pub fn with_config_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.config_dir = dir.into();
        self
    }

    pub fn with_resource_dir(mut self, dir: impl AsRef<Path>) -> Self {
        let dir = dir.as_ref();
        self.templates_dir = dir.join(TEMPLATES_DIR_NAME);
        self.models_dir = dir.join(MODELS_DIR_NAME);
        self.data_dir = dir.join(DATA_DIR_NAME);
        self.adb_bin_dir = dir.join(ADB_BIN_DIR_NAME);
        self
    }

    pub fn with_templates_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.templates_dir = dir.into();
        self
    }

    pub fn with_models_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.models_dir = dir.into();
        self
    }

    pub fn with_data_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.data_dir = dir.into();
        self
    }

    pub fn with_adb_bin_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.adb_bin_dir = dir.into();
        self
    }

    pub fn profile_dir(&self, profile: u32) -> PathBuf {
        self.config_dir.join(profile.to_string())
    }

    pub fn worker_args(&self) -> Vec<OsString> {
        [
            ("--config-dir", &self.config_dir),
            ("--templates-dir", &self.templates_dir),
            ("--models-dir", &self.models_dir),
            ("--data-dir", &self.data_dir),
            ("--adb-bin-dir", &self.adb_bin_dir),
        ]
        .into_iter()
        .flat_map(|(flag, dir)| [OsString::from(flag), dir.as_os_str().to_os_string()])
        .collect()
    }
}
