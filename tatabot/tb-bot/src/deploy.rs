use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tb_core::{Point, Result, TbError};
use tb_vision::Image;
use tracing::{debug, error, info, warn};

use crate::battle_layout::{
    card_box, cell_at, find_card_lefts, plan_drag, Bounds, Layout, ALL_FILTER_POINT, BATTLE_LAYOUT,
    DOJO_LAYOUT, STAGE_LABEL_BOX,
};
use crate::card_recognition::{CardRecognizer, Element};
use crate::deployment_plan::plan_deployment;
use crate::events::TaskEvent;
use crate::formation::{Formation, StageId, Unit};
use crate::ocr::OcrHandle;
use crate::quick_formation::mapping::OVERRIDE_FILE_NAME;
use crate::quick_formation::{
    FallbackNotices, QuickDeployError, QuickDeployOutcome, QuickDeployer, QuickLayout, RootShell,
    TatariMap,
};
use crate::session::Session;
use crate::tatari_api::TatariApi;

pub const DRAG_SECONDS: Duration = Duration::from_millis(600);
pub const DRAG_ATTEMPTS: usize = 2;
pub const CELL_HALF_SIZE: i32 = 40;
pub const CELL_CHANGE_MIN_DIFF: f64 = 10.0;
pub const DRAG_SETTLE: Duration = Duration::from_secs(1);
pub const SCROLL_DURATION: Duration = Duration::from_millis(1500);
pub const CLEAR_SETTLE: Duration = Duration::from_secs(1);
pub const STABLE_MAX_POLLS: usize = 8;
pub const STABLE_MAX_DIFF: f64 = 0.3;
pub const TRAY_MOVED_MIN_DIFF: f64 = 3.0;
pub const FILL_ATTEMPTS: usize = 5;
pub const TEACH_POLL: Duration = Duration::from_secs(1);
pub const TEACH_ROUNDS: usize = 3;
pub const QUICK_DEPLOY_POINT: Point = Point::new(390, 1800);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeployResult {
    pub count: usize,
    pub needed: usize,
    pub blocked: bool,
}

impl DeployResult {
    pub fn complete(&self) -> bool {
        !self.blocked && self.count >= self.needed
    }
}

pub type TrayCard = (Point, Option<String>);

pub trait TrayReader {
    fn cards(
        &mut self,
        screenshot: &Image,
        layout: &Layout,
        element: Option<Element>,
    ) -> Vec<TrayCard>;

    fn waiting_count(&mut self) -> usize;
}

pub fn crop_clipped(image: &Image, bounds: Bounds) -> Option<Image> {
    let left = bounds.left.max(0);
    let top = bounds.top.max(0);
    let right = bounds.right.min(image.width as i32);
    let bottom = bounds.bottom.min(image.height as i32);
    if right <= left || bottom <= top {
        return None;
    }
    image
        .crop(Bounds::new(left, top, right, bottom).region())
        .ok()
}

pub fn tray_card_crops(screenshot: &Image, layout: &Layout) -> Vec<(Point, Option<Image>)> {
    let lefts = find_card_lefts(screenshot, layout);
    let mut crops = Vec::new();
    for &row_y in layout.tray_rows_y {
        for &card_left in &lefts {
            let center = Point::new(card_left + layout.card_size.0 / 2, row_y);
            crops.push((center, crop_clipped(screenshot, card_box(layout, center))));
        }
    }
    crops
}

fn to_battle_size(crop: Image, layout: &Layout) -> Image {
    if layout.card_size == BATTLE_LAYOUT.card_size {
        return crop;
    }
    let (width, height) = BATTLE_LAYOUT.card_size;
    tb_vision::resize_bilinear(&crop, width as u32, height as u32)
}

impl TrayReader for CardRecognizer {
    fn cards(
        &mut self,
        screenshot: &Image,
        layout: &Layout,
        element: Option<Element>,
    ) -> Vec<TrayCard> {
        tray_card_crops(screenshot, layout)
            .into_iter()
            .map(|(center, crop)| {
                let id = crop.and_then(|crop| {
                    let card = to_battle_size(crop, layout);
                    self.recognize(&card, element)
                        .evolution_id()
                        .map(str::to_string)
                });
                (center, id)
            })
            .collect()
    }

    fn waiting_count(&mut self) -> usize {
        CardRecognizer::waiting_count(self)
    }
}

pub fn parse_counter(text: &str) -> Option<u32> {
    let chars: Vec<char> = text.chars().collect();
    for start in 0..chars.len() {
        if !chars[start].is_ascii_digit() {
            continue;
        }
        let mut at = start;
        while at < chars.len() && chars[at].is_ascii_digit() {
            at += 1;
        }
        let digits: String = chars[start..at].iter().collect();
        while at < chars.len() && chars[at].is_whitespace() {
            at += 1;
        }
        if chars.get(at) != Some(&'/') {
            continue;
        }
        at += 1;
        while at < chars.len() && chars[at].is_whitespace() {
            at += 1;
        }
        if chars.get(at).is_some_and(char::is_ascii_digit) {
            return digits.parse().ok();
        }
    }
    None
}

pub trait CounterReader {
    fn read(&mut self, crop: &Image) -> Result<Option<u32>>;
}

#[derive(Debug, Clone)]
pub struct OcrCounter {
    ocr: OcrHandle,
}

impl OcrCounter {
    pub fn new(ocr: OcrHandle) -> Self {
        Self { ocr }
    }
}

impl CounterReader for OcrCounter {
    fn read(&mut self, crop: &Image) -> Result<Option<u32>> {
        Ok(parse_counter(&self.ocr.extract_text(crop)?))
    }
}

pub fn read_stage(ocr: &OcrHandle, screenshot: &Image) -> Result<Option<StageId>> {
    read_stage_in(ocr, screenshot, STAGE_LABEL_BOX)
}

pub fn read_stage_in(
    ocr: &OcrHandle,
    screenshot: &Image,
    bounds: Bounds,
) -> Result<Option<StageId>> {
    let Some(crop) = crop_clipped(screenshot, bounds) else {
        return Ok(None);
    };
    Ok(StageId::parse(&ocr.extract_text(&crop)?))
}

pub trait QuickDeploy {
    fn deploy(
        &mut self,
        units: &[Unit],
        layout: &Layout,
        press: &mut dyn FnMut() -> Result<()>,
        counter: &mut dyn FnMut() -> Result<Option<u32>>,
    ) -> std::result::Result<QuickDeployOutcome, QuickDeployError>;
}

impl QuickDeploy for QuickDeployer<'_> {
    fn deploy(
        &mut self,
        units: &[Unit],
        layout: &Layout,
        press: &mut dyn FnMut() -> Result<()>,
        counter: &mut dyn FnMut() -> Result<Option<u32>>,
    ) -> std::result::Result<QuickDeployOutcome, QuickDeployError> {
        self.deploy_with(units, layout, press, Some(counter))
    }
}

pub fn quick_deployer_for<'a>(
    shell: impl RootShell + 'a,
    state_dir: &Path,
    data_dir: &Path,
) -> QuickDeployer<'a> {
    QuickDeployer::new(shell)
        .with_state_dir(state_dir)
        .with_mapping(TatariMap::with_override_file(
            data_dir.join(OVERRIDE_FILE_NAME),
        ))
}

pub fn mean_abs_diff(a: &Image, b: &Image, bounds: Bounds) -> f64 {
    let width = a.width.min(b.width) as i32;
    let height = a.height.min(b.height) as i32;
    let left = bounds.left.clamp(0, width) as usize;
    let right = bounds.right.clamp(0, width) as usize;
    let top = bounds.top.clamp(0, height) as usize;
    let bottom = bounds.bottom.clamp(0, height) as usize;
    if right <= left || bottom <= top {
        return f64::NAN;
    }
    let mut total: u64 = 0;
    for y in top..bottom {
        let ra = &a.data[(y * a.width as usize + left) * 3..(y * a.width as usize + right) * 3];
        let rb = &b.data[(y * b.width as usize + left) * 3..(y * b.width as usize + right) * 3];
        total += ra
            .iter()
            .zip(rb)
            .map(|(x, y)| u64::from(x.abs_diff(*y)))
            .sum::<u64>();
    }
    total as f64 / ((bottom - top) * (right - left) * 3) as f64
}

type Wanted = Vec<(String, Unit)>;

fn upsert(map: &mut Wanted, key: String, unit: Unit) {
    match map.iter_mut().find(|(k, _)| *k == key) {
        Some(entry) => entry.1 = unit,
        None => map.push((key, unit)),
    }
}

fn element_of(unit: &Unit) -> String {
    unit.tatari_id
        .split('-')
        .next()
        .unwrap_or_default()
        .to_string()
}

fn group_by_element<'u>(units: impl IntoIterator<Item = &'u Unit>) -> Vec<(String, Vec<Unit>)> {
    let mut groups: Vec<(String, Vec<Unit>)> = Vec::new();
    for unit in units {
        let element = element_of(unit);
        match groups.iter_mut().find(|(e, _)| *e == element) {
            Some((_, list)) => list.push(unit.clone()),
            None => groups.push((element, vec![unit.clone()])),
        }
    }
    groups
}

fn option_text(value: Option<u32>) -> String {
    value.map_or_else(|| "None".to_string(), |v| v.to_string())
}

pub type ReaderFactory<'a> = Box<dyn FnMut() -> Result<Box<dyn TrayReader + 'a>> + 'a>;

pub struct Deployer<'a> {
    layout: Layout,
    tray_element: Option<Element>,
    make_reader: ReaderFactory<'a>,
    reader: Option<Box<dyn TrayReader + 'a>>,
    counter: Option<Box<dyn CounterReader + 'a>>,
    quick: Option<Box<dyn QuickDeploy + 'a>>,
    notices: FallbackNotices,
    deployed_count: Option<u32>,
    occupied: Vec<(usize, usize)>,
}

impl<'a> Deployer<'a> {
    pub fn new(make_reader: ReaderFactory<'a>) -> Self {
        Self {
            layout: BATTLE_LAYOUT,
            tray_element: None,
            make_reader,
            reader: None,
            counter: None,
            quick: None,
            notices: FallbackNotices::default(),
            deployed_count: None,
            occupied: Vec::new(),
        }
    }

    pub fn in_config_dir(api: Arc<TatariApi>, config_dir: impl Into<PathBuf>) -> Self {
        let config_dir = config_dir.into();
        Self::new(Box::new(move || {
            let db = api.db()?;
            Ok(Box::new(CardRecognizer::in_config_dir(db, &config_dir)) as Box<dyn TrayReader>)
        }))
    }

    pub fn with_layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    pub fn with_tray_element(mut self, element: Option<Element>) -> Self {
        self.tray_element = element;
        self
    }

    pub fn with_counter(mut self, counter: Box<dyn CounterReader + 'a>) -> Self {
        self.counter = Some(counter);
        self
    }

    pub fn with_quick(mut self, quick: Box<dyn QuickDeploy + 'a>) -> Self {
        self.quick = Some(quick);
        self
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
    }

    pub fn set_tray_element(&mut self, element: Option<Element>) {
        self.tray_element = element;
    }

    pub fn deployed_count(&self) -> Option<u32> {
        self.deployed_count
    }

    fn reader(&mut self) -> Result<&mut (dyn TrayReader + 'a)> {
        if self.reader.is_none() {
            self.reader = Some((self.make_reader)()?);
        }
        match self.reader.as_deref_mut() {
            Some(reader) => Ok(reader),
            None => Err(TbError::InvalidInput("no tray reader".into())),
        }
    }

    fn visible_cards(&mut self, session: &mut Session) -> Result<Vec<TrayCard>> {
        let screenshot = session.capture()?;
        let layout = self.layout;
        let element = self.tray_element;
        Ok(self.reader()?.cards(&screenshot, &layout, element))
    }

    fn wait_tray_stable(&self, session: &mut Session) -> Result<Image> {
        let tray = self.layout.tray_box;
        let mut previous = session.capture()?;
        let seconds = session.settings.coc.auto_battle.tray_settle_poll_seconds;
        let poll = Duration::from_secs_f64(seconds.max(0.0));
        for _ in 0..STABLE_MAX_POLLS {
            session.sleep_cancellable(poll)?;
            let current = session.capture()?;
            if mean_abs_diff(&current, &previous, tray) <= STABLE_MAX_DIFF {
                return Ok(current);
            }
            previous = current;
        }
        warn!("The tray did not stop moving, continuing anyway.");
        Ok(previous)
    }

    fn scroll_tray(&self, session: &mut Session, forward: bool) -> Result<bool> {
        let layout = self.layout;
        let before = session.capture()?;
        let (start_x, end_x) = if forward {
            (layout.scroll_from_x, layout.scroll_to_x)
        } else {
            (layout.scroll_to_x, layout.scroll_from_x)
        };
        session.swipe(
            Point::new(start_x, layout.scroll_y),
            Point::new(end_x, layout.scroll_y),
            SCROLL_DURATION,
        )?;
        let after = self.wait_tray_stable(session)?;
        Ok(mean_abs_diff(&after, &before, layout.tray_box) > TRAY_MOVED_MIN_DIFF)
    }

    fn scan_owned(&mut self, session: &mut Session) -> Result<HashSet<String>> {
        while self.scroll_tray(session, false)? {}
        let mut owned = HashSet::new();
        loop {
            owned.extend(
                self.visible_cards(session)?
                    .into_iter()
                    .filter_map(|(_, id)| id),
            );
            if !self.scroll_tray(session, true)? {
                break;
            }
        }
        debug!("Recognized {} owned tatari in the tray.", owned.len());
        Ok(owned)
    }

    fn drag_card(&self, session: &mut Session, card: Point, cell: Point) -> Result<()> {
        session.swipe(card, cell, DRAG_SECONDS)?;
        session.sleep_cancellable(DRAG_SETTLE)
    }

    fn counter_reader(&mut self, session: &Session) -> &mut (dyn CounterReader + 'a) {
        self.counter
            .get_or_insert_with(|| Box::new(OcrCounter::new(session.ocr.clone())))
            .as_mut()
    }

    pub fn read_deployed_count(&mut self, session: &mut Session) -> Result<Option<u32>> {
        let screenshot = session.capture()?;
        let Some(crop) = crop_clipped(&screenshot, self.layout.counter_box) else {
            return Ok(None);
        };
        self.counter_reader(session).read(&crop)
    }

    fn select_element(&self, session: &mut Session, element: Option<&str>) -> Result<()> {
        if !self.layout.has_element_filter {
            return Ok(());
        }
        let point = match element {
            None => ALL_FILTER_POINT,
            Some(name) => Element::from_name(name)
                .ok_or_else(|| TbError::InvalidInput(format!("unknown element {name:?}")))?
                .filter_point(),
        };
        session.tap(point)?;
        self.wait_tray_stable(session)?;
        Ok(())
    }

    fn find_card(&mut self, session: &mut Session, evolution_id: &str) -> Result<Option<Point>> {
        Ok(self
            .visible_cards(session)?
            .into_iter()
            .find(|(_, found)| found.as_deref() == Some(evolution_id))
            .map(|(card, _)| card))
    }

    fn field_move(&self, session: &mut Session, source: Point, target: Point) -> Result<bool> {
        let around = Bounds::new(
            target.x - CELL_HALF_SIZE,
            target.y - CELL_HALF_SIZE,
            target.x + CELL_HALF_SIZE,
            target.y + CELL_HALF_SIZE,
        );
        for _ in 0..DRAG_ATTEMPTS {
            let before = session.capture()?;
            self.drag_card(session, source, target)?;
            let after = session.capture()?;
            if mean_abs_diff(&after, &before, around) > CELL_CHANGE_MIN_DIFF {
                return Ok(true);
            }
            warn!("The unit did not move, trying again.");
        }
        Ok(false)
    }

    fn occupy(&mut self, cell: (usize, usize)) {
        if !self.occupied.contains(&cell) {
            self.occupied.push(cell);
        }
    }

    fn place_card(
        &mut self,
        session: &mut Session,
        mut card: Point,
        row: usize,
        col: usize,
        evolution_id: &str,
    ) -> Result<bool> {
        for attempt in 0..DRAG_ATTEMPTS {
            let path = plan_drag(&self.layout, card, row, col, &self.occupied)?;
            let before = self.deployed_count;
            self.drag_card(session, card, path[1])?;
            let after = self.read_deployed_count(session)?;
            self.deployed_count = after;
            debug!(
                "Dragged card at ({}, {}) to ({}, {}): {} -> {} on the field.",
                card.x,
                card.y,
                path[1].x,
                path[1].y,
                option_text(before),
                option_text(after)
            );
            let registered = match (before, after) {
                (Some(before), Some(after)) => after > before,
                _ => true,
            };
            if registered {
                if path.len() == 3 {
                    let middle = cell_at(&self.layout, path[1]);
                    if !self.field_move(session, path[1], path[2])? {
                        if let Some(middle) = middle {
                            self.occupy(middle);
                        }
                        return Ok(false);
                    }
                }
                self.occupy((row, col));
                return Ok(true);
            }
            warn!(
                "The drag from ({}, {}) did not register, trying again.",
                card.x, card.y
            );
            if attempt + 1 < DRAG_ATTEMPTS {
                if let Some(found) = self.find_card(session, evolution_id)? {
                    card = found;
                }
            }
        }
        Ok(false)
    }

    fn place_wanted(&mut self, session: &mut Session, mut wanted: Wanted) -> Result<Wanted> {
        let mut failed: Wanted = Vec::new();
        loop {
            for (card, evolution_id) in self.visible_cards(session)? {
                let key = evolution_id.unwrap_or_default();
                let Some(position) = wanted.iter().position(|(k, _)| *k == key) else {
                    continue;
                };
                let (_, unit) = wanted.remove(position);
                debug!("Placing {key} at row {}, col {}.", unit.row, unit.col);
                let placed =
                    self.place_card(session, card, unit.row as usize, unit.col as usize, &key)?;
                if !placed {
                    warn!("Could not place {key}.");
                    upsert(&mut failed, key, unit);
                }
            }
            if wanted.is_empty() || !self.scroll_tray(session, false)? {
                break;
            }
        }
        for (evolution_id, _) in &wanted {
            warn!("{evolution_id} was not found in the tray.");
        }
        for (key, unit) in wanted {
            upsert(&mut failed, key, unit);
        }
        Ok(failed)
    }

    fn units_on_field(
        &mut self,
        session: &mut Session,
        needed: usize,
        missing: &[(String, Wanted)],
    ) -> Result<usize> {
        if let Some(count) = self.read_deployed_count(session)? {
            return Ok(count as usize);
        }
        let absent: usize = missing.iter().map(|(_, units)| units.len()).sum();
        Ok(needed.saturating_sub(absent))
    }

    pub fn deploy_formation(
        &mut self,
        session: &mut Session,
        formation: &Formation,
    ) -> Result<DeployResult> {
        if QuickLayout::from_layout(&self.layout).is_some() {
            if let Some(mut quick) = self.quick.take() {
                let layout = self.layout;
                let outcome = {
                    let state = RefCell::new((&mut *self, &mut *session));
                    let mut press = || {
                        let mut guard = state.borrow_mut();
                        guard.1.tap(QUICK_DEPLOY_POINT)
                    };
                    let mut counter = || {
                        let mut guard = state.borrow_mut();
                        let (deployer, session) = &mut *guard;
                        deployer.read_deployed_count(session)
                    };
                    quick.deploy(&formation.units, &layout, &mut press, &mut counter)
                };
                self.quick = Some(quick);
                match outcome {
                    Ok(outcome) if outcome.verified => {
                        self.deployed_count = Some(outcome.count);
                        return Ok(DeployResult {
                            count: outcome.count as usize,
                            needed: outcome.needed,
                            blocked: false,
                        });
                    }
                    Ok(_) => {
                        session.cancel.check()?;
                        self.notices.report_unverified();
                    }
                    Err(error) => {
                        session.cancel.check()?;
                        if !self.notices.report(&error) {
                            return Err(match error {
                                QuickDeployError::Device(message)
                                | QuickDeployError::Interaction(message) => TbError::Adb(message),
                                other => TbError::InvalidInput(other.repr()),
                            });
                        }
                    }
                }
            }
        }
        self.deploy_formation_by_drag(session, formation)
    }

    pub fn deploy_formation_by_drag(
        &mut self,
        session: &mut Session,
        formation: &Formation,
    ) -> Result<DeployResult> {
        if let Err(error) = self.reader() {
            error!("Cannot read the tatari data ({error}); not deploying.");
            return Ok(DeployResult {
                count: 0,
                needed: 0,
                blocked: false,
            });
        }
        let clear_point = self.layout.clear_field_point;
        session.tap(clear_point)?;
        session.sleep_cancellable(CLEAR_SETTLE)?;
        let mut count = self.read_deployed_count(session)?;
        if let Some(left) = count.filter(|&n| n != 0) {
            warn!("Field not empty after clearing ({left}), clearing again.");
            session.tap(clear_point)?;
            session.sleep_cancellable(CLEAR_SETTLE)?;
            count = self.read_deployed_count(session)?;
        }
        self.deployed_count = count;
        self.occupied.clear();

        let by_element = group_by_element(formation.units.iter().take(self.layout.max_deployed));
        let mut missing: Vec<(String, Wanted)> = Vec::new();
        let (mut needed, mut absent) =
            self.deploy_elements(session, formation, &by_element, &mut missing)?;

        let mut teach_rounds = 0;
        while !absent.is_empty() && self.reader()?.waiting_count() > 0 {
            if teach_rounds >= TEACH_ROUNDS || !self.await_card_teaching(session)? {
                self.select_element(session, None)?;
                let count = self.units_on_field(session, needed, &missing)?;
                self.deployed_count = Some(count as u32);
                warn!("Đã xếp {count}/{needed} quân, còn thẻ chưa nhận ra: bỏ đội hình này.");
                return Ok(DeployResult {
                    count,
                    needed,
                    blocked: true,
                });
            }
            teach_rounds += 1;
            let retry = group_by_element(absent.iter());
            let (more_needed, still_absent) =
                self.deploy_elements(session, formation, &retry, &mut missing)?;
            needed += more_needed;
            absent = still_absent;
        }

        let mut count = self.units_on_field(session, needed, &missing)?;
        for fill_round in 1..=FILL_ATTEMPTS {
            if count >= needed || missing.iter().all(|(_, wanted)| wanted.is_empty()) {
                break;
            }
            warn!(
                "Bù quân lần {fill_round}/{FILL_ATTEMPTS}: còn thiếu {} quân.",
                needed - count
            );
            for (element, wanted) in &mut missing {
                if wanted.is_empty() {
                    continue;
                }
                self.select_element(session, Some(element))?;
                self.scan_owned(session)?;
                let pending = std::mem::take(wanted);
                *wanted = self.place_wanted(session, pending)?;
            }
            count = self.units_on_field(session, needed, &missing)?;
        }
        self.select_element(session, None)?;
        self.deployed_count = Some(count as u32);

        info!("Đã xếp {count}/{needed} quân của đội hình.");
        Ok(DeployResult {
            count,
            needed,
            blocked: false,
        })
    }

    fn deploy_elements(
        &mut self,
        session: &mut Session,
        formation: &Formation,
        by_element: &[(String, Vec<Unit>)],
        missing: &mut Vec<(String, Wanted)>,
    ) -> Result<(usize, Vec<Unit>)> {
        let mut needed = 0;
        let mut absent_units = Vec::new();
        for (element, units) in by_element {
            self.select_element(session, Some(element))?;
            let owned = self.scan_owned(session)?;
            let part = Formation {
                stage: formation.stage,
                units: units.clone(),
                index: 0,
                level: None,
            };
            let plan = plan_deployment(&part, owned.iter(), self.layout.max_deployed);
            let mut wanted: Wanted = Vec::new();
            for placement in &plan {
                if let Some(id) = &placement.evolution_id {
                    upsert(&mut wanted, id.clone(), placement.unit.clone());
                }
            }
            let absent: Vec<&str> = plan
                .iter()
                .filter(|p| p.evolution_id.is_none())
                .map(|p| p.unit.evolution_id.as_str())
                .collect();
            absent_units.extend(
                plan.iter()
                    .filter(|p| p.evolution_id.is_none())
                    .map(|p| p.unit.clone()),
            );
            let summary = format!(
                "Hệ {element}: nhận diện {} tatari trong tray, có {}/{} tatari cần",
                owned.len(),
                wanted.len(),
                plan.len()
            );
            if absent.is_empty() {
                info!("{summary}, đủ {}/{}", plan.len(), plan.len());
            } else {
                warn!("{summary}, thiếu {}", absent.join(", "));
            }
            needed += wanted.len();
            let index = match missing.iter().position(|(e, _)| e == element) {
                Some(index) => index,
                None => {
                    missing.push((element.clone(), Vec::new()));
                    missing.len() - 1
                }
            };
            let failed = self.place_wanted(session, wanted.clone())?;
            for (key, unit) in failed {
                upsert(&mut missing[index].1, key, unit);
            }
            let placed = wanted.len() as i64 - missing[index].1.len() as i64;
            info!("Hệ {element}: đã xếp {placed}/{}", wanted.len());
        }
        Ok((needed, absent_units))
    }

    pub fn await_card_teaching(&mut self, session: &mut Session) -> Result<bool> {
        let waiting = self.reader()?.waiting_count();
        if waiting == 0 {
            return Ok(true);
        }
        info!("Có {waiting} thẻ chưa nhận ra, mở cửa sổ đội hình để chỉ cho bot.");
        let viewer_mode = if self.layout == DOJO_LAYOUT {
            "dojo"
        } else {
            "battle"
        };
        session.events.emit(TaskEvent::OpenCardTeaching {
            viewer_mode: viewer_mode.to_string(),
        });
        let limit = session.settings.coc.auto_battle.card_teaching_wait_seconds;
        let deadline = session.now() + Duration::from_secs(u64::from(limit));
        while self.reader()?.waiting_count() > 0 {
            if session.now() >= deadline {
                warn!("Chờ {limit}s mà vẫn còn thẻ chưa nhận ra.");
                return Ok(false);
            }
            session.sleep_cancellable(TEACH_POLL)?;
        }
        Ok(true)
    }
}
