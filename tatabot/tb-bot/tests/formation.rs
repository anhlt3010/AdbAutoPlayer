mod support;

use std::cell::RefCell;
use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{json, Value};
use support::golden_dir;
use tb_bot::{
    is_boss_stage, load_dojo_formations, load_formations, plan_deployment, split_evolution_id,
    Formation, FormationSource, StageId, Unit,
};

fn logic(group: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(golden_dir().join("logic.json")).unwrap();
    let all: Value = serde_json::from_str(&text).unwrap();
    all[group].as_array().unwrap().clone()
}

fn stage_json(stage: Option<StageId>) -> Value {
    match stage {
        None => Value::Null,
        Some(s) => json!({"chapter": s.chapter, "number": s.number}),
    }
}

struct DictSource {
    stages: HashMap<String, Value>,
    dojo: HashMap<String, Value>,
    reads: RefCell<Vec<String>>,
}

impl DictSource {
    fn new(stages: Value, dojo: Value) -> Self {
        let table = |v: Value| -> HashMap<String, Value> {
            v.as_object()
                .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default()
        };
        Self {
            stages: table(stages),
            dojo: table(dojo),
            reads: RefCell::new(Vec::new()),
        }
    }
}

impl FormationSource for DictSource {
    fn stage(&self, stage: StageId) -> Option<Value> {
        self.reads.borrow_mut().push(stage.to_string());
        self.stages.get(&stage.to_string()).cloned()
    }

    fn dojo_stage(&self, element: &str, stage: StageId) -> Option<Value> {
        self.reads.borrow_mut().push(format!("{element}/{stage}"));
        self.dojo.get(&format!("{element}/{stage}")).cloned()
    }
}

fn formations_json(list: &[Formation]) -> Value {
    serde_json::to_value(list).unwrap()
}

#[test]
fn stage_parse_matches_golden_cases() {
    let cases = logic("parse_stage");
    assert!(cases.len() >= 19);
    for case in cases {
        let input = case["input"].as_str().unwrap();
        let parsed = StageId::parse(input);
        assert_eq!(stage_json(parsed), case["output"], "{}", case["id"]);
        assert_eq!(
            parsed
                .map(is_boss_stage)
                .map(Value::Bool)
                .unwrap_or(Value::Null),
            case["is_boss"],
            "{}",
            case["id"]
        );
    }
}

#[test]
fn stage_parse_rejects_en_dash_and_glued_digits() {
    assert_eq!(StageId::parse("15\u{2013}50"), None);
    assert_eq!(StageId::parse("15\u{2212}50"), None);
    assert_eq!(StageId::parse("15-5O"), None);
    assert_eq!(StageId::parse("15-50x"), None);
    assert_eq!(StageId::parse("115-50"), None);
    assert_eq!(StageId::parse("15-5000"), None);
    assert_eq!(
        StageId::parse("ch 4-2 and 5-6"),
        Some(StageId {
            chapter: 4,
            number: 2
        })
    );
    assert_eq!(StageId::parse("15-50").unwrap().to_string(), "15-50");
}

#[test]
fn load_formations_matches_golden() {
    let cases: Vec<Value> = logic("load_formations")
        .into_iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("load_formations/"))
        .collect();
    assert!(cases.len() >= 12);
    for case in cases {
        let source = DictSource::new(case["files"].clone(), Value::Null);
        let stage = StageId::parse(case["stage"].as_str().unwrap()).unwrap();
        let got = load_formations(&source, stage);
        assert_eq!(formations_json(&got), case["output"], "{}", case["id"]);
    }
}

#[test]
fn load_dojo_formations_matches_golden() {
    let cases = logic("load_formations");
    let dojo: Vec<&Value> = cases
        .iter()
        .filter(|c| {
            c["id"]
                .as_str()
                .unwrap()
                .starts_with("load_dojo_formations/")
        })
        .collect();
    assert_eq!(dojo.len(), 2);
    for case in dojo {
        let source = DictSource::new(Value::Null, case["files"].clone());
        let stage = StageId::parse(case["stage"].as_str().unwrap()).unwrap();
        let got = load_dojo_formations(&source, case["element"].as_str().unwrap(), stage);
        assert_eq!(formations_json(&got), case["output"], "{}", case["id"]);
    }
}

fn unit_value(row: u32, col: u32, evolution: &str) -> Value {
    json!({"row": row, "col": col, "tatari_id": "water-3", "evolution_id": evolution, "tier": 2})
}

#[test]
fn shared_with_followed_only_when_formations_empty() {
    let files = json!({
        "1-1": {"formations": [{"units": [unit_value(1, 1, "water-3-2")]}], "shared_with": "1-2"},
        "1-2": {"formations": [{"units": [unit_value(2, 2, "water-3-2")]}]},
        "1-3": {"formations": [], "shared_with": "1-2"},
        "1-4": {"shared_with": "1-2"},
        "1-5": {"formations": null, "shared_with": "1-2"},
    });
    let source = DictSource::new(files, Value::Null);
    let stage = |text: &str| StageId::parse(text).unwrap();

    let own = load_formations(&source, stage("1-1"));
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].units[0].row, 1);
    assert_eq!(source.reads.borrow().as_slice(), ["1-1"]);

    source.reads.borrow_mut().clear();
    let shared = load_formations(&source, stage("1-3"));
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0].units[0].row, 2);
    assert_eq!(shared[0].stage, stage("1-3"));
    assert_eq!(source.reads.borrow().as_slice(), ["1-3", "1-2"]);

    assert_eq!(load_formations(&source, stage("1-4")).len(), 1);
    assert_eq!(load_formations(&source, stage("1-5")).len(), 1);
}

#[test]
fn share_chain_is_cut_after_five_hops() {
    let mut files = serde_json::Map::new();
    for n in 1..=8 {
        files.insert(
            format!("2-{n}"),
            json!({"formations": [], "shared_with": format!("2-{}", n + 1)}),
        );
    }
    files.insert(
        "2-9".into(),
        json!({"formations": [{"units": [unit_value(1, 1, "water-3-2")]}]}),
    );
    let source = DictSource::new(Value::Object(files), Value::Null);
    let at = |n| StageId {
        chapter: 2,
        number: n,
    };
    assert_eq!(load_formations(&source, at(4)).len(), 1);
    assert!(load_formations(&source, at(3)).is_empty());
    assert!(load_formations(&source, at(2)).is_empty());
    assert!(load_formations(&source, at(1)).is_empty());
}

#[test]
fn malformed_formation_is_skipped() {
    let files = json!({
        "3-1": {"formations": [
            {"units": [unit_value(9, 1, "water-3-2")]},
            {"units": [unit_value(0, 1, "water-3-2")]},
            {"units": []},
            {"units": [{"row": 1}]},
            {"units": "oops"},
            {"units": [5]},
            "text",
            {"nothing": true},
            {"units": [unit_value(1, 1, "water-3-2")], "level": 12},
        ]},
    });
    let source = DictSource::new(files, Value::Null);
    let got = load_formations(&source, StageId::parse("3-1").unwrap());
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].index, 0);
    assert_eq!(got[0].level, Some(12));
}

#[test]
fn unit_values_follow_python_conversions() {
    let files = json!({
        "4-1": {"formations": [{"units": [
            {"row": "2", "col": 3.0, "tatari_id": "fire-1", "evolution_id": "fire-1-1g",
             "tier": "1", "glitter": 1, "name": 7}
        ]}]},
    });
    let source = DictSource::new(files, Value::Null);
    let got = load_formations(&source, StageId::parse("4-1").unwrap());
    let unit = &got[0].units[0];
    assert_eq!((unit.row, unit.col, unit.tier), (2, 3, 1));
    assert!(unit.glitter);
    assert_eq!(unit.name, "7");
}

#[derive(Deserialize)]
struct PlanCase {
    id: String,
    units: Vec<Unit>,
    owned: Vec<String>,
    max_units: usize,
    output: Vec<Value>,
}

#[test]
fn plan_deployment_matches_golden() {
    let cases: Vec<PlanCase> = logic("plan_deployment")
        .into_iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("plan_deployment/"))
        .map(|c| serde_json::from_value(c).unwrap())
        .collect();
    assert_eq!(cases.len(), 10);
    for case in cases {
        let formation = Formation {
            stage: StageId {
                chapter: 15,
                number: 50,
            },
            units: case.units,
            index: 0,
            level: None,
        };
        let plan = plan_deployment(&formation, &case.owned, case.max_units);
        let got: Vec<Value> = plan
            .iter()
            .map(|p| json!({"row": p.unit.row, "col": p.unit.col, "evolution_id": p.evolution_id}))
            .collect();
        assert_eq!(got, case.output, "{}", case.id);
    }
}

#[test]
fn split_evolution_id_matches_golden() {
    let cases: Vec<Value> = logic("plan_deployment")
        .into_iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("split_evolution_id/"))
        .collect();
    assert_eq!(cases.len(), 3);
    for case in cases {
        let (tatari_id, tier, glitter) =
            split_evolution_id(case["input"].as_str().unwrap()).unwrap();
        assert_eq!(
            json!({"tatari_id": tatari_id, "tier": tier, "glitter": glitter}),
            case["output"],
            "{}",
            case["id"]
        );
    }
    assert!(split_evolution_id("nodash").is_none());
}
