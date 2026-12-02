use tb_core::{BoxRegion, Confidence, Point, TbError};

#[test]
fn confidence_from_percent_matches_confidence_value() {
    assert_eq!(Confidence::from_percent("90%").unwrap(), Confidence(0.9));
    assert_eq!(
        Confidence::from_percent(" 85 % ").unwrap(),
        Confidence(0.85)
    );
    assert_eq!(Confidence::from_percent("100%").unwrap(), Confidence(1.0));
    assert_eq!(Confidence::from_percent("0%").unwrap(), Confidence(0.0));
}

#[test]
fn confidence_rejects_bad_input() {
    assert!(matches!(
        Confidence::from_percent("101%"),
        Err(TbError::InvalidInput(_))
    ));
    assert!(Confidence::from_percent("-1%").is_err());
    assert!(Confidence::from_percent("abc%").is_err());
    assert!(Confidence::from_percent("90").is_err());
    assert!(Confidence::new(1.5).is_err());
    assert!(Confidence::new(-0.1).is_err());
    assert!(Confidence::new(f32::NAN).is_err());
    assert_eq!(Confidence::new(0.75).unwrap().value(), 0.75);
}

#[test]
fn resolution_error_names_actual_and_expected_sizes() {
    let err = TbError::Resolution {
        width: 720,
        height: 1600,
        expected_width: 1080,
        expected_height: 1920,
    };
    let text = err.to_string();
    assert!(text.contains("720x1600"), "{text}");
    assert!(text.contains("1080x1920"), "{text}");
}

#[test]
fn adb_and_streaming_errors_carry_their_message() {
    assert!(TbError::Adb("device offline".into())
        .to_string()
        .contains("device offline"));
    assert!(TbError::StreamingNotSupported("no decoder".into())
        .to_string()
        .contains("no decoder"));
}

#[test]
fn box_region_geometry() {
    let region = BoxRegion::new(Point::new(10, 20), 30, 40);
    assert_eq!(region.top_left, Point { x: 10, y: 20 });
    assert_eq!(region.center(), Point::new(25, 40));
    assert_eq!(region.bottom_right(), Point::new(40, 60));
}
