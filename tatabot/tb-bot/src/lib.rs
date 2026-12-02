mod battle_layout;
mod cancel;
mod card_recognition;
mod card_teaching;
mod deploy;
mod deployment_plan;
mod events;
mod formation;
mod formation_deploy;
mod formation_view;
mod ocr;
mod pyval;
pub mod quick_formation;
mod screen;
mod session;
pub mod tatari_api;
mod tatari_db;
mod templates;
pub mod testing;

pub use battle_layout::{
    card_box, card_image, cell_at, cell_center, find_card_lefts, plan_drag, tray_slots, Bounds,
    Layout, ALL_FILTER_POINT, BATTLE_LAYOUT, CARD_ART_BOX, CARD_SIZE, CLEAR_FIELD_POINT,
    COUNTER_BOX, DOJO_LAYOUT, DRAG_MAX_RATIO, ELEMENT_ICON_BOX, FIELD_COLUMNS_X, FIELD_ROWS_Y,
    MAX_DEPLOYED, STAGE_LABEL_BOX, TRAY_BOX, TRAY_COLUMNS_X, TRAY_ROWS_Y,
};
pub use cancel::{CancelToken, Clock, SystemClock};
pub use card_recognition::{
    art_match_score, classify_element, is_deployed, read_image, Candidate, CardRecognizer,
    CardTemplateStore, Element, Recognition, TEMPLATE_DIR_NAME, TEMPLATE_MIN_SCORE,
    UNRECOGNIZED_DIR_NAME,
};
pub use card_teaching::{
    card_choices, load_waiting_cards, teach_card, waiting_cards, CardChoice, TeachStatus,
    WaitingCard, WaitingCards,
};
pub use deploy::{
    crop_clipped, mean_abs_diff, parse_counter, quick_deployer_for, read_stage, read_stage_in,
    tray_card_crops, CounterReader, DeployResult, Deployer, OcrCounter, QuickDeploy, ReaderFactory,
    TrayCard, TrayReader, CELL_CHANGE_MIN_DIFF, CELL_HALF_SIZE, CLEAR_SETTLE, DRAG_ATTEMPTS,
    DRAG_SECONDS, DRAG_SETTLE, FILL_ATTEMPTS, QUICK_DEPLOY_POINT, SCROLL_DURATION, STABLE_MAX_DIFF,
    STABLE_MAX_POLLS, TEACH_POLL, TEACH_ROUNDS, TRAY_MOVED_MIN_DIFF,
};
pub use deployment_plan::{plan_deployment, split_evolution_id, Placement};
pub use events::{EventSink, TaskEvent};
pub use formation::{
    is_boss_stage, load_dojo_formations, load_formations, Formation, FormationSource, StageId, Unit,
};
pub use formation_deploy::{
    quick_deploy_formation, read_deployed_counter, QuickDeployResponse, QuickDeployStatus,
};
pub use formation_view::{
    base64, build_response, load_formation_view, parse_typed_stage, read_stage_from_screenshot,
    read_tray_element, read_tray_element_with, scaled, sprite_data_uri, tally_votes,
    thumbnail_size, FormationViewResponse, FormationViewStatus, Sprites, ViewFormation, ViewMode,
    ViewSource, ViewUnit, DOJO_MAX_STAGE, MIN_ELEMENT_VOTES, VIEW_STAGE_BOX,
};
pub use ocr::OcrHandle;
pub use quick_formation::{
    FallbackNotices, QuickDeployError, QuickDeployOutcome, QuickDeployer, QuickLayout, RootShell,
};
pub use screen::{GameApp, Screen};
pub use session::{
    apply_vertical_offset, FindOptions, Session, BASE_RESOLUTION, COMMON_BUTTONS,
    DEFAULT_THRESHOLD, GAME_PACKAGE, GAME_RUNNING_CHECK_INTERVAL, LAUNCH_SETTLE, MORE_GROUP_BUTTON,
    OK_BUTTON, OPEN_ALL_BUTTON, POLL_DELAY,
};
pub use tatari_api::{TatariApi, BASE_URL_ENV, CACHE_DIR_NAME, DEFAULT_BASE_URL, MEMO_SECONDS};
pub use tatari_db::{Sprite, TatariDb, ELEMENTS};
pub use templates::{Templates, TEMPLATE_FILES};
