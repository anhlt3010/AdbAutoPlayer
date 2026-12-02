use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;

use crate::paths::RuntimePaths;
use crate::worker::{run_worker, WorkerArgs};

pub const USAGE: &str = "usage: tatabot --worker --profile <n> --task <name> \
                         [--config-dir <dir>] [--resource-dir <dir>] [--templates-dir <dir>] \
                         [--models-dir <dir>] [--data-dir <dir>] [--adb-bin-dir <dir>]";
pub const EXIT_USAGE: i32 = 2;

fn fail(message: &str) -> i32 {
    let _ = writeln!(std::io::stderr(), "tatabot: {message}");
    EXIT_USAGE
}

pub fn parse_worker_args(args: &[OsString], base: RuntimePaths) -> Result<WorkerArgs, String> {
    let mut profile = None;
    let mut task = None;
    let mut paths = base;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let flag = arg.to_string_lossy();
        if flag == "--worker" {
            continue;
        }
        let value = it
            .next()
            .ok_or_else(|| format!("{flag} needs a value"))?
            .clone();
        let dir = PathBuf::from(&value);
        match flag.as_ref() {
            "--profile" => {
                let text = value.to_string_lossy();
                profile = Some(
                    text.parse::<u32>()
                        .map_err(|_| format!("--profile must be a number, got {text:?}"))?,
                );
            }
            "--task" => task = Some(value.to_string_lossy().into_owned()),
            "--config-dir" => paths = paths.with_config_dir(dir),
            "--resource-dir" => paths = paths.with_resource_dir(dir),
            "--templates-dir" => paths = paths.with_templates_dir(dir),
            "--models-dir" => paths = paths.with_models_dir(dir),
            "--data-dir" => paths = paths.with_data_dir(dir),
            "--adb-bin-dir" => paths = paths.with_adb_bin_dir(dir),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(WorkerArgs {
        profile: profile.ok_or("--profile is required")?,
        task: task.ok_or("--task is required")?,
        paths,
    })
}

pub fn run(args: impl IntoIterator<Item = OsString>) -> i32 {
    let args: Vec<OsString> = args.into_iter().skip(1).collect();
    if !args.iter().any(|a| a == "--worker") {
        return fail(&format!(
            "the desktop app is not implemented yet; run one task with --worker\n{USAGE}"
        ));
    }
    let base = match RuntimePaths::from_current_exe() {
        Ok(paths) => paths,
        Err(e) => return fail(&format!("cannot locate the executable: {e}")),
    };
    match parse_worker_args(&args, base) {
        Ok(worker) => run_worker(worker),
        Err(message) => fail(&format!("{message}\n{USAGE}")),
    }
}
