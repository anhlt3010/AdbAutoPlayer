use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use tb_core::{Result, TbError};
use tb_vision::Image;

pub const TEMPLATE_FILES: &[&str] = &[
    "artifact_adventure_accept_button.png",
    "artifact_adventure_advance_button.png",
    "artifact_adventure_claim_button.png",
    "artifact_adventure_fight_button.png",
    "artifact_adventure_icon.png",
    "artifact_adventure_retreat_button.png",
    "artifact_adventure_start_button.png",
    "artifact_adventure_tap_to_continue.png",
    "auto_fight_button.png",
    "badge_dojo_banner.png",
    "battle_report_retry_button.png",
    "battle_report_title.png",
    "camp_tab.png",
    "continue_button.png",
    "defeat_title.png",
    "dojo_claim_badge_button.png",
    "dojo_continue_button.png",
    "dojo_defeat_back_button.png",
    "dojo_great_button.png",
    "dojo_my_badges_button.png",
    "dojo_new_trait_title.png",
    "dojo_receive_text.png",
    "dojo_retry_button.png",
    "dojo_start_button.png",
    "dojo_victory_back_button.png",
    "fight_button.png",
    "fishing_contest_icon.png",
    "fishing_contest_result.png",
    "fishing_contest_title.png",
    "fishing_reward_claim_button.png",
    "hub_battle_button.png",
    "modes_button.png",
    "more_group_button.png",
    "ok_button.png",
    "open_all_button.png",
    "pinball_reward_close.png",
    "pinball_reward_confirm.png",
    "pinball_reward_gem.png",
    "pinball_reward_unlocked.png",
    "pinball_reward_unlocked_title.png",
    "pinball_tab.png",
    "prep_report_icon.png",
    "quick_deploy_button.png",
    "rally_confirm_button.png",
    "rally_join_button.png",
    "rally_list_join_button.png",
    "rally_list_title.png",
    "rally_map_close.png",
    "rally_megaphone.png",
    "rally_pending_button.png",
    "rally_status_full.png",
    "rally_status_joined.png",
    "rally_status_waiting.png",
    "retry_button.png",
    "stage_map_marker.png",
    "victory_title.png",
    "zobo_hunt_arena_close.png",
    "zobo_hunt_icon.png",
    "zobo_hunt_rage_button.png",
    "zobo_hunt_start_button.png",
    "zobo_hunt_target_lock_button.png",
];

#[derive(Debug, Clone, Default)]
pub struct Templates {
    images: Arc<HashMap<String, Image>>,
}

impl Templates {
    pub fn load(dir: &Path) -> Result<Self> {
        Self::load_names(dir, TEMPLATE_FILES)
    }

    pub fn load_names(dir: &Path, names: &[&str]) -> Result<Self> {
        let mut images = HashMap::with_capacity(names.len());
        for name in names {
            let path = dir.join(name);
            let bytes = std::fs::read(&path).map_err(|e| {
                TbError::Image(format!("cannot read template {}: {e}", path.display()))
            })?;
            let image = Image::from_png(&bytes).map_err(|e| {
                TbError::Image(format!("cannot load template {}: {e}", path.display()))
            })?;
            images.insert((*name).to_string(), image);
        }
        Ok(Self {
            images: Arc::new(images),
        })
    }

    pub fn get(&self, name: &str) -> Result<&Image> {
        self.images
            .get(name)
            .ok_or_else(|| TbError::InvalidInput(format!("unknown template {name}")))
    }

    pub fn len(&self) -> usize {
        self.images.len()
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }
}
