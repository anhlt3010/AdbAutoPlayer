use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{ExtendedColorType, ImageEncoder};
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use tb_core::Result;
use tb_vision::{resize_bilinear, Image};
use tracing::{debug, warn};

use crate::battle_layout::{Bounds, Layout, BATTLE_LAYOUT, DOJO_LAYOUT, ELEMENT_ICON_BOX};
use crate::card_recognition::{classify_element, Element};
use crate::deploy::{crop_clipped, read_stage_in, tray_card_crops};
use crate::formation::{
    load_dojo_formations, load_formations, Formation, FormationSource, StageId,
};
use crate::ocr::OcrHandle;
use crate::tatari_api::TatariApi;
use crate::tatari_db::{TatariDb, ELEMENTS};

pub const VIEW_STAGE_BOX: Bounds = Bounds::new(380, 25, 600, 95);
pub const SPRITE_MAX_SIDE: u32 = 96;
pub const DATA_URI_PREFIX: &str = "data:image/png;base64,";
pub const MIN_ELEMENT_VOTES: usize = 2;
pub const DOJO_MAX_STAGE: u32 = 10;
const BASE_WIDTH: u32 = 1080;
const BASE_HEIGHT: u32 = 1920;
const DASHES: [char; 3] = ['\u{2013}', '\u{2014}', '\u{2212}'];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    Battle,
    Dojo,
}

impl ViewMode {
    pub fn layout(self) -> Layout {
        match self {
            Self::Battle => BATTLE_LAYOUT,
            Self::Dojo => DOJO_LAYOUT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FormationViewStatus {
    Ok,
    NoDevice,
    StageUnreadable,
    StageInvalid,
    NoFormation,
    ElementUnreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewUnit {
    pub row: u32,
    pub col: u32,
    pub tatari_id: String,
    pub evolution_id: String,
    pub name: String,
    pub tier: i64,
    pub glitter: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewFormation {
    pub level: Option<i64>,
    pub units: Vec<ViewUnit>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sprites(pub Vec<(String, String)>);

impl Sprites {
    pub fn get(&self, evolution_id: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(id, _)| id == evolution_id)
            .map(|(_, uri)| uri.as_str())
    }
}

impl Serialize for Sprites {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (id, uri) in &self.0 {
            map.serialize_entry(id, uri)?;
        }
        map.end()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FormationViewResponse {
    pub status: FormationViewStatus,
    pub stage: Option<String>,
    pub formations: Vec<ViewFormation>,
    pub sprites: Sprites,
    pub element: Option<String>,
    pub mode: ViewMode,
}

pub trait ViewSource: FormationSource {
    fn db(&self) -> Result<Arc<TatariDb>>;
    fn forget_memo(&self);
}

impl ViewSource for TatariApi {
    fn db(&self) -> Result<Arc<TatariDb>> {
        TatariApi::db(self)
    }

    fn forget_memo(&self) {
        TatariApi::forget_memo(self);
    }
}

fn round_aspect(number: f64, key: impl Fn(f64) -> f64) -> u32 {
    let (floor, ceil) = (number.floor(), number.ceil());
    let best = if key(ceil) < key(floor) { ceil } else { floor };
    best.max(1.0) as u32
}

pub fn thumbnail_size(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    if max_side >= width && max_side >= height {
        return (width, height);
    }
    let aspect = f64::from(width) / f64::from(height);
    let side = f64::from(max_side);
    if 1.0 >= aspect {
        let x = round_aspect(side * aspect, |n| (aspect - n / side).abs());
        (x, max_side)
    } else {
        let y = round_aspect(side / aspect, |n| {
            if n == 0.0 {
                0.0
            } else {
                (aspect - side / n).abs()
            }
        });
        (max_side, y)
    }
}

pub fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn encode_sprite(path: &Path) -> Option<String> {
    let sprite = image::open(path).ok()?.to_rgba8();
    let (width, height) = thumbnail_size(sprite.width(), sprite.height(), SPRITE_MAX_SIDE);
    let sprite = if (width, height) == (sprite.width(), sprite.height()) {
        sprite
    } else {
        image::imageops::resize(&sprite, width, height, FilterType::CatmullRom)
    };
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(sprite.as_raw(), width, height, ExtendedColorType::Rgba8)
        .ok()?;
    Some(format!("{DATA_URI_PREFIX}{}", base64(&png)))
}

pub fn sprite_data_uri(path: &Path) -> Option<String> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<String>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(uri) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
        return uri.clone();
    }
    let uri = encode_sprite(path);
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf(), uri.clone());
    uri
}

fn view_unit(unit: &crate::formation::Unit) -> ViewUnit {
    ViewUnit {
        row: unit.row,
        col: unit.col,
        tatari_id: unit.tatari_id.clone(),
        evolution_id: unit.evolution_id.clone(),
        name: unit.name.clone(),
        tier: unit.tier,
        glitter: unit.glitter,
    }
}

fn collect_sprites(formations: &[Formation], db: &TatariDb) -> Sprites {
    let mut sprites = Sprites::default();
    for formation in formations {
        for unit in &formation.units {
            if sprites.get(&unit.evolution_id).is_some() {
                continue;
            }
            let uri = db
                .get(&unit.evolution_id)
                .and_then(|sprite| sprite_data_uri(&sprite.image_path));
            if let Some(uri) = uri {
                sprites.0.push((unit.evolution_id.clone(), uri));
            }
        }
    }
    sprites
}

pub fn build_response(
    stage: StageId,
    formations: &[Formation],
    db: &TatariDb,
    element: Option<String>,
    mode: ViewMode,
) -> FormationViewResponse {
    if formations.is_empty() {
        return FormationViewResponse {
            status: FormationViewStatus::NoFormation,
            stage: Some(stage.to_string()),
            formations: Vec::new(),
            sprites: Sprites::default(),
            element,
            mode,
        };
    }
    FormationViewResponse {
        status: FormationViewStatus::Ok,
        stage: Some(stage.to_string()),
        formations: formations
            .iter()
            .map(|formation| ViewFormation {
                level: formation.level,
                units: formation.units.iter().map(view_unit).collect(),
            })
            .collect(),
        sprites: collect_sprites(formations, db),
        element,
        mode,
    }
}

pub fn scaled(screenshot: &Image) -> Image {
    if (screenshot.width, screenshot.height) == (BASE_WIDTH, BASE_HEIGHT) {
        return screenshot.clone();
    }
    resize_bilinear(screenshot, BASE_WIDTH, BASE_HEIGHT)
}

pub fn read_stage_from_screenshot(
    ocr: &OcrHandle,
    screenshot: &Image,
    bounds: Bounds,
) -> Result<Option<StageId>> {
    read_stage_in(ocr, &scaled(screenshot), bounds)
}

pub fn tally_votes(votes: &[(Element, usize)]) -> Option<Element> {
    let leader = votes.iter().map(|(_, n)| *n).max()?;
    if leader < MIN_ELEMENT_VOTES {
        return None;
    }
    let mut leaders = votes.iter().filter(|(_, n)| *n == leader);
    let first = leaders.next()?.0;
    if leaders.next().is_some() {
        return None;
    }
    Some(first)
}

pub fn read_tray_element_with(
    screenshot: &Image,
    layout: &Layout,
    classify: &mut dyn FnMut(&Image) -> Option<Element>,
) -> Option<Element> {
    let screenshot = scaled(screenshot);
    let (card_width, card_height) = layout.card_size;
    let mut votes: Vec<(Element, usize)> = Vec::new();
    for (_, crop) in tray_card_crops(&screenshot, layout) {
        let Some(card) = crop else {
            continue;
        };
        if (card.height as i32) < card_height || (card.width as i32) < card_width {
            continue;
        }
        let card = if layout.card_size == BATTLE_LAYOUT.card_size {
            card
        } else {
            let (width, height) = BATTLE_LAYOUT.card_size;
            resize_bilinear(&card, width as u32, height as u32)
        };
        let Some(icon) = crop_clipped(&card, ELEMENT_ICON_BOX) else {
            continue;
        };
        if let Some(element) = classify(&icon) {
            match votes.iter_mut().find(|(e, _)| *e == element) {
                Some((_, count)) => *count += 1,
                None => votes.push((element, 1)),
            }
        }
    }
    tally_votes(&votes)
}

pub fn read_tray_element(screenshot: &Image, layout: &Layout) -> Option<Element> {
    read_tray_element_with(screenshot, layout, &mut |icon| classify_element(icon))
}

pub fn parse_typed_stage(text: &str) -> Option<StageId> {
    let normalised: String = text
        .chars()
        .map(|c| if DASHES.contains(&c) { '-' } else { c })
        .collect();
    StageId::parse(&normalised)
}

fn db_of(source: &dyn ViewSource) -> Arc<TatariDb> {
    source.db().unwrap_or_else(|error| {
        warn!("Tatari database not available, showing no sprites.");
        debug!("Tatari database error: {error}");
        Arc::new(TatariDb::new(Vec::new()))
    })
}

fn empty(
    status: FormationViewStatus,
    stage: Option<StageId>,
    mode: ViewMode,
) -> FormationViewResponse {
    FormationViewResponse {
        status,
        stage: stage.map(|s| s.to_string()),
        formations: Vec::new(),
        sprites: Sprites::default(),
        element: None,
        mode,
    }
}

fn load_dojo_view(
    stage_text: Option<&str>,
    grab: &mut dyn FnMut() -> Result<Image>,
    ocr: &OcrHandle,
    source: &dyn ViewSource,
    element: Option<&str>,
) -> Result<FormationViewResponse> {
    let mut element = element.filter(|e| ELEMENTS.contains(e)).map(str::to_string);
    let stage = match stage_text {
        Some(text) => match parse_typed_stage(text) {
            Some(stage) if stage.number <= DOJO_MAX_STAGE => stage,
            _ => {
                return Ok(empty(
                    FormationViewStatus::StageInvalid,
                    None,
                    ViewMode::Dojo,
                ))
            }
        },
        None => {
            let screenshot = match grab() {
                Ok(screenshot) => screenshot,
                Err(error) => {
                    debug!("Formation viewer could not take a screenshot: {error}");
                    return Ok(empty(FormationViewStatus::NoDevice, None, ViewMode::Dojo));
                }
            };
            let stage = read_stage_from_screenshot(ocr, &screenshot, DOJO_LAYOUT.stage_label_box)?;
            let Some(stage) = stage.filter(|s| s.number <= DOJO_MAX_STAGE) else {
                return Ok(empty(
                    FormationViewStatus::StageUnreadable,
                    None,
                    ViewMode::Dojo,
                ));
            };
            if let Some(read) = read_tray_element(&screenshot, &DOJO_LAYOUT) {
                element = Some(read.as_str().to_string());
            }
            stage
        }
    };
    let Some(element) = element else {
        return Ok(empty(
            FormationViewStatus::ElementUnreadable,
            Some(stage),
            ViewMode::Dojo,
        ));
    };
    let formations = load_dojo_formations(source, &element, stage);
    Ok(build_response(
        stage,
        &formations,
        &db_of(source),
        Some(element),
        ViewMode::Dojo,
    ))
}

pub fn load_formation_view(
    stage_text: Option<&str>,
    grab: &mut dyn FnMut() -> Result<Image>,
    ocr: &OcrHandle,
    source: &dyn ViewSource,
    mode: ViewMode,
    element: Option<&str>,
    refresh: bool,
) -> Result<FormationViewResponse> {
    if refresh {
        source.forget_memo();
    }
    if mode == ViewMode::Dojo {
        return load_dojo_view(stage_text, grab, ocr, source, element);
    }
    let stage = match stage_text {
        Some(text) => match parse_typed_stage(text) {
            Some(stage) => stage,
            None => return Ok(empty(FormationViewStatus::StageInvalid, None, mode)),
        },
        None => {
            let screenshot = match grab() {
                Ok(screenshot) => screenshot,
                Err(error) => {
                    debug!("Formation viewer could not take a screenshot: {error}");
                    return Ok(empty(FormationViewStatus::NoDevice, None, mode));
                }
            };
            match read_stage_from_screenshot(ocr, &screenshot, VIEW_STAGE_BOX)? {
                Some(stage) => stage,
                None => return Ok(empty(FormationViewStatus::StageUnreadable, None, mode)),
            }
        }
    };
    let formations = load_formations(source, stage);
    Ok(build_response(
        stage,
        &formations,
        &db_of(source),
        None,
        mode,
    ))
}
