use std::time::Duration;

use tb_core::{Point, Result};

use crate::device::Device;

fn input_command(display: Option<u32>, args: &[String]) -> String {
    let mut parts = vec!["input".to_string()];
    if let Some(id) = display {
        parts.push("-d".into());
        parts.push(id.to_string());
    }
    parts.extend(args.iter().cloned());
    parts.join(" ")
}

impl Device {
    pub fn tap(&self, point: Point) -> Result<()> {
        let args = ["tap".to_string(), point.x.to_string(), point.y.to_string()];
        self.shell_raw(&input_command(self.input_display(), &args))
            .map(drop)
    }

    pub fn swipe(&self, start: Point, end: Point, duration: Duration) -> Result<()> {
        let args = [
            "swipe".to_string(),
            start.x.to_string(),
            start.y.to_string(),
            end.x.to_string(),
            end.y.to_string(),
            duration.as_millis().to_string(),
        ];
        self.shell_raw(&input_command(self.input_display(), &args))
            .map(drop)
    }

    pub fn key(&self, code: u32) -> Result<()> {
        let args = ["keyevent".to_string(), code.to_string()];
        self.shell_raw(&input_command(self.input_display(), &args))
            .map(drop)
    }
}
