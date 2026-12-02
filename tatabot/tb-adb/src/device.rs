use std::collections::HashMap;

use tb_core::{Result, TbError};

use crate::client::{AdbClient, Connection};

const SECURITY_EXCEPTION: &str = "java.lang.SecurityException";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DisplayTarget {
    pub physical_id: u64,
    pub logical_id: u32,
}

#[derive(Debug, Clone)]
pub struct Device {
    client: AdbClient,
    serial: String,
    input_display: Option<u32>,
}

impl Device {
    pub(crate) fn new(client: AdbClient, serial: &str) -> Self {
        Self {
            client,
            serial: serial.to_string(),
            input_display: None,
        }
    }

    pub fn serial(&self) -> &str {
        &self.serial
    }

    pub fn with_input_display(mut self, logical_id: Option<u32>) -> Self {
        self.input_display = logical_id;
        self
    }

    pub fn input_display(&self) -> Option<u32> {
        self.input_display
    }

    pub fn shell(&self, cmd: &str) -> Result<Vec<u8>> {
        let output = self.shell_raw(cmd)?;
        if contains(&output, SECURITY_EXCEPTION.as_bytes()) {
            return Err(TbError::Adb(SECURITY_EXCEPTION.to_string()));
        }
        Ok(output)
    }

    pub fn exec_out(&self, cmd: &str) -> Result<Vec<u8>> {
        self.client
            .open_service(&self.serial, &format!("exec:{cmd}"))?
            .read_to_end()
    }

    pub fn su(&self, cmd: &str) -> Result<Vec<u8>> {
        self.shell(&format!("su -c \"{cmd}\""))
    }

    pub fn display_size(&self) -> Result<(u32, u32)> {
        let output = String::from_utf8_lossy(&self.shell("wm size")?).into_owned();
        parse_wm_size(&output).ok_or_else(|| {
            TbError::Adb(format!(
                "Unable to determine screen resolution: {}",
                output.trim()
            ))
        })
    }

    pub fn resolve_display_target(
        &self,
        package_prefixes: &[&str],
    ) -> Result<Option<DisplayTarget>> {
        let displays = String::from_utf8_lossy(&self.shell("dumpsys display")?).into_owned();
        if count_viewports(&displays) <= 1 || package_prefixes.is_empty() {
            return Ok(None);
        }
        let windows = String::from_utf8_lossy(&self.shell("dumpsys window displays")?).into_owned();
        let target = parse_display_target(&displays, &windows, package_prefixes);
        if let Some(t) = target {
            tracing::debug!(
                "Multiple displays detected, targeting display {} (physical id {}) for \
                 screenshots and input",
                t.logical_id,
                t.physical_id
            );
        }
        Ok(target)
    }

    pub(crate) fn shell_raw(&self, cmd: &str) -> Result<Vec<u8>> {
        self.open_shell(cmd)?.read_to_end()
    }

    pub(crate) fn open_shell(&self, cmd: &str) -> Result<Connection> {
        self.client
            .open_service(&self.serial, &format!("shell:{cmd}"))
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub(crate) fn parse_wm_size(output: &str) -> Option<(u32, u32)> {
    let mut physical = None;
    let mut overridden = None;
    for line in output.lines() {
        if let Some((_, size)) = line.split_once("Override size:") {
            overridden = Some(size.trim().to_string());
        } else if let Some((_, size)) = line.split_once("Physical size:") {
            physical = Some(size.trim().to_string());
        }
    }
    let size = overridden.or(physical)?;
    let (w, h) = size.split_once('x')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

fn viewports(displays: &str) -> Vec<(String, String)> {
    const DISPLAY_ID: &str = "displayId=";
    const UNIQUE_ID: &str = ", uniqueId='local:";
    let mut found = Vec::new();
    let mut rest = displays;
    while let Some(at) = rest.find(DISPLAY_ID) {
        rest = &rest[at + DISPLAY_ID.len()..];
        let wm_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        if wm_len == 0 {
            continue;
        }
        let Some(after) = rest[wm_len..].strip_prefix(UNIQUE_ID) else {
            continue;
        };
        let phys_len = after.bytes().take_while(u8::is_ascii_digit).count();
        if phys_len == 0 || !after[phys_len..].starts_with('\'') {
            continue;
        }
        found.push((rest[..wm_len].to_string(), after[..phys_len].to_string()));
    }
    found
}

fn count_viewports(displays: &str) -> usize {
    viewports(displays).len()
}

fn window_display_id(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("Display:")?;
    let rest = rest.trim_start().strip_prefix("mDisplayId=")?;
    let len = rest.bytes().take_while(u8::is_ascii_digit).count();
    (len > 0).then(|| &rest[..len])
}

pub fn parse_display_target(
    dumpsys_display: &str,
    dumpsys_window_displays: &str,
    package_prefixes: &[&str],
) -> Option<DisplayTarget> {
    let found = viewports(dumpsys_display);
    if found.len() <= 1 || package_prefixes.is_empty() {
        return None;
    }
    let wm_to_physical: HashMap<String, String> = found.into_iter().collect();
    let mut current: Option<&str> = None;
    for line in dumpsys_window_displays.lines() {
        if let Some(id) = window_display_id(line) {
            current = Some(id);
            continue;
        }
        let Some(wm_id) = current else { continue };
        if line.contains("visible=true") && package_prefixes.iter().any(|p| line.contains(p)) {
            if let Some(physical) = wm_to_physical.get(wm_id) {
                if let (Ok(physical_id), Ok(logical_id)) = (physical.parse(), wm_id.parse()) {
                    return Some(DisplayTarget {
                        physical_id,
                        logical_id,
                    });
                }
            }
        }
    }
    None
}
