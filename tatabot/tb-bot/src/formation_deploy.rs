use serde::Serialize;
use tb_core::Result;
use tb_vision::Image;
use tracing::{debug, warn};

use crate::battle_layout::Layout;
use crate::deploy::{crop_clipped, CounterReader, QuickDeploy};
use crate::formation::Unit;
use crate::formation_view::{scaled, ViewMode};
use crate::quick_formation::{QuickDeployError, QuickDeployOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickDeployStatus {
    Ok,
    Partial,
    Unverified,
    NoDevice,
    NotOnPreparation,
    Unsupported,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuickDeployResponse {
    pub status: QuickDeployStatus,
    pub count: u32,
    pub needed: usize,
    pub message: Option<String>,
}

impl QuickDeployResponse {
    fn status(status: QuickDeployStatus) -> Self {
        Self {
            status,
            count: 0,
            needed: 0,
            message: None,
        }
    }

    fn with_message(status: QuickDeployStatus, message: impl Into<String>) -> Self {
        Self {
            message: Some(message.into()),
            ..Self::status(status)
        }
    }

    pub fn forgets_deployer(&self) -> bool {
        self.status == QuickDeployStatus::Failed
    }
}

pub fn read_deployed_counter(
    counter: &mut dyn CounterReader,
    screenshot: &Image,
    layout: &Layout,
) -> Result<Option<u32>> {
    match crop_clipped(&scaled(screenshot), layout.counter_box) {
        Some(crop) => counter.read(&crop),
        None => Ok(None),
    }
}

fn answer(outcome: QuickDeployOutcome) -> QuickDeployResponse {
    let status = if !outcome.verified {
        QuickDeployStatus::Unverified
    } else if outcome.complete() {
        QuickDeployStatus::Ok
    } else {
        QuickDeployStatus::Partial
    };
    QuickDeployResponse {
        status,
        count: outcome.count,
        needed: outcome.needed,
        message: None,
    }
}

pub fn quick_deploy_formation(
    units: &[Unit],
    grab: &mut dyn FnMut() -> Result<Image>,
    counter: &mut dyn CounterReader,
    deployer: &mut dyn QuickDeploy,
    press: &mut dyn FnMut() -> Result<()>,
    mode: ViewMode,
) -> QuickDeployResponse {
    let layout = mode.layout();
    let screenshot = match grab() {
        Ok(screenshot) => screenshot,
        Err(error) => {
            debug!("Quick deploy could not take a screenshot: {error}");
            return QuickDeployResponse::status(QuickDeployStatus::NoDevice);
        }
    };
    match read_deployed_counter(counter, &screenshot, &layout) {
        Ok(Some(_)) => {}
        Ok(None) => return QuickDeployResponse::status(QuickDeployStatus::NotOnPreparation),
        Err(error) => {
            warn!("Quick deploy failed: {error}");
            return QuickDeployResponse::with_message(QuickDeployStatus::Failed, error.to_string());
        }
    }
    let mut read_counter = || -> Result<Option<u32>> {
        let read = grab().and_then(|shot| read_deployed_counter(&mut *counter, &shot, &layout));
        Ok(read.unwrap_or_else(|error| {
            debug!("Quick deploy could not read the counter: {error}");
            None
        }))
    };
    match deployer.deploy(units, &layout, press, &mut read_counter) {
        Ok(outcome) => answer(outcome),
        Err(
            error
            @ (QuickDeployError::UnsupportedBuild(_) | QuickDeployError::UnsupportedLayout(_)),
        ) => QuickDeployResponse::with_message(QuickDeployStatus::Unsupported, error.message()),
        Err(error) if error.is_fallback() => {
            QuickDeployResponse::with_message(QuickDeployStatus::Failed, error.message())
        }
        Err(error) => {
            warn!("Quick deploy failed: {}", error.repr());
            QuickDeployResponse::with_message(QuickDeployStatus::Failed, error.message())
        }
    }
}
