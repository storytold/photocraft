//! #29038: the selection bar's Fill selection icon opens a menu of fills. Three entries open Edit › Fill on their
//! contents, the other five fill the selection at once.

use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A red 400 x 300 layer with a 120 x 80 selection at 50,60, blue foreground and green background.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#0000ff", "background": "#00ff00"})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 60, "width": 120, "height": 80})).unwrap();
    app.sync_views();
    app.ui.panels.context_task_bar = true;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    h
}

fn run(h: &mut AppHarness, id: &str, params: Value) {
    h.state_mut().run(id, params).unwrap();
    h.state_mut().sync_views();
    h.run_steps(4);
}

/// Opens the icon's menu and clicks `entry` in it.
fn pick(h: &mut AppHarness, entry: &str) {
    h.get_by_label("Fill selection").click();
    h.run_steps(4);
    h.get_by_label(entry).click();
    h.run_steps(4);
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn pixel(h: &AppHarness, x: i32, y: i32) -> [u8; 3] {
    let st = h.state().session.active().unwrap();
    let c = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    [c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8)
}

/// The fields of the open Fill dialog.
fn fill_fields(h: &AppHarness) -> DialogFields {
    let dialogs = &h.state().framework.dialogs;
    let open = dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(crate::fill_ui::COMMAND)).expect("Fill is open");
    dialogs.get_by_id::<HostedParamDialog>(open.id).expect("a parameter dialog").fields().clone()
}

#[test]
fn the_icon_lists_eight_fills_in_order() {
    let mut h = harness();
    h.get_by_label("Fill selection").click();
    h.run_steps(4);
    assert!(!h.state().dialog_open(), "the icon opens a menu, no dialog");
    let entries = ["Content-Aware Fill…", "Fill Color…", "Fill Pattern…", "Foreground Color", "Background Color", "Black", "White", "50% Gray"];
    let ys: Vec<f32> = entries.iter().map(|label| h.get_by_label(label).rect().min.y).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "top to bottom {entries:?}: {ys:?}");
}

#[test]
fn five_entries_fill_the_selection_at_once() {
    for (entry, color) in [("Foreground Color", [0, 0, 255]), ("Background Color", [0, 255, 0]), ("Black", [0; 3]), ("White", [255; 3]), ("50% Gray", [128; 3])]
    {
        let mut h = harness();
        let before = history(&h);
        pick(&mut h, entry);
        assert!(!h.state().dialog_open(), "{entry}: no dialog");
        assert_eq!((pixel(&h, 100, 100), pixel(&h, 10, 10)), (color, [255, 0, 0]), "{entry}: inside and outside the selection");
        let st = h.state().session.active().unwrap();
        assert_eq!((history(&h), st.history.undo_label()), (before + 1, Some("Fill")), "{entry}");
        assert!(st.doc.selection.is_some(), "{entry}: the selection stays");
        assert!(h.query_by_label("Fill selection").is_some(), "{entry}: the bar stays");
    }
}

#[test]
fn a_fill_reaches_the_targeted_layer_mask_not_the_pixels() {
    let mut h = harness();
    run(&mut h, "layer.layerMask.revealAll", json!({}));
    h.state_mut().ui.mask_target = true;
    h.run_steps(4);
    pick(&mut h, "Black");
    assert_eq!(pixel(&h, 100, 100), [255, 0, 0], "the pixels are untouched");
    let st = h.state().session.active().unwrap();
    let mask = &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface;
    assert!(mask.pixel(100, 100)[0] < mask.pixel(10, 10)[0], "the selected part of the mask is black");
}

/// The three dialog entries open on their contents with the plain blending, over what an earlier Fill remembered, and
/// change nothing until OK.
#[test]
fn three_entries_open_fill_on_their_contents() {
    for (entry, contents) in [("Content-Aware Fill…", "contentAware"), ("Fill Color…", "color"), ("Fill Pattern…", "pattern")] {
        let mut h = harness();
        let mut saved = DialogFields::new();
        saved.set("contents", "black");
        saved.set("mode", "multiply");
        saved.set("opacity", 40.0);
        saved.set("colorAdaptation", false);
        saved.set("script", true);
        let key = SaveKey::named(crate::dialogs::params::memory_scope(crate::fill_ui::COMMAND));
        set_saved_value::<Option<DialogFields>>(h.state().ctx(), &key, Some(saved));
        let before = history(&h);

        pick(&mut h, entry);
        let f = fill_fields(&h);
        assert_eq!(f.text("contents"), Some(contents), "{entry}");
        assert_eq!((f.text("mode"), f.number("opacity")), (Some("normal"), Some(100.0)), "{entry}");
        assert_eq!((f.bool("colorAdaptation"), f.bool("script")), (Some(true), Some(false)), "{entry}");
        assert_eq!(history(&h), before, "{entry}: nothing is filled before OK");
        let picker = crate::color_picker_ui::top(h.state());
        assert_eq!(picker.is_some(), contents == "color", "{entry}: only Fill Color opens the Color Picker");

        if let Some(picker) = picker {
            crate::dialogs::testing::cancel(h.state_mut(), picker).unwrap();
            h.run_steps(3);
            assert_eq!(fill_fields(&h).text("contents"), Some("color"), "Cancel in the picker leaves Fill open on Color…");
        }
    }
}

/// Picker OK, then Fill OK, fills the selection with the picked colour.
#[test]
fn fill_color_fills_with_the_picked_colour() {
    let mut h = harness();
    pick(&mut h, "Fill Color…");
    let picker = crate::color_picker_ui::top(h.state()).expect("the Color Picker is open");
    crate::color_picker_ui::testing::set_color(h.state_mut(), picker, "#ff8000");
    crate::dialogs::testing::confirm(h.state_mut(), picker).unwrap();
    let fill = h.state().framework.dialogs.stack().top().expect("Fill is open under it");
    crate::dialogs::testing::confirm(h.state_mut(), fill).unwrap();
    h.run_steps(3);
    assert_eq!((pixel(&h, 100, 100), pixel(&h, 10, 10)), ([255, 128, 0], [255, 0, 0]));
}

/// The entries Edit › Fill greys are greyed here too: Indexed Color takes no fill from the surroundings.
#[test]
fn an_indexed_document_greys_the_fill_from_the_surroundings() {
    let mut h = harness();
    run(&mut h, "image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false}));
    run(&mut h, "select.rect", json!({"x": 50, "y": 60, "width": 120, "height": 80}));
    pick(&mut h, "Content-Aware Fill…");
    assert!(!h.state().dialog_open(), "the greyed entry does nothing");
}
