use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha1::{Digest, Sha1};
use tb_core::{Result, TbError};
use tb_vision::{
    bgr_to_hsv, flood_fill_mask, match_template, match_template_f32, match_template_masked,
    resize_area, resize_area_f32, Image, Raster,
};
use tracing::{debug, warn};

use crate::battle_layout::{Bounds, CARD_ART_BOX, ELEMENT_ICON_BOX};
use crate::tatari_api::write_atomic;
use crate::tatari_db::{Sprite, TatariDb};

pub const TEMPLATE_DIR_NAME: &str = "clash_of_critters_cards";
pub const UNRECOGNIZED_DIR_NAME: &str = "clash_of_critters_unrecognized";
pub const DEFAULT_THRESHOLD: f64 = 0.4;
pub const DEFAULT_MARGIN: f64 = 0.05;
pub const TEMPLATE_MIN_SCORE: f64 = 0.8;

const ELEMENT_COLORS: [(Element, f64, f64); 5] = [
    (Element::Rock, 15.0, 159.0),
    (Element::Lightning, 22.0, 250.0),
    (Element::Grass, 47.0, 197.0),
    (Element::Water, 106.0, 238.0),
    (Element::Fire, 173.0, 254.0),
];
const HUE_RANGE: f64 = 180.0;
const MIN_ICON_SATURATION: u8 = 90;
const MIN_ICON_VALUE: u8 = 80;
const MIN_ICON_PIXELS: usize = 200;
const HUE_WEIGHT: f64 = 2.0;
const VALUE_WEIGHT: f64 = 0.1;
const MAX_ICON_DISTANCE: f64 = 15.0;

const ART_TOP: usize = 44;
const ART_BOTTOM: usize = 166;
const SKILL_ICON_ROWS: (usize, usize) = (6, 60);
const SKILL_ICON_COLS: (usize, usize) = (0, 56);
const DARK_VALUE: u8 = 100;
const SEARCH_SCALE: f64 = 0.5;
const COLOUR_SCALE: f64 = 0.25;
const SPRITE_SIZES: [f64; 7] = [110.0, 130.0, 150.0, 170.0, 190.0, 210.0, 240.0];
const MIN_SPRITE_SIDE: usize = 4;
const ALPHA_MIN: u8 = 128;
const FLAT_STD: f64 = 1e-3;
const BACKGROUND_TOLERANCE: u8 = 14;
const BACKGROUND_SEED_STEP: usize = 4;
const OPAQUE: u8 = 255;

const TEMPLATE_MARGIN: i32 = 5;
const CHECK_ROWS: (i32, i32) = (60, 150);
const CHECK_COLS: (i32, i32) = (30, 130);
const CHECK_HUE: (u8, u8) = (45, 75);
const CHECK_MIN_SATURATION: u8 = 120;
const CHECK_MIN_VALUE: u8 = 150;
const CHECK_MIN_FRACTION: f64 = 0.05;
const DIMMED_MAX_ART_MEAN: f64 = 100.0;
const NAME_HASH_LEN: usize = 12;
const PNG_EXTENSION: &str = "png";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Element {
    Fire,
    Water,
    Grass,
    Rock,
    Lightning,
}

impl Element {
    pub const ALL: [Element; 5] = [
        Element::Fire,
        Element::Water,
        Element::Grass,
        Element::Rock,
        Element::Lightning,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fire => "fire",
            Self::Water => "water",
            Self::Grass => "grass",
            Self::Rock => "rock",
            Self::Lightning => "lightning",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recognition {
    Known(String),
    Deployed,
    NoElement,
    Unrecognized,
}

impl Recognition {
    pub fn evolution_id(&self) -> Option<&str> {
        match self {
            Self::Known(id) => Some(id),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub evolution_id: String,
    pub tatari_id: String,
    pub tier: i64,
    pub outline: f64,
    pub colour: f64,
}

impl Candidate {
    pub fn score(&self) -> f64 {
        (self.outline + self.colour) / 2.0
    }
}

fn crop(image: &Image, bounds: Bounds) -> Option<Image> {
    image.crop(bounds.region()).ok()
}

fn median(values: &mut [u8]) -> f64 {
    values.sort_unstable();
    let n = values.len();
    if n % 2 == 1 {
        f64::from(values[n / 2])
    } else {
        (f64::from(values[n / 2 - 1]) + f64::from(values[n / 2])) / 2.0
    }
}

pub fn classify_element(icon: &Image) -> Option<Element> {
    let hsv = bgr_to_hsv(icon);
    let (mut hues, mut values) = (Vec::new(), Vec::new());
    for p in hsv.data.as_chunks::<3>().0 {
        if p[1] > MIN_ICON_SATURATION && p[2] > MIN_ICON_VALUE {
            hues.push(p[0]);
            values.push(p[2]);
        }
    }
    if hues.len() < MIN_ICON_PIXELS {
        return None;
    }
    let (hue, value) = (median(&mut hues), median(&mut values));
    let mut best: Option<(Element, f64)> = None;
    for (element, ref_hue, ref_value) in ELEMENT_COLORS {
        let diff = (hue - ref_hue).abs();
        let diff = diff.min(HUE_RANGE - diff);
        let distance = diff * HUE_WEIGHT + (value - ref_value).abs() * VALUE_WEIGHT;
        if best.is_none_or(|(_, d)| distance < d) {
            best = Some((element, distance));
        }
    }
    best.filter(|&(_, d)| d <= MAX_ICON_DISTANCE)
        .map(|(e, _)| e)
}

pub fn is_deployed(card: &Image) -> bool {
    let Some(art) = crop(card, CARD_ART_BOX) else {
        return false;
    };
    let mean = art.data.iter().map(|&v| u64::from(v)).sum::<u64>() as f64 / art.data.len() as f64;
    if mean >= DIMMED_MAX_ART_MEAN {
        return false;
    }
    let middle = Bounds::new(CHECK_COLS.0, CHECK_ROWS.0, CHECK_COLS.1, CHECK_ROWS.1);
    let Some(middle) = crop(card, middle) else {
        return false;
    };
    let hsv = bgr_to_hsv(&middle);
    let pixels = hsv.data.as_chunks::<3>().0;
    let green = pixels
        .iter()
        .filter(|p| {
            p[0] > CHECK_HUE.0
                && p[0] < CHECK_HUE.1
                && p[1] > CHECK_MIN_SATURATION
                && p[2] > CHECK_MIN_VALUE
        })
        .count();
    green as f64 / pixels.len() as f64 >= CHECK_MIN_FRACTION
}

pub fn read_image(path: &Path) -> Option<Image> {
    let bytes = std::fs::read(path).ok()?;
    Image::from_png(&bytes).ok()
}

fn write_png(path: &Path, image: &Image) -> Result<()> {
    let png = image.to_png()?;
    write_atomic(path, &png)
        .map_err(|e| TbError::Image(format!("cannot write {}: {e}", path.display())))
}

fn best_score(scores: &[f32]) -> f64 {
    scores
        .iter()
        .map(|&s| if s.is_finite() { f64::from(s) } else { -1.0 })
        .fold(f64::NEG_INFINITY, f64::max)
}

fn template_of(card: &Image) -> Option<Image> {
    let art = CARD_ART_BOX;
    let m = TEMPLATE_MARGIN;
    crop(
        card,
        Bounds::new(art.left + m, art.top + m, art.right - m, art.bottom - m),
    )
}

fn art_score(card: &Image, template: &Image) -> Option<f64> {
    let search = crop(card, CARD_ART_BOX)?;
    let map = match_template(&search, template, false).ok()?;
    Some(best_score(&map.scores))
}

pub fn art_match_score(card: &Image, other: &Image) -> f64 {
    template_of(other)
        .and_then(|template| art_score(card, &template))
        .unwrap_or(-1.0)
}

fn png_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(PNG_EXTENSION))
        })
        .collect();
    files.sort_by_key(|p| {
        let name = p
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        (name.to_lowercase(), name)
    });
    files
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

type Signature = Vec<(String, u128)>;

pub struct CardTemplateStore {
    directory: PathBuf,
    templates: HashMap<Element, Vec<(String, Image)>>,
    signatures: HashMap<Element, Signature>,
}

impl CardTemplateStore {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
            templates: HashMap::new(),
            signatures: HashMap::new(),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    fn signature(&self, element: Element) -> Signature {
        let mut files: Signature = png_files(&self.directory.join(element.as_str()))
            .into_iter()
            .filter_map(|path| {
                let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
                let nanos = modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos());
                Some((path.file_name()?.to_string_lossy().into_owned(), nanos))
            })
            .collect();
        files.sort();
        files
    }

    fn of_element(&mut self, element: Element) -> &mut Vec<(String, Image)> {
        if !self.templates.contains_key(&element) {
            let signature = self.signature(element);
            self.signatures.insert(element, signature);
            let mut loaded = Vec::new();
            for path in png_files(&self.directory.join(element.as_str())) {
                match read_image(&path) {
                    Some(image) => loaded.push((stem(&path), image)),
                    None => warn!("Skipping unreadable card template {}.", path.display()),
                }
            }
            self.templates.insert(element, loaded);
        }
        self.templates.entry(element).or_default()
    }

    pub fn match_card(&mut self, card: &Image, element: Element) -> Option<String> {
        let found = self.best_template(card, element);
        if found.is_none() && Some(&self.signature(element)) != self.signatures.get(&element) {
            self.templates.remove(&element);
            return self.best_template(card, element);
        }
        found
    }

    fn best_template(&mut self, card: &Image, element: Element) -> Option<String> {
        let search = crop(card, CARD_ART_BOX)?;
        let mut best: Option<String> = None;
        let mut top = TEMPLATE_MIN_SCORE;
        for (evolution_id, template) in self.of_element(element).iter() {
            let Ok(map) = match_template(&search, template, false) else {
                warn!("Card template {evolution_id} does not fit a card; skipping it.");
                continue;
            };
            let score = best_score(&map.scores);
            if score >= top {
                best = Some(evolution_id.clone());
                top = score;
            }
        }
        best
    }

    pub fn save(&mut self, evolution_id: &str, card: &Image) -> Result<()> {
        let prefix = evolution_id.split('-').next().unwrap_or_default();
        let element = Element::from_name(prefix).ok_or_else(|| {
            TbError::InvalidInput(format!("{evolution_id} is not an evolution id"))
        })?;
        let template = template_of(card)
            .ok_or_else(|| TbError::InvalidInput("the card is too small".into()))?;
        let templates = self.of_element(element);
        match templates.iter_mut().find(|(id, _)| id == evolution_id) {
            Some(entry) => entry.1 = template.clone(),
            None => templates.push((evolution_id.to_string(), template.clone())),
        }
        let path = self
            .directory
            .join(element.as_str())
            .join(format!("{evolution_id}.png"));
        write_png(&path, &template)
    }
}

fn alpha_from_background(bgr: &Raster<u8>) -> Vec<u8> {
    let (w, h) = (bgr.width, bgr.height);
    let mut mask = Raster::filled(w + 2, h + 2, 1, 0u8);
    let step = BACKGROUND_SEED_STEP;
    let mut seeds: Vec<(usize, usize)> = (0..w).step_by(step).map(|x| (x, 0)).collect();
    seeds.extend((0..w).step_by(step).map(|x| (x, h - 1)));
    seeds.extend((0..h).step_by(step).map(|y| (0, y)));
    seeds.extend((0..h).step_by(step).map(|y| (w - 1, y)));
    for (x, y) in seeds {
        if mask.data[(y + 1) * (w + 2) + x + 1] == 0 {
            flood_fill_mask(bgr, &mut mask, x, y, BACKGROUND_TOLERANCE);
        }
    }
    let mut alpha = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let background = mask.data[(y + 1) * (w + 2) + x + 1] > 0;
            alpha.push(if background { 0 } else { OPAQUE });
        }
    }
    alpha
}

fn load_sprite(path: &Path) -> Option<Raster<u8>> {
    let bytes = std::fs::read(path).ok()?;
    let mut image = Raster::from_png_unchanged(&bytes).ok()?;
    if image.channels == 1 {
        image = Raster {
            width: image.width,
            height: image.height,
            channels: 3,
            data: image.data.iter().flat_map(|&g| [g, g, g]).collect(),
        };
    }
    if image.channels == 3 {
        let alpha = alpha_from_background(&image);
        let data = image
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .zip(&alpha)
            .flat_map(|(p, &a)| [p[0], p[1], p[2], a])
            .collect();
        image = Raster {
            width: image.width,
            height: image.height,
            channels: 4,
            data,
        };
    }
    Some(image)
}

fn dark(pixel: &[u8]) -> bool {
    pixel[0].max(pixel[1]).max(pixel[2]) < DARK_VALUE
}

struct CardArt {
    outline: Raster<f32>,
    colour: Raster<u8>,
}

fn card_art(card: &Image) -> Option<CardArt> {
    let width = card.width as usize;
    if (card.height as usize) < ART_BOTTOM {
        return None;
    }
    let rows = ART_BOTTOM - ART_TOP;
    let region = Raster::new(
        width,
        rows,
        3,
        card.data[ART_TOP * width * 3..ART_BOTTOM * width * 3].to_vec(),
    )
    .ok()?;
    let mut map = Raster::filled(width, rows, 1, 0f32);
    for y in 0..rows {
        for x in 0..width {
            let skill_icon = (SKILL_ICON_ROWS.0..SKILL_ICON_ROWS.1).contains(&y)
                && (SKILL_ICON_COLS.0..SKILL_ICON_COLS.1).contains(&x);
            if !skill_icon && dark(region.pixel(x, y)) {
                map.data[y * width + x] = 1.0;
            }
        }
    }
    let outline = resize_area_f32(
        &map,
        (width as f64 * SEARCH_SCALE) as usize,
        (rows as f64 * SEARCH_SCALE) as usize,
    );
    let n = outline.data.len() as f64;
    let mean = outline.data.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let var = outline
        .data
        .iter()
        .map(|&v| (f64::from(v) - mean).powi(2))
        .sum::<f64>()
        / n;
    if var.sqrt() < FLAT_STD {
        return None;
    }
    let colour = resize_area(
        &region,
        (width as f64 * COLOUR_SCALE) as usize,
        (rows as f64 * COLOUR_SCALE) as usize,
    );
    Some(CardArt { outline, colour })
}

fn sprite_size(sprite: &Raster<u8>, long_side: f64, scale: f64) -> (usize, usize) {
    let factor = long_side * scale / sprite.width.max(sprite.height) as f64;
    (
        ((sprite.width as f64 * factor) as usize).max(MIN_SPRITE_SIDE),
        ((sprite.height as f64 * factor) as usize).max(MIN_SPRITE_SIDE),
    )
}

fn score_sprite(sprite: &Sprite, image: Option<&Raster<u8>>, art: &CardArt) -> Candidate {
    let mut candidate = Candidate {
        evolution_id: sprite.evolution_id.clone(),
        tatari_id: sprite.tatari_id.clone(),
        tier: sprite.tier,
        outline: -1.0,
        colour: -1.0,
    };
    let Some(image) = image else {
        return candidate;
    };
    let (th, tw) = (art.outline.height, art.outline.width);
    for long_side in SPRITE_SIZES {
        let (w, h) = sprite_size(image, long_side, SEARCH_SCALE);
        let resized = resize_area(image, w, h);
        let outline: Vec<f32> = resized
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                if p[3] >= ALPHA_MIN && dark(p) {
                    1.0
                } else {
                    0.0
                }
            })
            .collect();
        let outline = Raster {
            width: w,
            height: h,
            channels: 1,
            data: outline,
        }
        .pad_constant(th / 2, th / 2, tw / 2, tw / 2, 0.0);
        if let Ok(scores) = match_template_f32(&outline, &art.outline) {
            candidate.outline = candidate.outline.max(best_score(&scores.data));
        }

        let (cw, ch) = sprite_size(image, long_side, COLOUR_SCALE);
        let coarse = resize_area(image, cw, ch);
        let pixels = coarse.data.as_chunks::<4>().0;
        let mask: Vec<bool> = pixels.iter().map(|p| p[3] >= ALPHA_MIN).collect();
        let bgr = Raster {
            width: cw,
            height: ch,
            channels: 3,
            data: pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect(),
        };
        let padded = art.colour.pad_replicate(ch / 2, ch / 2, cw / 2, cw / 2);
        if let Ok(scores) = match_template_masked(&padded, &bgr, &mask) {
            candidate.colour = candidate.colour.max(best_score(&scores.data));
        }
    }
    candidate
}

fn worker_count(jobs: usize) -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(jobs)
        .max(1)
}

pub struct CardRecognizer {
    db: Arc<TatariDb>,
    templates: CardTemplateStore,
    threshold: f64,
    margin: f64,
    unrecognized_dir: Option<PathBuf>,
    images: HashMap<String, Option<Arc<Raster<u8>>>>,
    last_candidates: Vec<Candidate>,
}

impl CardRecognizer {
    pub fn new(
        db: Arc<TatariDb>,
        templates: CardTemplateStore,
        unrecognized_dir: Option<PathBuf>,
    ) -> Self {
        Self::with_limits(
            db,
            templates,
            unrecognized_dir,
            DEFAULT_THRESHOLD,
            DEFAULT_MARGIN,
        )
    }

    pub fn with_limits(
        db: Arc<TatariDb>,
        templates: CardTemplateStore,
        unrecognized_dir: Option<PathBuf>,
        threshold: f64,
        margin: f64,
    ) -> Self {
        Self {
            db,
            templates,
            threshold,
            margin,
            unrecognized_dir,
            images: HashMap::new(),
            last_candidates: Vec::new(),
        }
    }

    pub fn in_config_dir(db: Arc<TatariDb>, config_dir: &Path) -> Self {
        Self::new(
            db,
            CardTemplateStore::new(config_dir.join(TEMPLATE_DIR_NAME)),
            Some(config_dir.join(UNRECOGNIZED_DIR_NAME)),
        )
    }

    pub fn templates(&mut self) -> &mut CardTemplateStore {
        &mut self.templates
    }

    pub fn last_candidates(&self) -> &[Candidate] {
        &self.last_candidates
    }

    pub fn recognize(&mut self, card: &Image, element: Option<Element>) -> Recognition {
        self.last_candidates.clear();
        let told = element;
        let element = match element {
            Some(element) => element,
            None => match crop(card, ELEMENT_ICON_BOX).and_then(|icon| classify_element(&icon)) {
                Some(element) => element,
                None => return Recognition::NoElement,
            },
        };
        if is_deployed(card) {
            return Recognition::Deployed;
        }
        if let Some(known) = self.templates.match_card(card, element) {
            if self.db.get(&known).is_some() {
                return Recognition::Known(known);
            }
        }
        match self.match_sprites(card, element) {
            Some(evolution_id) => {
                if let Err(error) = self.templates.save(&evolution_id, card) {
                    warn!("Card template {evolution_id} not saved: {error}");
                }
                Recognition::Known(evolution_id)
            }
            None => {
                debug!("A {} card was not recognized.", element.as_str());
                self.save_unrecognized(card, told);
                Recognition::Unrecognized
            }
        }
    }

    pub fn waiting_count(&self) -> usize {
        self.unrecognized_dir
            .as_deref()
            .map_or(0, |dir| png_files(dir).len())
    }

    pub fn save_unrecognized(&mut self, card: &Image, element: Option<Element>) {
        let Some(dir) = self.unrecognized_dir.clone() else {
            return;
        };
        if let Err(error) = std::fs::create_dir_all(&dir) {
            warn!("Cannot create {}: {error}", dir.display());
            return;
        }
        for path in png_files(&dir) {
            let Some(saved) = read_image(&path) else {
                continue;
            };
            if (saved.width, saved.height) != (card.width, card.height) {
                continue;
            }
            if art_match_score(card, &saved) >= TEMPLATE_MIN_SCORE {
                name_with_element(&path, element);
                return;
            }
        }
        let digest = Sha1::digest(&card.data);
        let hash: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let mut name = hash[..NAME_HASH_LEN].to_string();
        if let Some(element) = element {
            name = format!("{}_{name}", element.as_str());
        }
        if let Err(error) = write_png(&dir.join(format!("{name}.png")), card) {
            warn!("Unrecognized card not saved: {error}");
        }
    }

    fn sprite_image(&mut self, sprite: &Sprite) -> Option<Arc<Raster<u8>>> {
        if let Some(image) = self.images.get(&sprite.evolution_id) {
            return image.clone();
        }
        let image = load_sprite(&sprite.image_path).map(Arc::new);
        if image.is_none() {
            warn!(
                "Cannot read the sprite {}, skipping it.",
                sprite.image_path.display()
            );
        }
        self.images
            .insert(sprite.evolution_id.clone(), image.clone());
        image
    }

    fn match_sprites(&mut self, card: &Image, element: Element) -> Option<String> {
        let art = card_art(card)?;
        let sprites = self.db.sprites_for_element(element.as_str());
        if sprites.is_empty() {
            return None;
        }
        let jobs: Vec<(Sprite, Option<Arc<Raster<u8>>>)> = sprites
            .into_iter()
            .map(|sprite| {
                let image = self.sprite_image(&sprite);
                (sprite, image)
            })
            .collect();
        let per = jobs.len().div_ceil(worker_count(jobs.len()));
        let candidates: Vec<Candidate> = std::thread::scope(|scope| {
            let handles: Vec<_> = jobs
                .chunks(per)
                .map(|chunk| {
                    let art = &art;
                    scope.spawn(move || {
                        chunk
                            .iter()
                            .map(|(sprite, image)| score_sprite(sprite, image.as_deref(), art))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap_or_default())
                .collect()
        });
        self.last_candidates = candidates;
        self.decide()
    }

    fn decide(&self) -> Option<String> {
        let mut families: Vec<((&str, i64), Vec<&Candidate>)> = Vec::new();
        for candidate in &self.last_candidates {
            let key = (candidate.tatari_id.as_str(), candidate.tier);
            match families.iter_mut().find(|(k, _)| *k == key) {
                Some((_, members)) => members.push(candidate),
                None => families.push((key, vec![candidate])),
            }
        }
        let family_score = |members: &[&Candidate]| {
            members
                .iter()
                .map(|c| c.score())
                .fold(f64::NEG_INFINITY, f64::max)
        };
        families.sort_by(|a, b| family_score(&b.1).total_cmp(&family_score(&a.1)));
        let (_, first) = families.first()?;
        let best = family_score(first);
        let runner_up = families.get(1).map_or(-1.0, |(_, m)| family_score(m));
        if best < self.threshold || best - runner_up < self.margin {
            return None;
        }
        let mut chosen = first[0];
        for candidate in first.iter().skip(1) {
            if candidate.colour > chosen.colour {
                chosen = candidate;
            }
        }
        Some(chosen.evolution_id.clone())
    }
}

fn name_with_element(path: &Path, element: Option<Element>) {
    let Some(element) = element else {
        return;
    };
    let name = stem(path);
    let prefix = name.split('_').next().unwrap_or_default();
    if Element::from_name(prefix).is_some() {
        return;
    }
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let target = path.with_file_name(format!("{}_{file_name}", element.as_str()));
    if let Err(error) = std::fs::rename(path, &target) {
        debug!("Could not rename the crop {file_name}: {error}");
    }
}
