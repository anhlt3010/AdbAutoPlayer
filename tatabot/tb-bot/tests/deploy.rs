mod support;

use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tb_bot::quick_formation::RootShell;
use tb_bot::testing::{FakeApp, ManualClock};
use tb_bot::{
    load_formation_view, parse_counter, parse_typed_stage, quick_deploy_formation,
    quick_deployer_for, read_deployed_counter, read_stage, read_stage_from_screenshot,
    read_tray_element, read_tray_element_with, Bounds, CancelToken, CardRecognizer,
    CardTemplateStore, Clock, CounterReader, DeployResult, Deployer, Element, EventSink,
    FormationSource, FormationViewStatus, Layout, OcrCounter, OcrHandle, QuickDeploy,
    QuickDeployError, QuickDeployOutcome, QuickDeployStatus, Screen, Session, Sprite, StageId,
    TaskEvent, TatariDb, TrayCard, TrayReader, Unit, ViewMode, ViewSource, BATTLE_LAYOUT,
    DOJO_LAYOUT, FILL_ATTEMPTS, GAME_PACKAGE, QUICK_DEPLOY_POINT, STAGE_LABEL_BOX, VIEW_STAGE_BOX,
};
use tb_core::{Point, Result, TbError};
use tb_settings::ProfileSettings;
use tb_vision::Image;
use tracing::field::{Field, Visit};
use tracing::{span, Event, Level, Metadata};

use support::{golden_dir, golden_screen};

const WIDTH: u32 = 1080;
const HEIGHT: u32 = 1920;
const TIME_TOLERANCE: f64 = 1e-9;

fn json_file(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(golden_dir().join(name)).unwrap()).unwrap()
}

fn golden() -> &'static Value {
    static CACHE: OnceLock<Value> = OnceLock::new();
    CACHE.get_or_init(|| json_file("deploy.json"))
}

fn scenario(name: &str) -> Value {
    golden()["sequences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no scenario {name}"))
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

fn constant(name: &str) -> i64 {
    golden()["constants"][name].as_i64().unwrap()
}

type Card = (i32, i32, String, bool);

struct Model {
    layout: Layout,
    tray: HashMap<String, Vec<Vec<Card>>>,
    view: Option<String>,
    page: usize,
    glide: i64,
    glide_frames: i64,
    count: u32,
    stuck_clears: u32,
    readable: bool,
    fail_drags: HashSet<i64>,
    fail_moves: HashSet<i64>,
    drags: i64,
    moves: i64,
    field_moves: i64,
    placed: HashSet<String>,
    waiting: usize,
    teach_at: Option<f64>,
    taught: bool,
    clock: ManualClock,
    captures: usize,
    inputs: Vec<Value>,
    cancel_after: Option<(usize, CancelToken)>,
}

const ALL_VIEW: &str = "all";

fn element_points() -> Vec<(Point, Option<String>)> {
    let mut points: Vec<(Point, Option<String>)> = Element::ALL
        .iter()
        .map(|e| (e.filter_point(), Some(e.as_str().to_string())))
        .collect();
    points.push((tb_bot::ALL_FILTER_POINT, None));
    points
}

impl Model {
    fn new(scenario: &Value, clock: ManualClock) -> Self {
        let layout = if scenario["layout"] == "dojo" {
            DOJO_LAYOUT
        } else {
            BATTLE_LAYOUT
        };
        let mut tray = HashMap::new();
        for (element, pages) in scenario["tray"].as_object().unwrap() {
            let pages: Vec<Vec<Card>> = pages
                .as_array()
                .unwrap()
                .iter()
                .map(|page| {
                    page.as_array()
                        .unwrap()
                        .iter()
                        .map(|c| {
                            (
                                c[0].as_i64().unwrap() as i32,
                                c[1].as_i64().unwrap() as i32,
                                c[2].as_str().unwrap().to_string(),
                                c[3].as_bool().unwrap(),
                            )
                        })
                        .collect()
                })
                .collect();
            tray.insert(element.clone(), pages);
        }
        let set = |key: &str| -> HashSet<i64> {
            scenario[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap())
                .collect()
        };
        Self {
            layout,
            tray,
            view: None,
            page: 0,
            glide: 0,
            glide_frames: scenario["glide"].as_i64().unwrap(),
            count: scenario["start_count"].as_u64().unwrap() as u32,
            stuck_clears: scenario["stuck_clears"].as_u64().unwrap() as u32,
            readable: scenario["counter_readable"].as_bool().unwrap(),
            fail_drags: set("fail_drags"),
            fail_moves: set("fail_moves"),
            drags: 0,
            moves: 0,
            field_moves: 0,
            placed: HashSet::new(),
            waiting: scenario["waiting"].as_u64().unwrap() as usize,
            teach_at: scenario["teach_at"].as_f64(),
            taught: false,
            clock,
            captures: 0,
            inputs: Vec::new(),
            cancel_after: None,
        }
    }

    fn pages(&self) -> Vec<Vec<Card>> {
        self.tray
            .get(self.view.as_deref().unwrap_or(ALL_VIEW))
            .cloned()
            .unwrap_or_default()
    }

    fn tick(&mut self) {
        let now = self.clock.elapsed().as_secs_f64();
        if let Some(at) = self.teach_at {
            if !self.taught && now >= at {
                self.taught = true;
                self.waiting = 0;
            }
        }
    }

    fn frame(&mut self) -> Image {
        self.captures += 1;
        let split = constant("split_y") as usize;
        let field = (constant("field_base")
            + (constant("field_step") * self.field_moves) % constant("field_wrap"))
            as u8;
        let tray = (constant("tray_base")
            + constant("tray_step") * self.page as i64
            + constant("glide_step") * self.glide) as u8;
        if self.glide > 0 {
            self.glide -= 1;
        }
        let stride = WIDTH as usize * 3;
        let mut data = vec![field; stride * HEIGHT as usize];
        data[split * stride..].fill(tray);
        Image::new(WIDTH, HEIGHT, data).unwrap()
    }

    fn visible(&mut self) -> Vec<TrayCard> {
        self.tick();
        let pages = self.pages();
        let Some(page) = pages.get(self.page) else {
            return Vec::new();
        };
        page.iter()
            .map(|(x, y, id, teach)| {
                let hidden = self.placed.contains(id) || (*teach && !self.taught);
                (Point::new(*x, *y), (!hidden).then(|| id.clone()))
            })
            .collect()
    }

    fn after_input(&mut self) {
        if let Some((limit, token)) = &self.cancel_after {
            if self.inputs.len() >= *limit {
                token.cancel();
            }
        }
    }

    fn tap(&mut self, point: Point) {
        self.inputs.push(json!(["tap", point.x, point.y]));
        self.after_input();
        if point == self.layout.clear_field_point {
            if self.stuck_clears > 0 {
                self.stuck_clears -= 1;
            } else {
                self.count = 0;
                self.placed.clear();
            }
            return;
        }
        if let Some((_, view)) = element_points().into_iter().find(|(p, _)| *p == point) {
            self.view = view;
            self.page = 0;
            self.glide = self.glide_frames;
        }
    }

    fn swipe(&mut self, start: Point, end: Point, duration: Duration) {
        self.inputs.push(json!([
            "swipe",
            start.x,
            start.y,
            end.x,
            end.y,
            duration.as_secs_f64()
        ]));
        self.after_input();
        let split = constant("split_y") as i32;
        let scroll_y = self.layout.scroll_y;
        if start.y == scroll_y && end.y == scroll_y {
            let last = self.pages().len().saturating_sub(1) as i64;
            let step = if start.x > end.x { 1 } else { -1 };
            let page = (self.page as i64 + step).clamp(0, last) as usize;
            if page != self.page {
                self.page = page;
                self.glide = self.glide_frames;
            }
            return;
        }
        if start.y >= split && end.y < split {
            self.drags += 1;
            if self.fail_drags.contains(&self.drags) {
                return;
            }
            self.count += 1;
            let pages = self.pages();
            if let Some(page) = pages.get(self.page) {
                for (x, y, id, _) in page {
                    if (*x, *y) == (start.x, start.y) {
                        self.placed.insert(id.clone());
                    }
                }
            }
            return;
        }
        if start.y < split && end.y < split {
            self.moves += 1;
            if !self.fail_moves.contains(&self.moves) {
                self.field_moves += 1;
            }
        }
    }
}

type Shared = Arc<Mutex<Model>>;

struct FakeScreen(Shared);

impl Screen for FakeScreen {
    fn capture(&mut self) -> Result<Image> {
        Ok(self.0.lock().unwrap().frame())
    }

    fn tap(&mut self, point: Point) -> Result<()> {
        self.0.lock().unwrap().tap(point);
        Ok(())
    }

    fn swipe(&mut self, start: Point, end: Point, duration: Duration) -> Result<()> {
        self.0.lock().unwrap().swipe(start, end, duration);
        Ok(())
    }

    fn key(&mut self, _code: u32) -> Result<()> {
        Ok(())
    }
}

struct FakeTray(Shared);

impl TrayReader for FakeTray {
    fn cards(
        &mut self,
        _screenshot: &Image,
        _layout: &Layout,
        _element: Option<Element>,
    ) -> Vec<TrayCard> {
        self.0.lock().unwrap().visible()
    }

    fn waiting_count(&mut self) -> usize {
        let mut model = self.0.lock().unwrap();
        model.tick();
        model.waiting
    }
}

struct FakeCounter(Shared);

impl CounterReader for FakeCounter {
    fn read(&mut self, _crop: &Image) -> Result<Option<u32>> {
        let model = self.0.lock().unwrap();
        Ok(model.readable.then_some(model.count))
    }
}

struct Run {
    model: Shared,
    session: Session,
    deployer: Deployer<'static>,
    clock: ManualClock,
    events: std::sync::mpsc::Receiver<TaskEvent>,
}

fn units_of(scenario: &Value) -> Vec<Unit> {
    scenario["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| {
            let evolution_id = u[0].as_str().unwrap();
            let (tatari_id, tier) = evolution_id.rsplit_once('-').unwrap();
            Unit {
                row: u[1].as_u64().unwrap() as u32,
                col: u[2].as_u64().unwrap() as u32,
                tatari_id: tatari_id.to_string(),
                evolution_id: evolution_id.to_string(),
                tier: tier.parse().unwrap(),
                glitter: false,
                name: String::new(),
            }
        })
        .collect()
}

fn formation_of(scenario: &Value) -> tb_bot::Formation {
    tb_bot::Formation {
        stage: StageId {
            chapter: 15,
            number: 50,
        },
        units: units_of(scenario),
        index: 0,
        level: None,
    }
}

fn session_with(
    screen: Box<dyn Screen>,
    settings: ProfileSettings,
    clock: Arc<dyn Clock>,
) -> Session {
    Session::new(
        screen,
        Box::new(FakeApp::running(GAME_PACKAGE)),
        settings,
        support::templates(),
        std::env::temp_dir().join("tb-bot-no-models"),
    )
    .with_clock(clock)
}

fn run_for(scenario: &Value) -> Run {
    let clock = ManualClock::new();
    let model = Arc::new(Mutex::new(Model::new(scenario, clock.clone())));
    let mut settings = ProfileSettings::default();
    settings.coc.auto_battle.tray_settle_poll_seconds = scenario["tray_poll"].as_f64().unwrap();
    settings.coc.auto_battle.card_teaching_wait_seconds =
        scenario["teach_wait"].as_u64().unwrap() as u32;
    let (events, rx) = EventSink::channel();
    let session = session_with(
        Box::new(FakeScreen(model.clone())),
        settings,
        Arc::new(clock.clone()),
    )
    .with_events(events);
    let layout = model.lock().unwrap().layout;
    let tray = model.clone();
    let deployer = Deployer::new(Box::new(move || {
        Ok(Box::new(FakeTray(tray.clone())) as Box<dyn TrayReader>)
    }))
    .with_layout(layout)
    .with_counter(Box::new(FakeCounter(model.clone())));
    Run {
        model,
        session,
        deployer,
        clock,
        events: rx,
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
    fn user_lines(&self) -> Vec<(String, String)> {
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
                (name.to_string(), message.clone())
            })
            .collect()
    }

    fn all(&self) -> Vec<(Level, String)> {
        self.0.lock().unwrap().clone()
    }
}

fn logged<T>(f: impl FnOnce() -> T) -> (T, Collector) {
    let collector = Collector::default();
    let value = tracing::subscriber::with_default(collector.clone(), f);
    (value, collector)
}

fn golden_lines(scenario: &Value) -> Vec<(String, String)> {
    scenario["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l[0].as_str().unwrap().to_string(),
                l[1].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn floats(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

fn assert_sleeps(clock: &ManualClock, expected: &[f64]) {
    let sleeps: Vec<f64> = clock.sleeps().iter().map(Duration::as_secs_f64).collect();
    assert_eq!(sleeps.len(), expected.len(), "{sleeps:?} vs {expected:?}");
    for (got, want) in sleeps.iter().zip(expected) {
        assert!(
            (got - want).abs() < TIME_TOLERANCE,
            "{sleeps:?} vs {expected:?}"
        );
    }
}

fn result_json(result: &DeployResult) -> Value {
    json!({"count": result.count, "needed": result.needed, "blocked": result.blocked})
}

fn check_against_golden(name: &str) -> (Run, DeployResult, Collector) {
    let scenario = scenario(name);
    let mut run = run_for(&scenario);
    let formation = formation_of(&scenario);
    let (result, logs) = logged(|| {
        run.deployer
            .deploy_formation_by_drag(&mut run.session, &formation)
            .unwrap()
    });
    let model = run.model.lock().unwrap();
    assert_eq!(
        Value::Array(model.inputs.clone()),
        scenario["inputs"],
        "{name}: inputs"
    );
    assert_eq!(
        model.captures,
        scenario["captures"].as_u64().unwrap() as usize,
        "{name}: captures"
    );
    drop(model);
    assert_sleeps(&run.clock, &floats(&scenario["sleeps"]));
    assert_eq!(result_json(&result), scenario["result"], "{name}: result");
    assert_eq!(logs.user_lines(), golden_lines(&scenario), "{name}: logs");
    let events: Vec<Value> = run
        .events
        .try_iter()
        .map(|TaskEvent::OpenCardTeaching { viewer_mode }| Value::from(viewer_mode))
        .collect();
    assert_eq!(Value::Array(events), scenario["events"], "{name}: events");
    (run, result, logs)
}

#[test]
fn every_recorded_sequence_matches_python() {
    for scenario in golden()["sequences"].as_array().unwrap() {
        check_against_golden(scenario["name"].as_str().unwrap());
    }
}

fn drags(inputs: &[Value]) -> Vec<Value> {
    inputs
        .iter()
        .filter(|i| {
            i[0] == "swipe" && i[2].as_i64().unwrap() >= 1180 && i[4].as_i64().unwrap() < 1180
        })
        .cloned()
        .collect()
}

#[test]
fn drag_checked_against_counter_and_repeated_once() {
    let mut scenario = scenario("clear_stuck");
    scenario["start_count"] = json!(0);
    scenario["stuck_clears"] = json!(0);
    scenario["fail_drags"] = json!([1]);
    let mut run = run_for(&scenario);
    let (result, logs) = logged(|| {
        run.deployer
            .deploy_formation_by_drag(&mut run.session, &formation_of(&scenario))
            .unwrap()
    });
    assert_eq!(
        result,
        DeployResult {
            count: 1,
            needed: 1,
            blocked: false
        }
    );
    let inputs = run.model.lock().unwrap().inputs.clone();
    assert_eq!(
        drags(&inputs),
        vec![
            json!(["swipe", 110, 1285, 300, 490, 0.6]),
            json!(["swipe", 110, 1285, 300, 490, 0.6])
        ]
    );
    assert!(logs.user_lines().contains(&(
        "WARNING".to_string(),
        "The drag from (110, 1285) did not register, trying again.".to_string()
    )));
}

#[test]
fn fill_rounds_stop_at_five() {
    assert_eq!(FILL_ATTEMPTS, 5);
    let (run, result, logs) = check_against_golden("never_registers");
    assert_eq!(
        result,
        DeployResult {
            count: 0,
            needed: 1,
            blocked: false
        }
    );
    assert!(!result.complete());
    let inputs = run.model.lock().unwrap().inputs.clone();
    assert_eq!(drags(&inputs).len(), 2 * (1 + FILL_ATTEMPTS));
    let rounds: Vec<String> = logs
        .user_lines()
        .into_iter()
        .filter(|(_, m)| m.starts_with("Bù quân lần"))
        .map(|(_, m)| m)
        .collect();
    assert_eq!(rounds.len(), FILL_ATTEMPTS);
    assert_eq!(rounds[4], "Bù quân lần 5/5: còn thiếu 1 quân.");
}

#[test]
fn blocked_when_cards_wait_after_timeout() {
    let (run, result, logs) = check_against_golden("teaching_timeout");
    assert!(result.blocked);
    assert!(!result.complete());
    assert_sleeps(&run.clock, &floats(&scenario("teaching_timeout")["sleeps"]));
    let lines = logs.user_lines();
    assert!(lines.contains(&(
        "INFO".to_string(),
        "Có 2 thẻ chưa nhận ra, mở cửa sổ đội hình để chỉ cho bot.".to_string()
    )));
    assert!(lines.contains(&(
        "WARNING".to_string(),
        "Chờ 5s mà vẫn còn thẻ chưa nhận ra.".to_string()
    )));
    assert!(lines.contains(&(
        "WARNING".to_string(),
        "Đã xếp 1/1 quân, còn thẻ chưa nhận ra: bỏ đội hình này.".to_string()
    )));
}

#[test]
fn teaching_second_pass_places_the_taught_cards_without_clearing() {
    let (run, result, logs) = check_against_golden("teaching_second_pass");
    assert!(result.complete());
    let inputs = run.model.lock().unwrap().inputs.clone();
    let clears = inputs
        .iter()
        .filter(|i| **i == json!(["tap", 1000, 880]))
        .count();
    assert_eq!(clears, 1);
    assert!(logs.user_lines().contains(&(
        "INFO".to_string(),
        "Đã xếp 2/2 quân của đội hình.".to_string()
    )));
}

#[test]
fn open_card_teaching_event_names_the_mode() {
    for (name, mode) in [
        ("teaching_second_pass", "battle"),
        ("dojo_teaching", "dojo"),
    ] {
        let scenario = scenario(name);
        let mut run = run_for(&scenario);
        run.deployer
            .deploy_formation_by_drag(&mut run.session, &formation_of(&scenario))
            .unwrap();
        let events: Vec<TaskEvent> = run.events.try_iter().collect();
        assert_eq!(
            events,
            vec![TaskEvent::OpenCardTeaching {
                viewer_mode: mode.to_string()
            }]
        );
    }
}

#[test]
fn dojo_deploy_uses_the_dojo_coordinates() {
    let (run, _, _) = check_against_golden("dojo");
    let inputs = run.model.lock().unwrap().inputs.clone();
    assert_eq!(inputs[0], json!(["tap", 1000, 1040]));
    assert_eq!(
        drags(&inputs),
        vec![
            json!(["swipe", 337, 1354, 654, 634, 0.6]),
            json!(["swipe", 132, 1354, 429, 634, 0.6])
        ]
    );
    assert!(inputs.contains(&json!(["swipe", 654, 634, 654, 747, 0.6])));
    assert!(inputs.iter().all(|i| i[0] != "tap" || i[2] != 1665));
}

struct TeachingClock {
    inner: ManualClock,
    crop: PathBuf,
    taught_after: usize,
}

impl Clock for TeachingClock {
    fn now(&self) -> Instant {
        self.inner.now()
    }

    fn sleep(&self, duration: Duration, cancel: &CancelToken) -> Result<()> {
        self.inner.sleep(duration, cancel)?;
        if self.inner.sleeps().len() >= self.taught_after {
            let _ = std::fs::remove_file(&self.crop);
        }
        Ok(())
    }
}

#[test]
fn card_teaching_wait_polls_the_crop_folder_every_second() {
    let dir = tempfile::tempdir().unwrap();
    let crops = dir.path().join(tb_bot::UNRECOGNIZED_DIR_NAME);
    std::fs::create_dir_all(&crops).unwrap();
    let crop = crops.join("grass_abc.png");
    std::fs::write(
        &crop,
        golden_screen("prep_screen_cleared.png")
            .crop(Bounds::new(0, 0, 8, 8).region())
            .unwrap()
            .to_png()
            .unwrap(),
    )
    .unwrap();
    let inner = ManualClock::new();
    let clock = TeachingClock {
        inner: inner.clone(),
        crop,
        taught_after: 3,
    };
    let (events, rx) = EventSink::channel();
    let scenario = scenario("clear_stuck");
    let model = Arc::new(Mutex::new(Model::new(&scenario, inner.clone())));
    let mut session = session_with(
        Box::new(FakeScreen(model)),
        ProfileSettings::default(),
        Arc::new(clock),
    )
    .with_events(events);
    let mut recognizer = Some(CardRecognizer::new(
        Arc::new(TatariDb::new(Vec::new())),
        CardTemplateStore::new(dir.path().join(tb_bot::TEMPLATE_DIR_NAME)),
        Some(crops),
    ));
    let mut deployer = Deployer::new(Box::new(move || {
        recognizer
            .take()
            .map(|r| Box::new(r) as Box<dyn TrayReader>)
            .ok_or_else(|| TbError::InvalidInput("made twice".into()))
    }));
    let (taught, logs) = logged(|| deployer.await_card_teaching(&mut session).unwrap());
    assert!(taught);
    assert_eq!(inner.sleeps(), vec![Duration::from_secs(1); 3]);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        vec![TaskEvent::OpenCardTeaching {
            viewer_mode: "battle".into()
        }]
    );
    assert_eq!(
        logs.user_lines(),
        vec![(
            "INFO".to_string(),
            "Có 1 thẻ chưa nhận ra, mở cửa sổ đội hình để chỉ cho bot.".to_string()
        )]
    );
}

#[test]
fn cancellation_mid_deploy_stops_at_once() {
    let scenario = scenario("two_elements");
    let mut run = run_for(&scenario);
    let token = run.session.cancel.clone();
    run.model.lock().unwrap().cancel_after = Some((5, token));
    let result = run
        .deployer
        .deploy_formation_by_drag(&mut run.session, &formation_of(&scenario));
    assert!(matches!(result, Err(TbError::Cancelled)), "{result:?}");
    assert_eq!(run.model.lock().unwrap().inputs.len(), 5);
}

enum Behaviour {
    Verified(u32, usize),
    Unverified,
    Fail(QuickDeployError),
}

struct FakeQuick {
    behaviour: Behaviour,
    calls: Arc<Mutex<Vec<Layout>>>,
}

impl QuickDeploy for FakeQuick {
    fn deploy(
        &mut self,
        units: &[Unit],
        layout: &Layout,
        press: &mut dyn FnMut() -> Result<()>,
        counter: &mut dyn FnMut() -> Result<Option<u32>>,
    ) -> std::result::Result<QuickDeployOutcome, QuickDeployError> {
        self.calls.lock().unwrap().push(*layout);
        match &self.behaviour {
            Behaviour::Fail(error) => Err(error.clone()),
            Behaviour::Verified(count, needed) => {
                press().unwrap();
                counter().unwrap();
                Ok(QuickDeployOutcome {
                    count: *count,
                    needed: *needed,
                    verified: true,
                })
            }
            Behaviour::Unverified => {
                press().unwrap();
                let _ = counter();
                Ok(QuickDeployOutcome {
                    count: 0,
                    needed: units.len(),
                    verified: false,
                })
            }
        }
    }
}

fn quick_run(
    name: &str,
    behaviour: Behaviour,
) -> (
    Run,
    Result<DeployResult>,
    Collector,
    Arc<Mutex<Vec<Layout>>>,
) {
    let scenario = scenario(name);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let run = run_for(&scenario);
    let mut run = Run {
        deployer: run.deployer.with_quick(Box::new(FakeQuick {
            behaviour,
            calls: calls.clone(),
        })),
        ..run
    };
    let formation = formation_of(&scenario);
    let (result, logs) = logged(|| run.deployer.deploy_formation(&mut run.session, &formation));
    (run, result, logs, calls)
}

fn assert_fallback(
    name: &str,
    behaviour: Behaviour,
    pressed: bool,
    first_line: Option<(&str, &str)>,
) {
    let scenario = scenario(name);
    let (run, result, logs, calls) = quick_run(name, behaviour);
    assert_eq!(calls.lock().unwrap().len(), 1);
    let model = run.model.lock().unwrap();
    let mut expected = Vec::new();
    if pressed {
        expected.push(json!(["tap", QUICK_DEPLOY_POINT.x, QUICK_DEPLOY_POINT.y]));
    }
    expected.extend(scenario["inputs"].as_array().unwrap().iter().cloned());
    assert_eq!(model.inputs, expected);
    let captures = scenario["captures"].as_u64().unwrap() as usize + usize::from(pressed);
    assert_eq!(model.captures, captures);
    assert_eq!(result_json(&result.unwrap()), scenario["result"]);
    let mut lines = golden_lines(&scenario);
    if let Some((level, message)) = first_line {
        lines.insert(0, (level.to_string(), message.to_string()));
    }
    assert_eq!(logs.user_lines(), lines);
}

#[test]
fn quick_deploy_is_tried_first_and_used_when_verified() {
    let (run, result, _, calls) = quick_run("two_elements", Behaviour::Verified(3, 4));
    assert_eq!(
        result.unwrap(),
        DeployResult {
            count: 3,
            needed: 4,
            blocked: false
        }
    );
    assert_eq!(*calls.lock().unwrap(), vec![BATTLE_LAYOUT]);
    assert_eq!(
        run.model.lock().unwrap().inputs,
        vec![json!(["tap", 390, 1800])]
    );
}

#[test]
fn dojo_quick_deploy_gets_the_dojo_layout() {
    let (_, result, _, calls) = quick_run("dojo", Behaviour::Verified(2, 2));
    assert!(result.unwrap().complete());
    assert_eq!(*calls.lock().unwrap(), vec![DOJO_LAYOUT]);
}

#[test]
fn unverified_quick_deploy_falls_back_to_drag_and_drop() {
    assert_fallback(
        "two_elements",
        Behaviour::Unverified,
        true,
        Some((
            "WARNING",
            "Quick deploy could not be confirmed by the counter, deploying by drag and drop.",
        )),
    );
    assert_fallback(
        "dojo",
        Behaviour::Unverified,
        true,
        Some((
            "WARNING",
            "Quick deploy could not be confirmed by the counter, deploying by drag and drop.",
        )),
    );
}

#[test]
fn quick_deploy_error_falls_back_to_drag_and_drop() {
    assert_fallback(
        "two_elements",
        Behaviour::Fail(QuickDeployError::General("no root".into())),
        false,
        Some((
            "WARNING",
            "Quick deploy is not available (no root), deploying by drag and drop.",
        )),
    );
}

#[test]
fn unsupported_build_falls_back_and_is_told_once() {
    let message = "Quick deploy không dùng được: game 9.9. Bot xếp đội hình bằng kéo thả; hãy \
                   cập nhật AdbAutoPlayer khi có bản hỗ trợ phiên bản game mới.";
    assert_fallback(
        "flaky_fill",
        Behaviour::Fail(QuickDeployError::UnsupportedBuild("game 9.9".into())),
        false,
        Some(("INFO", message)),
    );
    let scenario = scenario("clear_stuck");
    let mut run = run_for(&scenario);
    let mut deployer = run.deployer.with_quick(Box::new(FakeQuick {
        behaviour: Behaviour::Fail(QuickDeployError::UnsupportedBuild("game 9.9".into())),
        calls: Arc::new(Mutex::new(Vec::new())),
    }));
    let formation = formation_of(&scenario);
    let (_, logs) = logged(|| {
        deployer
            .deploy_formation(&mut run.session, &formation)
            .unwrap();
        deployer
            .deploy_formation(&mut run.session, &formation)
            .unwrap();
    });
    let told: Vec<Level> = logs
        .all()
        .into_iter()
        .filter(|(_, m)| m.starts_with("Quick deploy không dùng được"))
        .map(|(l, _)| l)
        .collect();
    assert_eq!(told, vec![Level::INFO, Level::DEBUG]);
}

#[test]
fn quick_deploy_device_failure_is_an_error() {
    let (run, result, _, _) = quick_run(
        "two_elements",
        Behaviour::Fail(QuickDeployError::Device("device offline".into())),
    );
    assert!(result.is_err());
    assert!(run.model.lock().unwrap().inputs.is_empty());
}

#[test]
fn read_stage_from_golden_crop() {
    let ocr = ocr();
    for case in json_file("ocr.json").as_array().unwrap() {
        let kind = case["kind"].as_str().unwrap();
        if kind != "stage_label" && kind != "view_stage" {
            continue;
        }
        let crop = Image::from_png(
            &std::fs::read(golden_dir().join(case["crop_png"].as_str().unwrap())).unwrap(),
        )
        .unwrap();
        let text = ocr.extract_text(&crop).unwrap();
        assert_eq!(text, case["text"].as_str().unwrap(), "{}", case["id"]);
        let expected = case["parsed"].as_object().map(|p| StageId {
            chapter: p["chapter"].as_u64().unwrap() as u32,
            number: p["number"].as_u64().unwrap() as u32,
        });
        assert_eq!(StageId::parse(&text), expected, "{}", case["id"]);
        let screen = golden_screen(case["screenshot"].as_str().unwrap());
        let read = if kind == "stage_label" {
            read_stage(&ocr, &screen).unwrap()
        } else {
            read_stage_from_screenshot(&ocr, &screen, VIEW_STAGE_BOX).unwrap()
        };
        assert_eq!(read, expected, "{}", case["id"]);
    }
    assert_eq!(STAGE_LABEL_BOX, Bounds::new(380, 25, 550, 95));
    assert_eq!(VIEW_STAGE_BOX, Bounds::new(380, 25, 600, 95));
}

#[test]
fn counter_regex_reads_n_of_15() {
    for case in golden()["counter"].as_array().unwrap() {
        let expected = case["value"].as_u64().map(|v| v as u32);
        assert_eq!(
            parse_counter(case["text"].as_str().unwrap()),
            expected,
            "{case}"
        );
    }
    let mut counter = OcrCounter::new(ocr());
    for case in json_file("ocr.json").as_array().unwrap() {
        if case["kind"] != "counter" {
            continue;
        }
        let crop = Image::from_png(
            &std::fs::read(golden_dir().join(case["crop_png"].as_str().unwrap())).unwrap(),
        )
        .unwrap();
        let expected = case["parsed"]["deployed"].as_u64().map(|v| v as u32);
        assert_eq!(counter.read(&crop).unwrap(), expected, "{}", case["id"]);
    }
}

#[test]
fn dojo_labels_and_counters_match_python() {
    let ocr = ocr();
    let mut counter = OcrCounter::new(ocr.clone());
    for case in golden()["dojo_labels"].as_array().unwrap() {
        let screen = golden_screen(case["screen"].as_str().unwrap());
        let dojo = case["stage_text"].is_string();
        let layout = if dojo { DOJO_LAYOUT } else { BATTLE_LAYOUT };
        let expected = case["counter"].as_u64().map(|v| v as u32);
        assert_eq!(
            read_deployed_counter(&mut counter, &screen, &layout).unwrap(),
            expected,
            "{case}"
        );
        if dojo {
            let crop = screen.crop(DOJO_LAYOUT.stage_label_box.region()).unwrap();
            assert_eq!(
                ocr.extract_text(&crop).unwrap(),
                case["stage_text"].as_str().unwrap()
            );
            let stage = read_stage_from_screenshot(&ocr, &screen, DOJO_LAYOUT.stage_label_box)
                .unwrap()
                .map(|s| s.to_string());
            assert_eq!(Value::from(stage), case["stage"], "{case}");
        }
    }
}

#[test]
fn typed_stages_normalise_dashes() {
    for case in golden()["typed_stage"].as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        let typed = parse_typed_stage(text).map(|s| s.to_string());
        let raw = StageId::parse(text).map(|s| s.to_string());
        assert_eq!(Value::from(typed), case["typed"], "{text:?}");
        assert_eq!(Value::from(raw), case["raw"], "{text:?}");
    }
}

#[test]
fn tray_element_votes_match_python() {
    for case in golden()["tray_element"].as_array().unwrap() {
        let screen = golden_screen(case["screen"].as_str().unwrap());
        let layout = if case["layout"] == "dojo" {
            DOJO_LAYOUT
        } else {
            BATTLE_LAYOUT
        };
        let mut votes: Vec<Value> = Vec::new();
        let element = match case["scripted"].as_array() {
            None => {
                let mut real = |icon: &Image| {
                    let element = tb_bot::classify_element(icon);
                    votes.push(Value::from(element.map(Element::as_str)));
                    element
                };
                let element = read_tray_element_with(&screen, &layout, &mut real);
                if case["layout"] == "dojo" {
                    assert_eq!(read_tray_element(&screen, &layout), element);
                }
                element
            }
            Some(scripted) => {
                let mut answers = scripted.iter();
                let mut fake = |_: &Image| {
                    let element = answers
                        .next()
                        .and_then(Value::as_str)
                        .and_then(Element::from_name);
                    votes.push(Value::from(element.map(Element::as_str)));
                    element
                };
                read_tray_element_with(&screen, &layout, &mut fake)
            }
        };
        assert_eq!(Value::Array(votes), case["votes"], "{case}");
        assert_eq!(
            Value::from(element.map(Element::as_str)),
            case["element"],
            "{case}"
        );
    }
}

struct FakeCounterValue(Option<u32>);

impl CounterReader for FakeCounterValue {
    fn read(&mut self, _crop: &Image) -> Result<Option<u32>> {
        Ok(self.0)
    }
}

fn quick_units() -> Vec<Unit> {
    units_of(&scenario("two_elements"))
}

fn quick_formation_status(
    grab_ok: bool,
    counter: Option<u32>,
    behaviour: Behaviour,
    mode: ViewMode,
) -> (tb_bot::QuickDeployResponse, usize, Vec<Layout>, Collector) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut quick = FakeQuick {
        behaviour,
        calls: calls.clone(),
    };
    let mut presses = 0;
    let mut grab = || -> Result<Image> {
        if grab_ok {
            Ok(Image::new(WIDTH, HEIGHT, vec![0; (WIDTH * HEIGHT * 3) as usize]).unwrap())
        } else {
            Err(TbError::Adb("no device".into()))
        }
    };
    let mut reader = FakeCounterValue(counter);
    let (response, logs) = logged(|| {
        let mut press = || -> Result<()> {
            presses += 1;
            Ok(())
        };
        quick_deploy_formation(
            &quick_units(),
            &mut grab,
            &mut reader,
            &mut quick,
            &mut press,
            mode,
        )
    });
    let calls = calls.lock().unwrap().clone();
    (response, presses, calls, logs)
}

#[test]
fn quick_deploy_formation_statuses() {
    let (r, presses, calls, _) =
        quick_formation_status(true, None, Behaviour::Verified(4, 4), ViewMode::Battle);
    assert_eq!(r.status, QuickDeployStatus::NotOnPreparation);
    assert_eq!((presses, calls.len()), (0, 0));

    let (r, presses, calls, _) =
        quick_formation_status(false, Some(0), Behaviour::Verified(4, 4), ViewMode::Battle);
    assert_eq!(r.status, QuickDeployStatus::NoDevice);
    assert_eq!((presses, calls.len()), (0, 0));

    let (r, presses, calls, _) =
        quick_formation_status(true, Some(0), Behaviour::Verified(4, 4), ViewMode::Battle);
    assert_eq!((r.status, r.count, r.needed), (QuickDeployStatus::Ok, 4, 4));
    assert_eq!((presses, calls), (1, vec![BATTLE_LAYOUT]));

    let (r, _, calls, _) =
        quick_formation_status(true, Some(0), Behaviour::Verified(3, 4), ViewMode::Dojo);
    assert_eq!(r.status, QuickDeployStatus::Partial);
    assert_eq!(calls, vec![DOJO_LAYOUT]);

    let (r, _, _, _) =
        quick_formation_status(true, Some(0), Behaviour::Unverified, ViewMode::Battle);
    assert_eq!(r.status, QuickDeployStatus::Unverified);

    for error in [
        QuickDeployError::UnsupportedBuild("old game".into()),
        QuickDeployError::UnsupportedLayout("old game".into()),
    ] {
        let (r, _, _, _) =
            quick_formation_status(true, Some(0), Behaviour::Fail(error), ViewMode::Battle);
        assert_eq!(r.status, QuickDeployStatus::Unsupported);
        assert_eq!(r.message.as_deref(), Some("old game"));
    }

    let (r, _, _, logs) = quick_formation_status(
        true,
        Some(0),
        Behaviour::Fail(QuickDeployError::RootUnavailable("su: not found".into())),
        ViewMode::Battle,
    );
    assert_eq!(r.status, QuickDeployStatus::Failed);
    assert_eq!(r.message.as_deref(), Some("su: not found"));
    assert!(logs.user_lines().is_empty());

    let (r, _, _, logs) = quick_formation_status(
        true,
        Some(0),
        Behaviour::Fail(QuickDeployError::Interaction("tap failed".into())),
        ViewMode::Battle,
    );
    assert_eq!(r.status, QuickDeployStatus::Failed);
    assert_eq!(r.message.as_deref(), Some("tap failed"));
    assert!(logs.user_lines()[0].1.starts_with("Quick deploy failed: "));

    let json = serde_json::to_value(&r).unwrap();
    assert_eq!(json["status"], "failed");
    let (r, _, _, _) = quick_formation_status(true, None, Behaviour::Unverified, ViewMode::Battle);
    assert_eq!(
        serde_json::to_value(&r).unwrap(),
        json!({"status": "not_on_preparation", "count": 0, "needed": 0, "message": null})
    );
}

struct NoShell;

impl RootShell for NoShell {
    fn shell(&self, _cmd: &str) -> Result<Vec<u8>> {
        Err(TbError::Adb("no device".into()))
    }
}

#[test]
fn quick_deployer_reads_the_override_file_next_to_the_mapping() {
    let data = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut missing = quick_deployer_for(NoShell, state.path(), data.path());
    assert_eq!(
        missing.mapping().override_file(),
        Some(data.path().join("tatari_to_tid.override.json").as_path())
    );
    let error = missing.mapping().tid("custom-1").unwrap_err();
    assert!(error
        .message()
        .ends_with("add it to tatari_to_tid.override.json"));
    std::fs::write(
        data.path().join("tatari_to_tid.override.json"),
        r#"{"custom-1": 77}"#,
    )
    .unwrap();
    let mut deployer = quick_deployer_for(NoShell, state.path(), data.path());
    assert_eq!(deployer.mapping().tid("custom-1").unwrap(), 77);
}

struct FakeSource {
    stages: HashMap<String, Value>,
    dojo: HashMap<(String, String), Value>,
    db: Option<Arc<TatariDb>>,
    forgot: Mutex<usize>,
}

impl FormationSource for FakeSource {
    fn stage(&self, stage: StageId) -> Option<Value> {
        self.stages.get(&stage.to_string()).cloned()
    }

    fn dojo_stage(&self, element: &str, stage: StageId) -> Option<Value> {
        self.dojo
            .get(&(element.to_string(), stage.to_string()))
            .cloned()
    }
}

impl ViewSource for FakeSource {
    fn db(&self) -> Result<Arc<TatariDb>> {
        self.db
            .clone()
            .ok_or_else(|| TbError::InvalidInput("no db".into()))
    }

    fn forget_memo(&self) {
        *self.forgot.lock().unwrap() += 1;
    }
}

fn formation_json() -> Value {
    json!({"formations": [{"level": 3, "units": [
        {"row": 1, "col": 1, "tatari_id": "grass-4", "evolution_id": "grass-4-2",
         "tier": 2, "glitter": false, "name": "Leafy"}
    ]}]})
}

fn source() -> FakeSource {
    let sprite = Sprite {
        evolution_id: "grass-4-2".into(),
        tatari_id: "grass-4".into(),
        element: "grass".into(),
        tier: 2,
        glitter: false,
        image_path: golden_dir().join("screens").join("prep_screen_cleared.png"),
    };
    FakeSource {
        stages: HashMap::from([("15-50".to_string(), formation_json())]),
        dojo: HashMap::from([(("grass".to_string(), "4-2".to_string()), formation_json())]),
        db: Some(Arc::new(TatariDb::new(vec![sprite]))),
        forgot: Mutex::new(0),
    }
}

fn decode_base64(text: &str) -> Vec<u8> {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bits = 0u32;
    let mut count = 0;
    let mut out = Vec::new();
    for byte in text.bytes().filter(|b| *b != b'=') {
        let value = alphabet.iter().position(|a| *a == byte).unwrap() as u32;
        bits = (bits << 6) | value;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

fn view(
    text: Option<&str>,
    screen: Option<&str>,
    mode: ViewMode,
    element: Option<&str>,
    source: &FakeSource,
) -> tb_bot::FormationViewResponse {
    let mut grab = || -> Result<Image> {
        match screen {
            Some(name) => Ok(golden_screen(name)),
            None => Err(TbError::Adb("no device".into())),
        }
    };
    load_formation_view(text, &mut grab, &ocr(), source, mode, element, false).unwrap()
}

#[test]
fn load_formation_view_statuses() {
    let source = source();
    let ok = view(Some("15\u{2013}50"), None, ViewMode::Battle, None, &source);
    assert_eq!(ok.status, FormationViewStatus::Ok);
    let value = serde_json::to_value(&ok).unwrap();
    assert_eq!(value["stage"], "15-50");
    assert_eq!(value["mode"], "battle");
    assert_eq!(value["element"], Value::Null);
    assert_eq!(
        value["formations"],
        json!([{"level": 3, "units": [{"row": 1, "col": 1, "tatari_id": "grass-4",
            "evolution_id": "grass-4-2", "name": "Leafy", "tier": 2, "glitter": false}]}])
    );
    let uri = value["sprites"]["grass-4-2"].as_str().unwrap();
    let png = decode_base64(uri.strip_prefix("data:image/png;base64,").unwrap());
    let sprite = Image::from_png(&png).unwrap();
    assert_eq!((sprite.width, sprite.height), (54, 96));

    let none = view(Some("15-51"), None, ViewMode::Battle, None, &source);
    assert_eq!(none.status, FormationViewStatus::NoFormation);
    assert_eq!(none.stage.as_deref(), Some("15-51"));
    assert_eq!(
        view(Some("abc"), None, ViewMode::Battle, None, &source).status,
        FormationViewStatus::StageInvalid
    );
    assert_eq!(
        view(None, None, ViewMode::Battle, None, &source).status,
        FormationViewStatus::NoDevice
    );
    assert_eq!(
        view(
            None,
            Some("camp_screen.png"),
            ViewMode::Battle,
            None,
            &source
        )
        .status,
        FormationViewStatus::StageUnreadable
    );
    let read = view(
        None,
        Some("prep_screen_cleared.png"),
        ViewMode::Battle,
        None,
        &source,
    );
    assert_eq!(
        (read.status, read.stage.as_deref()),
        (FormationViewStatus::Ok, Some("15-50"))
    );

    let typed = view(Some("4-2"), None, ViewMode::Dojo, None, &source);
    assert_eq!(typed.status, FormationViewStatus::ElementUnreadable);
    assert_eq!(typed.stage.as_deref(), Some("4-2"));
    let typed = view(Some("4-2"), None, ViewMode::Dojo, Some("grass"), &source);
    assert_eq!(typed.status, FormationViewStatus::Ok);
    assert_eq!(typed.element.as_deref(), Some("grass"));
    assert_eq!(
        view(Some("4-11"), None, ViewMode::Dojo, Some("grass"), &source).status,
        FormationViewStatus::StageInvalid
    );
    let read = view(
        None,
        Some("dojo_prep_cleared.png"),
        ViewMode::Dojo,
        Some("fire"),
        &source,
    );
    assert_eq!(
        (read.status, read.stage.as_deref(), read.element.as_deref()),
        (FormationViewStatus::Ok, Some("4-2"), Some("grass"))
    );
    assert_eq!(serde_json::to_value(&read).unwrap()["mode"], "dojo");

    let mut grab = || -> Result<Image> { Err(TbError::Adb("unused".into())) };
    let refreshed = load_formation_view(
        Some("15-50"),
        &mut grab,
        &ocr(),
        &source,
        ViewMode::Battle,
        None,
        true,
    )
    .unwrap();
    assert_eq!(refreshed.status, FormationViewStatus::Ok);
    assert_eq!(*source.forgot.lock().unwrap(), 1);

    let no_db = FakeSource { db: None, ..source };
    let empty = view(Some("15-50"), None, ViewMode::Battle, None, &no_db);
    assert_eq!(empty.status, FormationViewStatus::Ok);
    assert_eq!(serde_json::to_value(&empty).unwrap()["sprites"], json!({}));
}
