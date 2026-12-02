mod support;

use std::collections::BTreeMap;

use serde::Deserialize;
use support::{golden_dir, golden_screen, rig};
use tb_bot::{testing::Input, COMMON_BUTTONS};
use tb_core::Point;

#[derive(Deserialize)]
struct Case {
    mode: String,
    screenshot: String,
    template: String,
    match_mode: String,
    grayscale: bool,
    threshold: f64,
    found: bool,
    x: Option<i32>,
    y: Option<i32>,
}

fn common_button_cases() -> BTreeMap<String, Vec<Case>> {
    let text = std::fs::read_to_string(golden_dir().join("templates.json")).unwrap();
    let cases: Vec<Case> = serde_json::from_str(&text).unwrap();
    let mut by_screen: BTreeMap<String, Vec<Case>> = BTreeMap::new();
    for case in cases {
        if case.mode == "auto_battle"
            && case.match_mode == "best"
            && !case.grayscale
            && COMMON_BUTTONS.contains(&case.template.as_str())
        {
            by_screen
                .entry(case.screenshot.clone())
                .or_default()
                .push(case);
        }
    }
    by_screen
}

#[test]
fn common_buttons_match_the_golden_screens_like_python() {
    let by_screen = common_button_cases();
    assert_eq!(by_screen.len(), 9);
    for (screen, cases) in &by_screen {
        assert_eq!(cases.len(), COMMON_BUTTONS.len(), "{screen}");
        let mut r = rig(vec![golden_screen(screen)]);
        for case in cases {
            assert!((case.threshold - 0.9).abs() < 1e-9, "{}", case.template);
            let found = r.session.find_any(&[case.template.as_str()]).unwrap();
            assert_eq!(
                found.is_some(),
                case.found,
                "{screen} {}: found differs from Python",
                case.template
            );
            if let (Some((_, hit)), Some(x), Some(y)) = (found, case.x, case.y) {
                assert_eq!(hit.region.center(), Point::new(x, y), "{screen}");
            }
        }
        let expected_tap = COMMON_BUTTONS.iter().find_map(|name| {
            cases
                .iter()
                .find(|c| c.template == *name && c.found)
                .map(|c| Point::new(c.x.unwrap(), c.y.unwrap()))
        });
        assert_eq!(
            r.session.tap_common_buttons().unwrap(),
            expected_tap.is_some(),
            "{screen}"
        );
        let taps: Vec<Input> = r.screen.inputs();
        assert_eq!(
            taps,
            expected_tap.map(Input::Tap).into_iter().collect::<Vec<_>>()
        );
    }
}
