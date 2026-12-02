mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use serde_json::Value;
use tb_bot::{
    art_match_score, card_box, card_image, cell_at, cell_center, classify_element, find_card_lefts,
    is_deployed, load_waiting_cards, plan_drag, read_image, teach_card, tray_slots, Bounds,
    CardRecognizer, CardTemplateStore, Element, Layout, Recognition, TatariDb, TeachStatus,
    ALL_FILTER_POINT, BATTLE_LAYOUT, CARD_ART_BOX, CARD_SIZE, CLEAR_FIELD_POINT, COUNTER_BOX,
    DOJO_LAYOUT, DRAG_MAX_RATIO, ELEMENT_ICON_BOX, MAX_DEPLOYED, STAGE_LABEL_BOX,
    TEMPLATE_DIR_NAME, TRAY_BOX, UNRECOGNIZED_DIR_NAME,
};
use tb_core::Point;
use tb_vision::Image;

use support::{golden_dir, golden_screen};

const SCORE_TOLERANCE: f64 = 1e-4;
const ART_TOLERANCE: f64 = 1e-4;

fn json(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(golden_dir().join(name)).unwrap()).unwrap()
}

fn cards_json() -> &'static Value {
    static CACHE: OnceLock<Value> = OnceLock::new();
    CACHE.get_or_init(|| json("cards.json"))
}

fn layout_cases() -> Vec<Value> {
    json("logic.json")["battle_layout"]
        .as_array()
        .unwrap()
        .clone()
}

fn db() -> Arc<TatariDb> {
    static CACHE: OnceLock<Arc<TatariDb>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let root = golden_dir().join(cards_json()["db"].as_str().unwrap());
            Arc::new(TatariDb::load(&root).unwrap())
        })
        .clone()
}

fn screens() -> &'static std::sync::Mutex<HashMap<String, Image>> {
    static CACHE: OnceLock<std::sync::Mutex<HashMap<String, Image>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn card(id: &str) -> Image {
    let source = &cards_json()["cards"][id];
    if let Some(file) = source["file"].as_str() {
        return Image::from_png(&std::fs::read(golden_dir().join(file)).unwrap()).unwrap();
    }
    let name = source["screenshot"].as_str().unwrap().to_string();
    let screen = screens()
        .lock()
        .unwrap()
        .entry(name.clone())
        .or_insert_with(|| golden_screen(&name))
        .clone();
    let b: Vec<i32> = ints(&source["box"]);
    let mut image = screen
        .crop(Bounds::new(b[0], b[1], b[2], b[3]).region())
        .unwrap();
    if let Some(paint) = source.get("paint_icon").filter(|v| !v.is_null()) {
        let paint: Vec<u8> = ints(paint).iter().map(|&v| v as u8).collect();
        let Bounds {
            left,
            top,
            right,
            bottom,
        } = ELEMENT_ICON_BOX;
        for y in top..bottom {
            for x in left..right {
                let at = ((y * image.width as i32 + x) * 3) as usize;
                image.data[at..at + 3].copy_from_slice(&paint);
            }
        }
    }
    image
}

fn ints(value: &Value) -> Vec<i32> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap() as i32)
        .collect()
}

fn point(value: &Value) -> Point {
    let v = ints(value);
    Point::new(v[0], v[1])
}

fn element(value: &Value) -> Option<Element> {
    value.as_str().map(|name| Element::from_name(name).unwrap())
}

fn temp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn recognizer(dir: &Path) -> CardRecognizer {
    CardRecognizer::new(
        db(),
        CardTemplateStore::new(dir.join(TEMPLATE_DIR_NAME)),
        Some(dir.join(UNRECOGNIZED_DIR_NAME)),
    )
}

fn png_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".png"))
        .collect();
    names.sort();
    names
}

fn layouts() -> [(&'static str, &'static Layout); 2] {
    [("battle", &BATTLE_LAYOUT), ("dojo", &DOJO_LAYOUT)]
}

fn layout_json(layout: &Layout) -> Value {
    let pair = |p: (i32, i32)| serde_json::json!([p.0, p.1]);
    serde_json::json!({
        "card_band_rows": pair(layout.card_band_rows),
        "card_size": pair(layout.card_size),
        "card_width_range": pair(layout.card_width_range),
        "clear_field_point": [layout.clear_field_point.x, layout.clear_field_point.y],
        "counter_box": layout.counter_box.to_array(),
        "field_columns_x": layout.field_columns_x,
        "field_rows_y": layout.field_rows_y,
        "has_element_filter": layout.has_element_filter,
        "max_deployed": layout.max_deployed,
        "scroll_from_x": layout.scroll_from_x,
        "scroll_to_x": layout.scroll_to_x,
        "scroll_y": layout.scroll_y,
        "stage_label_box": layout.stage_label_box.to_array(),
        "tray_box": layout.tray_box.to_array(),
        "tray_columns_x": layout.tray_columns_x,
        "tray_rows_y": layout.tray_rows_y,
    })
}

#[test]
fn layout_constants_equal_python() {
    let cases = layout_cases();
    let out = &cases[0]["output"];
    assert_eq!(layout_json(&BATTLE_LAYOUT), out["BATTLE_LAYOUT"]);
    assert_eq!(layout_json(&DOJO_LAYOUT), out["DOJO_LAYOUT"]);
    let arr = |b: Bounds| serde_json::json!(b.to_array());
    assert_eq!(arr(STAGE_LABEL_BOX), out["STAGE_LABEL_BOX"]);
    assert_eq!(arr(COUNTER_BOX), out["COUNTER_BOX"]);
    assert_eq!(arr(ELEMENT_ICON_BOX), out["ELEMENT_ICON_BOX"]);
    assert_eq!(arr(CARD_ART_BOX), out["CARD_ART_BOX"]);
    assert_eq!(arr(TRAY_BOX), out["TRAY_BOX"]);
    assert_eq!(point(&out["CLEAR_FIELD_POINT"]), CLEAR_FIELD_POINT);
    assert_eq!(point(&out["ALL_FILTER_POINT"]), ALL_FILTER_POINT);
    assert_eq!(CLEAR_FIELD_POINT, Point::new(1000, 880));
    assert_eq!(DOJO_LAYOUT.clear_field_point, Point::new(1000, 1040));
    assert_eq!(out["DRAG_MAX_RATIO"].as_f64().unwrap(), DRAG_MAX_RATIO);
    assert_eq!(out["MAX_DEPLOYED"].as_u64().unwrap() as usize, MAX_DEPLOYED);
    assert_eq!(
        serde_json::json!([CARD_SIZE.0, CARD_SIZE.1]),
        out["CARD_SIZE"]
    );
    for element in Element::ALL {
        assert_eq!(
            point(&out["ELEMENT_FILTER_POINTS"][element.as_str()]),
            element.filter_point(),
            "{element:?}"
        );
    }
}

#[test]
fn cells_slots_and_boxes_equal_python() {
    let cases = layout_cases();
    for (name, layout) in layouts() {
        let cells = cases
            .iter()
            .find(|c| c["id"] == format!("cell_center/{name}"))
            .unwrap();
        for (r, row) in cells["output"].as_array().unwrap().iter().enumerate() {
            for (c, expected) in row.as_array().unwrap().iter().enumerate() {
                let got = cell_center(layout, r + 1, c + 1).unwrap();
                assert_eq!(got, point(expected), "{name} {r} {c}");
                assert_eq!(cell_at(layout, got), Some((r + 1, c + 1)));
            }
        }
        assert!(cell_center(layout, 0, 1).is_err());
        assert!(cell_center(layout, 1, layout.field_columns_x.len() + 1).is_err());
        assert_eq!(cell_at(layout, Point::new(1, 1)), None);
        let slots = cases
            .iter()
            .find(|c| c["id"] == format!("tray_slots/{name}"))
            .unwrap();
        let got: Vec<Point> = tray_slots(layout);
        let expected: Vec<Point> = slots["output"]
            .as_array()
            .unwrap()
            .iter()
            .map(point)
            .collect();
        assert_eq!(got, expected, "{name}");
        for (slot, b) in got.iter().zip(slots["boxes"].as_array().unwrap()) {
            assert_eq!(card_box(layout, *slot).to_array().to_vec(), ints(b));
        }
    }
}

#[test]
fn plan_drag_and_card_lefts_equal_python() {
    for case in layout_cases() {
        let id = case["id"].as_str().unwrap();
        if id.starts_with("plan_drag/") {
            let occupied: Vec<(usize, usize)> = case["occupied"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    let v = ints(c);
                    (v[0] as usize, v[1] as usize)
                })
                .collect();
            let got = plan_drag(
                &BATTLE_LAYOUT,
                point(&case["card"]),
                case["row"].as_u64().unwrap() as usize,
                case["col"].as_u64().unwrap() as usize,
                &occupied,
            )
            .unwrap();
            let expected: Vec<Point> = case["output"]
                .as_array()
                .unwrap()
                .iter()
                .map(point)
                .collect();
            assert_eq!(got, expected, "{id}");
        }
        if id.starts_with("find_card_lefts/") {
            let screen = golden_screen(case["screenshot"].as_str().unwrap());
            assert_eq!(
                find_card_lefts(&screen, &BATTLE_LAYOUT),
                ints(&case["output"]),
                "{id}"
            );
        }
    }
}

fn steep(a: Point, b: Point) -> bool {
    f64::from((b.x - a.x).abs()) <= DRAG_MAX_RATIO * f64::from((b.y - a.y).abs())
}

#[test]
fn drag_is_steep_for_every_cell_pair() {
    for (name, layout) in layouts() {
        let mut steep_paths = 0;
        let rows = layout.field_rows_y.len();
        let cols = layout.field_columns_x.len();
        let cells: Vec<(usize, usize)> = (1..=rows)
            .flat_map(|r| (1..=cols).map(move |c| (r, c)))
            .collect();
        for card in tray_slots(layout) {
            for &target in &cells {
                for &taken in &cells {
                    if taken == target {
                        continue;
                    }
                    let path = plan_drag(layout, card, target.0, target.1, &[taken]).unwrap();
                    let end = cell_center(layout, target.0, target.1).unwrap();
                    assert_eq!(path.first(), Some(&card));
                    assert_eq!(path.last(), Some(&end));
                    let reachable = cells.iter().any(|&cell| {
                        cell != taken && steep(card, cell_center(layout, cell.0, cell.1).unwrap())
                    });
                    if !reachable {
                        assert_eq!(path, vec![card, end], "{name}: no steep cell from {card:?}");
                        continue;
                    }
                    steep_paths += 1;
                    assert!(
                        steep(path[0], path[1]),
                        "{name}: card {card:?} -> {target:?} with {taken:?} taken: {path:?}"
                    );
                    if path.len() == 3 {
                        let middle = cell_at(layout, path[1]).unwrap();
                        assert_ne!(middle, taken);
                        assert_ne!(middle, target);
                    } else {
                        assert_eq!(path.len(), 2);
                    }
                }
            }
        }
        assert!(steep_paths > 0, "{name}");
    }
}

#[test]
fn element_from_icon_matches_golden_cards() {
    for case in cards_json()["recognition"].as_array().unwrap() {
        let image = card(case["card"].as_str().unwrap());
        let icon = image.crop(ELEMENT_ICON_BOX.region()).unwrap();
        assert_eq!(
            classify_element(&icon),
            element(&case["icon_element"]),
            "{}",
            case["id"]
        );
        assert_eq!(
            is_deployed(&image),
            case["deployed"].as_bool().unwrap(),
            "{}",
            case["id"]
        );
    }
}

#[test]
fn recognition_matches_golden_cards() {
    for case in cards_json()["recognition"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let dir = temp();
        let store_dir = dir.path().join("store");
        let mut recognizer =
            CardRecognizer::new(db(), CardTemplateStore::new(store_dir.clone()), None);
        let result = recognizer.recognize(
            &card(case["card"].as_str().unwrap()),
            element(&case["element_arg"]),
        );
        assert_eq!(
            result.evolution_id(),
            case["result"].as_str(),
            "{id}: {result:?}"
        );
        let expected: Vec<&Value> = case["candidates"].as_array().unwrap().iter().collect();
        let got = recognizer.last_candidates();
        assert_eq!(got.len(), expected.len(), "{id}: candidate count");
        for (g, e) in got.iter().zip(expected) {
            assert_eq!(g.evolution_id, e["evolution_id"].as_str().unwrap(), "{id}");
            for (what, value, golden) in [
                ("outline", g.outline, &e["outline"]),
                ("colour", g.colour, &e["colour"]),
            ] {
                let golden = golden.as_f64().unwrap();
                assert!(
                    (value - golden).abs() <= SCORE_TOLERANCE,
                    "{id} {} {what}: {value} vs Python {golden}",
                    g.evolution_id
                );
            }
        }
        let mut saved = Vec::new();
        if let Some(element) = case["result"].as_str().and_then(|r| r.split('-').next()) {
            saved = png_names(&store_dir.join(element));
        }
        let expected_saved: Vec<String> = case["saved_templates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(saved, expected_saved, "{id}");
        if case["deployed"].as_bool().unwrap() && case["icon_element"].is_string() {
            assert_eq!(result, Recognition::Deployed, "{id}");
        }
    }
}

#[test]
fn deployed_cards_are_skipped_and_never_saved() {
    let dir = temp();
    let mut recognizer = recognizer(dir.path());
    let deployed: Vec<&Value> = cards_json()["recognition"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["deployed"].as_bool().unwrap())
        .collect();
    assert!(deployed.len() >= 5);
    for case in deployed {
        let image = card(case["card"].as_str().unwrap());
        let expected = if case["icon_element"].is_string() {
            Recognition::Deployed
        } else {
            Recognition::NoElement
        };
        assert_eq!(
            recognizer.recognize(&image, None),
            expected,
            "{}",
            case["id"]
        );
        assert!(recognizer.last_candidates().is_empty());
        let told = recognizer.recognize(&image, Some(Element::Water));
        assert_eq!(told, Recognition::Deployed, "{}", case["id"]);
    }
    assert!(png_names(&dir.path().join(UNRECOGNIZED_DIR_NAME)).is_empty());
    assert!(!dir.path().join(TEMPLATE_DIR_NAME).exists());
}

#[test]
fn art_match_scores_equal_python() {
    for case in cards_json()["art_match"].as_array().unwrap() {
        let got = art_match_score(
            &card(case["card"].as_str().unwrap()),
            &card(case["other"].as_str().unwrap()),
        );
        let expected = case["score"].as_f64().unwrap();
        assert!(
            (got - expected).abs() <= ART_TOLERANCE,
            "{}: {got} vs {expected}",
            case["id"]
        );
    }
}

#[test]
fn store_matches_equal_python() {
    for case in cards_json()["store"].as_array().unwrap() {
        let dir = temp();
        let mut store = CardTemplateStore::new(dir.path().to_path_buf());
        for saved in case["saved"].as_array().unwrap() {
            store
                .save(
                    saved[0].as_str().unwrap(),
                    &card(saved[1].as_str().unwrap()),
                )
                .unwrap();
        }
        let got = store.match_card(
            &card(case["query"].as_str().unwrap()),
            element(&case["element"]).unwrap(),
        );
        assert_eq!(got.as_deref(), case["result"].as_str(), "{}", case["id"]);
    }
}

#[test]
fn unknown_card_saved_once() {
    let dir = temp();
    let mut recognizer = recognizer(dir.path());
    for name in [
        "file/unrecognized_fire_8_a.png",
        "file/unrecognized_fire_8_b.png",
        "file/unrecognized_water_10_a.png",
        "file/unrecognized_water_10_b.png",
    ] {
        assert_eq!(
            recognizer.recognize(&card(name), None),
            Recognition::Unrecognized,
            "{name}"
        );
    }
    assert_eq!(recognizer.waiting_count(), 2);
    let golden: Vec<String> = cards_json()["unrecognized_names"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["element_arg"].is_null() && c["card"].as_str().unwrap().starts_with("file/"))
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect();
    let mut golden = golden;
    golden.sort();
    assert_eq!(png_names(&dir.path().join(UNRECOGNIZED_DIR_NAME)), golden);
}

fn unrecognized_name(card_id: &str, element_arg: Option<&str>) -> String {
    cards_json()["unrecognized_names"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["card"] == card_id && c["element_arg"].as_str() == element_arg)
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn crop_names_follow_python_and_take_the_told_element() {
    for card_id in [
        "file/unrecognized_fire_8_a.png",
        "prep_screen_cleared.png#2",
    ] {
        for told in [None, Some(Element::Fire)] {
            let dir = temp();
            let mut recognizer = recognizer(dir.path());
            recognizer.save_unrecognized(&card(card_id), told);
            assert_eq!(
                png_names(&dir.path().join(UNRECOGNIZED_DIR_NAME)),
                vec![unrecognized_name(card_id, told.map(Element::as_str))],
                "{card_id} {told:?}"
            );
        }
    }
}

#[test]
fn an_old_plain_crop_gets_the_told_element_once() {
    let dir = temp();
    let folder = dir.path().join(UNRECOGNIZED_DIR_NAME);
    let mut recognizer = recognizer(dir.path());
    recognizer.save_unrecognized(&card("file/unrecognized_fire_8_a.png"), None);
    let plain = unrecognized_name("file/unrecognized_fire_8_a.png", None);
    assert_eq!(png_names(&folder), vec![plain.clone()]);
    assert_eq!(
        recognizer.recognize(
            &card("file/unrecognized_fire_8_b.png"),
            Some(Element::Grass)
        ),
        Recognition::Unrecognized
    );
    assert_eq!(png_names(&folder), vec![format!("grass_{plain}")]);
    recognizer.save_unrecognized(&card("file/unrecognized_fire_8_b.png"), Some(Element::Rock));
    assert_eq!(png_names(&folder), vec![format!("grass_{plain}")]);
}

#[test]
fn a_corrupt_crop_is_ignored_by_the_dedup() {
    let dir = temp();
    let folder = dir.path().join(UNRECOGNIZED_DIR_NAME);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("bad.png"), b"junk").unwrap();
    let mut recognizer = recognizer(dir.path());
    recognizer.save_unrecognized(&card("file/unrecognized_fire_8_a.png"), None);
    assert_eq!(recognizer.waiting_count(), 2);
}

fn water(index: usize) -> Image {
    card(&format!("prep_screen_cleared.png#{index}"))
}

#[test]
fn store_rereads_changed_folder() {
    let dir = temp();
    let path = dir.path().to_path_buf();
    let mut reader = CardTemplateStore::new(path.clone());
    assert_eq!(reader.match_card(&water(2), Element::Water), None);
    CardTemplateStore::new(path.clone())
        .save("water-3-3", &water(2))
        .unwrap();
    assert_eq!(
        reader.match_card(&water(2), Element::Water).as_deref(),
        Some("water-3-3")
    );

    let mut reader = CardTemplateStore::new(path.clone());
    reader.save("water-4-1", &water(5)).unwrap();
    assert_eq!(reader.match_card(&water(3), Element::Water), None);
    CardTemplateStore::new(path.clone())
        .save("water-4-1", &water(3))
        .unwrap();
    let file = path.join("water").join("water-4-1.png");
    let later = SystemTime::now() + Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert_eq!(
        reader.match_card(&water(3), Element::Water).as_deref(),
        Some("water-4-1")
    );
}

#[test]
fn own_save_does_not_hide_a_template_written_meanwhile() {
    let dir = temp();
    let path = dir.path().to_path_buf();
    let mut battle = CardTemplateStore::new(path.clone());
    assert_eq!(battle.match_card(&water(2), Element::Water), None);
    CardTemplateStore::new(path.clone())
        .save("water-3-3", &water(2))
        .unwrap();
    battle.save("water-5-2", &water(3)).unwrap();
    assert_eq!(
        battle.match_card(&water(2), Element::Water).as_deref(),
        Some("water-3-3")
    );
}

#[test]
fn a_corrupt_template_is_skipped_and_a_missing_folder_is_fine() {
    let dir = temp();
    let mut missing = CardTemplateStore::new(dir.path().join("missing"));
    assert_eq!(missing.match_card(&water(2), Element::Water), None);
    std::fs::create_dir_all(dir.path().join("water")).unwrap();
    std::fs::write(dir.path().join("water").join("water-1-1.png"), b"not a png").unwrap();
    let mut store = CardTemplateStore::new(dir.path().to_path_buf());
    store.save("water-3-3", &water(2)).unwrap();
    assert_eq!(
        store.match_card(&water(2), Element::Water).as_deref(),
        Some("water-3-3")
    );
    let mut fresh = CardTemplateStore::new(dir.path().to_path_buf());
    assert_eq!(
        fresh.match_card(&water(2), Element::Water).as_deref(),
        Some("water-3-3")
    );
}

#[test]
fn folders_written_by_python_are_read_and_written_back() {
    let dir = temp();
    let path = dir.path().to_path_buf();
    CardTemplateStore::new(path.clone())
        .save("water-3-3", &water(2))
        .unwrap();
    let saved = read_image(&path.join("water").join("water-3-3.png")).unwrap();
    let art = CARD_ART_BOX;
    let inset = Bounds::new(art.left + 5, art.top + 5, art.right - 5, art.bottom - 5);
    assert_eq!(saved, water(2).crop(inset.region()).unwrap());
}

#[test]
fn non_ascii_paths_work() {
    let dir = temp();
    let root: PathBuf = dir.path().join("Võ Đường").join("thẻ bài");
    let mut recognizer = recognizer(&root);
    assert_eq!(
        recognizer.recognize(&card("file/unrecognized_fire_8_a.png"), None),
        Recognition::Unrecognized
    );
    assert_eq!(recognizer.waiting_count(), 1);
    let mut store = CardTemplateStore::new(root.join(TEMPLATE_DIR_NAME));
    store.save("water-3-3", &water(2)).unwrap();
    let mut other = CardTemplateStore::new(root.join(TEMPLATE_DIR_NAME));
    assert_eq!(
        other.match_card(&water(2), Element::Water).as_deref(),
        Some("water-3-3")
    );
}

#[test]
fn dojo_crops_are_resized_to_the_battle_card_size() {
    let screen = golden_screen("prep_screen_cleared.png");
    let center = tray_slots(&DOJO_LAYOUT)[0];
    let crop = card_image(&screen, &DOJO_LAYOUT, center).unwrap();
    assert_eq!((crop.width as i32, crop.height as i32), CARD_SIZE);
    let battle = card_image(&screen, &BATTLE_LAYOUT, tray_slots(&BATTLE_LAYOUT)[2]).unwrap();
    assert_eq!(battle, water(2));
}

fn add_crops(config: &Path, names: &[&str]) {
    let folder = config.join(UNRECOGNIZED_DIR_NAME);
    std::fs::create_dir_all(&folder).unwrap();
    for name in names {
        std::fs::copy(
            golden_dir()
                .join("cards")
                .join(format!("unrecognized_{name}.png")),
            folder.join(format!("{name}.png")),
        )
        .unwrap();
    }
}

#[test]
fn waiting_cards_are_listed_with_their_element() {
    let dir = temp();
    add_crops(dir.path(), &["fire_8_a", "water_10_a"]);
    std::fs::write(
        dir.path().join(UNRECOGNIZED_DIR_NAME).join("bad.png"),
        b"junk",
    )
    .unwrap();
    let waiting = load_waiting_cards(dir.path(), &db());
    let listed: Vec<(&str, Element)> = waiting
        .cards
        .iter()
        .map(|c| (c.id.as_str(), c.element))
        .collect();
    assert_eq!(
        listed,
        vec![("fire_8_a", Element::Fire), ("water_10_a", Element::Water)]
    );
    let water_choices = &waiting.choices[&Element::Water];
    assert!(!water_choices.is_empty());
    assert!(waiting.choices[&Element::Fire].is_empty());
    let empty = temp();
    assert!(load_waiting_cards(empty.path(), &db()).cards.is_empty());
}

#[test]
fn teaching_a_card_saves_it_and_removes_its_twins() {
    let dir = temp();
    add_crops(dir.path(), &["water_10_a", "water_10_b", "fire_8_a"]);
    let db = db();
    assert_eq!(
        teach_card(dir.path(), &db, "nope", "water-10-1"),
        TeachStatus::UnknownCrop
    );
    assert_eq!(
        teach_card(dir.path(), &db, "water_10_a", "water-99-9"),
        TeachStatus::UnknownEvolution
    );
    assert_eq!(
        teach_card(dir.path(), &db, "water_10_a", "rock-3-2"),
        TeachStatus::WrongElement
    );
    assert_eq!(
        teach_card(dir.path(), &db, "water_10_a", "water-10-1"),
        TeachStatus::Ok
    );
    assert_eq!(
        png_names(&dir.path().join(UNRECOGNIZED_DIR_NAME)),
        vec!["fire_8_a.png".to_string()]
    );
    let mut store = CardTemplateStore::new(dir.path().join(TEMPLATE_DIR_NAME));
    assert_eq!(
        store
            .match_card(&card("file/unrecognized_water_10_b.png"), Element::Water)
            .as_deref(),
        Some("water-10-1")
    );
    let mut recognizer = recognizer(dir.path());
    assert_eq!(
        recognizer.recognize(&card("file/unrecognized_water_10_b.png"), None),
        Recognition::Known("water-10-1".into())
    );
}

#[test]
fn a_prefixed_crop_keeps_the_element_of_its_name() {
    let dir = temp();
    let folder = dir.path().join(UNRECOGNIZED_DIR_NAME);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::copy(
        golden_dir().join("cards/unrecognized_fire_8_a.png"),
        folder.join("water_abc.png"),
    )
    .unwrap();
    let waiting = load_waiting_cards(dir.path(), &db());
    assert_eq!(waiting.cards[0].element, Element::Water);
    assert_eq!(
        teach_card(dir.path(), &db(), "water_abc", "water-10-1"),
        TeachStatus::Ok
    );
}
