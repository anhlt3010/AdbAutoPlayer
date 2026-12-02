use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use tracing::{info, warn};

use super::gameinfo::{detect_game_version, verified_text, GameVersion};
use super::mapping::TatariMap;
use super::memory::{DeviceMemory, DEFAULT_SU, PACKAGE};
use super::patcher::{FormationPatcher, MAX_CELLS};
use super::{Fault, PyClass, QuickDeployError, RootShell};
use crate::battle_layout::{Layout, BATTLE_LAYOUT, DOJO_LAYOUT};
use crate::formation::Unit;

const FIELD: i64 = 5;
const DOJO_ROWS: i64 = 4;
const DOJO_COLUMNS: i64 = 3;
const DEFAULT_SETTLE: Duration = Duration::from_millis(500);
const UNEXPECTED: [PyClass; 6] = [
    PyClass::RuntimeError,
    PyClass::KeyError,
    PyClass::IndexError,
    PyClass::ValueError,
    PyClass::OsError,
    PyClass::StructError,
];

pub type PressHook<'a> = Box<dyn FnMut() -> tb_core::Result<()> + 'a>;
pub type CounterHook<'a> = Box<dyn FnMut() -> tb_core::Result<Option<u32>> + 'a>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickLayout {
    Battle,
    Dojo,
}

impl QuickLayout {
    pub fn from_layout(layout: &Layout) -> Option<Self> {
        if *layout == DOJO_LAYOUT {
            Some(Self::Dojo)
        } else if *layout == BATTLE_LAYOUT {
            Some(Self::Battle)
        } else {
            None
        }
    }
}

fn unsupported_layout() -> QuickDeployError {
    QuickDeployError::UnsupportedLayout(
        "layout has not been verified (only 'battle' and 'dojo')".to_string(),
    )
}

pub fn cell_for(row: i64, col: i64, layout: QuickLayout) -> Result<(i64, i64), QuickDeployError> {
    let outside =
        || QuickDeployError::CellOutsideField(format!("cell ({row}, {col}) is outside the field"));
    match layout {
        QuickLayout::Dojo => {
            if !((1..=DOJO_ROWS).contains(&row) && (1..=DOJO_COLUMNS).contains(&col)) {
                return Err(outside());
            }
            Ok((col + 1, DOJO_ROWS + 1 - row))
        }
        QuickLayout::Battle => {
            if !((1..=FIELD).contains(&row) && (1..=FIELD).contains(&col)) {
                return Err(outside());
            }
            Ok((col, FIELD + 1 - row))
        }
    }
}

pub fn cell_for_layout(
    row: i64,
    col: i64,
    layout: &Layout,
) -> Result<(i64, i64), QuickDeployError> {
    let kind = QuickLayout::from_layout(layout).ok_or_else(unsupported_layout)?;
    cell_for(row, col, kind)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickDeployOutcome {
    pub count: u32,
    pub needed: usize,
    pub verified: bool,
}

impl QuickDeployOutcome {
    pub fn complete(&self) -> bool {
        self.verified && self.count as usize >= self.needed
    }
}

pub struct QuickDeployer<'a> {
    patcher: FormationPatcher<'a>,
    mapping: TatariMap,
    restore_after: bool,
    settle: Duration,
    press: Option<PressHook<'a>>,
    counter: Option<CounterHook<'a>>,
    version: Option<GameVersion>,
    game_pid: u64,
    unsupported: Option<QuickDeployError>,
    worked_reported: bool,
}

impl<'a> QuickDeployer<'a> {
    pub fn new(shell: impl RootShell + 'a) -> Self {
        Self {
            patcher: FormationPatcher::new(DeviceMemory::new(shell, PACKAGE, DEFAULT_SU), None),
            mapping: TatariMap::new(),
            restore_after: true,
            settle: DEFAULT_SETTLE,
            press: None,
            counter: None,
            version: None,
            game_pid: 0,
            unsupported: None,
            worked_reported: false,
        }
    }

    pub fn with_state_dir(mut self, dir: &Path) -> Self {
        self.patcher.set_state_dir(Some(dir));
        self
    }

    pub fn with_mapping(mut self, mapping: TatariMap) -> Self {
        self.mapping = mapping;
        self
    }

    pub fn with_settle(mut self, settle: Duration) -> Self {
        self.settle = settle;
        self
    }

    pub fn with_restore_after(mut self, restore_after: bool) -> Self {
        self.restore_after = restore_after;
        self
    }

    pub fn with_su(mut self, su: &str) -> Self {
        self.patcher.mem.set_su(su);
        self
    }

    pub fn with_package(mut self, package: &str) -> Self {
        self.patcher.mem.package = package.to_string();
        self
    }

    pub fn with_press(mut self, press: PressHook<'a>) -> Self {
        self.press = Some(press);
        self
    }

    pub fn with_counter(mut self, counter: CounterHook<'a>) -> Self {
        self.counter = Some(counter);
        self
    }

    pub fn mapping(&mut self) -> &mut TatariMap {
        &mut self.mapping
    }

    pub fn version(&self) -> Option<&GameVersion> {
        self.version.as_ref()
    }

    pub fn cells(
        &self,
        units: &[Unit],
        layout: &Layout,
    ) -> Result<Vec<(i64, i64, i64)>, QuickDeployError> {
        let kind = QuickLayout::from_layout(layout);
        let mut cells = Vec::with_capacity(units.len());
        for unit in units {
            let kind = kind.ok_or_else(unsupported_layout)?;
            let (x, y) = cell_for(i64::from(unit.row), i64::from(unit.col), kind)?;
            cells.push((self.mapping.tid(&unit.tatari_id)?, x, y));
        }
        cells.truncate(MAX_CELLS);
        let species: HashSet<i64> = cells.iter().map(|c| c.0).collect();
        if species.len() != cells.len() {
            return Err(QuickDeployError::General(
                "a species appears twice in the formation".to_string(),
            ));
        }
        Ok(cells)
    }

    pub fn deploy(
        &mut self,
        units: &[Unit],
        layout: &Layout,
    ) -> Result<QuickDeployOutcome, QuickDeployError> {
        let mut press = self.press.take();
        let mut counter = self.counter.take();
        let mut no_press = || Ok(());
        let press_ref: &mut dyn FnMut() -> tb_core::Result<()> = match press.as_mut() {
            Some(hook) => hook.as_mut(),
            None => &mut no_press,
        };
        let counter_ref = counter
            .as_mut()
            .map(|hook| hook.as_mut() as &mut dyn FnMut() -> tb_core::Result<Option<u32>>);
        let result = self.deploy_with(units, layout, press_ref, counter_ref);
        self.press = press;
        self.counter = counter;
        result
    }

    pub fn deploy_with(
        &mut self,
        units: &[Unit],
        layout: &Layout,
        press: &mut dyn FnMut() -> tb_core::Result<()>,
        counter: Option<&mut dyn FnMut() -> tb_core::Result<Option<u32>>>,
    ) -> Result<QuickDeployOutcome, QuickDeployError> {
        let cells = self.cells(units, layout)?;
        let started = Instant::now();
        let installed = self.prepare().and_then(|()| {
            info!("Quick deploy: chuẩn bị xếp {} quân vào sân.", cells.len());
            self.patcher.install(&cells)
        });
        match installed {
            Ok(_) => {}
            Err(Fault::Quick(error)) => return Err(self.remember_unsupported(error)),
            Err(fault) if fault.is_class(&UNEXPECTED) => {
                self.restore_quietly();
                return Err(QuickDeployError::General(format!(
                    "the game memory could not be read or written ({})",
                    fault.repr()
                )));
            }
            Err(fault) => return Err(fault.into_error()),
        }
        info!("Quick deploy: đã ghi đội hình vào game, bấm Triển Khai Nhanh.");
        let pressed = press();
        if pressed.is_ok() {
            std::thread::sleep(self.settle);
        }
        if self.restore_after {
            if let Err(fault) = self.patcher.restore() {
                warn!(
                    "Could not restore the original Quick Deploy: {}",
                    fault.repr()
                );
            }
        }
        pressed.map_err(|error| QuickDeployError::Interaction(error.to_string()))?;
        let count = match counter {
            Some(read) => {
                read().map_err(|error| QuickDeployError::Interaction(error.to_string()))?
            }
            None => None,
        };
        info!(
            "Quick deploy of {} units in {:.1} s, counter {}.",
            cells.len(),
            started.elapsed().as_secs_f64(),
            count.map_or_else(|| "None".to_string(), |n| n.to_string())
        );
        let Some(count) = count else {
            return Ok(QuickDeployOutcome {
                count: 0,
                needed: cells.len(),
                verified: false,
            });
        };
        self.report_worked(count);
        Ok(QuickDeployOutcome {
            count,
            needed: cells.len(),
            verified: true,
        })
    }

    fn game_version_fault(&mut self) -> Result<Option<GameVersion>, Fault> {
        let pid = self.patcher.mem.attach()?;
        if pid != self.game_pid {
            self.game_pid = pid;
            self.unsupported = None;
            self.worked_reported = false;
            self.version = detect_game_version(&self.patcher.mem);
            self.announce_version();
        }
        Ok(self.version.clone())
    }

    pub fn game_version(&mut self) -> Result<Option<GameVersion>, QuickDeployError> {
        self.game_version_fault().map_err(Fault::into_error)
    }

    fn prepare(&mut self) -> Result<(), Fault> {
        self.game_version_fault()?;
        match &self.unsupported {
            Some(error) => Err(Fault::Quick(error.clone())),
            None => Ok(()),
        }
    }

    fn version_text(&self) -> String {
        self.version
            .as_ref()
            .map_or_else(|| "không rõ phiên bản".to_string(), GameVersion::describe)
    }

    fn announce_version(&self) {
        match &self.version {
            None => info!("Quick deploy: không đọc được phiên bản game, vẫn thử xếp đội hình."),
            Some(version) if version.verified() => info!(
                "Quick deploy: game phiên bản {} đã được kiểm chứng (các bản đã kiểm chứng: {}).",
                version.describe(),
                verified_text()
            ),
            Some(version) => info!(
                "Quick deploy: game phiên bản {} chưa được kiểm chứng (các bản đã kiểm chứng: {}). \
                 Vẫn thử xếp đội hình bằng Quick deploy, nếu không được bot sẽ kéo thả.",
                version.describe(),
                verified_text()
            ),
        }
    }

    fn report_worked(&mut self, count: u32) {
        if self.worked_reported || count == 0 {
            return;
        }
        self.worked_reported = true;
        if let Some(version) = &self.version {
            if !version.verified() {
                info!(
                    "Quick deploy hoạt động với game phiên bản {} (đã xếp {count} quân) dù chưa \
                     nằm trong danh sách đã kiểm chứng.",
                    version.describe()
                );
            }
        }
    }

    fn remember_unsupported(&mut self, error: QuickDeployError) -> QuickDeployError {
        let QuickDeployError::UnsupportedBuild(message) = &error else {
            return error;
        };
        if self.unsupported.as_ref() == Some(&error) {
            return error;
        }
        let remembered = QuickDeployError::UnsupportedBuild(format!(
            "game phiên bản {} chưa được Quick deploy hỗ trợ ({message}); các bản đã kiểm chứng: {}",
            self.version_text(),
            verified_text()
        ));
        self.unsupported = Some(remembered.clone());
        remembered
    }

    fn restore_quietly(&mut self) {
        if let Err(fault) = self.patcher.restore() {
            warn!(
                "Could not restore the original Quick Deploy: {}",
                fault.repr()
            );
        }
    }

    pub fn restore(&mut self) -> Result<bool, QuickDeployError> {
        self.patcher.restore().map_err(Fault::into_error)
    }

    pub fn is_original(&mut self) -> Result<bool, QuickDeployError> {
        self.patcher.is_original().map_err(Fault::into_error)
    }
}
