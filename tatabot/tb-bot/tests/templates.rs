mod support;

use std::fs;
use std::path::{Path, PathBuf};

use support::templates_dir;
use tb_bot::{Templates, TEMPLATE_FILES};
use tb_vision::Image;

fn python_templates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../src-tauri/src-python/adb_auto_player/games/clash_of_critters/templates")
}

fn png_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".png"))
        .collect();
    names.sort();
    names
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tb-bot-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn template_list_matches_the_python_folder_and_the_copy() {
    let mut listed: Vec<String> = TEMPLATE_FILES.iter().map(|s| s.to_string()).collect();
    listed.sort();
    assert_eq!(listed, png_names(&python_templates_dir()));
    assert_eq!(listed, png_names(&templates_dir()));
}

#[test]
fn copied_templates_are_byte_identical_to_python() {
    for name in TEMPLATE_FILES {
        let ours = fs::read(templates_dir().join(name)).unwrap();
        let theirs = fs::read(python_templates_dir().join(name)).unwrap();
        assert!(ours == theirs, "{name} differs from the Python template");
    }
}

#[test]
fn every_template_is_loaded_with_from_png() {
    let templates = Templates::load(&templates_dir()).unwrap();
    for name in TEMPLATE_FILES {
        let bytes = fs::read(templates_dir().join(name)).unwrap();
        assert_eq!(
            templates.get(name).unwrap(),
            &Image::from_png(&bytes).unwrap()
        );
    }
    assert_eq!(templates.len(), TEMPLATE_FILES.len());
}

#[test]
fn missing_template_names_the_file() {
    let dir = scratch_dir("missing");
    for name in TEMPLATE_FILES {
        if *name != "ok_button.png" {
            fs::copy(templates_dir().join(name), dir.join(name)).unwrap();
        }
    }
    let err = Templates::load(&dir).unwrap_err();
    assert!(err.to_string().contains("ok_button.png"), "{err}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn unreadable_template_names_the_file() {
    let dir = scratch_dir("broken");
    fs::write(dir.join("broken.png"), b"not a png").unwrap();
    let err = Templates::load_names(&dir, &["broken.png"]).unwrap_err();
    assert!(err.to_string().contains("broken.png"), "{err}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn unknown_template_name_errors() {
    let templates = Templates::load_names(&templates_dir(), &["ok_button.png"]).unwrap();
    assert!(templates.get("ok_button.png").is_ok());
    let err = templates.get("camp_tab.png").unwrap_err();
    assert!(err.to_string().contains("camp_tab.png"), "{err}");
}
