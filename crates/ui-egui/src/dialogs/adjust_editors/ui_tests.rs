//! Tests for the adjustment editors (issue #12: "add an adjustment layer to a new document, edit
//! it, crash"). Most run the Properties panel and the app's dialogs over an adjustment layer on a
//! new document, with real pointer and key input; one edits through the docked panel in the whole
//! app, and the ones that use the image's eyedroppers need the whole app too. The checks that run per kind and
//! document setting use a bare engine session. The editors' own gestures are the framework's
//! tests; these cover what the app wires around them.

use craft::behavior::dock::Action;
use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::Srgba;
use egui::accesskit::{Role, Toggled};
use egui::{Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;

#[path = "black_white_layer_history_merge_tests.rs"]
mod black_white_layer_history_merge_tests;
#[path = "clarity_dehaze_ui_tests.rs"]
mod clarity_dehaze_ui_tests;
#[path = "../color_balance_layer_reset_tests.rs"]
mod color_balance_layer_reset_tests;
#[path = "grain_controls_tests.rs"]
mod grain_controls_tests;
#[path = "history_merge_tests.rs"]
mod history_merge_tests;
#[path = "../../panels/invert_layer_properties_text_tests.rs"]
mod invert_layer_properties_text_tests;
#[path = "levels_auto_brightness_contrast_ui_tests.rs"]
mod levels_auto_brightness_contrast_ui_tests;
#[path = "levels_auto_history_tests.rs"]
mod levels_auto_history_tests;
#[path = "light_ui_tests.rs"]
mod light_ui_tests;
#[path = "photo_filter_layer_history_merge_tests.rs"]
mod photo_filter_layer_history_merge_tests;
#[path = "photo_filter_preset_dropdown_tests.rs"]
mod photo_filter_preset_dropdown_tests;
#[path = "../../panels/posterize_layer_properties_layout_tests.rs"]
mod posterize_layer_properties_layout_tests;
#[path = "vibrance_use_legacy_ui_tests.rs"]
mod vibrance_use_legacy_ui_tests;
#[path = "vibrance_white_balance_ui_tests.rs"]
mod vibrance_white_balance_ui_tests;

/// Whether the engine refuses the adjustment layer `kind` in a document of `mode` (the spelling `file.new` takes) at
/// `depth`. Vibrance is made in 8- and 16-bit RGB only (#26728); Invert, Threshold and Gradient Map are refused in
/// 32-bit RGB, and with Posterize in 32-bit Grayscale (#28271).
/// Hue/Saturation is refused in Grayscale below 32-bit (#25661).
fn refused_layer(mode: &str, depth: u32, kind: &str) -> bool {
    matches!(
        (mode, kind),
        ("gray", "photoFilter" | "colorBalance" | "channelMixer" | "colorLookup")
            | ("lab", "channelMixer")
            | ("cmyk" | "lab", "exposure")
            | ("gray" | "cmyk" | "lab", "vibrance" | "blackWhite")
            | ("gray" | "lab", "selectiveColor")
    ) || (matches!(kind, "invert" | "threshold" | "gradientMap") && mode == "rgb" && depth == 32)
        || (matches!(kind, "invert" | "threshold" | "posterize" | "gradientMap") && mode == "gray" && depth == 32)
        || (kind == "vibrance" && depth == 32)
        || (kind == "hueSaturation" && mode == "gray" && depth != 32)
}

const ALL_KINDS: [&str; 19] = [
    "light",
    "brightnessContrast",
    "levels",
    "curves",
    "exposure",
    "vibrance",
    "hueSaturation",
    "colorBalance",
    "blackWhite",
    "photoFilter",
    "channelMixer",
    "invert",
    "posterize",
    "threshold",
    "gradientMap",
    "selectiveColor",
    "colorLookup",
    "clarityDehaze",
    "grain",
];

/// Kinds whose Properties editor no other test edits; `every_adjustment_control_family_edits_through_properties` drags
/// the first slider of each.
const SLIDER_KINDS: [&str; 6] = ["exposure", "hueSaturation", "channelMixer", "posterize", "threshold", "selectiveColor"];

/// A new 96 x 64 document in two tones, so histograms (and Levels' Auto) have something to work with, under a `kind`
/// adjustment layer.
fn session(kind: &str, mode: &str, depth: u32) -> Session {
    let mut s = Session::new();
    s.edit_prefs(|p| p.general.automatically_check_updates = false);
    s.execute("file.new", json!({"width": 96, "height": 64, "mode": mode, "depth": depth})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 48, "height": 64})).unwrap();
    s.execute("edit.fill", json!({"color": "#6a3020"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
    s
}

/// The Properties panel and the app's dialogs over `session`, without the rest of the app: a frame costs a fraction of
/// the whole window's.
pub(super) fn panel_over(session: Session) -> Harness<'static, Box<PhotocraftApp>> {
    let app = PhotocraftApp::new(session, crate::Services::default());
    let body = crate::panels::registry::entry("properties").unwrap().body;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1200.0, 1100.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            crate::i18n::with_language(crate::i18n::Lang::EN, || {
                ui.allocate_ui(vec2(320.0, 1000.0), |ui| body(app, ui));
                crate::dialogs::run(app, ui);
            });
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// [`panel_over`] a new document under a `kind` layer: what a test of the panel alone needs.
pub(super) fn app_harness(kind: &str, mode: &str, depth: u32) -> Harness<'static, Box<PhotocraftApp>> {
    panel_over(session(kind, mode, depth))
}

/// The whole app over the same document: for tests that click the canvas or arm its picker, and one that edits through the docked panel.
fn whole_app_harness(kind: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let s = session(kind, "rgb", 8);
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        // The default Properties group gives way to Layers (#147) and scrolls taller editors;
        // these tests drive every control without scrolling, so they size it like a user would.
        crate::panel_docking::apply(&mut app, vec![Action::resize_group("properties".to_owned(), Some(560.0))]).unwrap();
        app
    });
    // The Color panel above Properties has sliders of its own; these tests drive the Properties editor's.
    let ctx = h.ctx.clone();
    let (request, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color"]}}));
    crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(8);
    h
}

pub(super) fn layer(h: &Harness<'_, Box<PhotocraftApp>>) -> (LayerId, Adjustment) {
    let st = h.state().session.active().unwrap();
    let id = st.active_layer.unwrap();
    match &st.doc.layer(id).unwrap().content {
        LayerContent::Adjustment(a) => (id, a.clone()),
        other => panic!("{other:?}"),
    }
}

fn history_len(h: &Harness<'_, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn drag(h: &mut Harness<'_, Box<PhotocraftApp>>, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    // Three moves give the gesture several previews before its one commit, which is what the history check needs.
    for i in 1..=3 {
        h.hover_at(from + (to - from) * (i as f32 / 3.0));
        h.run_steps(1);
    }
    h.drop_at(to);
    h.run_steps(3);
}

pub(super) fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(3);
}

fn label_rect(h: &Harness<'_, Box<PhotocraftApp>>, text: &str) -> Option<Rect> {
    // The last caption: the Properties header repeats the kind's name above its controls.
    // `get_by_label` hides a caption that names a control, so ask for the label node itself;
    // a checkbox paints its caption as the control, so fall back to the last matching widget.
    h.query_all(egui_kittest::kittest::by().label(text).include_labels())
        .rfind(|n| n.accesskit_node().role() == Role::Label)
        .map(|n| n.rect())
        .or_else(|| h.query_all_by_label(text).last().map(|n| n.rect()))
}

/// The rectangles of the editor's sliders, top to bottom.
fn sliders(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<Rect> {
    let mut rects: Vec<Rect> = h.query_all_by_role(Role::Slider).map(|n| n.rect()).collect();
    rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
    rects
}

/// Non-default `layer.setAdjustment` parameters for every adjustment kind with editable fields.
fn non_default_edit(kind: &str, mode: &str) -> Option<serde_json::Value> {
    Some(match kind {
        // Outside 8 and 16 bit RGB the layer is a Brightness/Contrast layer.
        "light" => json!({"contrast": 25}),
        "brightnessContrast" => json!({"brightness": 25}),
        "levels" => json!({"inBlack": 12, "gamma": 1.25, "inWhite": 240}),
        "curves" => json!({"points": [[0, 0], [128, 168], [255, 255]]}),
        "exposure" => json!({"exposure": 0.5}),
        "vibrance" => json!({"vibrance": 35}),
        "hueSaturation" => json!({"hue": 18}),
        "colorBalance" => json!({"midtones": [12, 0, -12]}),
        "blackWhite" => json!({"tint": true}),
        "photoFilter" => json!({"density": 45}),
        "channelMixer" if mode == "cmyk" => json!({"cyan": [80, 20, 0, 0, 0]}),
        "channelMixer" => json!({"red": [80, 20, 0, 0]}),
        "invert" => return None,
        "posterize" => json!({"levels": 6}),
        "threshold" => json!({"level": 110}),
        "gradientMap" => json!({"reverse": true}),
        "selectiveColor" => json!({"reds": [15, -10, 5, 0]}),
        "colorLookup" => json!({"lut": "warm"}),
        "clarityDehaze" => json!({"clarity": 30, "dehaze": 20}),
        "grain" => json!({"amount": 40}),
        other => panic!("unhandled adjustment kind: {other}"),
    })
}

/// Engine-level check (#15940): every adjustment kind, across 8/16/32 bits and RGB, Grayscale,
/// CMYK and Lab, creates its adjustment layer. Each kind with editable fields (all but Invert)
/// then takes a non-default `layer.setAdjustment`: the layer changes, with one history step that
/// Undo takes back. An unregistered kind's command and an edit of a missing layer are refused.
#[test]
fn every_adjustment_layer_edits_through_engine_commands() {
    use photocraft_engine::adjust_params;

    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("gray", 8), ("cmyk", 8), ("lab", 16)] {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 16})).unwrap();
        s.execute("edit.fill", json!({"color": "#6a3020"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let mut created: Option<LayerId> = None;
        for kind in ALL_KINDS {
            if let Some(prev) = created.take() {
                s.execute("layer.delete", json!({"layer": prev.0})).unwrap();
            }
            let steps_before_add = s.active().unwrap().history.past_len();
            if refused_layer(mode, depth, kind) {
                assert!(s.execute(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).is_err(), "{kind} {mode}: refused");
                assert_eq!(s.active().unwrap().history.past_len(), steps_before_add, "{kind} {mode}: refusal adds no history step");
                continue;
            }
            s.execute(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
            assert_eq!(s.active().unwrap().history.past_len(), steps_before_add + 1, "{kind} {mode}: add adds 1 history step");
            let id = s.active().unwrap().active_layer.unwrap();
            created = Some(id);
            let color_mode = s.active().unwrap().doc.mode;
            let _ = adjust_params::default_for(kind, color_mode).unwrap_or_else(|e| panic!("{kind} {mode}@{depth}: default_for failed: {e}"));
            let before = match &s.active().unwrap().doc.layer(id).unwrap().content {
                LayerContent::Adjustment(a) => a.clone(),
                other => panic!("{kind} {mode}: expected adjustment layer, got {other:?}"),
            };
            if let Some(mut params) = non_default_edit(kind, mode) {
                let steps = s.active().unwrap().history.past_len();
                params.as_object_mut().unwrap().insert("layer".into(), json!(id.0));
                s.execute("layer.setAdjustment", params).unwrap();
                let after = match &s.active().unwrap().doc.layer(id).unwrap().content {
                    LayerContent::Adjustment(a) => a.clone(),
                    other => panic!("{other:?}"),
                };
                if kind == "channelMixer" && mode == "cmyk" {
                    let Adjustment::ChannelMixer { cmyk: Some(inks), .. } = &after else { panic!("{mode}: ink mixer must remain CMYK") };
                    assert!((inks[0][0] - 0.8).abs() < 1e-6 && (inks[0][1] - 0.2).abs() < 1e-6, "cyan output takes the edited ink weights");
                }
                assert_ne!(after, before, "{kind} {mode}@{depth}: non-default edit changed layer");
                assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{kind} {mode}@{depth}: 1 history step");
                s.execute("edit.undo", json!({})).unwrap();
                let undone = match &s.active().unwrap().doc.layer(id).unwrap().content {
                    LayerContent::Adjustment(a) => a.clone(),
                    other => panic!("{other:?}"),
                };
                assert_eq!(undone, before, "{kind} {mode}@{depth}: undo restored prior adjustment");
            }
        }
        let st = s.active().unwrap();
        let (layers, steps) = (st.doc.layers.len(), st.history.past_len());
        assert!(s.execute("layer.newAdjustmentLayer.nonexistent", json!({})).is_err(), "{mode}@{depth}: unknown kind");
        assert!(s.execute("layer.setAdjustment", json!({"layer": u64::MAX, "brightness": 25})).is_err(), "{mode}@{depth}: missing layer");
        let st = s.active().unwrap();
        assert_eq!((st.doc.layers.len(), st.history.past_len()), (layers, steps), "{mode}@{depth}: refusals change nothing");
    }
}

/// The parts of a Properties edit that depend on the document, for every adjustment kind across
/// 8/16/32 bits and RGB, Grayscale, CMYK and Lab, without booting the app (#15940): the edited
/// adjustment is read into the editor's value and written back as a Properties commit writes it,
/// that commit changes the layer in one history step, and the document composites. Invert, Color
/// Lookup and the CMYK Channel Mixer (refused by the conversion) have no such value; they composite
/// as created or as edited by the command.
#[test]
fn every_adjustment_layer_converts_and_composites_in_every_document_setting() {
    use crate::adjust_editors::values::{self, CMYK_MIXER_UNAVAILABLE, ValueCx};
    use photocraft_engine::{Session, adjust_params};

    fn adjustment(s: &Session, id: LayerId) -> Adjustment {
        match &s.active().unwrap().doc.layer(id).unwrap().content {
            LayerContent::Adjustment(a) => a.clone(),
            other => panic!("{other:?}"),
        }
    }

    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("gray", 8), ("cmyk", 8), ("lab", 16)] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 16})).unwrap();
        s.execute("edit.fill", json!({"color": "#6a3020"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let mut created: Option<LayerId> = None;
        for kind in ALL_KINDS {
            if let Some(previous) = created.take() {
                s.execute("layer.delete", json!({"layer": previous.0})).unwrap();
            }
            if refused_layer(mode, depth, kind) {
                let steps = s.active().unwrap().history.past_len();
                assert!(s.execute(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).is_err(), "{kind} {mode}: refused");
                assert_eq!(s.active().unwrap().history.past_len(), steps, "{kind} {mode}: refusal adds no history step");
                continue;
            }
            s.execute(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
            let id = s.active().unwrap().active_layer.unwrap();
            created = Some(id);
            let before = adjustment(&s, id);
            let committed = adjust_params::to_params(&before);
            let cx = ValueCx::new(s.active().unwrap().doc.mode, committed.clone());
            let ink_mixer = kind == "channelMixer" && mode == "cmyk";
            if ink_mixer {
                assert_eq!(values::from_params(kind, &committed, &cx).err().as_deref(), Some(CMYK_MIXER_UNAVAILABLE));
            }
            if let Some(mut params) = non_default_edit(kind, mode) {
                params["layer"] = json!(id.0);
                s.execute("layer.setAdjustment", params).unwrap();
                if crate::adjust_editors::has_editor(kind) && !ink_mixer {
                    let edited = adjust_params::to_params(&adjustment(&s, id));
                    s.execute("edit.undo", json!({})).unwrap();
                    let value = values::from_params(kind, &edited, &cx).unwrap_or_else(|e| panic!("{kind} {mode}@{depth}: to the editor's value: {e}"));
                    let mut written = values::to_params(&value, &cx, true);
                    written["layer"] = json!(id.0);
                    let steps = s.active().unwrap().history.past_len();
                    s.execute("layer.setAdjustment", written).unwrap_or_else(|e| panic!("{kind} {mode}@{depth}: commit: {e}"));
                    assert_ne!(adjustment(&s, id), before, "{kind} {mode}@{depth}: the converted edit changed the layer");
                    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{kind} {mode}@{depth}: one history step");
                }
            }
            let shown = photocraft_compose::flatten(&s.active().unwrap().doc);
            assert!(!shown.px.is_empty() && shown.px.iter().flatten().all(|c| c.is_finite()), "{kind} {mode}@{depth}: composites");
        }
    }
}

/// Issue #12 / #15940: each of the `SLIDER_KINDS` opens in the Properties panel on an `rgb@8` document and takes a real
/// pointer gesture, checked for a layer change, one history step and the end of the preview. The other kinds have
/// Properties tests of their own. Other modes and depths do not boot the app:
/// see `every_adjustment_layer_converts_and_composites_in_every_document_setting`.
#[test]
fn every_adjustment_control_family_edits_through_properties() {
    let mut h = whole_app_harness(SLIDER_KINDS[0]);
    for (i, kind) in SLIDER_KINDS.into_iter().enumerate() {
        if i > 0 {
            let (previous, _) = layer(&h);
            h.state_mut().run("layer.delete", json!({"layer": previous.0})).unwrap();
            h.state_mut().run(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
            h.run_steps(2);
        }
        let (_, before) = layer(&h);
        let steps = history_len(&h);
        let r = sliders(&h).first().copied().unwrap_or_else(|| panic!("{kind}: slider in Properties editor"));
        drag(&mut h, r.center() - vec2(r.width() * 0.2, 0.0), r.center() + vec2(r.width() * 0.2, 0.0));
        h.run_steps(4);
        assert!(h.state().live_adjust.is_none(), "{kind}: preview ended with the gesture");
        assert_ne!(layer(&h).1, before, "{kind}: the edit reached the layer");
        assert_eq!(history_len(&h), steps + 1, "{kind}: one history step");
    }
}

/// The comparison with the original holds the edit back, so a slider previews none on the current side.
#[test]
fn a_slider_previews_nothing_while_comparing_with_the_original() {
    let mut h = app_harness("brightnessContrast", "rgb", 8);
    let (_, before) = layer(&h);
    let r = sliders(&h)[0];
    for comparing in [false, true] {
        if comparing {
            h.state_mut().run("edit.undo", json!({})).unwrap();
            let ctx = h.ctx.clone();
            crate::menus::invoke(h.state_mut(), &ctx, crate::canvas::compare_split::COMMAND, json!({})).unwrap();
            h.run_steps(4);
        }
        h.hover_at(r.center());
        h.run_steps(1);
        h.drag_at(r.center());
        h.run_steps(1);
        h.hover_at(r.center() + vec2(r.width() * 0.2, 0.0));
        h.run_steps(1);
        assert_eq!(h.state().live_adjust.is_some(), !comparing, "comparing: {comparing}");
        h.drop_at(r.center() + vec2(r.width() * 0.2, 0.0));
        h.run_steps(3);
        assert_eq!(layer(&h).1 == before, comparing, "comparing: {comparing}");
    }
    assert!(crate::canvas::compare_split::on(h.state()));
}

/// The Color Lookup list previews nothing while comparing either, and a preview from before the comparison goes.
#[test]
fn the_lookup_list_previews_nothing_while_comparing_with_the_original() {
    let mut h = app_harness("colorLookup", "rgb", 8);
    let label = label_rect(&h, "3D LUT File").expect("Color Lookup file label");
    h.query_all_by_role(egui::accesskit::Role::ComboBox)
        .min_by(|a, b| a.rect().center().distance(label.center()).total_cmp(&b.rect().center().distance(label.center())))
        .expect("Color Lookup picker")
        .click();
    h.run_steps(1);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(1);
    assert!(h.state().live_adjust.is_some(), "a step in the list previews");

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, crate::canvas::compare_split::COMMAND, json!({})).unwrap();
    assert!(h.state().live_adjust.is_none(), "the comparison drops the preview");
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(1);
    assert!(crate::canvas::compare_split::on(h.state()));
    assert!(h.state().live_adjust.is_none(), "a step in the list while comparing");
}

/// #8047: the framework Channel Mixer editor has red, green and blue outputs only, so a CMYK
/// document's mixer (cyan, magenta, yellow and black outputs) is not opened in it. The Properties
/// panel says why and edits nothing, the Image › Adjustments dialog refuses with the same reason,
/// and the layer keeps its ink rows.
#[test]
fn cmyk_channel_mixer_is_kept_out_of_the_rgb_editor() {
    use crate::adjust_editors::values::{self, CMYK_MIXER_UNAVAILABLE, ValueCx};
    use photocraft_doc::ColorMode;
    use photocraft_engine::adjust_params;

    // The conversion refuses ink outputs: a CMYK mixer, an imported monochrome one, a CMYK document's defaults.
    let ink = adjust_params::to_params(&adjust_params::default_for("channelMixer", ColorMode::Cmyk).unwrap());
    let mut mono = ink.clone();
    mono["monochrome"] = json!(true);
    mono["gray"] = json!([30, 30, 30, 100, 0]);
    for params in [&ink, &mono, &json!({})] {
        let read = values::from_params("channelMixer", params, &ValueCx::new(ColorMode::Cmyk, params.clone()));
        assert_eq!(read.err().as_deref(), Some(CMYK_MIXER_UNAVAILABLE), "{params}");
    }
    let rgb = json!({"red": [50, 50, 0, 0]});
    let read = values::from_params("channelMixer", &rgb, &ValueCx::new(ColorMode::Rgb, rgb.clone()));
    assert!(matches!(read, Ok(crate::adjust_editors::AdjustValue::ChannelMixer { .. })), "RGB mixers read: {read:?}");

    // A CMYK document: the Properties panel shows no editor but a faint label saying why (not the status bar, which
    // it would overwrite on every frame), the dialog refuses with the same reason, the mixer is unchanged.
    let mut h = app_harness("channelMixer", "cmyk", 8);
    let (_, before) = layer(&h);
    assert!(matches!(&before, Adjustment::ChannelMixer { cmyk: Some(_), .. }), "{before:?}");
    let steps = history_len(&h);
    h.run_steps(4);
    assert!(label_rect(&h, CMYK_MIXER_UNAVAILABLE).is_some(), "the Properties panel says why");
    assert_ne!(h.state().ui.status, CMYK_MIXER_UNAVAILABLE, "the status bar is left alone");
    let err = crate::adjust_dialog::open(h.state_mut(), "image.adjustments.channelMixer").unwrap_err();
    assert_eq!(err, CMYK_MIXER_UNAVAILABLE);
    h.run_steps(4);
    assert_eq!(layer(&h).1, before, "the mixer is kept as it is");
    assert_eq!(history_len(&h), steps, "nothing was edited");
}

/// #3264: wheel browsing previews without recording one edit per selected LUT.
#[test]
fn color_lookup_picker_cycles_luts_with_the_mouse_wheel() {
    let mut h = app_harness("colorLookup", "rgb", 8);
    let (_, before) = layer(&h);
    let Adjustment::ColorLookup { name: before_name, .. } = before else { panic!("Color Lookup layer") };
    let label = label_rect(&h, "3D LUT File").expect("Color Lookup file label");
    let at = h
        .query_all_by_role(egui::accesskit::Role::ComboBox)
        .min_by(|a, b| a.rect().center().distance(label.center()).total_cmp(&b.rect().center().distance(label.center())))
        .expect("Color Lookup picker")
        .rect()
        .center();
    let steps = h.state().session.active().unwrap().history.past_len();
    h.hover_at(at);
    h.run_steps(1);
    h.query_all_by_role(egui::accesskit::Role::ComboBox)
        .min_by(|a, b| a.rect().center().distance(label.center()).total_cmp(&b.rect().center().distance(label.center())))
        .expect("Color Lookup picker")
        .click();
    h.run_steps(1);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(1);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "arrow navigation previews");
    assert!(h.state().live_adjust.is_some(), "arrow navigation selects a preview LUT");
    // Over the open list the wheel only previews and a pick commits, as the keys do; the wheel run this test is about is
    // the closed field's. Escape ends the keys' preview and closes the list.
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().live_adjust.is_none(), "Escape drops the previewed LUT");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "nothing was picked");
    h.hover_at(at);
    h.run_steps(1);
    for _ in 0..3 {
        h.event(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, -1.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        });
        h.run_steps(1);
    }
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "cycling remains a preview");
    assert!(h.state().live_adjust.is_some(), "the selected LUT is previewed");
    // The wheel run commits when the wheel gap passes without a notch (the harness steps 1/60 s).
    h.run_steps((craft::behavior::GESTURE_GAP * 60.0).ceil() as usize + 4);
    let (_, after) = layer(&h);
    let Adjustment::ColorLookup { name: after_name, .. } = after else { panic!("Color Lookup layer") };
    assert_ne!(after_name, before_name, "wheel browsing selects a different LUT");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1, "one wheel gesture makes one adjustment edit");
    assert!(h.state().live_adjust.is_none(), "the completed wheel gesture is committed");
}

fn color_balance_of(a: &Adjustment) -> ([f32; 3], [f32; 3], [f32; 3], bool) {
    match a {
        Adjustment::ColorBalance { shadows, midtones, highlights, preserve_luminosity } => (*shadows, *midtones, *highlights, *preserve_luminosity),
        other => panic!("{other:?}"),
    }
}

/// The tone radio Color Balance shows as chosen.
fn shown_tone(h: &Harness<'_, Box<PhotocraftApp>>) -> Option<&'static str> {
    ["Shadows", "Midtones", "Highlights"].into_iter().find(|name| h.query_all_by_label(name).any(|n| n.accesskit_node().toggled() == Some(Toggled::True)))
}

#[test]
fn color_balance_properties_checkbox_is_used_by_menu_creation() {
    let mut h = app_harness("colorBalance", "rgb", 8);
    let (first, adjustment) = layer(&h);
    assert!(color_balance_of(&adjustment).3);
    h.get_by_role_and_label(Role::CheckBox, "Preserve Luminosity").click();
    h.run_steps(4);
    assert!(!color_balance_of(&layer(&h).1).3, "the Properties checkbox committed");

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "layer.newAdjustmentLayer.colorBalance", json!({})).unwrap();
    // The menu entry asks with the New Layer step first; OK makes the layer.
    let step = h.state().framework.dialogs.stack().top().expect("the New Layer step is open");
    crate::dialogs::confirm(h.state_mut(), &ctx, step).unwrap();
    h.run_steps(5);
    let (second, adjustment) = layer(&h);
    assert_ne!(second, first);
    assert_eq!(color_balance_of(&adjustment), ([0.0; 3], [0.0; 3], [0.0; 3], false));
}

/// Color Balance in Properties: consecutive edits and Reset share one History step.
/// Reset clears every tone, shows Midtones and keeps Preserve Luminosity (#25609).
#[test]
fn color_balance_properties_history_and_reset_like_photoshop() {
    let mut h = app_harness("colorBalance", "rgb", 8);
    let (id, _) = layer(&h);
    let start = ([10.0, 0.0, 0.0], [40.0, -30.0, 20.0], [0.0, 0.0, -15.0], false);
    h.state_mut()
        .run(
            "layer.setAdjustment",
            json!({"layer": id.0, "shadows": [10, 0, 0], "midtones": [40, -30, 20], "highlights": [0, 0, -15], "preserveLuminosity": false}),
        )
        .unwrap();
    // Show another layer, then this one again: the panel starts showing it with these settings.
    let bg = h.state().session.active().unwrap().doc.layers[0].id;
    h.state_mut().session.select_layer(bg).unwrap();
    h.run_steps(4);
    h.state_mut().session.select_layer(id).unwrap();
    h.run_steps(4);
    let cb = |h: &Harness<'_, Box<PhotocraftApp>>| color_balance_of(&layer(h).1);
    let track = *sliders(&h).first().expect("the Cyan · Red slider");
    let before = history_len(&h);
    // Two clicks far apart (not a double-click): the second follows the first within one step.
    click(&mut h, Pos2::new(track.left() + track.width() * 0.25, track.center().y));
    let first = cb(&h).1[0];
    click(&mut h, Pos2::new(track.left() + track.width() * 0.75, track.center().y));
    let second = cb(&h).1[0];
    assert!(first < 0.0 && second > 0.0, "the clicks jump to the pointer: {first} then {second}");
    assert_eq!(history_len(&h), before + 1, "two edits in a row: one history step");
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!(cb(&h), start, "one Undo returns to the settings before them");
    // Edit with Highlights shown; one Reset clears all the tones.
    let hl = label_rect(&h, "Highlights").expect("Highlights radio");
    click(&mut h, hl.center());
    assert_eq!(shown_tone(&h), Some("Highlights"));
    click(&mut h, Pos2::new(track.left() + track.width() * 0.25, track.center().y));
    assert_ne!(cb(&h), start);
    let reset = h.get_by_label("Reset to defaults").rect();
    let before = history_len(&h);
    click(&mut h, reset.center());
    assert_eq!(cb(&h), ([0.0; 3], [0.0; 3], [0.0; 3], false), "one Reset: defaults, Preserve Luminosity kept");
    assert_eq!(shown_tone(&h), Some("Midtones"), "defaults show Midtones");
    click(&mut h, reset.center());
    assert_eq!(cb(&h), ([0.0; 3], [0.0; 3], [0.0; 3], false), "another click: still the defaults");
    assert_eq!(history_len(&h), before, "the edit and Reset share one history step");
}

/// #19660: Reset of a Vibrance layer in Properties is a history state of its own, "Reset Vibrance", after which the
/// next edit starts a new "Modify Color and vibrance Layer" state.
#[test]
fn vibrance_reset_in_properties_is_its_own_state() {
    let mut h = app_harness("vibrance", "rgb", 8);
    let vib = |h: &Harness<'_, Box<PhotocraftApp>>| match layer(h).1 {
        Adjustment::Vibrance { vibrance, saturation, .. } => (vibrance, saturation),
        other => panic!("{other:?}"),
    };
    let track = *sliders(&h).get(2).expect("the Vibrance slider, below Temperature and Tint");
    let at = |f: f32| Pos2::new(track.left() + track.width() * f, track.center().y);
    let entries = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().session.active().unwrap().history.entries();
    click(&mut h, at(0.75));
    assert_ne!(vib(&h), (0.0, 0.0), "an edit for Reset to clear");
    let reset = h.get_by_label("Reset to defaults").rect();
    let before = history_len(&h);
    click(&mut h, reset.center());
    assert_eq!(vib(&h), (0.0, 0.0), "Reset: the defaults");
    assert_eq!(history_len(&h), before + 1, "Reset is a state of its own");
    assert_eq!(entries(&h).last().map(String::as_str), Some("Reset Vibrance"));
    click(&mut h, at(0.25));
    assert_eq!(history_len(&h), before + 2, "the edit after Reset starts a new state");
    assert_eq!(entries(&h).last().map(String::as_str), Some("Modify Color and vibrance Layer"));
}

/// UI-217-15 (#3110, #3116): the Properties panel of a Curves or Levels layer has the Set
/// Black/Neutral Gray/White Point eyedroppers. With Set White Point armed, a click on the image
/// makes that pixel white as one history step (sampled below the layer), the picker stays armed for
/// another click, and Esc disarms it.
#[test]
fn properties_white_point_eyedropper_edits_the_layer() {
    for kind in ["curves", "levels"] {
        let mut h = whole_app_harness(kind);
        let (_, before) = layer(&h);
        let steps = history_len(&h);
        h.get_by_label("Set White Point").click();
        h.run_steps(2);
        assert!(crate::layer_picker::armed(h.state()).is_some(), "{kind}: armed from the Properties panel");
        // The left half is #6a3020: the white point moves to it, so it composites white.
        let view = crate::canvas::testing::view(h.state()).expect("the canvas has a view");
        let at = view.to_screen(craft::behavior::kurbo::Point::new(10.0, 10.0));
        click(&mut h, at);
        let px: Vec<f32> = serde_json::from_value(h.state_mut().run("document.pixel", json!({"x": 10, "y": 10})).unwrap()).unwrap();
        assert!(px.iter().take(3).all(|v| *v > 0.99), "{kind}: {px:?}");
        assert_ne!(layer(&h).1, before, "{kind}: the layer changed");
        assert_eq!(history_len(&h), steps + 1, "{kind}: one history step");
        assert!(crate::layer_picker::armed(h.state()).is_some(), "{kind}: stays armed for another click");
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.state().ui.layer_picker.is_none(), "{kind}: Esc disarms");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(layer(&h).1, before, "{kind}: undo restores the layer");
    }
}

fn photo_filter_color(a: &Adjustment) -> [f32; 3] {
    match a {
        Adjustment::PhotoFilter { color, .. } => *color,
        other => panic!("{other:?}"),
    }
}

/// Clicks the colour well labelled `label` and returns the Color Picker it opened.
fn open_picker(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str) -> craft::ui::dialog::DialogId {
    // The panel scrolls: bring the well into view before the pointer goes to it.
    h.get_by_role_and_label(Role::ColorWell, label).scroll_to_me();
    h.run_steps(2);
    h.get_by_role_and_label(Role::ColorWell, label).click();
    h.run_steps(3);
    crate::color_picker_ui::top(h.state()).expect("the colour well opens the Color Picker")
}

fn show_in_picker(h: &mut Harness<'_, Box<PhotocraftApp>>, picker: craft::ui::dialog::DialogId, hex: &str) {
    let color = Srgba::from_hex(hex).expect("a hex colour");
    h.state_mut().framework.dialogs.get_mut_by_id::<ColorPickerDialog>(picker).expect("the picker is open").set_color(PickedColor::rgb(color));
    h.run_steps(3);
}

#[test]
fn photo_filter_colour_picker_previews_live_cancel_restores_and_ok_is_one_step() {
    let mut h = app_harness("photoFilter", "rgb", 8);
    let (id, _) = layer(&h);
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "color": "#336699"})).unwrap();
    h.run_steps(4);
    h.get_by_role_and_label(Role::RadioButton, "Color").click();
    h.run_steps(3);
    let start = photo_filter_color(&layer(&h).1);
    let before = history_len(&h);

    // While the picker is open, the canvas previews its colour; nothing is committed yet.
    let picker = open_picker(&mut h, "Filter Color");
    show_in_picker(&mut h, picker, "#ff0000");
    let live = h.state().live_adjust.clone();
    assert!(matches!(&live, Some((l, v)) if *l == id && v["color"] == "#ff0000"), "live preview while the picker is open: {live:?}");
    assert_eq!(photo_filter_color(&layer(&h).1), start);
    assert_eq!(history_len(&h), before);

    // Cancel: back to the opening colour, no history step.
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, picker);
    h.run_steps(4);
    assert!(h.state().live_adjust.is_none(), "Cancel ends the preview");
    assert_eq!(photo_filter_color(&layer(&h).1), start);
    assert_eq!(history_len(&h), before);

    // OK: the colour, as one history step however long it previewed.
    let picker = open_picker(&mut h, "Filter Color");
    show_in_picker(&mut h, picker, "#00ff80");
    show_in_picker(&mut h, picker, "#00ff00");
    assert_eq!(history_len(&h), before);
    crate::dialogs::confirm(h.state_mut(), &ctx, picker).expect("OK is enabled");
    h.run_steps(4);
    assert!(h.state().live_adjust.is_none());
    assert_eq!(photo_filter_color(&layer(&h).1), [0.0, 1.0, 0.0]);
    assert_eq!(history_len(&h), before + 1, "OK: one history step");
}

/// Opening a Gradient Map stop's Color Picker and closing it without a new colour (Cancel, or OK
/// unchanged) edits nothing: a stop at a location finer than a 0.001 grid (a PSD's 30 % is
/// 1229/4096) stays as it is, with no history step.
#[test]
fn gradient_map_stop_picker_closed_without_a_colour_changes_nothing() {
    let mut h = app_harness("gradientMap", "rgb", 16);
    let (id, _) = layer(&h);
    let fine = 1229.0 / 4096.0;
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "stops": [[0, "#000000"], [fine, "#ff0000"], [1, "#ffffff"]]})).unwrap();
    h.run_steps(4);
    let before = layer(&h).1;
    let history = history_len(&h);
    let ctx = h.ctx.clone();
    for button in ["Cancel", "OK"] {
        let picker = open_picker(&mut h, "Color");
        if button == "OK" {
            crate::dialogs::confirm(h.state_mut(), &ctx, picker).expect("OK is enabled");
        } else {
            h.state_mut().framework.dialogs.cancel_by_id(&ctx, picker);
        }
        h.run_steps(4);
        assert!(crate::color_picker_ui::top(h.state()).is_none(), "{button}: the picker closed");
        assert_eq!(layer(&h).1, before, "{button}: the stops are untouched");
        assert_eq!(history_len(&h), history, "{button}: no history step");
        assert!(h.state().live_adjust.is_none());
    }
}

/// A `curves` layer whose adjustment is set to `params` as a file import does, and that adjustment.
fn imported_curves(params: serde_json::Value) -> (Session, LayerId, Adjustment) {
    let mut s = session("curves", "rgb", 8);
    let id = s.active().unwrap().active_layer.unwrap();
    let imported = photocraft_engine::adjust_params::from_params("curves", &params, None, photocraft_doc::ColorMode::Rgb).unwrap();
    s.edit("Import", |doc, _| {
        doc.layer_mut(id).unwrap().content = LayerContent::Adjustment(imported.clone());
        Ok(())
    })
    .unwrap();
    (s, id, imported)
}

/// Commits `edit` of the layer's curves as the Properties panel does (`session::commit_params`, then
/// `layer.setAdjustment`) as one history step. Returns the params sent and the layer's adjustment after them.
fn commit_curves(s: &mut Session, id: LayerId, before: &Adjustment, edit: impl FnOnce(&mut serde_json::Value)) -> (serde_json::Value, Adjustment) {
    use super::values::{self, ValueCx};
    let committed_params = photocraft_engine::adjust_params::to_params(before);
    let vcx = ValueCx::new(photocraft_doc::ColorMode::Rgb, committed_params.clone());
    let committed = values::from_params("curves", &committed_params, &vcx).unwrap();
    let mut edited_params = committed_params;
    edit(&mut edited_params);
    let edited = values::from_params("curves", &edited_params, &vcx).unwrap();
    let live = values::to_params(&edited, &vcx, true);
    let opening = s.active().unwrap().opening;
    let preview = photocraft_engine::adjust_params::layer_from_params("curves", &live, before, photocraft_doc::ColorMode::Rgb, (opening, id)).unwrap();
    let mut p = super::session::commit_params(&committed, &edited, &vcx).unwrap();
    p["layer"] = json!(id.0);
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.setAdjustment", p.clone()).unwrap_or_else(|e| panic!("the edit is refused: {e}"));
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1, "one history step");
    let LayerContent::Adjustment(after) = &st.doc.layer(id).unwrap().content else { panic!("an adjustment layer") };
    assert_eq!(&preview, after, "the live preview matches the committed edit");
    (p, after.clone())
}

fn nineteen_points() -> Vec<[f64; 2]> {
    (0..19).map(|k| [k as f64 * 14.0, (k as f64 * 14.0 + 6.0).min(255.0)]).collect()
}

/// A Properties commit sends only the keys the user changed (#14444 review): editing the Red curve of a layer
/// that carries an imported composite curve (19 points, or hundredths of a level) leaves that composite curve
/// exactly as the file had it, instead of the command refusing it or truncating it.
#[test]
fn curves_properties_edit_of_red_keeps_an_imported_master_exact() {
    for (name, points) in [("19 points", nineteen_points()), ("hundredths of a level", vec![[0.0, 0.0], [43.35, 33.2], [255.0, 255.0]])] {
        let (mut s, id, imported) = imported_curves(json!({"points": points}));
        let (sent, after) = commit_curves(&mut s, id, &imported, |p| p["red"] = json!([[0, 0], [128, 160], [255, 255]]));
        assert!(sent.get("points").is_none(), "{name}: the untouched composite curve is not sent: {sent}");
        let (Adjustment::Curves { master: file_master, .. }, Adjustment::Curves { master, per_channel, .. }) = (&imported, &after) else { panic!("{after:?}") };
        assert_eq!(per_channel[0].len(), 3, "{name}: the Red curve got its new point");
        assert_eq!(master, file_master, "{name}: the composite curve is exactly the file's");
    }
}

/// Moving a point of a curve that itself carries a file's 19 points, or an eyedropper's anchor at hundredths of a
/// level, is an edit the Properties panel makes: the commit keeps every other point as it was instead of the command
/// refusing the 19 points (#14444 review) or truncating the anchor.
#[test]
fn curves_properties_edit_of_an_imported_19_point_red_curve_keeps_its_points() {
    let hundredths = vec![[0.0, 0.0], [43.35, 33.2], [128.0, 128.0], [255.0, 255.0]];
    for (name, points) in [("19 points", nineteen_points()), ("hundredths of a level", hundredths)] {
        let (mut s, id, imported) = imported_curves(json!({"red": points}));
        // The last point of the Red curve dragged down to 250.
        let (_, after) = commit_curves(&mut s, id, &imported, |p| *p["red"].as_array_mut().unwrap().last_mut().unwrap() = json!([255, 250]));
        let (Adjustment::Curves { per_channel: file, .. }, Adjustment::Curves { per_channel, .. }) = (&imported, &after) else { panic!("{after:?}") };
        let (red, file_red) = (&per_channel[0], &file[0]);
        assert_eq!(red.len(), file_red.len(), "{name}: the Red curve keeps all its points");
        assert_eq!(red[..red.len() - 1], file_red[..file_red.len() - 1], "{name}: the points not moved are exactly the file's");
        assert!(red.last().unwrap().output < file_red.last().unwrap().output, "{name}: the moved point went down");
    }
}

#[track_caller]
fn assert_black_white_preset(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) {
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").accesskit_node().value().as_deref(), Some(name));
}

#[test]
fn black_white_presets_apply_through_properties_and_undo() {
    let mut h = app_harness("blackWhite", "rgb", 8);
    let (id, _) = layer(&h);
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "tint": true, "tintColor": "#336699"})).unwrap();
    h.run_steps(4);
    let (_, before) = layer(&h);
    let Adjustment::BlackWhite { weights: original, tint: original_tint } = &before else { panic!("{before:?}") };
    let history = history_len(&h);
    let pixel = h.state_mut().run("document.pixel", json!({"x": 10, "y": 10})).unwrap();
    assert_black_white_preset(&h, "Default");

    h.get_by_role_and_label(Role::ComboBox, "Preset").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Darker").click();
    h.run_steps(4);
    assert_black_white_preset(&h, "Darker");
    let (_, after) = layer(&h);
    let Adjustment::BlackWhite { weights, tint } = &after else { panic!("{after:?}") };
    assert!(weights.iter().zip(original).all(|(weight, original)| weight < original));
    assert_eq!(tint, original_tint);
    assert_ne!(h.state_mut().run("document.pixel", json!({"x": 10, "y": 10})).unwrap(), pixel);
    assert_eq!(history_len(&h), history + 1);
    assert!(h.state().live_adjust.is_none());

    let ctx = h.ctx.clone();
    let picker = open_picker(&mut h, "Tint Color");
    show_in_picker(&mut h, picker, "#ad632a");
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, picker);
    h.run_steps(4);
    assert_black_white_preset(&h, "Darker");
    assert_eq!(layer(&h).1, after);
    assert_eq!(history_len(&h), history + 1);

    let picker = open_picker(&mut h, "Tint Color");
    show_in_picker(&mut h, picker, "#ad632a");
    crate::dialogs::confirm(h.state_mut(), &ctx, picker).expect("OK is enabled");
    h.run_steps(4);
    assert_black_white_preset(&h, "Custom");
    assert_eq!(history_len(&h), history + 1, "the tint pick merges with the preset pick");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(layer(&h).1, before, "one Undo restores both the preset and the tint");
    assert_black_white_preset(&h, "Default");
}

#[test]
fn black_white_presets_distinguish_manual_edits_from_named_choices() {
    let mut h = app_harness("blackWhite", "rgb", 8);
    // Opening the dropdown on Custom reveals the last row, so leave room for Default too.
    h.set_size(vec2(1200.0, 1350.0));
    let (id, defaults) = layer(&h);
    let Adjustment::BlackWhite { weights, .. } = &defaults else { panic!("{defaults:?}") };
    let red = weights[0];
    let type_default = |h: &mut Harness<'_, Box<PhotocraftApp>>| {
        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "reds": red + 7.0})).unwrap();
        h.run_steps(4);
        assert_black_white_preset(h, "Custom");
        h.get_by_role_and_label(Role::SpinButton, "Reds").click();
        h.run_steps(1);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(red.to_string()));
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        assert_eq!(layer(h).1, defaults);
        assert_black_white_preset(h, "Custom");
    };

    type_default(&mut h);

    h.state_mut().run("layer.newAdjustmentLayer.blackWhite", json!({})).unwrap();
    h.run_steps(4);
    assert_black_white_preset(&h, "Default");
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    // Layer selection can keep the mask targeted. Return to the adjustment's controls.
    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.run_steps(4);
    assert_black_white_preset(&h, "Custom");

    let history = history_len(&h);
    h.get_by_role_and_label(Role::ComboBox, "Preset").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Default").click();
    h.run_steps(4);
    assert_black_white_preset(&h, "Default");
    assert_eq!(layer(&h).1, defaults);
    assert_eq!(history_len(&h), history);

    type_default(&mut h);
    h.get_by_role_and_label(Role::Button, "Reset to defaults").scroll_to_me();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Reset to defaults").click();
    h.run_steps(4);
    assert_black_white_preset(&h, "Default");
    assert_eq!(layer(&h).1, defaults);
}

/// #21931 review: a Levels layer replaced by a Curves adjustment while its Gamma handle is dragged (automation's
/// `layer.replaceAdjustment` keeps the layer and the preview) shows the Curves editor with its controls, not the
/// Levels value the drag proposed, which the Curves editor can't show.
#[test]
fn an_adjustment_replaced_during_a_levels_drag_shows_the_new_kinds_editor() {
    let mut h = app_harness("levels", "rgb", 8);
    let (id, _) = layer(&h);
    let r = h.query_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().as_deref() == Some("Input Levels, Gamma")).unwrap().rect();
    h.hover_at(r.center());
    h.run_steps(1);
    h.drag_at(r.center());
    h.run_steps(1);
    h.hover_at(r.center() + vec2(10.0, 0.0));
    h.run_steps(1);
    assert!(h.state().live_adjust.is_some(), "the drag previews");
    h.state_mut().run("layer.replaceAdjustment", json!({"layer": id.0, "kind": "curves"})).unwrap();
    h.hover_at(r.center() + vec2(20.0, 0.0));
    h.run_steps(2);
    assert!(matches!(layer(&h).1, Adjustment::Curves { .. }), "the layer is a Curves adjustment now");
    assert!(h.query_by_label("Draw to modify the curve").is_some(), "the Curves editor shows its controls");
    h.drop_at(r.center() + vec2(20.0, 0.0));
    h.run_steps(3);
}

/// #21931: the Levels Gamma handle in the Properties panel follows a drag. Its values are finer than the layer stores
/// (0.89 is kept as 0.8899999856948853), so the preview read back from the layer differed from what the editor had set,
/// and the editor ended the drag after its first step: the layer kept gamma 1.
#[test]
fn the_levels_gamma_handle_in_properties_follows_a_drag() {
    let mut h = app_harness("levels", "rgb", 8);
    let handle = h.query_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().as_deref() == Some("Input Levels, Gamma"));
    let from = handle.expect("the Gamma handle").rect().center();
    let steps = history_len(&h);
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    for i in 1..=3 {
        h.hover_at(from + vec2(10.0 * i as f32, 0.0));
        h.run_steps(1);
        assert!(h.state().live_adjust.is_some(), "the drag is still previewing after step {i}");
    }
    h.drop_at(from + vec2(30.0, 0.0));
    h.run_steps(3);
    let Adjustment::Levels { master, .. } = layer(&h).1 else { panic!("a Levels layer") };
    assert!(master.gamma < 0.85, "the drag's whole distance reached the layer: {master:?}");
    assert_eq!(history_len(&h), steps + 1, "one history step");
    assert!(h.state().live_adjust.is_none(), "the preview ended with the gesture");
}

/// #25677: Invert has no editable fields, but Properties shows its note and retains shared actions.
#[test]
fn invert_properties_shows_note_and_keeps_header_and_bottom_actions() {
    let mut h = app_harness("invert", "rgb", 8);
    assert!(label_rect(&h, "Invert").is_some(), "Invert adjustment header remains visible");
    assert_eq!(h.query_all_by_role(Role::Tab).filter(|tab| tab.accesskit_node().label().as_deref() == Some("Adjustment")).count(), 1);
    assert_eq!(h.query_all_by_role(Role::Tab).filter(|tab| tab.accesskit_node().label().as_deref() == Some("Mask")).count(), 1);
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 1, "exactly one translated body note is visible");
    for action in ["Clip to layer below", "View previous state", "Reset to defaults", "Layer visibility", "Delete layer"] {
        assert!(h.query_all_by_label(action).next().is_some(), "shared bottom action {action} remains available");
    }
    h.query_all_by_role(Role::Tab).find(|tab| tab.accesskit_node().label().as_deref() == Some("Mask")).unwrap().click();
    h.run_steps(2);
    assert!(h.query_all_by_label("Density").next().is_some(), "Mask tab shows the existing pixel-mask page");
    assert!(h.query_all_by_label("Feather").next().is_some(), "Mask tab retains the existing feather control");
    h.query_all_by_role(Role::Tab).find(|tab| tab.accesskit_node().label().as_deref() == Some("Adjustment")).unwrap().click();
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 1, "Adjustment tab returns to the note");
}

/// The screen x of input `level` (0..=255) on the Curves graph, from its end points' nodes.
fn curve_x(h: &Harness<'_, Box<PhotocraftApp>>, points: &[[f32; 2]], level: f32) -> f32 {
    let n = points.len();
    let first = h.get_by_label(&format!("Point 1 of {n}")).rect().center();
    let last = h.get_by_label(&format!("Point {n} of {n}")).rect().center();
    let (a, b) = (points[0][0], points[n - 1][0]);
    first.x + (level - a) / (b - a) * (last.x - first.x)
}

/// The master curve of the Curves layer, in levels.
fn master_points(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<[f32; 2]> {
    match layer(h).1 {
        Adjustment::Curves { master, .. } => master.iter().map(|p| [(p.input * 255.0).round(), (p.output * 255.0).round()]).collect(),
        other => panic!("{other:?}"),
    }
}

const BLACK_SLIDER: &str = "Input levels, Black input";
const WHITE_SLIDER: &str = "Input levels, White input";

/// #14384 in the Properties panel: the black and white input sliders under a Curves layer's graph move the end points'
/// inputs and keep their outputs, an end point keeps 4 levels from its neighbour, and a drag adds one history step.
#[test]
fn properties_curves_input_sliders_move_the_end_points() {
    let mut h = app_harness("curves", "rgb", 8);
    assert_eq!(master_points(&h), vec![[0.0, 0.0], [255.0, 255.0]]);
    let steps = history_len(&h);
    let black = h.get_by_label(BLACK_SLIDER).rect().center();
    let to = curve_x(&h, &[[0.0, 0.0], [255.0, 255.0]], 40.0);
    drag(&mut h, black, Pos2::new(to, black.y));
    assert_eq!(master_points(&h), vec![[40.0, 0.0], [255.0, 255.0]], "the black end's input moves, its output stays");
    assert_eq!(history_len(&h), steps + 1, "one history step");
    // The panel's scroll bar takes presses along its right edge, over the right half of the white thumb.
    let white = h.get_by_label(WHITE_SLIDER).rect();
    let from = Pos2::new(white.left() + 1.0, white.center().y);
    let to = curve_x(&h, &[[40.0, 0.0], [255.0, 255.0]], 0.0);
    drag(&mut h, from, Pos2::new(to, from.y));
    assert_eq!(master_points(&h), vec![[40.0, 0.0], [44.0, 255.0]], "the white end stops 4 levels past the black one");
    assert_eq!(history_len(&h), steps + 1, "edits of one layer in a row share a step");
}

/// #10110: in the Properties panel the Curves graph takes the panel's width and the height left above the controls
/// under it, so it isn't square, and the controls under it stay in view. Its points still map levels on each axis.
#[test]
fn properties_curves_graph_fills_the_panel() {
    let mut h = whole_app_harness("curves");
    let black = h.get_by_label("Point 1 of 2").rect().center();
    let white = h.get_by_label("Point 2 of 2").rect().center();
    let (wide, tall) = (white.x - black.x, black.y - white.y);
    assert!((wide - tall).abs() > 20.0, "not a square: {wide} × {tall}");
    let reset = h.get_by_label("Reset to defaults").rect();
    let layers = h.query_all_by_role(Role::Tab).find(|tab| tab.accesskit_node().label().as_deref() == Some("Layers")).expect("the Layers tab").rect();
    assert!(layers.top() > white.y, "the Layers group is under Properties: {layers:?}");
    assert!(reset.bottom() <= layers.top(), "the controls under the editor stay in view: {reset:?}, {layers:?}");
    let input = h.get_by_label(BLACK_SLIDER).rect().center();
    assert!((input.x - black.x).abs() < 0.5, "the black slider sits under the black end point");
    // A click at the levels (64, 192) of this graph adds a point there.
    let at = Pos2::new(black.x + wide * 64.0 / 255.0, black.y - tall * 192.0 / 255.0);
    click(&mut h, at);
    assert_eq!(master_points(&h), vec![[0.0, 0.0], [64.0, 192.0], [255.0, 255.0]]);
}

/// #14383 in the Properties panel: Alt on the drag of the black input slider shows the clipping display on the canvas,
/// and the display ends when Alt or the mouse is released.
#[test]
fn properties_curves_alt_drag_shows_clipping_until_alt_or_the_mouse_ends() {
    use craft::imaging::ui::adjust::LevelsClip;
    let mut h = whole_app_harness("curves");
    let clipping = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().adjust_session.as_ref().and_then(|r| r.clipping);
    let black = h.get_by_label(BLACK_SLIDER).rect().center();
    // As a pointer reports it: the button event carries the modifiers held.
    let button =
        |pos: Pos2, pressed: bool, modifiers: egui::Modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    let hold = |h: &mut Harness<'_, Box<PhotocraftApp>>, modifiers: egui::Modifiers| h.event(egui::Event::ModifiersChanged(modifiers));
    hold(&mut h, egui::Modifiers::ALT);
    h.hover_at(black);
    h.run_steps(1);
    h.event(button(black, true, egui::Modifiers::ALT));
    h.run_steps(1);
    h.hover_at(black + vec2(12.0, 0.0));
    h.run_steps(3);
    assert_eq!(clipping(&h), Some(LevelsClip::Shadows), "Alt-drag of the black slider");
    assert!(h.state().levels_clipping.is_some(), "the canvas draws the display");
    hold(&mut h, egui::Modifiers::NONE);
    h.hover_at(black + vec2(14.0, 0.0));
    h.run_steps(3);
    assert_eq!(clipping(&h), None, "Alt released");
    hold(&mut h, egui::Modifiers::ALT);
    h.hover_at(black + vec2(16.0, 0.0));
    h.run_steps(3);
    assert_eq!(clipping(&h), Some(LevelsClip::Shadows), "Alt again during the drag");
    h.event(button(black + vec2(16.0, 0.0), false, egui::Modifiers::ALT));
    h.run_steps(3);
    assert_eq!(clipping(&h), None, "mouse released");
    hold(&mut h, egui::Modifiers::NONE);
    h.run_steps(2);
    assert!(h.state().levels_clipping.is_none(), "the display's cache goes once nothing asks for it");
}

/// Alt (Option) held on the press of an input slider shows the clipping display at once, before the pointer moves,
/// and keeps it while the button stays down; the release ends it. An Alt-click on a triangle shows what it clips.
#[test]
fn properties_curves_alt_press_on_a_slider_shows_clipping_before_it_moves() {
    use craft::imaging::ui::adjust::LevelsClip;
    let mut h = whole_app_harness("curves");
    let clipping = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().adjust_session.as_ref().and_then(|r| r.clipping);
    let button =
        |pos: Pos2, pressed: bool, modifiers: egui::Modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    for (name, end) in [(BLACK_SLIDER, LevelsClip::Shadows), (WHITE_SLIDER, LevelsClip::Highlights)] {
        let at = h.get_by_label(name).rect().center();
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
        h.hover_at(at);
        h.run_steps(1);
        h.event(button(at, true, egui::Modifiers::ALT));
        h.run_steps(3);
        assert_eq!(clipping(&h), Some(end), "Alt-press of the {name}, the pointer still");
        assert!(h.state().levels_clipping.is_some(), "the canvas draws the display for the {name}");
        h.event(button(at, false, egui::Modifiers::ALT));
        h.run_steps(3);
        assert_eq!(clipping(&h), None, "the {name} released");
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(2);
    }
    assert_eq!(master_points(&h), vec![[0.0, 0.0], [255.0, 255.0]], "a press that does not move changes nothing");
}

/// The Show Clipping check box shows the display on the press of an end without Alt; unchecked, the press shows
/// nothing.
#[test]
fn properties_curves_show_clipping_shows_the_display_without_alt() {
    use craft::imaging::ui::adjust::LevelsClip;
    let mut h = whole_app_harness("curves");
    let clipping = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().adjust_session.as_ref().and_then(|r| r.clipping);
    let press = |h: &mut Harness<'_, Box<PhotocraftApp>>, at: Pos2, pressed: bool| {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(3);
    };
    let white = h.get_by_label(WHITE_SLIDER).rect().center();
    h.hover_at(white);
    h.run_steps(1);
    press(&mut h, white, true);
    assert_eq!(clipping(&h), None, "no Alt, Show Clipping off");
    press(&mut h, white, false);
    let check = label_rect(&h, "Show Clipping").expect("the Show Clipping check box shows").center();
    click(&mut h, check);
    let white = h.get_by_label(WHITE_SLIDER).rect().center();
    h.hover_at(white);
    h.run_steps(1);
    press(&mut h, white, true);
    assert_eq!(clipping(&h), Some(LevelsClip::Highlights), "Show Clipping on: the white slider's press");
    assert!(h.state().levels_clipping.is_some(), "the canvas draws the display");
    press(&mut h, white, false);
    assert_eq!(clipping(&h), None, "released");
}

/// Photoshop's Alt+2 to Alt+5 pick the Channel select's entry of a Levels or Curves layer in Properties: the
/// composite, Red, Green and Blue; Alt+6, past an RGB document's list, changes nothing. The key matches by its position,
/// so the character Option types with it on a Mac (£ for Option+3) doesn't matter; they work with the panel docked and
/// floating. While the Input field has the keys, Alt+3 stays with its text. The select shows each key.
#[test]
fn properties_alt_digits_pick_the_channel() {
    use egui::{Key, Modifiers};
    for kind in ["curves", "levels"] {
        let mut h = whole_app_harness(kind);
        let channel = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().adjust_session.as_ref().map(|r| r.channel);
        let alt_digit = |h: &mut Harness<'_, Box<PhotocraftApp>>, key: Key, typed: &str| {
            h.event(egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::ALT });
            h.event(egui::Event::Text(typed.into()));
            h.event(egui::Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: Modifiers::ALT });
            h.run_steps(3);
        };
        assert_eq!(channel(&h), Some(0), "{kind}: the composite to begin with");
        let shown = |h: &Harness<'_, Box<PhotocraftApp>>| h.get_by_role_and_label(Role::ComboBox, "Channel").accesskit_node().value();
        let keys =
            [(Key::Num3, "£", 1, "Red"), (Key::Num4, "¢", 2, "Green"), (Key::Num5, "∞", 3, "Blue"), (Key::Num6, "§", 3, "Blue"), (Key::Num2, "™", 0, "RGB")];
        for (key, typed, want, name) in keys {
            alt_digit(&mut h, key, typed);
            assert_eq!(channel(&h), Some(want), "{kind}: Alt+{key:?}");
            // An idle panel replays its last run: the select shows the entry only once the key has run its body again.
            assert_eq!(shown(&h).as_deref(), Some(name), "{kind}: Alt+{key:?} shows in the Channel select");
        }
        let ctx = h.ctx.clone();
        let shown: Vec<String> = super::channel_keys::commands()
            .iter()
            .take(4)
            .map(|command| craft::ui::runtime::commands::chord(&ctx, command).map(|chord| chord.display(craft::host::target::Os::Linux)).unwrap_or_default())
            .collect();
        assert_eq!(shown, ["Alt+2", "Alt+3", "Alt+4", "Alt+5"], "{kind}: the keys the select shows");
        // Properties floating in a window of its own takes the keys too.
        crate::panel_docking::apply(
            h.state_mut(),
            vec![Action::float("properties".to_owned(), Rect::from_min_size(Pos2::new(400.0, 200.0), vec2(320.0, 560.0)))],
        )
        .unwrap();
        h.run_steps(4);
        alt_digit(&mut h, Key::Num4, "¢");
        assert_eq!(channel(&h), Some(2), "{kind}: Alt+4 with Properties floating");
    }
    // A text field with the keys keeps Alt+3: the Curves Input field.
    let mut h = whole_app_harness("curves");
    let white = h.get_by_label(WHITE_SLIDER).rect().center();
    click(&mut h, white);
    let input = h.get_by_label("Input").rect().center();
    click(&mut h, input);
    h.run_steps(2);
    h.event(egui::Event::Key { key: Key::Num3, physical_key: Some(Key::Num3), pressed: true, repeat: false, modifiers: Modifiers::ALT });
    h.event(egui::Event::Text("£".into()));
    h.run_steps(3);
    assert_eq!(h.state().adjust_session.as_ref().map(|r| r.channel), Some(0), "typing in Input: the channel stays");
}

/// Alt+3 leaves the channel alone while Properties shows no Levels or Curves controls: on the layer's mask page, and
/// with the panels hidden.
#[test]
fn properties_alt_digits_leave_a_hidden_editor_alone() {
    use egui::{Key, Modifiers};
    let alt_3 = |h: &mut Harness<'_, Box<PhotocraftApp>>| {
        h.key_press_modifiers(Modifiers::ALT, Key::Num3);
        h.run_steps(3);
        h.state().adjust_session.as_ref().map(|r| r.channel)
    };
    let channel_select = |h: &Harness<'_, Box<PhotocraftApp>>| h.query_by_role_and_label(Role::ComboBox, "Channel").is_some();

    let mut h = whole_app_harness("curves");
    let id = layer(&h).0;
    if h.state().session.active().unwrap().doc.layer(id).unwrap().mask.is_none() {
        h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    h.state_mut().ui.mask_target = true;
    h.state_mut().ui.properties_layer = None;
    h.run_steps(4);
    assert!(!channel_select(&h), "Properties shows the mask");
    assert_eq!(alt_3(&mut h), Some(0), "on the mask page");

    let mut h = whole_app_harness("curves");
    h.key_press(Key::Tab);
    h.run_steps(6);
    assert!(!channel_select(&h), "Tab hides the panels");
    assert_eq!(alt_3(&mut h), Some(0), "with the panels hidden");
    h.key_press(Key::Tab);
    h.run_steps(6);
    assert!(channel_select(&h), "Tab shows them again");
    assert_eq!(alt_3(&mut h), Some(1), "with the panels back");
}
