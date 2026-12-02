mod support;

use std::collections::VecDeque;
use std::fmt::Debug;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tb_bot::quick_formation::RootShell;
use tb_bot::testing::{FakeApp, ManualClock};
use tb_bot::{
    plan_for, run_auto_battle, with_quick_deploy, AutoBattle, AutoBattleOutcome, BattleIo,
    CancelToken, Clock, DeployResult, Deployer, Flow, Formation, FormationSource, Layout,
    OcrHandle, QuickDeploy, QuickDeployError, QuickDeployOutcome, Screen, Session, StageId, Step,
    StopReason, Unit, GAME_PACKAGE, PINBALL_REWARD_CLOSE, SCREENS, STAGE_MAP_START_POINT,
};
use tb_core::{Point, Result, TbError};
use tb_settings::{AutoBattle as AutoBattleSettings, ProfileSettings};
use tb_vision::Image;
use tracing::field::{Field, Visit};
use tracing::{span, Event, Level, Metadata};

use support::{golden_dir, golden_screen, rig, solid};

const MAX_SLEEPS: usize = 400;

fn json_file(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(golden_dir().join(name)).unwrap()).unwrap()
}

fn golden() -> &'static Value {
    static CACHE: OnceLock<Value> = OnceLock::new();
    CACHE.get_or_init(|| json_file("auto_battle.json"))
}

fn find_named(group: &str, name: &str) -> Value {
    golden()[group]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no {group} scenario {name}"))
        .clone()
}

fn ocr() -> OcrHandle {
    static CACHE: OnceLock<OcrHandle> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tb-ocr/models");
            assert!(
                tb_ocr::MODEL_FILES.iter().all(|f| models.join(f).is_file()),
                "OCR models missing: run scripts/fetch_ocr_models.py"
            );
            OcrHandle::new(models)
        })
        .clone()
}

fn settings_of(scenario: &Value) -> AutoBattleSettings {
    let values = &scenario["settings"];
    let mut settings = AutoBattleSettings::default();
    let int = |key: &str| values[key].as_u64().unwrap() as u32;
    settings.poll_interval_seconds = int("poll_interval_seconds");
    settings.startup_wait_seconds = int("startup_wait_seconds");
    settings.idle_limit_seconds = int("idle_limit_seconds");
    settings.max_formation_attempts = int("max_formation_attempts");
    settings.keep_formation_after_win = values["keep_formation_after_win"].as_bool().unwrap();
    settings
}

fn stage_of(text: &str) -> StageId {
    StageId::parse(text).unwrap()
}

fn unit(index: usize) -> Unit {
    Unit {
        row: 1,
        col: 1,
        tatari_id: "fire-3".to_string(),
        evolution_id: format!("fire-3-{}", index + 1),
        tier: index as i64 + 1,
        glitter: false,
        name: String::new(),
    }
}

fn formations_for(scenario: &Value, stage: StageId) -> Vec<Formation> {
    let count = scenario["formations"][stage.to_string()]
        .as_u64()
        .unwrap_or(0) as usize;
    (0..count)
        .map(|index| Formation {
            stage,
            units: vec![unit(index)],
            index,
            level: None,
        })
        .collect()
}

struct FakeIo {
    settings: AutoBattleSettings,
    scenario: Value,
    polls: Vec<Value>,
    points: Value,
    results: VecDeque<Value>,
    start: Instant,
    elapsed: Duration,
    index: usize,
    sleeps: Vec<f64>,
    calls: Vec<Value>,
}

impl FakeIo {
    fn new(scenario: &Value) -> Self {
        Self {
            settings: settings_of(scenario),
            scenario: scenario.clone(),
            polls: scenario["polls"].as_array().unwrap().clone(),
            points: golden()["points"].clone(),
            results: scenario["deploy_results"]
                .as_array()
                .unwrap()
                .iter()
                .cloned()
                .collect(),
            start: Instant::now(),
            elapsed: Duration::ZERO,
            index: 0,
            sleeps: Vec::new(),
            calls: Vec::new(),
        }
    }

    fn poll(&self) -> &Value {
        &self.polls[self.index.min(self.polls.len() - 1)]
    }

    fn taps(&self) -> Vec<Point> {
        self.calls
            .iter()
            .filter(|c| c[0] == "tap")
            .map(|c| Point::new(c[1].as_i64().unwrap() as i32, c[2].as_i64().unwrap() as i32))
            .collect()
    }

    fn deploys(&self) -> usize {
        self.calls.iter().filter(|c| c[0] == "deploy").count()
    }

    fn point(&self, name: &str) -> Point {
        let p = &self.points[name];
        Point::new(p[0].as_i64().unwrap() as i32, p[1].as_i64().unwrap() as i32)
    }
}

impl BattleIo for FakeIo {
    fn settings(&self) -> &AutoBattleSettings {
        &self.settings
    }

    fn now(&self) -> Instant {
        self.start + self.elapsed
    }

    fn sleep(&mut self, duration: Duration) -> Result<()> {
        self.sleeps.push(duration.as_secs_f64());
        self.elapsed += duration;
        self.index += 1;
        assert!(self.index <= MAX_SLEEPS, "the auto battle did not stop");
        Ok(())
    }

    fn is_game_running(&mut self) -> Result<bool> {
        self.calls.push(json!(["is_game_running"]));
        Ok(self.poll()["running"].as_bool().unwrap())
    }

    fn start_game(&mut self) -> Result<()> {
        self.calls.push(json!(["start_game"]));
        Ok(())
    }

    fn find_any(&mut self, names: &[&str]) -> Result<Option<(String, Point)>> {
        self.calls.push(json!(["find", names]));
        let shown = self.poll()["templates"].as_array().unwrap().clone();
        for name in names {
            if shown.iter().any(|t| t == name) {
                return Ok(Some(((*name).to_string(), self.point(name))));
            }
        }
        Ok(None)
    }

    fn tap(&mut self, point: Point) -> Result<()> {
        self.calls.push(json!(["tap", point.x, point.y]));
        Ok(())
    }

    fn read_stage(&mut self) -> Result<Option<StageId>> {
        self.calls.push(json!(["read_stage"]));
        Ok(self.poll()["stage"].as_str().map(stage_of))
    }

    fn read_deployed_count(&mut self) -> Result<Option<u32>> {
        self.calls.push(json!(["read_counter"]));
        Ok(self.poll()["counter"].as_u64().map(|c| c as u32))
    }

    fn load_formations(&mut self, stage: StageId) -> Vec<Formation> {
        self.calls
            .push(json!(["load_formations", stage.to_string()]));
        formations_for(&self.scenario, stage)
    }

    fn deploy_formation(&mut self, formation: &Formation) -> Result<DeployResult> {
        self.calls.push(json!([
            "deploy",
            formation.stage.to_string(),
            formation.index
        ]));
        let result = self
            .results
            .pop_front()
            .unwrap_or_else(|| json!({"count": 15, "needed": 15, "blocked": false}));
        Ok(DeployResult {
            count: result["count"].as_u64().unwrap() as usize,
            needed: result["needed"].as_u64().unwrap() as usize,
            blocked: result["blocked"].as_bool().unwrap(),
        })
    }
}

#[derive(Clone, Default)]
struct Collector(Arc<Mutex<Vec<(Level, String)>>>);

struct MessageVisitor(String);

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl tracing::Subscriber for Collector {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut visitor = MessageVisitor(String::new());
        event.record(&mut visitor);
        self.0
            .lock()
            .unwrap()
            .push((*event.metadata().level(), visitor.0));
    }

    fn enter(&self, _span: &span::Id) {}

    fn exit(&self, _span: &span::Id) {}
}

impl Collector {
    fn user_lines(&self) -> Vec<Value> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(level, _)| *level <= Level::INFO)
            .map(|(level, message)| {
                let name = match *level {
                    Level::ERROR => "ERROR",
                    Level::WARN => "WARNING",
                    _ => "INFO",
                };
                json!([name, message])
            })
            .collect()
    }
}

fn logged<T>(f: impl FnOnce() -> T) -> (T, Collector) {
    let collector = Collector::default();
    let value = tracing::subscriber::with_default(collector.clone(), f);
    (value, collector)
}

fn floats(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

fn check_scripted(name: &str) -> (FakeIo, AutoBattleOutcome) {
    let scenario = find_named("scripted", name);
    let mut io = FakeIo::new(&scenario);
    let (outcome, logs) = logged(|| AutoBattle::new().run(&mut io).unwrap());
    assert_eq!(
        Value::Array(io.calls.clone()),
        scenario["calls"],
        "{name}: calls"
    );
    assert_eq!(io.sleeps, floats(&scenario["sleeps"]), "{name}: sleeps");
    assert_eq!(
        Value::Array(logs.user_lines()),
        scenario["logs"],
        "{name}: logs"
    );
    assert_eq!(
        outcome.polls as u64,
        scenario["steps"].as_u64().unwrap(),
        "{name}: steps"
    );
    (io, outcome)
}

#[test]
fn every_recorded_sequence_matches_python() {
    let names: Vec<String> = golden()["scripted"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.len() >= 20);
    for name in names {
        check_scripted(&name);
    }
}

fn formation_list(count: usize, stage: StageId) -> Vec<Formation> {
    (0..count)
        .map(|index| Formation {
            stage,
            units: vec![unit(index)],
            index,
            level: None,
        })
        .collect()
}

#[test]
fn plan_for_normal_boss_and_empty() {
    let normal = stage_of("15-49");
    let boss = stage_of("15-50");
    assert_eq!(
        plan_for(normal, &formation_list(2, normal)),
        vec![Step::QuickDeploy, Step::Formation(0), Step::Formation(1)]
    );
    assert_eq!(
        plan_for(boss, &formation_list(2, boss)),
        vec![Step::Formation(0), Step::Formation(1)]
    );
    assert_eq!(plan_for(normal, &[]), vec![Step::QuickDeploy]);
    assert_eq!(plan_for(boss, &[]), vec![Step::QuickDeploy]);
}

struct FileSource(Value);

impl FormationSource for FileSource {
    fn stage(&self, stage: StageId) -> Option<Value> {
        self.0.get(stage.to_string()).cloned()
    }

    fn dojo_stage(&self, _element: &str, _stage: StageId) -> Option<Value> {
        None
    }
}

#[test]
fn plan_for_matches_the_recorded_python_plans() {
    let logic = json_file("logic.json");
    let cases = logic["plan_for"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let stage = stage_of(case["stage"].as_str().unwrap());
        assert_eq!(
            tb_bot::is_boss_stage(stage),
            case["is_boss"].as_bool().unwrap()
        );
        let source = FileSource(case["files"].clone());
        let formations = tb_bot::load_formations(&source, stage);
        let steps: Vec<Value> = plan_for(stage, &formations)
            .into_iter()
            .map(|step| match step {
                Step::QuickDeploy => Value::Null,
                Step::Formation(at) => json!({
                    "index": formations[at].index,
                    "units": formations[at].units.len()
                }),
            })
            .collect();
        assert_eq!(Value::Array(steps), case["steps"], "{}", case["id"]);
        assert_eq!(case["pos"], 0);
        assert_eq!(case["fights"], 0);
    }
}

fn fight_taps(io: &FakeIo) -> usize {
    let fight = io.point("fight_button.png");
    io.taps().iter().filter(|p| **p == fight).count()
}

#[test]
fn retry_does_not_deploy_again() {
    let (io, outcome) = check_scripted("retry_does_not_deploy_again");
    assert_eq!(io.deploys(), 1);
    assert_eq!(fight_taps(&io), 2);
    assert_eq!(outcome.reason, StopReason::StageLost(stage_of("15-50")));
    let (io, _) = check_scripted("empty_field_deploys_again");
    assert_eq!(io.deploys(), 3);
}

#[test]
fn plan_advances_after_max_attempts() {
    let (io, outcome) = check_scripted("plan_advances_after_max_attempts");
    let deploys: Vec<&Value> = io.calls.iter().filter(|c| c[0] == "deploy").collect();
    assert_eq!(
        deploys,
        vec![
            &json!(["deploy", "15-49", 0]),
            &json!(["deploy", "15-49", 1])
        ]
    );
    assert_eq!(outcome.reason, StopReason::StageLost(stage_of("15-49")));
    let quick = io.point("quick_deploy_button.png");
    assert_eq!(io.taps().iter().filter(|p| **p == quick).count(), 1);
}

#[test]
fn plan_position_moves_step_by_step_without_time() {
    let scenario = find_named("scripted", "plan_advances_after_max_attempts");
    let mut io = FakeIo::new(&scenario);
    let mut battle = AutoBattle::new();
    let mut positions = Vec::new();
    loop {
        let flow = battle.step(&mut io).unwrap();
        if io.poll()["templates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "quick_deploy_button.png")
        {
            positions.push(battle.plan_position());
        }
        if matches!(flow, Flow::Stop(_)) {
            break;
        }
        io.index += 1;
    }
    assert_eq!(
        battle.plan_steps().unwrap(),
        &[Step::QuickDeploy, Step::Formation(0), Step::Formation(1)]
    );
    assert_eq!(
        positions,
        vec![(0, 1), (0, 2), (1, 1), (1, 2), (2, 1), (2, 2), (3, 0)]
    );
    assert!(io.sleeps.is_empty());
}

#[test]
fn win_clears_plan() {
    let (io, _) = check_scripted("win_clears_plan");
    let deploys: Vec<&Value> = io.calls.iter().filter(|c| c[0] == "deploy").collect();
    assert_eq!(deploys, vec![&json!(["deploy", "15-50", 0]); 2]);
    let loads = io
        .calls
        .iter()
        .filter(|c| c[0] == "load_formations")
        .count();
    assert_eq!(loads, 2);
}

#[test]
fn unreadable_stage_stops_after_lost_visits() {
    let (io, outcome) = check_scripted("unreadable_stage_stops_after_lost_visits");
    assert_eq!(outcome.reason, StopReason::UnreadableStageLost(4));
    assert_eq!(io.deploys(), 1);
}

#[test]
fn report_icon_only_feeds_the_unreadable_counter() {
    let (io, _) = check_scripted("normal_stage_win_then_next_stage");
    assert!(io
        .calls
        .iter()
        .any(|c| c == &json!(["find", ["prep_report_icon.png"]])));
    let (_, outcome) = check_scripted("boss_without_formation_uses_quick_deploy");
    assert_eq!(outcome.reason, StopReason::StageLost(stage_of("15-60")));
}

#[test]
fn pinball_x_alone_is_never_tapped() {
    let (io, _) = check_scripted("pinball_reward_screen");
    let close = io.point(PINBALL_REWARD_CLOSE);
    assert_eq!(io.taps().iter().filter(|p| **p == close).count(), 1);
    let scenario = find_named("scripted", "pinball_reward_screen");
    let polls = scenario["polls"].as_array().unwrap();
    let with_gem = polls
        .iter()
        .position(|p| {
            let shown = p["templates"].as_array().unwrap();
            shown.iter().any(|t| t == "pinball_reward_gem.png")
                && shown.iter().any(|t| t == PINBALL_REWARD_CLOSE)
                && !shown.iter().any(|t| t == "pinball_reward_unlocked.png")
        })
        .unwrap();
    assert_eq!(with_gem, 2);
    let (io, _) = check_scripted("normal_stage_win_then_next_stage");
    assert!(!io.taps().contains(&io.point(PINBALL_REWARD_CLOSE)));
    let (io, _) = check_scripted("retry_does_not_deploy_again");
    assert!(!io.taps().contains(&io.point(PINBALL_REWARD_CLOSE)));
}

#[test]
fn idle_limit_stops_loop() {
    let (io, outcome) = check_scripted("idle_limit_stops_loop");
    assert_eq!(outcome.reason, StopReason::NoKnownScreen);
    assert_eq!(io.elapsed, Duration::from_secs(12));
    let (_, outcome) = check_scripted("same_screen_stops_loop");
    assert_eq!(
        outcome.reason,
        StopReason::SameScreen("stage_map_marker.png".into())
    );
    assert_eq!(outcome.polls, 9 / 2 + 1);
    let (_, outcome) = check_scripted("fight_button_never_found");
    assert_eq!(
        outcome.reason,
        StopReason::SameScreen("quick_deploy_button.png".into())
    );
}

#[test]
fn stage_map_is_left_with_the_fixed_start_point() {
    assert_eq!(STAGE_MAP_START_POINT, Point::new(540, 1690));
    let (io, _) = check_scripted("same_screen_stops_loop");
    assert_eq!(io.taps(), vec![STAGE_MAP_START_POINT; 4]);
}

#[test]
fn keep_formation_after_win_keeps_only_a_field_with_units() {
    let (io, _) = check_scripted("keep_formation_after_win");
    assert_eq!(io.deploys(), 1);
    let (io, _) = check_scripted("kept_field_needs_units");
    assert!(io.taps().contains(&io.point("quick_deploy_button.png")));
    let (io, _) = check_scripted("keep_formation_off_by_default");
    assert!(!io.calls.iter().any(|c| c == &json!(["read_counter"])));
}

#[test]
fn keep_formation_ends_at_a_boss_and_at_a_loss() {
    let (io, _) = check_scripted("keep_formation_until_a_boss");
    let deploys: Vec<&Value> = io.calls.iter().filter(|c| c[0] == "deploy").collect();
    assert_eq!(
        deploys,
        vec![
            &json!(["deploy", "15-50", 0]),
            &json!(["deploy", "15-60", 0])
        ]
    );
    let (io, _) = check_scripted("keep_formation_after_win");
    let loads: Vec<&Value> = io
        .calls
        .iter()
        .filter(|c| c[0] == "load_formations")
        .collect();
    assert_eq!(
        loads,
        vec![
            &json!(["load_formations", "15-50"]),
            &json!(["load_formations", "15-52"]),
            &json!(["load_formations", "15-53"])
        ]
    );
}

#[test]
fn deploy_failures_move_on_or_stop() {
    let (io, _) = check_scripted("incomplete_and_blocked_formations");
    assert_eq!(io.deploys(), 4);
    let (_, outcome) = check_scripted("last_formation_blocked_stops");
    assert_eq!(
        outcome.reason,
        StopReason::FormationBlocked(stage_of("15-50"))
    );
    let (_, outcome) = check_scripted("last_formation_incomplete_stops");
    assert_eq!(
        outcome.reason,
        StopReason::FormationIncomplete(stage_of("15-50"))
    );
    let (_, outcome) = check_scripted("nothing_deployed_stops");
    assert_eq!(outcome.reason, StopReason::NothingDeployed);
}

#[test]
fn restart_and_common_buttons_match_python() {
    let (io, _) = check_scripted("game_restart_and_common_buttons");
    assert_eq!(io.calls[1], json!(["start_game"]));
    assert_eq!(io.sleeps[0], 7.0);
}

struct StepClock {
    inner: ManualClock,
    index: Arc<AtomicUsize>,
    cancel_on_sleep: Option<usize>,
}

impl Clock for StepClock {
    fn now(&self) -> Instant {
        self.inner.now()
    }

    fn sleep(&self, duration: Duration, cancel: &CancelToken) -> Result<()> {
        self.inner.sleep(duration, cancel)?;
        let done = self.index.fetch_add(1, Ordering::SeqCst) + 1;
        if self.cancel_on_sleep == Some(done) {
            cancel.cancel();
        }
        Ok(())
    }
}

struct PollScreen {
    frames: Vec<Image>,
    index: Arc<AtomicUsize>,
    calls: Arc<Mutex<Vec<Value>>>,
}

impl Screen for PollScreen {
    fn capture(&mut self) -> Result<Image> {
        let at = self.index.load(Ordering::SeqCst).min(self.frames.len() - 1);
        Ok(self.frames[at].clone())
    }

    fn tap(&mut self, point: Point) -> Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(json!(["tap", point.x, point.y]));
        Ok(())
    }

    fn swipe(&mut self, _start: Point, _end: Point, _duration: Duration) -> Result<()> {
        panic!("no swipe expected");
    }

    fn key(&mut self, _code: u32) -> Result<()> {
        panic!("no key expected");
    }
}

struct RecordingSource {
    scenario: Value,
    calls: Arc<Mutex<Vec<Value>>>,
}

impl FormationSource for RecordingSource {
    fn stage(&self, stage: StageId) -> Option<Value> {
        self.calls
            .lock()
            .unwrap()
            .push(json!(["load_formations", stage.to_string()]));
        let formations: Vec<Value> = formations_for(&self.scenario, stage)
            .iter()
            .map(|f| json!({"units": f.units}))
            .collect();
        (!formations.is_empty()).then(|| json!({ "formations": formations }))
    }

    fn dojo_stage(&self, _element: &str, _stage: StageId) -> Option<Value> {
        None
    }
}

struct RecordingQuick {
    calls: Arc<Mutex<Vec<Value>>>,
}

impl QuickDeploy for RecordingQuick {
    fn deploy(
        &mut self,
        units: &[Unit],
        _layout: &Layout,
        _press: &mut dyn FnMut() -> Result<()>,
        _counter: &mut dyn FnMut() -> Result<Option<u32>>,
    ) -> std::result::Result<QuickDeployOutcome, QuickDeployError> {
        let mut calls = self.calls.lock().unwrap();
        let stage = calls
            .iter()
            .rev()
            .find(|c| c[0] == "load_formations")
            .map(|c| c[1].clone())
            .unwrap();
        let index = units[0].tier - 1;
        calls.push(json!(["deploy", stage, index]));
        Ok(QuickDeployOutcome {
            count: 15,
            needed: 15,
            verified: true,
        })
    }
}

fn no_tray<'a>() -> tb_bot::ReaderFactory<'a> {
    Box::new(|| Err(TbError::InvalidInput("no tray in this test".into())))
}

struct GoldenRun {
    session: Session,
    deployer: Deployer<'static>,
    source: RecordingSource,
    calls: Arc<Mutex<Vec<Value>>>,
    clock: ManualClock,
}

fn golden_run(scenario: &Value, cancel_on_sleep: Option<usize>) -> GoldenRun {
    let frames: Vec<Image> = scenario["screens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| golden_screen(s.as_str().unwrap()))
        .collect();
    let index = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let clock = ManualClock::new();
    let mut settings = ProfileSettings::default();
    settings.coc.auto_battle = settings_of(scenario);
    let session = Session::new(
        Box::new(PollScreen {
            frames,
            index: index.clone(),
            calls: calls.clone(),
        }),
        Box::new(FakeApp::running(GAME_PACKAGE)),
        settings,
        support::templates(),
        std::env::temp_dir(),
    )
    .with_clock(Arc::new(StepClock {
        inner: clock.clone(),
        index,
        cancel_on_sleep,
    }));
    let mut session = session;
    session.ocr = ocr();
    let deployer = Deployer::new(no_tray()).with_quick(Box::new(RecordingQuick {
        calls: calls.clone(),
    }));
    GoldenRun {
        session,
        deployer,
        source: RecordingSource {
            scenario: scenario.clone(),
            calls: calls.clone(),
        },
        calls,
        clock,
    }
}

fn check_golden(name: &str) -> (Vec<Value>, AutoBattleOutcome) {
    let scenario = find_named("golden", name);
    let mut run = golden_run(&scenario, None);
    let (outcome, logs) =
        logged(|| run_auto_battle(&mut run.session, &mut run.deployer, &run.source).unwrap());
    let calls = run.calls.lock().unwrap().clone();
    assert_eq!(
        Value::Array(calls.clone()),
        scenario["calls"],
        "{name}: calls"
    );
    let sleeps: Vec<f64> = run
        .clock
        .sleeps()
        .iter()
        .map(Duration::as_secs_f64)
        .collect();
    assert_eq!(sleeps, floats(&scenario["sleeps"]), "{name}: sleeps");
    assert_eq!(
        Value::Array(logs.user_lines()),
        scenario["logs"],
        "{name}: logs"
    );
    assert_eq!(
        outcome.polls as u64,
        scenario["steps"].as_u64().unwrap(),
        "{name}: steps"
    );
    (calls, outcome)
}

#[test]
fn golden_screens_play_like_python() {
    let (calls, outcome) = check_golden("golden_screens_win_then_boss_lost");
    assert_eq!(outcome.reason, StopReason::StageLost(stage_of("15-50")));
    assert!(calls.contains(&json!(["tap", 540, 1690])));
    assert!(!calls.contains(&json!(["tap", 540, 1845])));
    let (_, outcome) = check_golden("golden_screens_kept_field");
    assert_eq!(
        outcome.reason,
        StopReason::SameScreen("defeat_title.png".into())
    );
}

#[test]
fn screen_detection_on_golden_screens_matches_python() {
    let cases = golden()["lookups"].as_array().unwrap();
    assert!(cases.len() >= 100);
    let screens: Vec<&str> = SCREENS.to_vec();
    assert_eq!(cases[0]["templates"], json!(screens));
    let mut current: Option<(String, support::Rig)> = None;
    for case in cases {
        let screen = case["screen"].as_str().unwrap();
        if current.as_ref().map(|(s, _)| s.as_str()) != Some(screen) {
            current = Some((screen.to_string(), rig(vec![golden_screen(screen)])));
        }
        let rig = &mut current.as_mut().unwrap().1;
        let names: Vec<&str> = case["templates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap())
            .collect();
        let found = rig.session.find_any(&names).unwrap().map(|(name, hit)| {
            let centre = hit.region.center();
            json!([name, centre.x, centre.y])
        });
        assert_eq!(
            found.unwrap_or(Value::Null),
            case["found"],
            "{}",
            case["id"]
        );
    }
}

#[test]
fn cancel_stops_the_loop_within_one_poll() {
    let scenario = find_named("golden", "golden_screens_win_then_boss_lost");
    let mut run = golden_run(&scenario, Some(2));
    let result = run_auto_battle(&mut run.session, &mut run.deployer, &run.source);
    assert!(matches!(result, Err(TbError::Cancelled)), "{result:?}");
    let taps: Vec<Value> = run.calls.lock().unwrap().clone();
    assert_eq!(
        taps,
        vec![json!(["tap", 110, 1815]), json!(["tap", 540, 1690])]
    );
    assert_eq!(run.clock.sleeps().len(), 2);
}

struct RecordingShell(Arc<Mutex<Vec<String>>>);

impl RootShell for RecordingShell {
    fn shell(&self, cmd: &str) -> Result<Vec<u8>> {
        self.0.lock().unwrap().push(cmd.to_string());
        Ok(b"uid=2000(shell) gid=2000(shell)".to_vec())
    }
}

fn boss_formation() -> Formation {
    Formation {
        stage: stage_of("15-50"),
        units: vec![unit(0)],
        index: 0,
        level: None,
    }
}

#[test]
fn quick_deployer_is_wired_when_a_device_shell_is_present() {
    let state = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let mut r = rig(vec![solid(1080, 1920, [0, 0, 0])]);
    let mut deployer = with_quick_deploy(
        Deployer::new(no_tray()),
        Some(RecordingShell(commands.clone())),
        state.path(),
        data.path(),
    );
    let (result, logs) = logged(|| deployer.deploy_formation(&mut r.session, &boss_formation()));
    assert_eq!(result.unwrap().count, 0);
    assert!(!commands.lock().unwrap().is_empty());
    let lines = logs.user_lines();
    assert!(
        !lines
            .iter()
            .any(|l| l[1].as_str().unwrap().contains("no device shell")),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|l| l[1]
            .as_str()
            .unwrap()
            .starts_with("Cannot read the tatari data")),
        "{lines:?}"
    );
}

#[test]
fn without_a_device_shell_deploy_falls_back_to_drag_and_drop_with_a_warning() {
    let state = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let mut r = rig(vec![solid(1080, 1920, [0, 0, 0])]);
    let (mut deployer, built) = logged(|| {
        with_quick_deploy(
            Deployer::new(no_tray()),
            None::<RecordingShell>,
            state.path(),
            data.path(),
        )
    });
    assert_eq!(
        built.user_lines(),
        vec![json!([
            "WARNING",
            "Quick deploy is not available (no device shell), deploying by drag and drop."
        ])]
    );
    let (result, logs) = logged(|| deployer.deploy_formation(&mut r.session, &boss_formation()));
    assert_eq!(result.unwrap().count, 0);
    assert!(logs.user_lines().iter().any(|l| l[1]
        .as_str()
        .unwrap()
        .starts_with("Cannot read the tatari data")));
    assert!(r.screen.inputs().is_empty());
}
