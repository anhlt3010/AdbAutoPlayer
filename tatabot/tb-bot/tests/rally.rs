mod support;

use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tb_bot::testing::FakeApp;
use tb_bot::{
    confirm_button_shown, find_card_titles, more_group_reveal_shown, open_pinball_screen,
    pick_candidate, run_auto_rally, spiral_moves, tap_is_safe, AutoRally, CancelToken, CardStatus,
    Clock, CropMargins, FindOptions, RallyCard, RallyIo, RallyOutcome, RejoinGate, Screen, Session,
    GAME_PACKAGE, HUNT_TAB_POINT, MAX_LIST_JOINS, RALLY_BACK_POINT, RALLY_CONFIRM_BUTTON,
    RALLY_CONFIRM_POINT, RALLY_CONFIRM_THRESHOLD, RALLY_HUD_BOXES, RALLY_MAP_CLOSE_POINT,
};
use tb_core::{BoxRegion, Confidence, Point, Result, TbError};
use tb_settings::{ProfileSettings, Rally as RallySettings};
use tb_vision::Image;
use tracing::field::{Field, Visit};
use tracing::{span, Event, Level, Metadata};

use support::{golden_dir, golden_screen};

const MAX_SLEEPS: usize = 600;
const WIDTH: i32 = 1080;
const HEIGHT: i32 = 1920;

fn json_file(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(golden_dir().join(name)).unwrap()).unwrap()
}

fn golden() -> &'static Value {
    static CACHE: OnceLock<Value> = OnceLock::new();
    CACHE.get_or_init(|| json_file("rally.json"))
}

fn logic() -> &'static Value {
    static CACHE: OnceLock<Value> = OnceLock::new();
    CACHE.get_or_init(|| json_file("logic.json"))
}

fn screen(name: &str) -> Image {
    static CACHE: OnceLock<Mutex<HashMap<String, Image>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    cache
        .lock()
        .unwrap()
        .entry(name.to_string())
        .or_insert_with(|| golden_screen(name))
        .clone()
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

fn settings_of(scenario: &Value) -> RallySettings {
    let values = &scenario["settings"];
    let int = |key: &str| values[key].as_u64().unwrap() as u32;
    RallySettings {
        poll_seconds: int("poll_seconds"),
        rejoin_cooldown_seconds: int("rejoin_cooldown_seconds"),
        screen_timeout_seconds: int("screen_timeout_seconds"),
        idle_limit_seconds: int("idle_limit_seconds"),
        max_scroll_steps: int("max_scroll_steps"),
    }
}

fn floats(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

struct Machine {
    states: Value,
    state: String,
    waited: u64,
    sleeps: Vec<f64>,
    calls: Vec<Value>,
}

impl Machine {
    fn new(scenario: &Value) -> Self {
        Self {
            states: scenario["states"].clone(),
            state: scenario["start"].as_str().unwrap().to_string(),
            waited: 0,
            sleeps: Vec::new(),
            calls: Vec::new(),
        }
    }

    fn current(&self) -> &Value {
        &self.states[&self.state]
    }

    fn go(&mut self, next: &Value) {
        if let Some(name) = next.as_str() {
            assert!(self.states.get(name).is_some(), "no state {name}");
            self.state = name.to_string();
            self.waited = 0;
        }
    }

    fn sleep(&mut self, duration: Duration) {
        self.sleeps.push(duration.as_secs_f64());
        self.waited += 1;
        let after = self.current()["after"].clone();
        if let Some(after) = after.as_array() {
            if self.waited >= after[0].as_u64().unwrap() {
                self.go(&after[1]);
            }
        }
        assert!(
            self.sleeps.len() <= MAX_SLEEPS,
            "the auto rally did not stop"
        );
    }

    fn tap(&mut self, point: Point) {
        self.calls.push(json!(["tap", point.x, point.y]));
        let next = self.current()["taps"][format!("{},{}", point.x, point.y)].clone();
        self.go(&next);
    }

    fn swipe(&mut self, start: Point, end: Point, duration: Duration) {
        self.calls.push(json!([
            "swipe",
            start.x,
            start.y,
            end.x,
            end.y,
            duration.as_secs_f64()
        ]));
        let next = self.current()["swipe"].clone();
        self.go(&next);
    }

    fn list(&self, key: &str) -> Vec<Value> {
        self.current()[key].as_array().cloned().unwrap_or_default()
    }
}

struct ScriptedIo {
    settings: RallySettings,
    machine: Machine,
    points: Value,
    start: Instant,
    elapsed: Duration,
    cancel_after: Option<usize>,
}

impl ScriptedIo {
    fn new(scenario: &Value) -> Self {
        Self {
            settings: settings_of(scenario),
            machine: Machine::new(scenario),
            points: golden()["points"].clone(),
            start: Instant::now(),
            elapsed: Duration::ZERO,
            cancel_after: None,
        }
    }

    fn taps(&self) -> Vec<Point> {
        self.machine
            .calls
            .iter()
            .filter(|c| c[0] == "tap")
            .map(|c| Point::new(c[1].as_i64().unwrap() as i32, c[2].as_i64().unwrap() as i32))
            .collect()
    }
}

fn label_crop(title: &[Value]) -> Vec<i64> {
    let v: Vec<i64> = title[..4].iter().map(|n| n.as_i64().unwrap()).collect();
    let (x, y, w, h) = (v[0], v[1], v[2], v[3]);
    vec![
        (x - 30).max(0),
        (i64::from(WIDTH) - (x + w + 30)).max(0),
        y + h + 5,
        (i64::from(HEIGHT) - (y + h + 55)).max(0),
    ]
}

fn threshold_value(threshold: Option<Confidence>) -> Value {
    match threshold {
        None => Value::Null,
        Some(c) => json!((f64::from(c.0) * 1000.0).round() / 1000.0),
    }
}

impl RallyIo for ScriptedIo {
    type Shot = String;

    fn settings(&self) -> &RallySettings {
        &self.settings
    }

    fn now(&self) -> Instant {
        self.start + self.elapsed
    }

    fn sleep(&mut self, duration: Duration) -> Result<()> {
        if self.cancel_after == Some(self.machine.sleeps.len()) {
            return Err(TbError::Cancelled);
        }
        self.elapsed += duration;
        self.machine.sleep(duration);
        Ok(())
    }

    fn capture(&mut self) -> Result<String> {
        Ok(self.machine.state.clone())
    }

    fn shot_size(&self, _shot: &String) -> (i32, i32) {
        (WIDTH, HEIGHT)
    }

    fn find(
        &mut self,
        _shot: &String,
        names: &[&str],
        threshold: Option<Confidence>,
        crop: Option<CropMargins>,
    ) -> Result<Option<(String, Point)>> {
        let crop_value = crop.map_or(Value::Null, |c| json!([c.left, c.right, c.top, c.bottom]));
        self.machine.calls.push(json!([
            "find",
            names,
            threshold_value(threshold),
            crop_value.clone()
        ]));
        if crop.is_some() {
            for title in self.machine.list("titles") {
                let title = title.as_array().unwrap();
                let Some(label) = title[4].as_str() else {
                    continue;
                };
                if names.contains(&label) && json!(label_crop(title)) == crop_value {
                    let at = Point::new(
                        title[0].as_i64().unwrap() as i32,
                        title[1].as_i64().unwrap() as i32,
                    );
                    return Ok(Some((label.to_string(), at)));
                }
            }
            return Ok(None);
        }
        let shown = self.machine.list("templates");
        for name in names {
            if shown.iter().any(|t| t == name) {
                let p = &self.points[*name];
                let at = Point::new(p[0].as_i64().unwrap() as i32, p[1].as_i64().unwrap() as i32);
                return Ok(Some(((*name).to_string(), at)));
            }
        }
        Ok(None)
    }

    fn find_all(&mut self, name: &str) -> Result<Vec<Point>> {
        self.machine.calls.push(json!(["find_all", name]));
        Ok(self
            .machine
            .list("list_buttons")
            .iter()
            .map(|p| Point::new(p[0].as_i64().unwrap() as i32, p[1].as_i64().unwrap() as i32))
            .collect())
    }

    fn card_titles(&mut self, _shot: &String) -> Vec<BoxRegion> {
        self.machine.calls.push(json!(["titles"]));
        self.machine
            .list("titles")
            .iter()
            .map(|t| {
                let n = |i: usize| t[i].as_i64().unwrap() as i32;
                BoxRegion::new(Point::new(n(0), n(1)), n(2), n(3))
            })
            .collect()
    }

    fn confirm_shown(&mut self, _shot: &String) -> bool {
        self.machine.calls.push(json!(["lime"]));
        self.machine.current()["lime"].as_bool().unwrap_or(false)
    }

    fn reveal_shown(&mut self, _shot: &String) -> bool {
        self.machine.calls.push(json!(["reveal"]));
        self.machine.current()["reveal"].as_bool().unwrap_or(false)
    }

    fn tap(&mut self, point: Point) -> Result<()> {
        self.machine.tap(point);
        Ok(())
    }

    fn swipe(&mut self, start: Point, end: Point, duration: Duration) -> Result<()> {
        self.machine.swipe(start, end, duration);
        Ok(())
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

fn outcome_value(result: &Result<RallyOutcome>) -> Value {
    match result {
        Ok(outcome) => json!({"visits": outcome.visits, "error": null}),
        Err(TbError::Timeout(message)) => json!({"visits": 0, "error": message}),
        Err(other) => panic!("unexpected error {other:?}"),
    }
}

fn check_scripted(name: &str) -> (ScriptedIo, Result<RallyOutcome>) {
    let scenario = find_named("scripted", name);
    let mut io = ScriptedIo::new(&scenario);
    let (result, logs) = logged(|| AutoRally::new().run(&mut io));
    assert_eq!(
        Value::Array(io.machine.calls.clone()),
        scenario["calls"],
        "{name}: calls"
    );
    assert_eq!(
        io.machine.sleeps,
        floats(&scenario["sleeps"]),
        "{name}: sleeps"
    );
    assert_eq!(
        Value::Array(logs.user_lines()),
        scenario["logs"],
        "{name}: logs"
    );
    let mut expected = scenario["outcome"].clone();
    if !expected["error"].is_null() {
        expected["visits"] = json!(0);
    }
    assert_eq!(outcome_value(&result), expected, "{name}: outcome");
    (io, result)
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
        let _ = check_scripted(&name);
    }
}

#[test]
fn titles_found_on_rally_1_to_11() {
    let cases: Vec<&Value> = logic()["rally"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("find_card_titles/"))
        .collect();
    assert_eq!(cases.len(), 11);
    for case in cases {
        let name = case["screenshot"].as_str().unwrap();
        let mut titles: Vec<[i32; 4]> = find_card_titles(&screen(name))
            .iter()
            .map(|b| [b.top_left.x, b.top_left.y, b.width, b.height])
            .collect();
        titles.sort_unstable();
        assert_eq!(
            titles.len() as u64,
            case["count"].as_u64().unwrap(),
            "{name}"
        );
        assert_eq!(json!(titles), case["titles"], "{name}");
    }
}

#[test]
fn colour_tests_and_card_reads_match_python_on_every_golden_screen() {
    let cases = golden()["screens"].as_array().unwrap();
    assert!(cases.len() >= 20);
    for case in cases {
        let name = case["screen"].as_str().unwrap();
        let image = screen(name);
        let titles: Vec<[i32; 4]> = find_card_titles(&image)
            .iter()
            .map(|b| [b.top_left.x, b.top_left.y, b.width, b.height])
            .collect();
        assert_eq!(json!(titles), case["titles"], "{name}: titles");
        assert_eq!(
            json!(confirm_button_shown(&image)),
            case["confirm"],
            "{name}"
        );
        assert_eq!(
            json!(more_group_reveal_shown(&image)),
            case["reveal"],
            "{name}"
        );
        let mut session = session_on(vec![image.clone()]);
        let mut io = tb_bot::RallySessionIo {
            session: &mut session,
        };
        let (read, _) = logged(|| AutoRally::read_cards(&mut io));
        let cards: Vec<Value> = read
            .unwrap()
            .iter()
            .map(|c| json!([c.x, c.y, c.status.as_str()]))
            .collect();
        assert_eq!(Value::Array(cards), case["cards"], "{name}: cards");
    }
}

#[test]
fn confirm_found_with_confetti_rally_10() {
    let popup = screen("rally-10.png");
    assert!(confirm_button_shown(&popup));
    for case in logic()["rally"].as_array().unwrap() {
        if case["id"]
            .as_str()
            .unwrap()
            .starts_with("confirm_button_shown/")
        {
            let name = case["screenshot"].as_str().unwrap();
            assert_eq!(
                json!(confirm_button_shown(&screen(name))),
                case["output"],
                "{name}"
            );
        }
    }
    assert_eq!(RALLY_CONFIRM_THRESHOLD, Confidence(0.6));
    assert_eq!(RALLY_CONFIRM_POINT, Point::new(540, 1600));
    let session = session_on(vec![popup.clone()]);
    let low = FindOptions {
        threshold: RALLY_CONFIRM_THRESHOLD,
        ..FindOptions::default()
    };
    let hit = session
        .find_any_in(&popup, &[RALLY_CONFIRM_BUTTON], &low)
        .unwrap()
        .unwrap();
    assert_eq!(hit.1.region.center(), Point::new(538, 1602));
    assert!(session
        .find_any_in(&popup, &[RALLY_CONFIRM_BUTTON], &FindOptions::default())
        .unwrap()
        .is_none());
    let (io, _) = check_scripted("popups_and_buttons_in_the_loop");
    assert!(io.taps().contains(&RALLY_CONFIRM_POINT));
}

fn status_of(text: &str) -> CardStatus {
    match text {
        "open" => CardStatus::Open,
        "waiting" => CardStatus::Waiting,
        "full" => CardStatus::Full,
        "joined" => CardStatus::Joined,
        other => panic!("status {other}"),
    }
}

#[test]
fn pick_candidate_skips_full_joined_and_tapped() {
    let mut count = 0;
    for case in logic()["rally"].as_array().unwrap() {
        if !case["id"].as_str().unwrap().starts_with("pick_candidate/") {
            continue;
        }
        count += 1;
        let cards: Vec<RallyCard> = case["cards"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| RallyCard {
                x: c["x"].as_i64().unwrap() as i32,
                y: c["y"].as_i64().unwrap() as i32,
                status: status_of(c["status"].as_str().unwrap()),
            })
            .collect();
        let skip: Vec<(i32, i32)> = case["skip"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p[0].as_i64().unwrap() as i32, p[1].as_i64().unwrap() as i32))
            .collect();
        let chosen = pick_candidate(&cards, &skip).map_or(
            Value::Null,
            |c| json!({"x": c.x, "y": c.y, "status": c.status.as_str()}),
        );
        assert_eq!(chosen, case["output"], "{}", case["id"]);
    }
    assert_eq!(count, 8);
    let full = RallyCard {
        x: 100,
        y: 100,
        status: CardStatus::Full,
    };
    let joined = RallyCard {
        x: 200,
        y: 150,
        status: CardStatus::Joined,
    };
    let tapped = RallyCard {
        x: 300,
        y: 200,
        status: CardStatus::Waiting,
    };
    let open = RallyCard {
        x: 400,
        y: 900,
        status: CardStatus::Open,
    };
    assert_eq!(
        pick_candidate(&[full, joined, tapped, open], &[(310, 190)]),
        Some(open)
    );
    assert_eq!(pick_candidate(&[full, joined], &[]), None);
}

#[test]
fn spiral_and_hud_logic_match_python() {
    for case in logic()["rally"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        if id.starts_with("spiral_moves/") {
            let moves = spiral_moves(case["count"].as_u64().unwrap() as usize);
            let got: Vec<[i32; 2]> = moves.iter().map(|&(x, y)| [x, y]).collect();
            assert_eq!(json!(got), case["output"], "{id}");
        }
        if id.starts_with("tap_is_safe/") {
            let x = case["x"].as_i64().unwrap() as i32;
            let y = case["y"].as_i64().unwrap() as i32;
            assert_eq!(json!(tap_is_safe(x, y)), case["output"], "{id}");
        }
    }
}

#[test]
fn tap_is_safe_drops_hud_cards() {
    assert_eq!(RALLY_HUD_BOXES.len(), 5);
    for &(left, top, right, bottom) in &RALLY_HUD_BOXES {
        assert!(!tap_is_safe(left, top));
        assert!(!tap_is_safe(right - 1, bottom - 1));
    }
    assert!(!tap_is_safe(575, 1595));
    assert!(tap_is_safe(575, 515));
    let (io, _) = check_scripted("second_card_joins_after_the_leader_wait");
    assert!(!io.taps().contains(&Point::new(375, 1595)));
    assert!(io.taps().contains(&Point::new(275, 515)));
    assert!(io.taps().contains(&Point::new(675, 1015)));
}

#[test]
fn rejoin_gate_waits_cooldown_after_visit_end() {
    let start = Instant::now();
    let at = |s: u64| start + Duration::from_secs(s);
    let mut gate = RejoinGate::new(Duration::from_secs(60));
    assert!(!gate.may_enter(false, at(0)));
    assert!(gate.may_enter(true, at(0)));
    gate.entered(at(100));
    assert!(!gate.may_enter(true, at(159)));
    assert!(!gate.may_enter(false, at(160)));
    assert!(gate.may_enter(true, at(160)));
    let (io, outcome) = check_scripted("cooldown_gate_counts_from_the_end_of_the_visit");
    assert_eq!(outcome.unwrap().visits, 2);
    let hunts: Vec<usize> = io
        .machine
        .calls
        .iter()
        .enumerate()
        .filter(|(_, c)| **c == json!(["tap", HUNT_TAB_POINT.x, HUNT_TAB_POINT.y]))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(hunts.len(), 2);
}

#[test]
fn x_never_tapped_before_map_seen() {
    let close = RALLY_MAP_CLOSE_POINT;
    let (io, _) = check_scripted("map_does_not_come_back");
    assert!(!io.taps().contains(&close));
    assert_eq!(
        io.taps().iter().filter(|p| **p == RALLY_BACK_POINT).count(),
        12
    );
    let (io, _) = check_scripted("startup_clears_popup_rewards_then_map");
    let taps = io.taps();
    assert_eq!(taps[0], Point::new(538, 1602));
    assert_eq!(taps[1], Point::new(540, 1710));
    assert_eq!(taps[2], Point::new(543, 1770));
    assert_eq!(taps[3], close);
    let confirm = io
        .machine
        .calls
        .iter()
        .position(|c| c == &json!(["tap", 538, 1602]))
        .unwrap();
    let map_look = io
        .machine
        .calls
        .iter()
        .position(|c| c == &json!(["find", ["rally_map_close.png"], null, null]))
        .unwrap();
    assert!(confirm < map_look);
}

#[test]
fn list_screen_stops_at_8_presses() {
    assert_eq!(MAX_LIST_JOINS, 8);
    let (io, _) = check_scripted("list_screen_stops_at_8_presses");
    let presses = io
        .taps()
        .iter()
        .filter(|p| **p == Point::new(840, 600))
        .count();
    assert_eq!(presses, 8);
    let (io, _) = check_scripted("list_with_more_rows_than_presses_is_not_pressed");
    assert!(!io.taps().contains(&Point::new(840, 600)));
}

#[test]
fn map_look_waits_four_seconds_before_swiping() {
    let (io, _) = check_scripted("map_still_loading_waits_for_the_cards");
    let calls = &io.machine.calls;
    let card_tap = calls
        .iter()
        .position(|c| c == &json!(["tap", 575, 815]))
        .unwrap();
    let first_swipe = calls.iter().position(|c| c[0] == "swipe").unwrap();
    assert!(card_tap < first_swipe);
    assert_eq!(&io.machine.sleeps[1..4], &[0.5, 0.5, 0.5]);
    let (io, _) = check_scripted("empty_map_swipes_a_spiral");
    let halves = io.machine.sleeps.iter().filter(|s| **s == 0.5).count();
    assert_eq!(halves, 8);
    let swipes: Vec<&Value> = io
        .machine
        .calls
        .iter()
        .filter(|c| c[0] == "swipe")
        .collect();
    assert_eq!(
        swipes,
        vec![
            &json!(["swipe", 890, 945, 190, 945, 0.6]),
            &json!(["swipe", 540, 1495, 540, 395, 0.6])
        ]
    );
}

#[test]
fn cancel_stops_the_scripted_loop_within_one_poll() {
    let scenario = find_named("scripted", "visit_joins_an_open_card");
    let mut io = ScriptedIo::new(&scenario);
    io.cancel_after = Some(5);
    let (result, _) = logged(|| AutoRally::new().run(&mut io));
    assert!(matches!(result, Err(TbError::Cancelled)), "{result:?}");
    assert_eq!(io.machine.sleeps.len(), 5);
}

struct MachineScreen(Arc<Mutex<(Machine, HashMap<String, Image>)>>);

impl Screen for MachineScreen {
    fn capture(&mut self) -> Result<Image> {
        let state = self.0.lock().unwrap();
        let name = state.0.current()["screen"].as_str().unwrap().to_string();
        Ok(state.1[&name].clone())
    }

    fn tap(&mut self, point: Point) -> Result<()> {
        self.0.lock().unwrap().0.tap(point);
        Ok(())
    }

    fn swipe(&mut self, start: Point, end: Point, duration: Duration) -> Result<()> {
        self.0.lock().unwrap().0.swipe(start, end, duration);
        Ok(())
    }

    fn key(&mut self, _code: u32) -> Result<()> {
        panic!("no key expected");
    }
}

struct MachineClock {
    machine: Arc<Mutex<(Machine, HashMap<String, Image>)>>,
    start: Instant,
    elapsed: Mutex<Duration>,
    cancel_on_sleep: Option<usize>,
}

impl Clock for MachineClock {
    fn now(&self) -> Instant {
        self.start + *self.elapsed.lock().unwrap()
    }

    fn sleep(&self, duration: Duration, cancel: &CancelToken) -> Result<()> {
        cancel.check()?;
        *self.elapsed.lock().unwrap() += duration;
        let mut state = self.machine.lock().unwrap();
        state.0.sleep(duration);
        if self.cancel_on_sleep == Some(state.0.sleeps.len()) {
            cancel.cancel();
        }
        Ok(())
    }
}

fn session_on(frames: Vec<Image>) -> Session {
    let mut rig = support::rig(frames);
    rig.session.settings.coc.rally = RallySettings::default();
    rig.session
}

struct GoldenRun {
    session: Session,
    machine: Arc<Mutex<(Machine, HashMap<String, Image>)>>,
}

fn golden_run(scenario: &Value, cancel_on_sleep: Option<usize>) -> GoldenRun {
    let machine = Machine::new(scenario);
    let images: HashMap<String, Image> = machine
        .states
        .as_object()
        .unwrap()
        .values()
        .filter_map(|s| s["screen"].as_str())
        .map(|name| (name.to_string(), screen(name)))
        .collect();
    let shared = Arc::new(Mutex::new((machine, images)));
    let mut settings = ProfileSettings::default();
    settings.coc.rally = settings_of(scenario);
    let session = Session::new(
        Box::new(MachineScreen(shared.clone())),
        Box::new(FakeApp::running(GAME_PACKAGE)),
        settings,
        support::templates(),
        std::env::temp_dir(),
    )
    .with_clock(Arc::new(MachineClock {
        machine: shared.clone(),
        start: Instant::now(),
        elapsed: Mutex::new(Duration::ZERO),
        cancel_on_sleep,
    }));
    GoldenRun {
        session,
        machine: shared,
    }
}

fn check_run(
    group: &str,
    name: &str,
    run: impl FnOnce(&mut Session) -> Result<RallyOutcome>,
) -> Vec<Value> {
    let scenario = find_named(group, name);
    let mut golden = golden_run(&scenario, None);
    let (result, logs) = logged(|| run(&mut golden.session));
    let state = golden.machine.lock().unwrap();
    assert_eq!(
        Value::Array(state.0.calls.clone()),
        scenario["calls"],
        "{name}: calls"
    );
    assert_eq!(
        state.0.sleeps,
        floats(&scenario["sleeps"]),
        "{name}: sleeps"
    );
    assert_eq!(
        Value::Array(logs.user_lines()),
        scenario["logs"],
        "{name}: logs"
    );
    let mut expected = scenario["outcome"].clone();
    if !expected["error"].is_null() {
        expected["visits"] = json!(0);
    }
    assert_eq!(outcome_value(&result), expected, "{name}: outcome");
    state.0.calls.clone()
}

fn check_golden(name: &str) -> Vec<Value> {
    let calls = check_run("golden", name, run_auto_rally);
    assert!(calls.contains(&json!(["tap", 540, 1820])), "{name}");
    calls
}

#[test]
fn golden_screens_cover_three_runs() {
    let names: Vec<&str> = golden()["golden"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec![
            "golden_visit_joins_a_waiting_card",
            "golden_startup_popup_then_list_screen",
            "golden_pending_then_scroll_then_join"
        ]
    );
}

#[test]
fn golden_visit_joins_a_waiting_card() {
    check_golden("golden_visit_joins_a_waiting_card");
}

#[test]
fn golden_startup_popup_then_list_screen() {
    let calls = check_golden("golden_startup_popup_then_list_screen");
    assert_eq!(calls[0], json!(["tap", 538, 1602]));
    assert_eq!(calls[1], json!(["tap", 540, 1710]));
    assert_eq!(calls[2], json!(["tap", 540, 1845]));
}

#[test]
fn golden_pending_then_scroll_then_join() {
    let calls = check_golden("golden_pending_then_scroll_then_join");
    assert!(calls.contains(&json!(["swipe", 890, 945, 190, 945, 0.6])));
}

#[test]
fn open_pinball_screen_matches_python_on_golden_screens() {
    let names: Vec<String> = golden()["pinball"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names.len(), 4);
    for name in names {
        check_run("pinball", &name, |session| {
            open_pinball_screen(session).map(|()| RallyOutcome { visits: 0 })
        });
    }
}

#[test]
fn cancel_stops_a_golden_run_mid_visit() {
    let scenario = find_named("golden", "golden_pending_then_scroll_then_join");
    let mut golden = golden_run(&scenario, Some(2));
    let (result, _) = logged(|| run_auto_rally(&mut golden.session));
    assert!(matches!(result, Err(TbError::Cancelled)), "{result:?}");
    let state = golden.machine.lock().unwrap();
    assert_eq!(state.0.sleeps, vec![1.0, 1.0]);
    let recorded = scenario["calls"].as_array().unwrap();
    assert_eq!(&recorded[..4], state.0.calls.as_slice());
    assert_eq!(state.0.calls[3][0], "swipe");
}
