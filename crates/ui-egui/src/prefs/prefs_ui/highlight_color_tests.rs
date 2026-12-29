//! #25950: Preferences › Interface › Highlight Color paints the selected rows of lists blue on the medium theme, at
//! once while the window is open, and Cancel takes it back.

use egui::{Color32, Rect, Shape, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

use super::*;
use crate::prefs_ui::tests::{app_with_store, prefs_harness};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The selected and unselected row colours measured in the reference application on its medium theme.
const GREY: Color32 = Color32::from_rgb(0x6b, 0x6b, 0x6b);
const BLUE: Color32 = Color32::from_rgb(0x50, 0x66, 0x7c);

/// Preferences open on Interface over a document with two layers, the upper one selected.
fn window(files: &Arc<craft::settings::testing::MemoryFiles>) -> H {
    prefs_harness(files, "interface", vec2(1400.0, 1000.0), |app| {
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.run("layer.new.layer", json!({"name": "Upper"})).unwrap();
    })
}

type Texts = Vec<(String, Rect)>;
type Fills = Vec<(Rect, Color32)>;

/// The painted texts and row-sized opaque fills of the last frame, in paint order.
fn painted(h: &H) -> (Texts, Fills) {
    fn collect(shape: &Shape, texts: &mut Texts, fills: &mut Fills) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, texts, fills)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|shape| collect(&shape.shape, texts, fills)),
            Shape::Text(text) => texts.push((text.galley.text().to_owned(), text.galley.rect.translate(text.pos.to_vec2()))),
            Shape::Rect(rect) if rect.fill.is_opaque() && rect.rect.width() > 60.0 => fills.push((rect.rect, rect.fill)),
            _ => {}
        }
    }
    let (mut texts, mut fills) = (Vec::new(), Vec::new());
    h.output().shapes.iter().for_each(|shape| collect(&shape.shape, &mut texts, &mut fills));
    (texts, fills)
}

/// Whether a row filled `color` holds a text `label`.
fn row_is(h: &H, label: &str, color: Color32) -> bool {
    let (texts, fills) = painted(h);
    fills.iter().any(|(rect, fill)| *fill == color && texts.iter().any(|(text, at)| text == label && rect.contains(at.center())))
}

/// The smallest fill around each text `label`, in paint order: the list row is the last one. The smallest, not the
/// last painted, as the Preferences window lies over the panel's rows.
fn row_fill(h: &H, label: &str) -> Vec<Color32> {
    let (texts, fills) = painted(h);
    let behind =
        |at: &Rect| fills.iter().filter(|(rect, _)| rect.contains(at.center())).min_by(|(a, _), (b, _)| a.area().total_cmp(&b.area())).map(|(_, fill)| *fill);
    texts.iter().filter(|(text, _)| text == label).filter_map(|(_, at)| behind(at)).collect()
}

/// The selected layer row and the selected page row are `color`, and no unselected row is.
fn assert_selected(h: &H, color: Color32) {
    let other = if color == BLUE { GREY } else { BLUE };
    for selected in ["Upper", "Interface"] {
        assert!(row_is(h, selected, color), "{selected} is not {color:?}: {:?}", painted(h));
        assert!(!row_is(h, selected, other), "{selected} is still {other:?}");
    }
    for unselected in ["Background", "General"] {
        assert!(!row_is(h, unselected, color) && !row_is(h, unselected, other), "{unselected} is highlighted");
    }
}

/// Picks Blue in the dropdown, by its label and its entry.
fn pick_blue(h: &mut H) {
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Highlight Color").click();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::ListBoxOption, "Blue").click();
    h.run_steps(4);
}

fn highlight(h: &H) -> HighlightColor {
    h.state().session.prefs().interface.highlight_color
}

#[test]
fn blue_shows_at_once_in_the_panel_and_the_window_cancel_reverts_and_ok_keeps_it() {
    let (_, files) = app_with_store();
    let mut h = window(&files);
    assert_selected(&h, GREY);

    pick_blue(&mut h);
    assert_selected(&h, BLUE);
    assert_eq!(highlight(&h), HighlightColor::Default, "a preview saves nothing");
    let id = dialog_id("photocraft.preferences");
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(row_is(&h, "Upper", GREY), "Cancel puts the old colour back");

    open_preferences(h.state_mut(), "interface");
    h.run_steps(4);
    pick_blue(&mut h);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(row_is(&h, "Upper", BLUE), "OK keeps it");
    assert_eq!(highlight(&h), HighlightColor::Blue);
    drop(h);
    assert_selected(&window(&files), BLUE);
}

#[test]
fn a_scripted_change_shows_and_other_themes_keep_their_row_colour() {
    let (_, files) = app_with_store();
    let mut h = window(&files);
    h.state_mut().run("prefs.set", json!({"path": "interface.highlightColor", "value": "blue"})).unwrap();
    h.run_steps(3);
    assert_selected(&h, BLUE);
    assert!(h.state_mut().run("prefs.set", json!({"path": "interface.highlightColor", "value": "red"})).is_err());
    // Blue is measured on the medium theme only: on another theme the selected rows look as they do with Default.
    let mut rows = |highlight: &str| {
        h.state_mut().run("prefs.set", json!({"values": {"interface.darkTheme": "craft.pro", "interface.highlightColor": highlight}})).unwrap();
        h.run_steps(3);
        ["Upper", "Interface", "Background", "General"].map(|label| row_fill(&h, label))
    };
    let default = rows("default");
    let [layer, page, other_layer, other_page] = default.each_ref().map(|fills| fills.last());
    assert!(layer.is_some() && page.is_some() && layer != other_layer && page != other_page, "the theme marks its selected rows: {default:?}");
    assert_eq!(rows("blue"), default);
}

/// The dropdown is the first row after the themes, above the canvas grid.
#[test]
fn the_row_comes_right_after_the_themes() {
    let (_, files) = app_with_store();
    let h = window(&files);
    let (texts, _) = painted(&h);
    let top = |name: &str| texts.iter().find(|(text, _)| text.trim_end_matches(':') == name).map(|(_, at)| at.top());
    let (Some(theme), Some(row), Some(canvas)) = (top("Pro Light Gray"), top("Highlight Color"), top("Standard Screen Mode")) else { panic!("{texts:?}") };
    assert!(theme < row && row < canvas, "{theme} {row} {canvas}");
}
