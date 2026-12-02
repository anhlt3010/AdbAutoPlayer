use std::collections::HashSet;

use tracing::warn;

use crate::formation::{Formation, Unit};

const GLITTER_SUFFIX: &str = "g";

pub fn split_evolution_id(evolution_id: &str) -> Option<(String, i64, bool)> {
    let glitter = evolution_id.ends_with(GLITTER_SUFFIX);
    let base = evolution_id
        .strip_suffix(GLITTER_SUFFIX)
        .unwrap_or(evolution_id);
    let (tatari_id, tier) = base.rsplit_once('-')?;
    let tier = tier.trim().parse::<i64>().ok()?;
    Some((tatari_id.to_string(), tier, glitter))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub unit: Unit,
    pub evolution_id: Option<String>,
}

fn choose(unit: &Unit, available: &HashSet<String>) -> Option<String> {
    let base = unit
        .evolution_id
        .strip_suffix(GLITTER_SUFFIX)
        .unwrap_or(&unit.evolution_id);
    let glittered = format!("{base}{GLITTER_SUFFIX}");
    let wanted: &str = if unit.glitter { &glittered } else { base };
    for candidate in [wanted, base, glittered.as_str()] {
        if available.contains(candidate) {
            return Some(candidate.to_string());
        }
    }
    available
        .iter()
        .filter_map(|owned_id| {
            let Some((tatari_id, tier, glitter)) = split_evolution_id(owned_id) else {
                warn!("Ignoring owned evolution id {owned_id:?}: not tatari-tier.");
                return None;
            };
            (tatari_id == unit.tatari_id)
                .then(|| ((tier - unit.tier).abs(), -tier, glitter, owned_id.clone()))
        })
        .min()
        .map(|(_, _, _, owned_id)| owned_id)
}

pub fn plan_deployment<S: AsRef<str>>(
    formation: &Formation,
    owned: impl IntoIterator<Item = S>,
    max_units: usize,
) -> Vec<Placement> {
    let mut available: HashSet<String> =
        owned.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut placements = Vec::new();
    for unit in formation.units.iter().take(max_units) {
        let chosen = choose(unit, &available);
        match &chosen {
            Some(id) => {
                available.remove(id);
            }
            None => warn!(
                "No owned tatari for {} (row {}, col {}), leaving the cell empty.",
                unit.evolution_id, unit.row, unit.col
            ),
        }
        placements.push(Placement {
            unit: unit.clone(),
            evolution_id: chosen,
        });
    }
    placements
}
