//! #27217: Select > Modify > Feather opens a dialog titled "Feather Selection" with "Feather Radius" and "Apply effect at
//! canvas bounds". It used to be titled "Feather", with names made from the parameter keys.

use super::{dialog_title, params};
use crate::PhotocraftApp;

const FEATHER: &str = "select.modify.feather";

/// The title and the row labels of `command`'s dialog, in the language in use.
fn texts(command: &str) -> (String, Vec<(String, String)>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let spec = photocraft_engine::commands::find(command).unwrap();
    let rows = params(&mut app, command, spec.params).iter().map(|p| (p.key.clone(), p.label.as_str().to_owned())).collect();
    (dialog_title(command, spec.label).as_str().to_owned(), rows)
}

fn pair(key: &str, label: &str) -> (String, String) {
    (key.to_owned(), label.to_owned())
}

#[test]
fn the_feather_dialog_s_texts_are_translated() {
    let catalog = "\tFeather Selection\tContour progressif de la sélection\n\tFeather Radius\tRayon du contour\n\tApply effect at canvas bounds\tAppliquer l'effet aux limites\n";
    let (title, rows) = crate::i18n::with_language(crate::i18n::fixture_lang("fr", catalog), || texts(FEATHER));
    assert_eq!(title, "Contour progressif de la sélection");
    assert_eq!(rows, [pair("radius", "Rayon du contour"), pair("applyAtCanvasBounds", "Appliquer l'effet aux limites")]);
}

#[test]
fn the_other_modify_dialogs_keep_their_texts() {
    // Smooth has texts of its own since #32008 (`smooth_selection_labels_tests`).
    for (command, title) in [("select.modify.expand", "Expand"), ("select.modify.contract", "Contract")] {
        let (shown, rows) = texts(command);
        assert_eq!(shown, title);
        assert_eq!(rows.first(), Some(&pair("radius", "Radius")), "{command}");
        assert!(rows.iter().all(|(_, label)| !label.contains("Feather") && label != "Apply effect at canvas bounds"), "{command}: {rows:?}");
    }
}
