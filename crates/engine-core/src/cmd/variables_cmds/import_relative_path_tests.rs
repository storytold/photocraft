//! #13934: a relative Pixel Replacement value in a data file is stored as a path in the data
//! file's folder, so it names the same image wherever the app runs. Absolute values, and the
//! values of other kinds of variable, are stored as written.

use std::path::Path;

use super::*;

/// A document with `Photo` (pixel replacement), `Title` (text) and `Badge` (visibility).
fn session_with_variables() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let layer = s.active().unwrap().doc.layers[0].id;
    s.execute(
        "image.variables.define",
        json!({"defs": [
            {"name": "Photo", "layer": layer.0, "type": "pixelReplacement", "method": "conform"},
            {"name": "Title", "layer": layer.0, "type": "textReplacement"},
            {"name": "Badge", "layer": layer.0, "type": "visibility"},
        ]}),
    )
    .unwrap();
    s
}

/// The stored value of `variable` in the first data set.
fn stored(s: &mut Session, variable: &str) -> Value {
    let sets = s.execute("variables.list", json!({})).unwrap();
    let values = sets["dataSets"][0]["values"].as_array().unwrap().clone();
    values.into_iter().find(|v| v["variable"] == variable).unwrap()["value"].clone()
}

#[test]
fn a_relative_image_name_is_stored_in_the_data_files_folder() {
    let mut s = session_with_variables();
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("sets.csv");
    std::fs::write(&csv, "Photo,Title,Badge\nimg-b.png,img-b.png,true\n").unwrap();
    s.execute("file.import.variableDataSets", json!({"path": csv})).unwrap();
    let photo = stored(&mut s, "Photo");
    assert_eq!(Path::new(photo.as_str().unwrap()), dir.path().join("img-b.png"));
    assert!(Path::new(photo.as_str().unwrap()).is_absolute());
    // A text value that looks like a file name is still just text.
    assert_eq!(stored(&mut s, "Title"), "img-b.png");
    assert_eq!(stored(&mut s, "Badge"), true);
}

#[test]
fn the_folder_is_the_files_even_when_the_path_is_relative_to_the_working_directory() {
    let mut s = session_with_variables();
    // The fixture lies below the working directory, so the path handed to the command is relative.
    let dir = tempfile::tempdir_in(".").unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    // `tempdir_in` hands back an absolute path, so the relative one is built from the folder's name.
    let name = dir.path().file_name().unwrap();
    let csv = Path::new(name).join("sub").join("sets.csv");
    assert!(csv.is_relative(), "{csv:?}");
    std::fs::write(&csv, "Photo,Title,Badge\nimg-b.png,t,true\n").unwrap();
    s.execute("file.import.variableDataSets", json!({"path": csv})).unwrap();
    let photo = stored(&mut s, "Photo");
    let expected = dir.path().join("sub").join("img-b.png");
    assert!(Path::new(photo.as_str().unwrap()).is_absolute());
    assert_eq!(Path::new(photo.as_str().unwrap()), expected);
}

#[test]
fn an_absolute_path_and_a_missing_file_are_stored_as_written() {
    let mut s = session_with_variables();
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap().keep().join("gone.png");
    let csv = dir.path().join("sets.csv");
    std::fs::write(&csv, format!("Photo,Title,Badge\n\"{}\",t,true\n", elsewhere.display())).unwrap();
    s.execute("file.import.variableDataSets", json!({"path": csv})).unwrap();
    assert_eq!(Path::new(stored(&mut s, "Photo").as_str().unwrap()), elsewhere);
}

/// A `file:` URL names a file already, so it is not joined onto the folder.
#[test]
fn a_file_url_is_stored_as_written() {
    let mut s = session_with_variables();
    let dir = tempfile::tempdir().unwrap();
    let url = "file:///home/me/img.png";
    import_data_sets_text_in(&mut s, &format!("Photo,Title,Badge\n{url},t,true\n"), Some(dir.path()), &json!({})).unwrap();
    assert_eq!(stored(&mut s, "Photo"), url);
}

#[test]
fn text_with_no_file_behind_it_keeps_a_relative_name() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, "Photo,Title,Badge\nimg-b.png,t,true\n", &json!({})).unwrap();
    assert_eq!(stored(&mut s, "Photo"), "img-b.png");
}

#[test]
fn a_folder_given_with_the_text_is_used() {
    let mut s = session_with_variables();
    let dir = tempfile::tempdir().unwrap();
    import_data_sets_text_in(&mut s, "Photo,Title,Badge\nimg-b.png,t,true\n", Some(dir.path()), &json!({})).unwrap();
    assert_eq!(Path::new(stored(&mut s, "Photo").as_str().unwrap()), dir.path().join("img-b.png"));
}

/// A relative folder is made absolute, so the stored value does not depend on the working directory.
#[test]
fn a_relative_folder_is_stored_as_an_absolute_path() {
    let mut s = session_with_variables();
    import_data_sets_text_in(
        &mut s,
        "Photo,Title,Badge
img-b.png,t,true
",
        Some(Path::new("assets")),
        &json!({}),
    )
    .unwrap();
    let value = stored(&mut s, "Photo");
    let stored_path = Path::new(value.as_str().unwrap());
    assert!(stored_path.is_absolute(), "{stored_path:?}");
    assert!(stored_path.ends_with(Path::new("assets").join("img-b.png")), "{stored_path:?}");
}
