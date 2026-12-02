use std::time::Duration;

use tb_adb::{AdbScreen, Device};
use tb_core::{Point, Result, TbError};
use tb_vision::Image;

pub trait Screen: Send {
    fn capture(&mut self) -> Result<Image>;
    fn tap(&mut self, point: Point) -> Result<()>;
    fn swipe(&mut self, start: Point, end: Point, duration: Duration) -> Result<()>;
    fn key(&mut self, code: u32) -> Result<()>;

    fn start_stream(&mut self) -> bool {
        false
    }

    fn stop_stream(&mut self) {}

    fn is_streaming(&self) -> bool {
        false
    }

    fn retarget(&mut self, _package_prefixes: &[&str]) -> Result<()> {
        Ok(())
    }
}

pub trait GameApp: Send {
    fn resumed_apps(&mut self) -> Result<Vec<String>>;
    fn installed_packages(&mut self, name_filter: &str) -> Result<Vec<String>>;
    fn launch(&mut self, package: &str) -> Result<()>;
}

impl Screen for AdbScreen {
    fn capture(&mut self) -> Result<Image> {
        AdbScreen::capture(self)
    }

    fn tap(&mut self, point: Point) -> Result<()> {
        AdbScreen::tap(self, point)
    }

    fn swipe(&mut self, start: Point, end: Point, duration: Duration) -> Result<()> {
        AdbScreen::swipe(self, start, end, duration)
    }

    fn key(&mut self, code: u32) -> Result<()> {
        AdbScreen::key(self, code)
    }

    fn start_stream(&mut self) -> bool {
        self.start_streaming()
    }

    fn stop_stream(&mut self) {
        self.stop();
    }

    fn is_streaming(&self) -> bool {
        AdbScreen::is_streaming(self)
    }

    fn retarget(&mut self, package_prefixes: &[&str]) -> Result<()> {
        AdbScreen::retarget(self, package_prefixes).map(|_| ())
    }
}

const RESUMED_APPS: &str = "dumpsys activity activities | grep ResumedActivity | \
                            cut -d \"{\" -f2 | cut -d ' ' -f3 | cut -d \"/\" -f1";
const NO_ACTIVITIES: &str = "No activities found to run";

fn shell_text(device: &Device, cmd: &str) -> Result<String> {
    Ok(String::from_utf8_lossy(&device.shell(cmd)?).into_owned())
}

impl GameApp for Device {
    fn resumed_apps(&mut self) -> Result<Vec<String>> {
        let output = shell_text(self, RESUMED_APPS)?;
        let mut apps: Vec<String> = Vec::new();
        for line in output.lines() {
            let app = line.trim();
            if !app.is_empty() && !apps.iter().any(|a| a == app) {
                apps.push(app.to_string());
            }
        }
        Ok(apps)
    }

    fn installed_packages(&mut self, name_filter: &str) -> Result<Vec<String>> {
        let output = shell_text(self, &format!("pm list packages {name_filter}"))?;
        Ok(output
            .lines()
            .map(|line| line.trim())
            .map(|line| line.strip_prefix("package:").unwrap_or(line))
            .filter(|package| package.contains(name_filter))
            .map(str::to_string)
            .collect())
    }

    fn launch(&mut self, package: &str) -> Result<()> {
        let output = shell_text(
            self,
            &format!("monkey -p {package} -c android.intent.category.LAUNCHER 1"),
        )?;
        if output.contains(NO_ACTIVITIES) {
            tracing::debug!("start_game: {}", output.trim());
            return Err(TbError::GameStart("Game cannot be started".into()));
        }
        Ok(())
    }
}
