use std::thread;
use std::time::Duration;

use tb_bot::TaskEvent;
use tb_core::{Result, TbError};

use crate::worker::TaskContext;

pub(crate) const PREFIX: &str = "selftest-";
pub const ACCESS_VIOLATION: u32 = 0xC000_0005;
const TICK: Duration = Duration::from_millis(200);

fn describe(ctx: &TaskContext) {
    tracing::info!(
        "selftest: rally.poll_seconds = {}",
        ctx.settings.coc.rally.poll_seconds
    );
    tracing::debug!("selftest: templates={}", ctx.paths.templates_dir.display());
}

fn mark(ctx: &TaskContext) -> Result<()> {
    let dir = ctx.paths.profile_dir(ctx.profile);
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join("selftest-marker.txt"), ctx.profile.to_string()))
        .map_err(|e| TbError::InvalidInput(format!("selftest marker: {e}")))
}

pub(crate) fn run(name: &str, ctx: TaskContext) -> Result<()> {
    match name {
        "selftest-log" => {
            describe(&ctx);
            tracing::debug!("selftest debug");
            let waiting = 2;
            tracing::info!("selftest info: Có {waiting} thẻ chưa nhận ra \"quoted\"");
            tracing::warn!("selftest warning\nsecond line");
            tracing::error!("selftest error 🦊");
            tracing::info!(count = 7_u64, "selftest fields");
            ctx.events.emit(TaskEvent::OpenCardTeaching {
                viewer_mode: "dojo".into(),
            });
            Ok(())
        }
        "selftest-sleep" => {
            describe(&ctx);
            mark(&ctx)?;
            tracing::info!("selftest sleeping");
            while !ctx.cancel.wait(TICK) {
                tracing::debug!("selftest tick");
            }
            Err(TbError::Cancelled)
        }
        "selftest-hang" => {
            tracing::info!("selftest hanging");
            loop {
                thread::sleep(TICK);
            }
        }
        "selftest-crash" => std::process::exit(ACCESS_VIOLATION as i32),
        "selftest-exit0" => std::process::exit(0),
        "selftest-exit3" => std::process::exit(3),
        "selftest-panic" => panic!("selftest panic"),
        "selftest-fail" => Err(TbError::GameStart("selftest failure".into())),
        "selftest-garbage" => {
            ctx.output.send_raw("this is not json");
            tracing::info!("selftest after garbage");
            Ok(())
        }
        other => Err(TbError::InvalidInput(format!("unknown selftest {other:?}"))),
    }
}
