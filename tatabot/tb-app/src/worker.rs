use std::io::{self, BufRead};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;
use std::thread;

use tb_adb::{AdbClient, AdbConfig, AdbScreen, AdbScreenOptions, Device, DeviceInfo};
use tb_bot::{
    run_auto_battle, run_auto_rally, with_quick_deploy, CancelToken, Deployer, EventSink, Session,
    TatariApi, Templates, GAME_PACKAGE,
};
use tb_core::{Result, TbError};
use tb_settings::{
    AdbSettings, CocSettings, DeviceSettings, ProfileSettings, ProfileStore, ADB_FILE, COC_FILE,
};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::Layer;

use crate::paths::RuntimePaths;
use crate::protocol::{
    home_dir, is_stop_command, sanitize_path, JsonLayer, LineOutput, WorkerMessage,
};

pub const TASKS: [&str; 2] = ["auto_battle", "auto_rally"];
pub const STOPPED: &str = "stopped";
pub const COMMON_DEVICE_IDS: [&str; 5] = [
    "127.0.0.1:5555",
    "127.0.0.1:5556",
    "emulator-5554",
    "127.0.0.1:5557",
    "127.0.0.1:7555",
];
const LOG_TARGETS: [&str; 9] = [
    "tb_core",
    "tb_vision",
    "tb_ocr",
    "tb_adb",
    "tb_settings",
    "tb_bot",
    "tb_update",
    "tb_app",
    "tatabot",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerArgs {
    pub profile: u32,
    pub task: String,
    pub paths: RuntimePaths,
}

pub(crate) struct TaskContext {
    pub(crate) profile: u32,
    pub(crate) paths: RuntimePaths,
    pub(crate) settings: ProfileSettings,
    pub(crate) adb_error: Option<String>,
    pub(crate) cancel: CancelToken,
    pub(crate) events: EventSink,
    #[cfg_attr(not(feature = "selftest"), allow(dead_code))]
    pub(crate) output: LineOutput,
}

fn install_logging(output: LineOutput) {
    let filter = Targets::new()
        .with_default(LevelFilter::WARN)
        .with_targets(LOG_TARGETS.map(|t| (t, LevelFilter::DEBUG)));
    let layer = JsonLayer::new(output, home_dir()).with_filter(filter);
    let _ = tracing::subscriber::set_global_default(tracing_subscriber::registry().with(layer));
}

fn watch_stdin(cancel: CancelToken) {
    thread::spawn(move || {
        let stdin = io::stdin();
        let mut line = String::new();
        loop {
            line.clear();
            match stdin.lock().read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if is_stop_command(&line) => break,
                Ok(_) => {}
            }
        }
        cancel.cancel();
    });
}

fn load_part<T: Default>(
    dir: &Path,
    file: &str,
    parse: impl Fn(&str) -> std::result::Result<T, tb_settings::SettingsError>,
) -> (T, Option<String>) {
    let path = dir.join(file);
    let parsed = std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|text| parse(&text).map_err(|e| e.to_string()));
    match parsed {
        Ok(value) => (value, None),
        Err(error) => {
            tracing::warn!("Error reading Settings ({file}): {error} - using default");
            (T::default(), Some(error))
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadedSettings {
    pub settings: ProfileSettings,
    pub adb_error: Option<String>,
}

pub fn load_settings(config_dir: &Path, profile: u32) -> LoadedSettings {
    let store = ProfileStore::new(config_dir);
    match store.load(profile) {
        Ok(settings) => LoadedSettings {
            settings,
            adb_error: None,
        },
        Err(_) => {
            let dir = config_dir.join(profile.to_string());
            let (coc, _) = load_part(&dir, COC_FILE, CocSettings::from_toml_str);
            let (adb, adb_error) = load_part(&dir, ADB_FILE, AdbSettings::from_toml_str);
            LoadedSettings {
                settings: ProfileSettings { coc, adb },
                adb_error,
            }
        }
    }
}

pub fn default_device_id() -> String {
    DeviceSettings::default().id
}

pub fn fallback_allowed(adb: &AdbSettings) -> bool {
    let id = adb.device.id.trim();
    adb.advanced.auto_resolve_device && (id.is_empty() || id == default_device_id())
}

fn online_list(devices: &[DeviceInfo]) -> String {
    let online: Vec<&str> = devices
        .iter()
        .filter(|d| d.state == "device")
        .map(|d| d.serial.as_str())
        .collect();
    if online.is_empty() {
        "None".to_string()
    } else {
        online.join(", ")
    }
}

pub fn choose_serial(adb: &AdbSettings, devices: &[DeviceInfo]) -> Result<String> {
    let online = |serial: &str| {
        devices
            .iter()
            .any(|d| d.serial == serial && d.state == "device")
    };
    let id = adb.device.id.trim();
    if !id.is_empty() && online(id) {
        return Ok(id.to_string());
    }
    if !fallback_allowed(adb) {
        return Err(TbError::Adb(format!(
            "Device '{id}' not found.
Online devices: {}. This profile only uses its configured Device ID; start that emulator or change the Device ID in the ADB Settings.",
            online_list(devices)
        )));
    }
    let online_devices: Vec<&DeviceInfo> = devices.iter().filter(|d| d.state == "device").collect();
    let fallback = match online_devices.as_slice() {
        [only] => Some(only.serial.clone()),
        _ => COMMON_DEVICE_IDS
            .iter()
            .find(|c| **c != id && online(c))
            .map(|c| (*c).to_string()),
    };
    match fallback {
        Some(serial) => {
            tracing::warn!("Device '{id}' not found, using device '{serial}' instead.");
            Ok(serial)
        }
        None => Err(TbError::Adb(format!(
            "Unable to resolve ADB device. Device ID '{id}' not found. Make sure the device is connected, ADB is enabled and check the `Show Debug info` button."
        ))),
    }
}

pub fn check_adb_settings(adb_error: Option<&str>) -> Result<()> {
    match adb_error {
        Some(error) => Err(TbError::Adb(format!(
            "ADB settings of this profile cannot be read ({error}); not choosing a device. Fix the ADB Settings of this profile."
        ))),
        None => Ok(()),
    }
}

fn connect_device(paths: &RuntimePaths, adb: &AdbSettings) -> Result<Device> {
    let mut config = AdbConfig::from_host_port(&adb.advanced.adb_host, adb.advanced.adb_port);
    config.bin_dir = paths.adb_bin_dir.clone();
    let client = AdbClient::connect_with(config)?;
    if !adb.device.id.trim().is_empty() {
        if let Err(e) = client.connect_device(adb.device.id.trim()) {
            tracing::debug!("adb connect {}: {e}", adb.device.id);
        }
    }
    let mut devices = client.devices()?;
    let mut chosen = choose_serial(adb, &devices);
    if chosen.is_err() && fallback_allowed(adb) {
        tracing::debug!(
            "Device '{}' not found. Attempting to resolve using common device IDs...",
            adb.device.id
        );
        for id in COMMON_DEVICE_IDS.iter().filter(|c| **c != adb.device.id) {
            let _ = client.connect_device(id);
        }
        devices = client.devices()?;
        chosen = choose_serial(adb, &devices);
    }
    if chosen.is_err() && devices.is_empty() {
        tracing::warn!("No devices found");
    }
    let serial = chosen?;
    tracing::debug!("Connected to Device: {serial}");
    Ok(client.device(&serial))
}

#[derive(Debug, Clone, Copy)]
enum DeviceTask {
    AutoBattle,
    AutoRally,
}

fn run_device_task(ctx: TaskContext, task: DeviceTask) -> Result<()> {
    check_adb_settings(ctx.adb_error.as_deref())?;
    let device = connect_device(&ctx.paths, &ctx.settings.adb)?;
    let display = device.resolve_display_target(&[GAME_PACKAGE])?;
    let screen = AdbScreen::new(
        device.clone(),
        AdbScreenOptions {
            display,
            ..AdbScreenOptions::default()
        },
    );
    let templates = Templates::load(&ctx.paths.templates_dir)?;
    let profile_dir = ctx.paths.profile_dir(ctx.profile);
    let mut session = Session::new(
        Box::new(screen),
        Box::new(device.clone()),
        ctx.settings,
        templates,
        ctx.paths.models_dir.clone(),
    )
    .with_cancel(ctx.cancel)
    .with_events(ctx.events);
    match task {
        DeviceTask::AutoBattle => {
            let api = Arc::new(TatariApi::in_config_dir(&profile_dir));
            let deployer = Deployer::in_config_dir(Arc::clone(&api), &profile_dir);
            let mut deployer =
                with_quick_deploy(deployer, Some(device), &profile_dir, &ctx.paths.data_dir);
            run_auto_battle(&mut session, &mut deployer, api.as_ref()).map(|_| ())
        }
        DeviceTask::AutoRally => run_auto_rally(&mut session).map(|_| ()),
    }
}

fn run_task(task: &str, ctx: TaskContext) -> Result<()> {
    match task {
        "auto_battle" => run_device_task(ctx, DeviceTask::AutoBattle),
        "auto_rally" => run_device_task(ctx, DeviceTask::AutoRally),
        #[cfg(feature = "selftest")]
        name if name.starts_with(crate::selftest::PREFIX) => crate::selftest::run(name, ctx),
        other => Err(TbError::InvalidInput(format!(
            "unknown task {other:?}, expected one of: {}",
            TASKS.join(", ")
        ))),
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

pub fn run_worker(args: WorkerArgs) -> i32 {
    let cancel = CancelToken::new();
    let output = LineOutput::stdout().cancel_on_broken(cancel.clone());
    install_logging(output.clone());
    watch_stdin(cancel.clone());
    tracing::info!(
        "Tatabot {} worker started: profile {}, task {}",
        env!("CARGO_PKG_VERSION"),
        args.profile,
        args.task
    );
    let loaded = load_settings(&args.paths.config_dir, args.profile);
    let (events, receiver) = EventSink::channel();
    let forward = output.clone();
    let forwarder = thread::spawn(move || {
        for event in receiver {
            forward.send(&WorkerMessage::from(event));
        }
    });
    let ctx = TaskContext {
        profile: args.profile,
        paths: args.paths,
        settings: loaded.settings,
        adb_error: loaded.adb_error,
        cancel,
        events,
        output: output.clone(),
    };
    let task = args.task;
    let failure = match panic::catch_unwind(AssertUnwindSafe(|| run_task(&task, ctx))) {
        Ok(Ok(())) => None,
        Ok(Err(TbError::Cancelled)) => Some(None),
        Ok(Err(e)) => Some(Some(e.to_string())),
        Err(payload) => Some(Some(format!("panic: {}", panic_text(payload.as_ref())))),
    };
    let _ = forwarder.join();
    let (ok, error) = match failure {
        None => (true, None),
        Some(None) => (false, Some(STOPPED.to_string())),
        Some(Some(text)) => {
            tracing::error!("{text}");
            (false, Some(sanitize_path(&text, home_dir().as_deref())))
        }
    };
    output.send(&WorkerMessage::Completed { ok, error });
    i32::from(!ok)
}
