use std::time::{Duration, Instant};

use tb_core::{BoxRegion, Confidence, Point, Result, TbError};
use tb_settings::Rally as RallySettings;
use tb_vision::{connected_components, dilate_rect, find_all, in_range_hsv, Image};
use tracing::{debug, info, warn};

use crate::session::{
    common_button_log, FindOptions, Session, COMMON_BUTTONS, DEFAULT_THRESHOLD, POLL_DELAY,
};

pub const RALLY_MEGAPHONE: &str = "rally_megaphone.png";
pub const RALLY_MAP_CLOSE: &str = "rally_map_close.png";
pub const RALLY_STATUS_FULL: &str = "rally_status_full.png";
pub const RALLY_STATUS_JOINED: &str = "rally_status_joined.png";
pub const RALLY_STATUS_WAITING: &str = "rally_status_waiting.png";
pub const RALLY_JOIN_BUTTON: &str = "rally_join_button.png";
pub const RALLY_PENDING_BUTTON: &str = "rally_pending_button.png";
pub const RALLY_LIST_TITLE: &str = "rally_list_title.png";
pub const RALLY_LIST_JOIN_BUTTON: &str = "rally_list_join_button.png";
pub const RALLY_CONFIRM_BUTTON: &str = "rally_confirm_button.png";
pub const RALLY_CONFIRM_THRESHOLD: Confidence = Confidence(0.6);

pub const PINBALL_TAB: &str = "pinball_tab.png";
pub const CAMP_TAB: &str = "camp_tab.png";
pub const HOME_SCREENS: [&str; 2] = [PINBALL_TAB, CAMP_TAB];
pub const PINBALL_TAB_TIMEOUT: Duration = Duration::from_secs(10);

pub const HUNT_TAB_POINT: Point = Point::new(540, 1820);
pub const RALLY_MAP_CLOSE_POINT: Point = Point::new(540, 1845);
pub const RALLY_BACK_POINT: Point = Point::new(85, 1800);
pub const RALLY_CONFIRM_POINT: Point = Point::new(540, 1600);
pub const REVEAL_BUTTON_POINT: Point = Point::new(540, 1710);

pub const RALLY_SWIPE_DX: i32 = 700;
pub const RALLY_SWIPE_DY: i32 = 1100;
pub const RALLY_SWIPE_CENTRE: Point = Point::new(540, 945);
pub const RALLY_SWIPE_AREA: (i32, i32, i32, i32) = (160, 150, 920, 1540);
pub const RALLY_SWIPE_DURATION: Duration = Duration::from_millis(600);
pub const RALLY_SCROLL_SETTLE: Duration = Duration::from_secs(1);
pub const SETTLE: Duration = Duration::from_secs(1);
pub const MAP_LOOK: Duration = Duration::from_secs(4);
pub const MAP_LOOK_POLL: Duration = Duration::from_millis(500);
pub const MAX_LIST_JOINS: usize = 8;
pub const STARTUP_MISSES: u32 = 2;
pub const MAX_STARTUP_CLEARS: u32 = 12;
pub const BACK_ATTEMPTS: u32 = 2;
pub const MAX_CARD_TRIES: u32 = 3;
pub const SAME_CARD_PIXELS: i32 = 80;
pub const RECOVER_TIMEOUTS: u32 = 2;
pub const RALLY_HUD_BOXES: [(i32, i32, i32, i32); 5] = [
    (0, 110, 320, 450),
    (860, 110, 1080, 640),
    (0, 1120, 140, 1560),
    (930, 1410, 1080, 1560),
    (0, 1560, 1080, 1920),
];

const TITLE_HUE: (u8, u8) = (85, 100);
const TITLE_MIN_SATURATION: u8 = 170;
const TITLE_MIN_VALUE: u8 = 230;
const MAP_TOP: usize = 110;
const MAP_BOTTOM: usize = 1780;
const TITLE_JOIN_SIZE: usize = 25;
const TITLE_MIN_AREA: usize = 800;
const TITLE_WIDTH: (usize, usize) = (140, 200);
const TITLE_HEIGHT: (usize, usize) = (80, 120);
const LABEL_TOP: i32 = 5;
const LABEL_BOTTOM: i32 = 55;
const LABEL_PAD: i32 = 30;
const CARD_TAP_OFFSET: i32 = 35;

const CONFIRM_ROWS: (usize, usize) = (1545, 1655);
const CONFIRM_COLS: (usize, usize) = (340, 740);
const CONFIRM_HUE: (u8, u8) = (35, 60);
const CONFIRM_MIN_SATURATION: u8 = 140;
const CONFIRM_MIN_VALUE: u8 = 150;
const CONFIRM_MIN_FRACTION: f64 = 0.4;

const REVEAL_ROWS: (usize, usize) = (1655, 1765);
const REVEAL_COLS: (usize, usize) = (60, 1020);
const REVEAL_HUE: (u8, u8) = (30, 56);
const REVEAL_MIN_SATURATION: u8 = 140;
const REVEAL_MIN_VALUE: u8 = 150;
const REVEAL_MIN_FRACTION: f64 = 0.6;

const SPIRAL_DIRECTIONS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
const LABELS: [&str; 3] = [RALLY_STATUS_FULL, RALLY_STATUS_JOINED, RALLY_STATUS_WAITING];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardStatus {
    Open,
    Waiting,
    Full,
    Joined,
}

impl CardStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Waiting => "waiting",
            Self::Full => "full",
            Self::Joined => "joined",
        }
    }

    fn of_label(label: &str) -> Self {
        match label {
            RALLY_STATUS_FULL => Self::Full,
            RALLY_STATUS_JOINED => Self::Joined,
            RALLY_STATUS_WAITING => Self::Waiting,
            _ => Self::Open,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RallyCard {
    pub x: i32,
    pub y: i32,
    pub status: CardStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropMargins {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

fn box_fraction(
    image: &Image,
    rows: (usize, usize),
    cols: (usize, usize),
    lower: [u8; 3],
    upper: [u8; 3],
) -> Option<f64> {
    let (width, height) = (image.width as usize, image.height as usize);
    let (top, bottom) = (rows.0.min(height), rows.1.min(height));
    let (left, right) = (cols.0.min(width), cols.1.min(width));
    if bottom <= top || right <= left {
        return None;
    }
    let region = BoxRegion::new(
        Point::new(left as i32, top as i32),
        (right - left) as i32,
        (bottom - top) as i32,
    );
    let mask = in_range_hsv(&image.crop(region).ok()?, lower, upper);
    let count = mask.data.iter().filter(|&&v| v != 0).count();
    Some(count as f64 / mask.data.len() as f64)
}

pub fn find_card_titles(image: &Image) -> Vec<BoxRegion> {
    let mut mask = in_range_hsv(
        image,
        [TITLE_HUE.0, TITLE_MIN_SATURATION, TITLE_MIN_VALUE],
        [TITLE_HUE.1, u8::MAX, u8::MAX],
    );
    let width = mask.width;
    for (row, line) in mask.data.chunks_mut(width.max(1)).enumerate() {
        if !(MAP_TOP..MAP_BOTTOM).contains(&row) {
            line.fill(0);
        }
    }
    let joined = dilate_rect(&mask, TITLE_JOIN_SIZE);
    let margin = TITLE_JOIN_SIZE / 2;
    connected_components(&joined)
        .into_iter()
        .filter(|c| {
            c.area >= TITLE_MIN_AREA
                && (TITLE_WIDTH.0..=TITLE_WIDTH.1).contains(&c.width)
                && (TITLE_HEIGHT.0..=TITLE_HEIGHT.1).contains(&c.height)
        })
        .map(|c| {
            BoxRegion::new(
                Point::new((c.left + margin) as i32, (c.top + margin) as i32),
                (c.width - 2 * margin) as i32,
                (c.height - 2 * margin) as i32,
            )
        })
        .collect()
}

pub fn confirm_button_shown(image: &Image) -> bool {
    box_fraction(
        image,
        CONFIRM_ROWS,
        CONFIRM_COLS,
        [CONFIRM_HUE.0, CONFIRM_MIN_SATURATION, CONFIRM_MIN_VALUE],
        [CONFIRM_HUE.1, u8::MAX, u8::MAX],
    )
    .is_some_and(|fraction| fraction >= CONFIRM_MIN_FRACTION)
}

pub fn more_group_reveal_shown(image: &Image) -> bool {
    box_fraction(
        image,
        REVEAL_ROWS,
        REVEAL_COLS,
        [
            REVEAL_HUE.0,
            REVEAL_MIN_SATURATION + 1,
            REVEAL_MIN_VALUE + 1,
        ],
        [REVEAL_HUE.1 - 1, u8::MAX, u8::MAX],
    )
    .is_some_and(|fraction| fraction >= REVEAL_MIN_FRACTION)
}

pub fn tap_is_safe(x: i32, y: i32) -> bool {
    !RALLY_HUD_BOXES
        .iter()
        .any(|&(left, top, right, bottom)| left <= x && x < right && top <= y && y < bottom)
}

pub fn pick_candidate(cards: &[RallyCard], skip: &[(i32, i32)]) -> Option<RallyCard> {
    cards
        .iter()
        .filter(|card| {
            !matches!(card.status, CardStatus::Full | CardStatus::Joined)
                && !skip.iter().any(|&(x, y)| {
                    (card.x - x).abs() <= SAME_CARD_PIXELS && (card.y - y).abs() <= SAME_CARD_PIXELS
                })
        })
        .min_by_key(|card| (card.y, card.x))
        .copied()
}

pub fn spiral_moves(count: usize) -> Vec<(i32, i32)> {
    let mut moves = Vec::with_capacity(count);
    let mut length = 1;
    let mut turn = 0;
    while moves.len() < count {
        for _ in 0..length {
            if moves.len() == count {
                break;
            }
            moves.push(SPIRAL_DIRECTIONS[turn % SPIRAL_DIRECTIONS.len()]);
        }
        turn += 1;
        if turn % 2 == 0 {
            length += 1;
        }
    }
    moves
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RejoinGate {
    cooldown: Duration,
    last_entry: Option<Instant>,
}

impl RejoinGate {
    pub fn new(cooldown: Duration) -> Self {
        Self {
            cooldown,
            last_entry: None,
        }
    }

    pub fn may_enter(&self, megaphone_visible: bool, now: Instant) -> bool {
        if !megaphone_visible {
            return false;
        }
        self.last_entry
            .is_none_or(|last| now.saturating_duration_since(last) >= self.cooldown)
    }

    pub fn entered(&mut self, now: Instant) {
        self.last_entry = Some(now);
    }
}

pub trait RallyIo {
    type Shot;

    fn settings(&self) -> &RallySettings;
    fn now(&self) -> Instant;
    fn sleep(&mut self, duration: Duration) -> Result<()>;
    fn capture(&mut self) -> Result<Self::Shot>;
    fn shot_size(&self, shot: &Self::Shot) -> (i32, i32);
    fn find(
        &mut self,
        shot: &Self::Shot,
        names: &[&str],
        threshold: Option<Confidence>,
        crop: Option<CropMargins>,
    ) -> Result<Option<(String, Point)>>;
    fn find_all(&mut self, name: &str) -> Result<Vec<Point>>;
    fn card_titles(&mut self, shot: &Self::Shot) -> Vec<BoxRegion>;
    fn confirm_shown(&mut self, shot: &Self::Shot) -> bool;
    fn reveal_shown(&mut self, shot: &Self::Shot) -> bool;
    fn tap(&mut self, point: Point) -> Result<()>;
    fn swipe(&mut self, start: Point, end: Point, duration: Duration) -> Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RallyFlow {
    Continue,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RallyOutcome {
    pub visits: usize,
}

fn seconds(value: u32) -> Duration {
    Duration::from_secs(u64::from(value))
}

fn find_now<I: RallyIo>(io: &mut I, names: &[&str]) -> Result<Option<(String, Point)>> {
    let shot = io.capture()?;
    io.find(&shot, names, None, None)
}

fn wait_any<I: RallyIo>(
    io: &mut I,
    names: &[&str],
    timeout: Duration,
    message: &str,
) -> Result<(String, Point)> {
    let end = io.now() + timeout;
    loop {
        if let Some(found) = find_now(io, names)? {
            return Ok(found);
        }
        if io.now() >= end {
            return Err(TbError::Timeout(message.to_string()));
        }
        io.sleep(POLL_DELAY)?;
    }
}

fn timed_out<T>(result: Result<T>) -> Result<std::result::Result<T, String>> {
    match result {
        Ok(value) => Ok(Ok(value)),
        Err(TbError::Timeout(message)) => Ok(Err(message)),
        Err(other) => Err(other),
    }
}

fn open_pinball<I: RallyIo>(io: &mut I) -> Result<()> {
    let (name, point) = wait_any(
        io,
        &HOME_SCREENS,
        PINBALL_TAB_TIMEOUT,
        "Neither camp nor pinball screen detected.",
    )?;
    if name != PINBALL_TAB {
        info!("Already on Pinball screen.");
        return Ok(());
    }
    info!("On camp screen, switching to Pinball screen.");
    io.tap(point)?;
    wait_any(
        io,
        &[CAMP_TAB],
        PINBALL_TAB_TIMEOUT,
        "Pinball screen did not open.",
    )?;
    Ok(())
}

fn tap_common_button<I: RallyIo>(io: &mut I) -> Result<bool> {
    let Some((name, point)) = find_now(io, &COMMON_BUTTONS)? else {
        return Ok(false);
    };
    let Some(message) = common_button_log(&name) else {
        return Ok(false);
    };
    info!("{message}");
    io.tap(point)?;
    Ok(true)
}

#[derive(Debug, Clone)]
pub struct AutoRally {
    gate: RejoinGate,
    idle_since: Option<Instant>,
    recover_until: Option<Instant>,
    visits: usize,
}

impl Default for AutoRally {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoRally {
    pub fn new() -> Self {
        Self {
            gate: RejoinGate::new(Duration::ZERO),
            idle_since: None,
            recover_until: None,
            visits: 0,
        }
    }

    pub fn visits(&self) -> usize {
        self.visits
    }

    pub fn run<I: RallyIo>(&mut self, io: &mut I) -> Result<RallyOutcome> {
        self.start(io)?;
        while self.step(io)? == RallyFlow::Continue {}
        warn!("No known screen seen for a long time, stopping.");
        Ok(RallyOutcome {
            visits: self.visits,
        })
    }

    pub fn start<I: RallyIo>(&mut self, io: &mut I) -> Result<()> {
        *self = Self::new();
        Self::leave_rally_screens(io, None)?;
        Self::clear_popups(io)?;
        if find_now(io, &[RALLY_MAP_CLOSE])?.is_some() {
            info!("The hunt map is open, closing it.");
            Self::close_rally_map(io)?;
        }
        open_pinball(io)?;
        self.gate = RejoinGate::new(seconds(io.settings().rejoin_cooldown_seconds));
        self.idle_since = Some(io.now());
        self.recover_until = None;
        Ok(())
    }

    pub fn step<I: RallyIo>(&mut self, io: &mut I) -> Result<RallyFlow> {
        let settings = io.settings().clone();
        let idle_since = *self.idle_since.get_or_insert_with(|| io.now());
        if io.now().saturating_duration_since(idle_since) >= seconds(settings.idle_limit_seconds) {
            return Ok(RallyFlow::Stop);
        }
        if tap_common_button(io)? {
            self.idle_since = Some(io.now());
            io.sleep(seconds(settings.poll_seconds))?;
            return Ok(RallyFlow::Continue);
        }
        let shot = io.capture()?;
        if Self::leave_rally_screens(io, Some(&shot))? {
            self.idle_since = Some(io.now());
            return Ok(RallyFlow::Continue);
        }
        if Self::press_confirm(io, &shot)? || Self::tap_reveal_button(io, &shot)? {
            self.idle_since = Some(io.now());
            return Ok(RallyFlow::Continue);
        }
        if self.recover_until.is_some_and(|until| io.now() < until)
            && io.find(&shot, &[RALLY_MAP_CLOSE], None, None)?.is_some()
        {
            info!("The hunt map is still open, closing it.");
            io.tap(RALLY_MAP_CLOSE_POINT)?;
            io.sleep(SETTLE)?;
            self.idle_since = Some(io.now());
            return Ok(RallyFlow::Continue);
        }
        let megaphone = io.find(&shot, &[RALLY_MEGAPHONE], None, None)?;
        let home = if megaphone.is_some() {
            None
        } else {
            io.find(&shot, &HOME_SCREENS, None, None)?
        };
        if megaphone.is_some() || home.is_some() {
            self.idle_since = Some(io.now());
        }
        if home.is_some_and(|(name, _)| name == PINBALL_TAB) {
            info!("On the camp screen, going to the pinball screen.");
            open_pinball(io)?;
        }
        if self.gate.may_enter(megaphone.is_some(), io.now()) {
            info!("Megaphone seen, opening the hunt map.");
            self.visits += 1;
            Self::visit(io)?;
            self.gate.entered(io.now());
            self.recover_until =
                Some(io.now() + seconds(settings.screen_timeout_seconds) * RECOVER_TIMEOUTS);
            self.idle_since = Some(io.now());
            return Ok(RallyFlow::Continue);
        }
        io.sleep(seconds(settings.poll_seconds))?;
        Ok(RallyFlow::Continue)
    }

    fn clear_popups<I: RallyIo>(io: &mut I) -> Result<()> {
        let mut misses = 0;
        for _ in 0..MAX_STARTUP_CLEARS {
            let shot = io.capture()?;
            if Self::press_confirm(io, &shot)?
                || Self::tap_reveal_button(io, &shot)?
                || tap_common_button(io)?
            {
                misses = 0;
                io.sleep(SETTLE)?;
                continue;
            }
            misses += 1;
            if misses >= STARTUP_MISSES {
                break;
            }
            io.sleep(SETTLE)?;
        }
        Ok(())
    }

    fn press_confirm<I: RallyIo>(io: &mut I, shot: &I::Shot) -> Result<bool> {
        let confirm = io.find(
            shot,
            &[RALLY_CONFIRM_BUTTON],
            Some(RALLY_CONFIRM_THRESHOLD),
            None,
        )?;
        if confirm.is_none() && !io.confirm_shown(shot) {
            return Ok(false);
        }
        info!("A rally ended, pressing Xác Nhận.");
        io.tap(confirm.map_or(RALLY_CONFIRM_POINT, |(_, point)| point))?;
        io.sleep(SETTLE)?;
        Ok(true)
    }

    fn tap_reveal_button<I: RallyIo>(io: &mut I, shot: &I::Shot) -> Result<bool> {
        if !io.reveal_shown(shot) {
            return Ok(false);
        }
        info!("Mở Thêm Nhóm shown, pressing it.");
        io.tap(REVEAL_BUTTON_POINT)?;
        io.sleep(SETTLE)?;
        Ok(true)
    }

    fn leave_rally_screens<I: RallyIo>(io: &mut I, shot: Option<&I::Shot>) -> Result<bool> {
        let names = [RALLY_JOIN_BUTTON, RALLY_PENDING_BUTTON];
        let found = match shot {
            Some(shot) => io.find(shot, &names, None, None)?,
            None => find_now(io, &names)?,
        };
        if found.is_none() {
            return Ok(false);
        }
        info!("A join screen is open, going back.");
        io.tap(RALLY_BACK_POINT)?;
        io.sleep(SETTLE)?;
        Ok(true)
    }

    fn visit<I: RallyIo>(io: &mut I) -> Result<()> {
        let timeout = seconds(io.settings().screen_timeout_seconds);
        io.tap(HUNT_TAB_POINT)?;
        let opened = wait_any(
            io,
            &[RALLY_MAP_CLOSE],
            timeout,
            "The hunt map did not open.",
        );
        if let Err(message) = timed_out(opened)? {
            warn!("{message}");
            return Ok(());
        }
        let mut on_map = true;
        let mut tried: Vec<(i32, i32)> = Vec::new();
        for _ in 0..MAX_CARD_TRIES {
            let wait = tried.is_empty();
            let Some(card) = Self::find_rally_card(io, &tried, wait)? else {
                info!("No open rally on the map.");
                break;
            };
            info!("Opening a rally.");
            io.tap(Point::new(card.x, card.y))?;
            tried.push((card.x, card.y));
            let (joined, back) = Self::join_screen(io)?;
            on_map = back;
            if joined || !on_map {
                break;
            }
        }
        if on_map {
            Self::close_rally_map(io)
        } else {
            warn!("The hunt map did not come back, not tapping its X.");
            Ok(())
        }
    }

    fn find_rally_card<I: RallyIo>(
        io: &mut I,
        skip: &[(i32, i32)],
        wait_for_cards: bool,
    ) -> Result<Option<RallyCard>> {
        let mut cards = Self::read_cards(io)?;
        if wait_for_cards {
            let deadline = io.now() + MAP_LOOK;
            while cards.is_empty() && io.now() < deadline {
                io.sleep(MAP_LOOK_POLL)?;
                cards = Self::read_cards(io)?;
            }
        }
        if let Some(card) = pick_candidate(&cards, skip) {
            return Ok(Some(card));
        }
        for step in spiral_moves(io.settings().max_scroll_steps as usize) {
            Self::scroll_map(io, step)?;
            let cards = Self::read_cards(io)?;
            if let Some(card) = pick_candidate(&cards, skip) {
                return Ok(Some(card));
            }
        }
        Ok(None)
    }

    fn scroll_map<I: RallyIo>(io: &mut I, (dx, dy): (i32, i32)) -> Result<()> {
        let half_x = (dx * RALLY_SWIPE_DX).div_euclid(2);
        let half_y = (dy * RALLY_SWIPE_DY).div_euclid(2);
        let centre = RALLY_SWIPE_CENTRE;
        io.swipe(
            Point::new(centre.x + half_x, centre.y + half_y),
            Point::new(centre.x - half_x, centre.y - half_y),
            RALLY_SWIPE_DURATION,
        )?;
        io.sleep(RALLY_SCROLL_SETTLE)
    }

    pub fn read_cards<I: RallyIo>(io: &mut I) -> Result<Vec<RallyCard>> {
        let shot = io.capture()?;
        let (width, height) = io.shot_size(&shot);
        let mut cards = Vec::new();
        for title in io.card_titles(&shot) {
            let (x, y) = (title.top_left.x, title.top_left.y);
            let (w, h) = (title.width, title.height);
            let crop = CropMargins {
                left: (x - LABEL_PAD).max(0),
                right: (width - (x + w + LABEL_PAD)).max(0),
                top: y + h + LABEL_TOP,
                bottom: (height - (y + h + LABEL_BOTTOM)).max(0),
            };
            let label = io.find(&shot, &LABELS, None, Some(crop))?;
            let status = label.map_or(CardStatus::Open, |(name, _)| CardStatus::of_label(&name));
            let (tap_x, tap_y) = (x + w.div_euclid(2), y + h + CARD_TAP_OFFSET);
            if !tap_is_safe(tap_x, tap_y) {
                debug!("Card at ({tap_x}, {tap_y}) is under a HUD button.");
                continue;
            }
            cards.push(RallyCard {
                x: tap_x,
                y: tap_y,
                status,
            });
        }
        Ok(cards)
    }

    fn join_screen<I: RallyIo>(io: &mut I) -> Result<(bool, bool)> {
        let timeout = seconds(io.settings().screen_timeout_seconds);
        let waited = wait_any(
            io,
            &[RALLY_LIST_TITLE, RALLY_JOIN_BUTTON, RALLY_PENDING_BUTTON],
            timeout,
            "The join screen was not recognised.",
        );
        let found = match timed_out(waited)? {
            Ok(found) => Some(found),
            Err(message) => {
                warn!("{message} Going back.");
                None
            }
        };
        if found
            .as_ref()
            .is_some_and(|(name, _)| name == RALLY_LIST_TITLE)
        {
            return Self::join_rally_list(io);
        }
        let joined = found
            .as_ref()
            .is_some_and(|(name, _)| name == RALLY_JOIN_BUTTON);
        if let (true, Some((_, point))) = (joined, &found) {
            info!("Joining the rally.");
            io.tap(*point)?;
            let changed = wait_any(
                io,
                &[RALLY_PENDING_BUTTON],
                timeout,
                "The join screen did not change.",
            );
            if let Err(message) = timed_out(changed)? {
                info!("{message}");
            }
        } else if found.is_some() {
            info!("Waiting for the leader to accept, going back.");
        }
        Ok((joined, Self::back_to_rally_map(io)?))
    }

    fn join_rally_list<I: RallyIo>(io: &mut I) -> Result<(bool, bool)> {
        let mut joined = false;
        let mut previous = MAX_LIST_JOINS + 1;
        for _ in 0..MAX_LIST_JOINS {
            let buttons = io.find_all(RALLY_LIST_JOIN_BUTTON)?;
            if buttons.is_empty() || buttons.len() >= previous {
                break;
            }
            previous = buttons.len();
            info!("Joining a rally of the list.");
            if let Some(&top) = buttons.iter().min_by_key(|p| p.y) {
                io.tap(top)?;
            }
            joined = true;
            io.sleep(SETTLE)?;
        }
        for _ in 0..BACK_ATTEMPTS {
            io.tap(RALLY_MAP_CLOSE_POINT)?;
            io.sleep(SETTLE)?;
            if find_now(io, &[RALLY_LIST_TITLE])?.is_none() {
                return Ok((joined, true));
            }
        }
        Ok((joined, false))
    }

    fn back_to_rally_map<I: RallyIo>(io: &mut I) -> Result<bool> {
        let timeout = seconds(io.settings().screen_timeout_seconds);
        for _ in 0..BACK_ATTEMPTS {
            io.tap(RALLY_BACK_POINT)?;
            let back = wait_any(
                io,
                &[RALLY_MAP_CLOSE],
                timeout,
                "The hunt map did not come back.",
            );
            if timed_out(back)?.is_ok() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn close_rally_map<I: RallyIo>(io: &mut I) -> Result<()> {
        io.tap(RALLY_MAP_CLOSE_POINT)?;
        let timeout = seconds(io.settings().screen_timeout_seconds);
        let home = wait_any(
            io,
            &HOME_SCREENS,
            timeout,
            "The pinball screen did not come back.",
        );
        if let Err(message) = timed_out(home)? {
            warn!("{message}");
        }
        Ok(())
    }
}

pub struct RallySessionIo<'a> {
    pub session: &'a mut Session,
}

impl RallyIo for RallySessionIo<'_> {
    type Shot = Image;

    fn settings(&self) -> &RallySettings {
        &self.session.settings.coc.rally
    }

    fn now(&self) -> Instant {
        self.session.now()
    }

    fn sleep(&mut self, duration: Duration) -> Result<()> {
        self.session.sleep_cancellable(duration)
    }

    fn capture(&mut self) -> Result<Image> {
        self.session.capture()
    }

    fn shot_size(&self, shot: &Image) -> (i32, i32) {
        (shot.width as i32, shot.height as i32)
    }

    fn find(
        &mut self,
        shot: &Image,
        names: &[&str],
        threshold: Option<Confidence>,
        crop: Option<CropMargins>,
    ) -> Result<Option<(String, Point)>> {
        let options = FindOptions {
            threshold: threshold.unwrap_or(DEFAULT_THRESHOLD),
            ..FindOptions::default()
        };
        let Some(crop) = crop else {
            return Ok(self
                .session
                .find_any_in(shot, names, &options)?
                .map(|(name, hit)| (name, hit.region.center())));
        };
        let (width, height) = self.shot_size(shot);
        let region = BoxRegion::new(
            Point::new(crop.left, crop.top),
            width - crop.right - crop.left,
            height - crop.bottom - crop.top,
        );
        let cropped = shot.crop(region)?;
        Ok(self
            .session
            .find_any_in(&cropped, names, &options)?
            .map(|(name, hit)| {
                let centre = hit.region.center();
                (name, Point::new(centre.x + crop.left, centre.y + crop.top))
            }))
    }

    fn find_all(&mut self, name: &str) -> Result<Vec<Point>> {
        let image = self.session.capture()?;
        let template = self.session.templates.get(name)?;
        Ok(find_all(&image, template, DEFAULT_THRESHOLD, false, 10)?
            .iter()
            .map(|hit| hit.region.center())
            .collect())
    }

    fn card_titles(&mut self, shot: &Image) -> Vec<BoxRegion> {
        find_card_titles(shot)
    }

    fn confirm_shown(&mut self, shot: &Image) -> bool {
        confirm_button_shown(shot)
    }

    fn reveal_shown(&mut self, shot: &Image) -> bool {
        more_group_reveal_shown(shot)
    }

    fn tap(&mut self, point: Point) -> Result<()> {
        self.session.tap(point)
    }

    fn swipe(&mut self, start: Point, end: Point, duration: Duration) -> Result<()> {
        self.session.swipe(start, end, duration)
    }
}

pub fn open_pinball_screen(session: &mut Session) -> Result<()> {
    open_pinball(&mut RallySessionIo { session })
}

pub fn run_auto_rally(session: &mut Session) -> Result<RallyOutcome> {
    session.open_eyes(false)?;
    AutoRally::new().run(&mut RallySessionIo { session })
}
