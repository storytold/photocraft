//! File menu: Package… shares the Place Embedded… / Place Linked… block, with no separator
//! between Place Linked… and Package… (#14084).

use super::file_menu_close_save_block_tests::file_list;
use super::*;

/// Top-level File menu ids around Package…, from the separator before Place Embedded… to the
/// separator after Package….
fn place_block() -> Vec<String> {
    let ctx = egui::Context::default();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let file = file_list(&mut app, &ctx);
    let embedded = file.iter().position(|id| id == "file.placeEmbedded").expect("Place Embedded… in File");
    file[embedded - 1..=embedded + 3].to_vec()
}

#[test]
fn package_sits_in_the_place_block_without_a_separator() {
    assert_eq!(place_block(), ["---", "file.placeEmbedded", "file.placeLinked", "file.package", "---"]);
}
