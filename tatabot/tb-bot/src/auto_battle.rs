use std::path::Path;
use std::time::{Duration, Instant};

use tb_core::{Point, Result};
use tb_settings::AutoBattle as AutoBattleSettings;
use tracing::{error, info, warn};

use crate::deploy::{quick_deployer_for, read_stage_in, DeployResult, Deployer};
use crate::formation::{is_boss_stage, load_formations, Formation, FormationSource, StageId};
use crate::quick_formation::RootShell;
use crate::session::{common_button_log, Session, COMMON_BUTTONS};

pub const HUB_BATTLE_BUTTON: &str = "hub_battle_button.png";
pub const STAGE_MAP_MARKER: &str = "stage_map_marker.png";
pub const STAGE_MAP_START_POINT: Point = Point::new(540, 1690);
pub const QUICK_DEPLOY_BUTTON: &str = "quick_deploy_button.png";
pub const FIGHT_BUTTON: &str = "fight_button.png";
pub const AUTO_FIGHT_BUTTON: &str = "auto_fight_button.png";
pub const PREP_REPORT_ICON: &str = "prep_report_icon.png";
pub const DEFEAT_TITLE: &str = "defeat_title.png";
pub const RETRY_BUTTON: &str = "retry_button.png";
pub const VICTORY_TITLE: &str = "victory_title.png";
pub const CONTINUE_BUTTON: &str = "continue_button.png";
pub const PINBALL_REWARD_GEM: &str = "pinball_reward_gem.png";
pub const PINBALL_REWARD_CLOSE: &str = "pinball_reward_close.png";
pub const PINBALL_REWARD_UNLOCKED: &str = "pinball_reward_unlocked.png";
pub const PINBALL_REWARD_UNLOCKED_TITLE: &str = "pinball_reward_unlocked_title.png";
pub const PINBALL_REWARD_CONFIRM: &str = "pinball_reward_confirm.png";
pub const BATTLE_REPORT_TITLE: &str = "battle_report_title.png";
pub const BATTLE_REPORT_RETRY_BUTTON: &str = "battle_report_retry_button.png";

pub const SCREENS: [&str; 6] = [
    BATTLE_REPORT_TITLE,
    DEFEAT_TITLE,
    VICTORY_TITLE,
    QUICK_DEPLOY_BUTTON,
    STAGE_MAP_MARKER,
    HUB_BATTLE_BUTTON,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    QuickDeploy,
    Formation(usize),
}

pub fn plan_for(stage: StageId, formations: &[Formation]) -> Vec<Step> {
    let mut steps = if is_boss_stage(stage) {
        Vec::new()
    } else {
        vec![Step::QuickDeploy]
    };
    steps.extend((0..formations.len()).map(Step::Formation));
    if steps.is_empty() {
        steps.push(Step::QuickDeploy);
    }
    steps
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    SameScreen(String),
    NoKnownScreen,
    UnreadableStageLost(u32),
    StageLost(StageId),
    FormationBlocked(StageId),
    FormationIncomplete(StageId),
    NothingDeployed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Stop(StopReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoBattleOutcome {
    pub reason: StopReason,
    pub polls: usize,
}

pub trait BattleIo {
    fn settings(&self) -> &AutoBattleSettings;
    fn now(&self) -> Instant;
    fn sleep(&mut self, duration: Duration) -> Result<()>;
    fn is_game_running(&mut self) -> Result<bool>;
    fn start_game(&mut self) -> Result<()>;
    fn find_any(&mut self, names: &[&str]) -> Result<Option<(String, Point)>>;
    fn tap(&mut self, point: Point) -> Result<()>;
    fn read_stage(&mut self) -> Result<Option<StageId>>;
    fn read_deployed_count(&mut self) -> Result<Option<u32>>;
    fn load_formations(&mut self, stage: StageId) -> Vec<Formation>;
    fn deploy_formation(&mut self, formation: &Formation) -> Result<DeployResult>;

    fn tap_common_button(&mut self) -> Result<bool> {
        let Some((name, point)) = self.find_any(&COMMON_BUTTONS)? else {
            return Ok(false);
        };
        let Some(message) = common_button_log(&name) else {
            return Ok(false);
        };
        info!("{message}");
        self.tap(point)?;
        Ok(true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrepPhase {
    Quick,
    Formation,
    Kept,
}

#[derive(Debug, Clone, Default)]
struct Plan {
    stage: Option<StageId>,
    steps: Vec<Step>,
    formations: Vec<Formation>,
    built: bool,
    pos: usize,
    fights: u32,
}

#[derive(Debug, Clone, Default)]
pub struct AutoBattle {
    prep_phase: Option<PrepPhase>,
    formation_in_use: bool,
    keep_field: bool,
    plan: Plan,
    unreadable_losses: u32,
    idle_since: Option<Instant>,
    same_screen: Option<String>,
    same_screen_polls: u32,
}

impl AutoBattle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn plan_steps(&self) -> Option<&[Step]> {
        self.plan.built.then_some(self.plan.steps.as_slice())
    }

    pub fn plan_position(&self) -> (usize, u32) {
        (self.plan.pos, self.plan.fights)
    }

    pub fn run(&mut self, io: &mut dyn BattleIo) -> Result<AutoBattleOutcome> {
        *self = Self::default();
        let mut polls = 0;
        let reason = loop {
            polls += 1;
            match self.step(io)? {
                Flow::Continue => {
                    let poll = io.settings().poll_interval_seconds;
                    io.sleep(Duration::from_secs(u64::from(poll)))?;
                }
                Flow::Stop(reason) => break reason,
            }
        };
        info!("Auto battle stopped.");
        Ok(AutoBattleOutcome { reason, polls })
    }

    pub fn step(&mut self, io: &mut dyn BattleIo) -> Result<Flow> {
        if !io.is_game_running()? {
            warn!("Clash of Critters is not running, restarting.");
            io.start_game()?;
            let wait = io.settings().startup_wait_seconds;
            io.sleep(Duration::from_secs(u64::from(wait)))?;
            return Ok(Flow::Continue);
        }
        if io.tap_common_button()? || self.close_pinball_reward_screen(io)? {
            self.idle_since = None;
            self.same_screen = None;
            return Ok(Flow::Continue);
        }
        let Some((screen, point)) = io.find_any(&SCREENS)? else {
            return Ok(self.wait_on_unknown_screen(io));
        };
        self.idle_since = None;
        if self.is_stuck(io, &screen) {
            return Ok(Flow::Stop(StopReason::SameScreen(screen)));
        }
        if screen == QUICK_DEPLOY_BUTTON {
            return self.prepare_and_fight(io, point);
        }
        self.prep_phase = None;
        match screen.as_str() {
            DEFEAT_TITLE => {
                self.keep_field = false;
                self.formation_in_use = false;
                if let Some((_, retry)) = io.find_any(&[RETRY_BUTTON])? {
                    info!("Defeated, trying again.");
                    io.tap(retry)?;
                }
            }
            BATTLE_REPORT_TITLE => {
                if let Some((_, retry)) = io.find_any(&[BATTLE_REPORT_RETRY_BUTTON])? {
                    info!("Battle report shown, pressing Thử Lại.");
                    io.tap(retry)?;
                }
            }
            VICTORY_TITLE => {
                self.keep_field = self.formation_in_use;
                self.plan.stage = None;
                if let Some((_, button)) = io.find_any(&[CONTINUE_BUTTON])? {
                    info!("Victory, continuing to the stage map.");
                    io.tap(button)?;
                }
            }
            STAGE_MAP_MARKER => {
                info!("On the stage map, opening the battle preparation.");
                io.tap(STAGE_MAP_START_POINT)?;
            }
            _ => {
                info!("On the camp screen, opening the stage map.");
                io.tap(point)?;
            }
        }
        Ok(Flow::Continue)
    }

    fn close_pinball_reward_screen(&mut self, io: &mut dyn BattleIo) -> Result<bool> {
        if io.find_any(&[PINBALL_REWARD_UNLOCKED_TITLE])?.is_some() {
            if let Some((_, confirm)) = io.find_any(&[PINBALL_REWARD_CONFIRM])? {
                info!("Pinball reward popup shown, confirming it.");
                io.tap(confirm)?;
                return Ok(true);
            }
        }
        if io.find_any(&[PINBALL_REWARD_GEM])?.is_none() {
            return Ok(false);
        }
        if let Some((_, unlocked)) = io.find_any(&[PINBALL_REWARD_UNLOCKED])? {
            info!("Pinball reward unlocked, tapping it.");
            io.tap(unlocked)?;
            return Ok(true);
        }
        let Some((_, close)) = io.find_any(&[PINBALL_REWARD_CLOSE])? else {
            return Ok(false);
        };
        info!("Pinball reward upgrade screen shown, closing it.");
        io.tap(close)?;
        Ok(true)
    }

    fn is_stuck(&mut self, io: &dyn BattleIo, template: &str) -> bool {
        if self.same_screen.as_deref() != Some(template) {
            self.same_screen = Some(template.to_string());
            self.same_screen_polls = 0;
            return false;
        }
        self.same_screen_polls += 1;
        let settings = io.settings();
        let limit = (settings.idle_limit_seconds / settings.poll_interval_seconds.max(1)).max(1);
        if self.same_screen_polls >= limit {
            warn!("Still on the same screen ({template}), stopping.");
            return true;
        }
        false
    }

    fn wait_on_unknown_screen(&mut self, io: &dyn BattleIo) -> Flow {
        self.prep_phase = None;
        self.same_screen = None;
        let now = io.now();
        let Some(since) = self.idle_since else {
            self.idle_since = Some(now);
            return Flow::Continue;
        };
        let limit = Duration::from_secs(u64::from(io.settings().idle_limit_seconds));
        if now.saturating_duration_since(since) >= limit {
            warn!("No known screen for a long time, stopping.");
            return Flow::Stop(StopReason::NoKnownScreen);
        }
        Flow::Continue
    }

    fn count_unreadable_loss(&mut self, io: &dyn BattleIo, lost_before: bool) -> bool {
        if !lost_before {
            return true;
        }
        self.unreadable_losses += 1;
        if self.unreadable_losses > io.settings().max_formation_attempts {
            warn!(
                "Unreadable stage was lost {} times.",
                self.unreadable_losses
            );
            return false;
        }
        true
    }

    fn prepare_and_fight(&mut self, io: &mut dyn BattleIo, quick_button: Point) -> Result<Flow> {
        if self.prep_phase.is_some() {
            self.tap_fight(io)?;
            return Ok(Flow::Continue);
        }
        let stage = io.read_stage()?;
        let lost_before = io.find_any(&[PREP_REPORT_ICON])?.is_some();
        match stage {
            None => {
                if !self.count_unreadable_loss(io, lost_before) {
                    return Ok(Flow::Stop(StopReason::UnreadableStageLost(
                        self.unreadable_losses,
                    )));
                }
            }
            Some(_) => self.unreadable_losses = 0,
        }
        let is_boss = stage.is_some_and(is_boss_stage);
        if !lost_before && !is_boss && self.keep_formation(io)? {
            return Ok(Flow::Continue);
        }
        let Some(stage) = stage else {
            warn!("Stage unreadable, using Quick Deploy.");
            self.quick_deploy(io, quick_button)?;
            return Ok(Flow::Continue);
        };
        self.play_plan_step(io, stage, quick_button)
    }

    fn make_plan(&mut self, io: &mut dyn BattleIo, stage: StageId) {
        if self.plan.stage == Some(stage) && self.plan.built {
            return;
        }
        let formations = io.load_formations(stage);
        if is_boss_stage(stage) && formations.is_empty() {
            warn!("No formation for stage {stage}, using Quick Deploy.");
        }
        self.plan = Plan {
            stage: Some(stage),
            steps: plan_for(stage, &formations),
            formations,
            built: true,
            pos: 0,
            fights: 0,
        };
    }

    fn play_plan_step(
        &mut self,
        io: &mut dyn BattleIo,
        stage: StageId,
        quick_button: Point,
    ) -> Result<Flow> {
        self.make_plan(io, stage);
        if self.plan.fights >= io.settings().max_formation_attempts {
            self.plan.pos += 1;
            self.plan.fights = 0;
        }
        let Some(&step) = self.plan.steps.get(self.plan.pos) else {
            warn!("Stage {stage} was lost with every prepared formation.");
            return Ok(Flow::Stop(StopReason::StageLost(stage)));
        };
        let retry = self.plan.fights > 0;
        self.plan.fights += 1;
        if step == Step::QuickDeploy {
            if !retry {
                self.quick_deploy(io, quick_button)?;
                return Ok(Flow::Continue);
            }
            self.prep_phase = Some(PrepPhase::Quick);
            self.formation_in_use = false;
            self.tap_fight(io)?;
            return Ok(Flow::Continue);
        }
        if !retry || !self.field_has_units(io)? {
            if let Some(reason) = self.deploy_current_step(io, stage)? {
                return Ok(Flow::Stop(reason));
            }
        }
        self.prep_phase = Some(PrepPhase::Formation);
        self.formation_in_use = true;
        self.tap_fight(io)?;
        Ok(Flow::Continue)
    }

    fn deploy_current_step(
        &mut self,
        io: &mut dyn BattleIo,
        stage: StageId,
    ) -> Result<Option<StopReason>> {
        let total = self
            .plan
            .steps
            .iter()
            .filter(|s| matches!(s, Step::Formation(_)))
            .count();
        let max = io.settings().max_formation_attempts;
        loop {
            let Step::Formation(at) = self.plan.steps[self.plan.pos] else {
                return Ok(None);
            };
            let formation = self.plan.formations[at].clone();
            let number = formation.index + 1;
            info!(
                "Stage {stage}: đội hình {number}/{total}, lần đánh {}/{max}.",
                self.plan.fights
            );
            let result = io.deploy_formation(&formation)?;
            let last = self.plan.pos + 1 >= self.plan.steps.len();
            if result.blocked {
                if last {
                    error!(
                        "Stage {stage}: đội hình {number} còn thẻ chưa nhận ra và không còn \
                         đội hình khác, dừng."
                    );
                    return Ok(Some(StopReason::FormationBlocked(stage)));
                }
                warn!("Stage {stage}: đội hình {number} còn thẻ chưa nhận ra, đổi đội hình khác.");
                self.plan.pos += 1;
                self.plan.fights = 1;
                continue;
            }
            if result.count == 0 {
                warn!("No tatari could be deployed, stopping.");
                return Ok(Some(StopReason::NothingDeployed));
            }
            if result.complete() {
                return Ok(None);
            }
            if last {
                error!(
                    "Stage {stage}: không đội hình nào xếp đủ quân (đội hình {number}: {}/{}), \
                     dừng.",
                    result.count, result.needed
                );
                return Ok(Some(StopReason::FormationIncomplete(stage)));
            }
            warn!(
                "Stage {stage}: đội hình {number} chỉ có {}/{} quân, đổi đội hình khác.",
                result.count, result.needed
            );
            self.plan.pos += 1;
            self.plan.fights = 1;
        }
    }

    fn keep_formation(&mut self, io: &mut dyn BattleIo) -> Result<bool> {
        if !io.settings().keep_formation_after_win {
            return Ok(false);
        }
        if !self.keep_field || !self.field_has_units(io)? {
            return Ok(false);
        }
        info!("Keeping the formation of the last win.");
        self.prep_phase = Some(PrepPhase::Kept);
        self.formation_in_use = true;
        self.tap_fight(io)?;
        Ok(true)
    }

    fn quick_deploy(&mut self, io: &mut dyn BattleIo, quick_button: Point) -> Result<()> {
        info!("Quick Deploy.");
        io.tap(quick_button)?;
        self.prep_phase = Some(PrepPhase::Quick);
        self.formation_in_use = false;
        Ok(())
    }

    fn field_has_units(&mut self, io: &mut dyn BattleIo) -> Result<bool> {
        Ok(io.read_deployed_count()?.unwrap_or(0) > 0)
    }

    fn tap_fight(&mut self, io: &mut dyn BattleIo) -> Result<()> {
        let Some((_, fight)) = io.find_any(&[FIGHT_BUTTON, AUTO_FIGHT_BUTTON])? else {
            warn!("Fight button not found.");
            return Ok(());
        };
        info!("Fight.");
        io.tap(fight)
    }
}

pub struct SessionIo<'r, 'd> {
    pub session: &'r mut Session,
    pub deployer: &'r mut Deployer<'d>,
    pub formations: &'r dyn FormationSource,
}

impl BattleIo for SessionIo<'_, '_> {
    fn settings(&self) -> &AutoBattleSettings {
        &self.session.settings.coc.auto_battle
    }

    fn now(&self) -> Instant {
        self.session.now()
    }

    fn sleep(&mut self, duration: Duration) -> Result<()> {
        self.session.sleep_cancellable(duration)
    }

    fn is_game_running(&mut self) -> Result<bool> {
        self.session.is_game_running()
    }

    fn start_game(&mut self) -> Result<()> {
        self.session.start_game()
    }

    fn find_any(&mut self, names: &[&str]) -> Result<Option<(String, Point)>> {
        Ok(self
            .session
            .find_any(names)?
            .map(|(name, hit)| (name, hit.region.center())))
    }

    fn tap(&mut self, point: Point) -> Result<()> {
        self.session.tap(point)
    }

    fn read_stage(&mut self) -> Result<Option<StageId>> {
        let screenshot = self.session.capture()?;
        let bounds = self.deployer.layout().stage_label_box;
        read_stage_in(&self.session.ocr, &screenshot, bounds)
    }

    fn read_deployed_count(&mut self) -> Result<Option<u32>> {
        self.deployer.read_deployed_count(self.session)
    }

    fn load_formations(&mut self, stage: StageId) -> Vec<Formation> {
        load_formations(self.formations, stage)
    }

    fn deploy_formation(&mut self, formation: &Formation) -> Result<DeployResult> {
        self.deployer.deploy_formation(self.session, formation)
    }

    fn tap_common_button(&mut self) -> Result<bool> {
        self.session.tap_common_buttons()
    }
}

pub fn run_auto_battle(
    session: &mut Session,
    deployer: &mut Deployer<'_>,
    formations: &dyn FormationSource,
) -> Result<AutoBattleOutcome> {
    session.open_eyes(false)?;
    let mut io = SessionIo {
        session,
        deployer,
        formations,
    };
    AutoBattle::new().run(&mut io)
}

pub fn with_quick_deploy<'a, S: RootShell + 'a>(
    deployer: Deployer<'a>,
    shell: Option<S>,
    state_dir: &Path,
    data_dir: &Path,
) -> Deployer<'a> {
    match shell {
        Some(shell) => {
            deployer.with_quick(Box::new(quick_deployer_for(shell, state_dir, data_dir)))
        }
        None => {
            warn!("Quick deploy is not available (no device shell), deploying by drag and drop.");
            deployer
        }
    }
}
