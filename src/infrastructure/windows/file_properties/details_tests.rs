use super::{read, DetailRow, FieldKind};
use crate::infrastructure::windows::ComScope;

#[test]
fn text_file_details_are_read() {
    let _com = ComScope::sta();
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, b"hello").expect("write");
    let rows = read(&file).expect("details");
    assert!(rows
        .iter()
        .any(|row| matches!(row, DetailRow::Field(field) if !field.value.is_empty())));
}

/// The values a photo carries are read even though its handler can write
/// them: the read-write store must not keep the reader from the file.
#[test]
fn a_photos_writable_fields_show_the_values_it_carries() {
    use crate::domain::list_columns::PropertyId;
    // System.Title
    const TITLE: PropertyId = PropertyId {
        fmtid: 0xf29f85e0_4ff9_1068_ab91_08002b27b3d9,
        pid: 2,
    };
    let _com = ComScope::sta();
    let dir = tempfile::tempdir().expect("temp dir");
    let photo = dir.path().join("photo.jpg");
    image::RgbImage::from_pixel(16, 16, image::Rgb([90, 140, 200]))
        .save(&photo)
        .expect("jpeg");
    super::write(
        &photo,
        &[(TITLE, FieldKind::Text, "Synthetic title".into())],
    )
    .expect("write title");
    let rows = read(&photo).expect("details");
    let title = rows.iter().find_map(|row| match row {
        DetailRow::Field(field) if field.id == TITLE => Some(field),
        _ => None,
    });
    let title = title.expect("the title row");
    assert_eq!(title.value, "Synthetic title");
    assert!(title.editable);
}

/// A photo's rating is shown as stars, can be changed, and can be cleared.
#[test]
fn a_photos_rating_is_written_read_as_stars_and_cleared() {
    use super::rating::RATING;
    let _com = ComScope::sta();
    let dir = tempfile::tempdir().expect("temp dir");
    let photo = dir.path().join("rated.jpg");
    image::RgbImage::from_pixel(16, 16, image::Rgb([200, 120, 60]))
        .save(&photo)
        .expect("jpeg");
    let rating = |rows: &[DetailRow]| {
        rows.iter()
            .find_map(|row| match row {
                DetailRow::Field(field) if field.id == RATING => Some(field.clone()),
                _ => None,
            })
            .expect("the rating row")
    };
    let unrated = rating(&read(&photo).expect("details"));
    assert_eq!(
        (unrated.kind, unrated.value.as_str()),
        (FieldKind::Stars, "0")
    );
    assert!(unrated.editable);
    super::write(&photo, &[(RATING, FieldKind::Stars, "4".into())]).expect("rate");
    assert_eq!(rating(&read(&photo).expect("details")).value, "4");
    super::write(&photo, &[(RATING, FieldKind::Stars, "0".into())]).expect("clear");
    assert_eq!(rating(&read(&photo).expect("details")).value, "0");
}
