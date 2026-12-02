use std::path::Path;

use serde::Deserialize;
use tb_vision::{connected_components, dilate_rect, in_range_hsv, Component, Image, Raster};

#[derive(Deserialize)]
struct Case {
    width: usize,
    height: usize,
    size: usize,
    mask: String,
    dilated: String,
    mask_components: Vec<[usize; 5]>,
    dilated_components: Vec<[usize; 5]>,
}

#[derive(Deserialize)]
struct Screen {
    screen: String,
    mask_pixels: usize,
    dilated_pixels: usize,
    dilated_components: Vec<[usize; 5]>,
}

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
    screens: Vec<Screen>,
}

fn fixture() -> Fixture {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/morph.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn stats(components: &[Component]) -> Vec<[usize; 5]> {
    components
        .iter()
        .map(|c| [c.left, c.top, c.width, c.height, c.area])
        .collect()
}

#[test]
fn rect_dilation_matches_opencv_exactly() {
    let cases = fixture().cases;
    assert!(cases.len() >= 10);
    for (i, case) in cases.iter().enumerate() {
        let mask = Raster::new(case.width, case.height, 1, unhex(&case.mask)).unwrap();
        let got = dilate_rect(&mask, case.size);
        assert_eq!(
            (got.width, got.height, got.channels),
            (mask.width, mask.height, 1)
        );
        assert_eq!(
            got.data,
            unhex(&case.dilated),
            "case {i} size {}",
            case.size
        );
    }
}

#[test]
fn components_match_opencv_stats_and_label_order() {
    for (i, case) in fixture().cases.iter().enumerate() {
        let mask = Raster::new(case.width, case.height, 1, unhex(&case.mask)).unwrap();
        assert_eq!(
            stats(&connected_components(&mask)),
            case.mask_components,
            "case {i} mask"
        );
        let dilated = Raster::new(case.width, case.height, 1, unhex(&case.dilated)).unwrap();
        assert_eq!(
            stats(&connected_components(&dilated)),
            case.dilated_components,
            "case {i} dilated"
        );
    }
}

fn title_mask(image: &Image) -> Raster<u8> {
    let mut mask = in_range_hsv(image, [85, 170, 230], [100, 255, 255]);
    let width = mask.width;
    for (i, value) in mask.data.iter_mut().enumerate() {
        if !(110..1780).contains(&(i / width)) {
            *value = 0;
        }
    }
    mask
}

#[test]
fn rally_screen_title_blobs_match_opencv() {
    let screens = Path::new(env!("CARGO_MANIFEST_DIR")).join("../golden/data/screens");
    let fx = fixture().screens;
    assert_eq!(fx.len(), 11);
    for screen in fx {
        let image = Image::from_png(&std::fs::read(screens.join(&screen.screen)).unwrap()).unwrap();
        let mask = title_mask(&image);
        let count = |r: &Raster<u8>| r.data.iter().map(|&v| usize::from(v)).sum::<usize>();
        assert_eq!(count(&mask), screen.mask_pixels, "{}", screen.screen);
        let dilated = dilate_rect(&mask, 25);
        assert_eq!(count(&dilated), screen.dilated_pixels, "{}", screen.screen);
        assert_eq!(
            stats(&connected_components(&dilated)),
            screen.dilated_components,
            "{}",
            screen.screen
        );
    }
}
