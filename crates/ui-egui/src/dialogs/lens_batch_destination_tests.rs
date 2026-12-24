//! #13982: the batch Lens Correction destination starts empty, and the first file added to an empty Source Files list
//! sets it to `results` in that file's folder, as the reference dialog does. A destination already set is kept.

use serde_json::{Value, json};

use craft::host::Picked;

use super::lens_batch_layout_tests::{field, open_in, opened, set, source_folder};
use super::lens_batch_source_tests::{app_answering, en, opened_answering, press};
use super::lens_batch_sources::USE;

fn results(dir: &std::path::Path) -> Value {
    json!(dir.join("results").to_string_lossy())
}

#[test]
fn the_destination_is_empty_until_the_first_file_is_listed() {
    let (mut h, id) = opened();
    assert_eq!(field(&h, id, "output"), json!(""));
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    set(&mut h, id, "input", json!([first.path().join("a.png"), second.path().join("b.png")]));
    assert_eq!(field(&h, id, "output"), results(first.path()), "results next to the first file");
    // More files, or another first file, keep it.
    set(&mut h, id, "input", json!([second.path().join("b.png")]));
    assert_eq!(field(&h, id, "output"), results(first.path()));
}

#[test]
fn emptying_the_list_and_listing_again_keeps_a_destination_that_was_set() {
    let (mut h, id) = opened();
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    set(&mut h, id, "input", json!([first.path().join("a.png")]));
    set(&mut h, id, "input", json!([]));
    set(&mut h, id, "input", json!([second.path().join("b.png")]));
    assert_eq!(field(&h, id, "output"), results(first.path()), "the destination is set, so the new first file keeps it");
    // Cleared by hand, the next first file of an empty list sets it again.
    set(&mut h, id, "output", json!(""));
    set(&mut h, id, "input", json!([]));
    set(&mut h, id, "input", json!([second.path().join("b.png")]));
    assert_eq!(field(&h, id, "output"), results(second.path()));
}

/// A destination chosen or set through `ui.dialog.set`, as scripts do, stays when the list gets its first files.
#[test]
fn a_destination_set_first_is_kept() {
    let (mut h, id) = opened();
    let (sources, chosen) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    set(&mut h, id, "output", json!(chosen.path().to_string_lossy()));
    set(&mut h, id, "input", json!([sources.path().join("a.png")]));
    assert_eq!(field(&h, id, "output"), json!(chosen.path().to_string_lossy()));
}

/// OK writes into the `results` folder the first file gave, creating it.
#[test]
fn ok_creates_the_results_folder() {
    let (mut h, id) = opened();
    let dir = source_folder();
    set(&mut h, id, "input", json!([dir.path().join("a.png")]));
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(4);
    assert!(dir.path().join("results").join("a.psd").exists(), "OK wrote into <folder>/results");
}

/// A script that sets the list and confirms in the same frame, with no pass between: OK still sends the `results`
/// folder, so the batch doesn't refuse a missing `output`.
#[test]
fn ok_right_after_a_script_set_the_list_writes_into_results() {
    let (mut h, id) = opened();
    let dir = source_folder();
    let ctx = h.ctx.clone();
    let input = json!([dir.path().join("a.png")]);
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "input", input).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(4);
    assert!(dir.path().join("results").join("a.psd").exists(), "OK wrote into <folder>/results");
}

/// Folder's Browse… lists the folder's images: the first of them is in that folder, so the destination is
/// `<folder>/results`. A second folder keeps it.
#[test]
fn a_folder_sets_results_in_that_folder() {
    let (first, second) = (source_folder(), source_folder());
    let picks = [first.path(), second.path()].map(|dir| Picked::Paths(vec![dir.to_path_buf()]));
    let (mut h, id, _) = opened_answering(picks);
    set(&mut h, id, USE, json!("folder"));
    en(|| press(&mut h, "Browse…"));
    assert_eq!(field(&h, id, "output"), results(first.path()));
    en(|| press(&mut h, "Browse…"));
    assert_eq!(field(&h, id, "output"), results(first.path()), "the next source keeps it");
}

/// Add Open Files as the first source sets `results` in the document's folder.
#[test]
fn add_open_files_sets_results_in_the_documents_folder() {
    let dir = source_folder();
    let (mut app, _) = app_answering([]);
    let file = dir.path().join("a.png");
    app.open_file(&file.to_string_lossy(), &std::fs::read(&file).unwrap()).unwrap();
    let (mut h, id) = open_in(app);
    en(|| press(&mut h, "Add Open Files"));
    assert_eq!(field(&h, id, "output"), results(dir.path()));
}

/// One automation write that clears the destination and lists another first file, with no pass or other write
/// between: OK still sends `results` beside the new first file, not an empty destination the batch refuses.
#[test]
fn one_write_clearing_the_destination_and_listing_another_file_sets_results() {
    let (mut h, id) = opened();
    let (old, new) = (tempfile::tempdir().unwrap(), source_folder());
    set(&mut h, id, "input", json!([old.path().join("a.png")]));
    assert_eq!(field(&h, id, "output"), results(old.path()));
    let ctx = h.ctx.clone();
    let write = [("output".to_owned(), json!("")), ("input".to_owned(), json!([new.path().join("a.png")]))];
    h.state_mut().framework.dialogs.set_json_fields(&ctx, id, &write).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(4);
    assert!(new.path().join("results").join("a.psd").exists(), "OK wrote into <new folder>/results");
}

/// The same as single `ui.dialog.set` calls with no frame between: empty the list, clear the destination, list
/// another file, confirm.
#[test]
fn separate_writes_emptying_and_refilling_the_list_set_results() {
    let (mut h, id) = opened();
    let (old, new) = (tempfile::tempdir().unwrap(), source_folder());
    set(&mut h, id, "input", json!([old.path().join("a.png")]));
    let ctx = h.ctx.clone();
    for (key, value) in [("input", json!([])), ("output", json!("")), ("input", json!([new.path().join("a.png")]))] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    }
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(4);
    assert!(new.path().join("results").join("a.psd").exists(), "OK wrote into <new folder>/results");
}

/// Clearing the destination while the first file stays leaves it empty: a typed path is not filled in under the
/// cursor.
#[test]
fn clearing_the_destination_with_the_same_first_file_leaves_it_empty() {
    let (mut h, id) = opened();
    let dir = tempfile::tempdir().unwrap();
    set(&mut h, id, "input", json!([dir.path().join("a.png")]));
    set(&mut h, id, "output", json!(""));
    set(&mut h, id, "input", json!([dir.path().join("a.png"), dir.path().join("b.png")]));
    assert_eq!(field(&h, id, "output"), json!(""));
}
