use tb_core::TbError;
use tb_vision::Image;

#[test]
fn from_bgra_drops_alpha_and_keeps_order() {
    let raw = [1, 2, 3, 255, 4, 5, 6, 0];
    let image = Image::from_bgra(2, 1, &raw).unwrap();
    assert_eq!((image.width, image.height), (2, 1));
    assert_eq!(image.data, vec![1, 2, 3, 4, 5, 6]);
}

#[test]
fn from_rgba_swaps_to_bgr_and_drops_alpha() {
    let raw = [10, 20, 30, 255, 40, 50, 60, 128, 70, 80, 90, 0, 1, 2, 3, 4];
    let image = Image::from_rgba(2, 2, &raw).unwrap();
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!(
        image.data,
        vec![30, 20, 10, 60, 50, 40, 90, 80, 70, 3, 2, 1]
    );
}

#[test]
fn raw_constructors_reject_wrong_length() {
    assert!(matches!(
        Image::from_bgra(2, 2, &[0; 15]),
        Err(TbError::Image(_))
    ));
    assert!(matches!(
        Image::from_rgba(2, 2, &[0; 17]),
        Err(TbError::Image(_))
    ));
    assert!(matches!(
        Image::from_rgba(0, 2, &[]),
        Err(TbError::Image(_))
    ));
}
