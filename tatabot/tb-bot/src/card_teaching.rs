use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tb_vision::Image;
use tracing::warn;

use crate::battle_layout::ELEMENT_ICON_BOX;
use crate::card_recognition::{
    art_match_score, classify_element, read_image, CardTemplateStore, Element, TEMPLATE_DIR_NAME,
    UNRECOGNIZED_DIR_NAME,
};
use crate::tatari_db::{Sprite, TatariDb};

const SAME_CARD_SCORE: f64 = 0.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeachStatus {
    Ok,
    UnknownCrop,
    UnknownEvolution,
    WrongElement,
}

impl TeachStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::UnknownCrop => "unknown_crop",
            Self::UnknownEvolution => "unknown_evolution",
            Self::WrongElement => "wrong_element",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WaitingCard {
    pub id: String,
    pub element: Element,
    pub image: Image,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardChoice {
    pub evolution_id: String,
    pub tatari_id: String,
    pub tier: i64,
    pub glitter: bool,
    pub sprite_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WaitingCards {
    pub cards: Vec<WaitingCard>,
    pub choices: BTreeMap<Element, Vec<CardChoice>>,
}

pub fn waiting_cards(config_dir: &Path) -> Vec<WaitingCard> {
    let folder = config_dir.join(UNRECOGNIZED_DIR_NAME);
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        })
        .collect();
    paths.sort();
    let mut cards = Vec::new();
    for path in paths {
        let Some(image) = read_image(&path) else {
            continue;
        };
        let id = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let prefixed = id
            .split_once('_')
            .and_then(|(prefix, _)| Element::from_name(prefix));
        let element = prefixed.or_else(|| {
            image
                .crop(ELEMENT_ICON_BOX.region())
                .ok()
                .and_then(|icon| classify_element(&icon))
        });
        if let Some(element) = element {
            cards.push(WaitingCard {
                id,
                element,
                image,
                path,
            });
        }
    }
    cards
}

fn tatari_number(sprite: &Sprite) -> i64 {
    sprite
        .tatari_id
        .rsplit('-')
        .next()
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

pub fn card_choices(db: &TatariDb, element: Element) -> Vec<CardChoice> {
    let mut sprites = db.sprites_for_element(element.as_str());
    sprites.sort_by(|a, b| {
        (tatari_number(a), &a.tatari_id, a.glitter, a.tier).cmp(&(
            tatari_number(b),
            &b.tatari_id,
            b.glitter,
            b.tier,
        ))
    });
    sprites
        .into_iter()
        .map(|s| CardChoice {
            evolution_id: s.evolution_id,
            tatari_id: s.tatari_id,
            tier: s.tier,
            glitter: s.glitter,
            sprite_path: s.image_path,
        })
        .collect()
}

pub fn load_waiting_cards(config_dir: &Path, db: &TatariDb) -> WaitingCards {
    let cards = waiting_cards(config_dir);
    let choices = cards
        .iter()
        .map(|card| (card.element, card_choices(db, card.element)))
        .collect();
    WaitingCards { cards, choices }
}

pub fn teach_card(
    config_dir: &Path,
    db: &TatariDb,
    crop_id: &str,
    evolution_id: &str,
) -> TeachStatus {
    let crops = waiting_cards(config_dir);
    let Some(taught) = crops.iter().find(|c| c.id == crop_id) else {
        return TeachStatus::UnknownCrop;
    };
    let Some(sprite) = db.get(evolution_id) else {
        return TeachStatus::UnknownEvolution;
    };
    if sprite.element != taught.element.as_str() {
        return TeachStatus::WrongElement;
    }
    let mut store = CardTemplateStore::new(config_dir.join(TEMPLATE_DIR_NAME));
    if let Err(error) = store.save(evolution_id, &taught.image) {
        warn!("Card {crop_id} not taught: {error}");
        return TeachStatus::UnknownEvolution;
    }
    for other in &crops {
        let same = other.id == taught.id
            || ((other.image.width, other.image.height)
                == (taught.image.width, taught.image.height)
                && art_match_score(&other.image, &taught.image) >= SAME_CARD_SCORE);
        if same {
            if let Err(error) = std::fs::remove_file(&other.path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    warn!("Cannot remove {}: {error}", other.path.display());
                }
            }
        }
    }
    TeachStatus::Ok
}
