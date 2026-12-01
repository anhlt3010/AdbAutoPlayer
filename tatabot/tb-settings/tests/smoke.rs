#[test]
fn workspace_builds() {
    assert_eq!(env!("CARGO_PKG_NAME"), "tb-settings");
}
