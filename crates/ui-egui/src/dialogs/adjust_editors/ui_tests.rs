//! Tests for the adjustment editors (issue #12: "add an adjustment layer to a new document, edit
//! it, crash"). Most run the whole app (eframe harness, CPU canvas) with an adjustment layer on a
//! new document, edited through the Properties panel with real pointer and key input; the checks
//! that run per kind and document setting use a bare engine session, without the app. The editors'
//! own gestures are the framework's tests; these cover what the app wires around them.

use craft::behavior::dock::Action;
use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::Srgba;
use egui::accesskit::{Role, Toggled};
use egui::{Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;

#[path = "black_white_layer_history_merge_tests.rs"]
mod black_white_layer_history_merge_tests;
#[path = "../color_balance_layer_reset_tests.rs"]
mod color_balance_layer_reset_tests;
#[path = "history_merge_tests.rs"]
mod history_merge_tests;
#[path = "../../panels/invert_layer_properties_text_tests.rs"]
mod invert_layer_properties_text_tests;
#[path = "levels_auto_history_tests.rs"]
mod levels_auto_history_tests;
#[path = "photo_filter_layer_history_merge_tests.rs"]
mod photo_filter_layer_history_merge_tests;
#[path = "vibrance_use_legacy_ui_tests.rs"]
mod vibrance_use_legacy_ui_tests;
#[path = "vibrance_white_balance_ui_tests.rs"]
mod vibrance_white_balance_ui_tests;

/// Whether the engine refuses the adjustment layer `kind` in a document of `mode` (the spelling `file.new` takes).
fn refused_layer(mode: &str, depth: u32, kind: &str) -> bool {
    matches!((mode, kind), ("gray", "photoFilter" | "colorBalance" | "channelMixer") | ("lab", "channelMixer") | ("cmyk" | "lab", "exposure"))
        || (kind == "invert" && mode == "rgb" && depth == 32)
}

const ALL_KINDS: [&str; 16] = [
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
];

/// Kinds whose Properties editor has a slider; `every_adjustment_control_family_edits_through_properties` drags the first one.
const SLIDER_KINDS: [&str; 11] = [
    "brightnessContrast",
    "exposure",
    "vibrance",
    "hueSaturation",
    "colorBalance",
    "blackWhite",
    "photoFilter",
    "channelMixer",
    "posterize",
    "threshold",
    "selectiveColor",
];

fn app_harness(kind: &str, mode: &str, depth: u32) -> Harness<'static, Box<PhotocraftApp>> {
    app_harness_with(kind, mode, depth, 1.0 / 60.0, crate::Services::default())
}

/// [`app_harness`] with the app's `services` (a file source the test scripts).
fn app_harness_with(kind: &str, mode: &str, depth: u32, step_dt: f32, services: crate::Services) -> Harness<'static, Box<PhotocraftApp>> {
    let (kind, mode) = (kind.to_string(), mode.to_string());
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).with_step_dt(step_dt).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.edit_prefs(|p| p.general.automatically_check_updates = false);
        s.execute("file.new", json!({"width": 96, "height": 64, "mode": mode, "depth": depth})).unwrap();
        // Two tones so histograms (and Levels' Auto) have something to work with.
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 48, "height": 64})).unwrap();
        s.execute("edit.fill", json!({"color": "#6a3020"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, services);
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

fn layer(h: &Harness<'_, Box<PhotocraftApp>>) -> (LayerId, Adjustment) {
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

fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, at: Pos2) {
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

/// Issue #12 / #15940: every adjustment kind opens in the Properties panel on an `rgb@8` document.
/// The 11 `SLIDER_KINDS` and `gradientMap` (Reverse) take a real pointer gesture, checked for a layer
/// change, one history step and the end of the preview. The other kinds are only checked for what
/// their editor shows: `levels` (Set White Point), `curves` (`Input`/`Output`), `colorLookup`
/// (`3D LUT File`) and `invert` (its no-options note, adjustment header and actions). Other modes and depths do not boot the app:
/// see `every_adjustment_layer_converts_and_composites_in_every_document_setting`.
#[test]
fn every_adjustment_control_family_edits_through_properties() {
    let mut h = app_harness(ALL_KINDS[0], "rgb", 8);
    for (i, kind) in ALL_KINDS.into_iter().enumerate() {
        if i > 0 {
            let (previous, _) = layer(&h);
            h.state_mut().run("layer.delete", json!({"layer": previous.0})).unwrap();
            h.state_mut().run(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
            h.run_steps(2);
        }
        assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2, "{kind}: background and adjustment");
        let (_, before) = layer(&h);
        let steps = history_len(&h);
        if SLIDER_KINDS.contains(&kind) {
            let r = sliders(&h).first().copied().unwrap_or_else(|| panic!("{kind}: slider in Properties editor"));
            drag(&mut h, r.center() - vec2(r.width() * 0.2, 0.0), r.center() + vec2(r.width() * 0.2, 0.0));
        } else if kind == "gradientMap" {
            let r = label_rect(&h, "Reverse").expect("Reverse button");
            click(&mut h, r.center());
        } else if kind == "levels" {
            assert!(h.query_all_by_label("Set White Point").next().is_some(), "Levels editor in Properties");
        } else if kind == "invert" {
            assert!(label_rect(&h, "No options for Invert").is_some(), "Invert's translated note is in Properties");
        } else if kind == "curves" {
            assert!(label_rect(&h, "Input").is_some() && label_rect(&h, "Output").is_some(), "Curves point controls in Properties");
        } else if kind == "colorLookup" {
            assert!(h.query_all_by_role(Role::ComboBox).any(|node| node.accesskit_node().label().as_deref() == Some("3D LUT File")), "Color Lookup LUT picker");
        }
        h.run_steps(4);
        let (_, after) = layer(&h);
        assert!(h.state().live_adjust.is_none(), "{kind}: preview ended with the gesture");
        if SLIDER_KINDS.contains(&kind) || kind == "gradientMap" {
            assert_ne!(after, before, "{kind}: the edit reached the layer");
            assert_eq!(history_len(&h), steps + 1, "{kind}: one history step");
        }
    }
}

/// #8047: the framework Channel Mixer editor has red, green and blue outputs only, so a CMYK
/// document's mixer (cyan, magenta, yellow and black outputs) is not opened in it. The Properties
/// panel says why and edits nothing, the Image › Adjustments dialog refuses with the same reason,
/// and the layer keeps its ink rows. RGB mixers still open.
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

    // An RGB document's mixer still opens in the dialog.
    let mut h = app_harness("channelMixer", "rgb", 8);
    assert!(crate::adjust_dialog::open(h.state_mut(), "image.adjustments.channelMixer").is_ok(), "RGB mixers open");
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

/// #19660: consecutive Properties edits of a Vibrance layer make one history state, one Undo
/// returns to the values before them, and Reset is a state of its own, "Reset Vibrance", after
/// which the next edit starts a new "Modify Color and vibrance Layer" state.
#[test]
fn vibrance_properties_edits_merge_and_reset_is_its_own_state() {
    let mut h = app_harness("vibrance", "rgb", 8);
    let vib = |h: &Harness<'_, Box<PhotocraftApp>>| match layer(h).1 {
        Adjustment::Vibrance { vibrance, saturation, .. } => (vibrance, saturation),
        other => panic!("{other:?}"),
    };
    let start = vib(&h);
    let track = *sliders(&h).get(2).expect("the Vibrance slider, below Temperature and Tint");
    let at = |f: f32| Pos2::new(track.left() + track.width() * f, track.center().y);
    let entries = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().session.active().unwrap().history.entries();
    let before = history_len(&h);
    click(&mut h, at(0.25));
    let first = vib(&h);
    click(&mut h, at(0.75));
    assert!(first != start && vib(&h) != first, "both clicks edit the layer");
    assert_eq!(history_len(&h), before + 1, "two edits in a row: one history state");
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!(vib(&h), start, "one Undo returns to the values before them");

    click(&mut h, at(0.75));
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

/// #19660: a change of the active layer ends a run of Vibrance edits, so an edit after showing
/// another layer and coming back starts a new state, and one Undo keeps the edit before it.
#[test]
fn vibrance_edit_after_another_layer_was_active_starts_a_new_state() {
    let mut h = app_harness("vibrance", "rgb", 8);
    let (id, _) = layer(&h);
    let track = *sliders(&h).first().expect("the Vibrance slider");
    let at = |f: f32| Pos2::new(track.left() + track.width() * f, track.center().y);
    let before = history_len(&h);
    click(&mut h, at(0.25));
    let first = layer(&h).1;
    let bg = h.state().session.active().unwrap().doc.layers[0].id;
    h.state_mut().session.select_layer(bg).unwrap();
    h.run_steps(4);
    h.state_mut().session.select_layer(id).unwrap();
    h.run_steps(4);
    assert_eq!(history_len(&h), before + 1, "selecting layers records no state");
    click(&mut h, at(0.75));
    assert_ne!(layer(&h).1, first, "the second click edits the layer");
    assert_eq!(history_len(&h), before + 2, "the edit after the layer change is a state of its own");
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!(layer(&h).1, first, "one Undo keeps the edit before the layer change");
}

/// UI-217-15 (#3110, #3116): the Properties panel of a Curves or Levels layer has the Set
/// Black/Neutral Gray/White Point eyedroppers. With Set White Point armed, a click on the image
/// makes that pixel white as one history step (sampled below the layer), the picker stays armed for
/// another click, and Esc disarms it.
#[test]
fn properties_white_point_eyedropper_edits_the_layer() {
    for kind in ["curves", "levels"] {
        let mut h = app_harness(kind, "rgb", 8);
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

/// #9269: Black & White's Auto button sets the layer's weights from the image under it, as one
/// history step.
#[test]
fn black_white_auto_button_sets_the_weights() {
    let mut h = app_harness("blackWhite", "rgb", 8);
    // A red and a blue the default mix turns into the same grey, under the adjustment layer.
    h.state_mut()
        .session
        .edit("setup", |doc, _| {
            let b = doc.bounds();
            let bg = doc.layers.first_mut().and_then(|l| l.surface_mut()).unwrap();
            let fmt = bg.format();
            let mut data = Vec::new();
            for _ in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    let c = if x < b.x1 / 2 { [0.776, 0.2, 0.2, 1.0] } else { [0.29, 0.29, 1.0, 1.0] };
                    data.extend(photocraft_raster::from_rgba(&fmt, c));
                }
            }
            bg.write_region(b, &data);
            Ok(())
        })
        .unwrap();
    h.run_steps(2);
    let (_, before) = layer(&h);
    let steps = history_len(&h);
    let auto = h.query_all_by_label("Auto").last().map(|n| n.rect().center()).expect("an Auto button");
    click(&mut h, auto);
    let (_, after) = layer(&h);
    let Adjustment::BlackWhite { weights, .. } = &after else { panic!("{after:?}") };
    let id = layer(&h).0;
    let expected = h.state_mut().run("image.adjustments.blackWhite.auto", json!({"layer": id.0})).unwrap();
    let want: Vec<f32> = photocraft_engine::adjust_params::HUE_RANGES.iter().map(|k| expected[*k].as_f64().unwrap() as f32).collect();
    assert_eq!(weights.to_vec(), want);
    assert_ne!(after, before, "the red and blue are told apart");
    assert_eq!(history_len(&h), steps + 1);
}

/// The Curves Preset menu (#9221): the dropdown named Preset, if the editor shows one.
fn preset_shown(h: &Harness<'_, Box<PhotocraftApp>>) -> Option<String> {
    h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Preset")).map(|n| n.value().unwrap_or_default())
}

/// Opens the Preset menu and picks the entry `label`.
fn pick_preset(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str) {
    h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Preset")).expect("the Preset menu").click();
    h.run_steps(4);
    h.get_all_by_label(label).rfind(|n| n.accesskit_node().role() != Role::ComboBox).unwrap_or_else(|| panic!("a {label} entry")).click();
    h.run_steps(4);
}

fn points(curve: &[photocraft_doc::adjust::CurvePoint]) -> Vec<[f32; 2]> {
    curve.iter().map(|p| [(p.input * 255.0 * 100.0).round() / 100.0, (p.output * 255.0 * 100.0).round() / 100.0]).collect()
}

/// #9221: the Preset menu loads a preset's curves into the layer as one history step, names it,
/// and reads Custom once the curve is edited by hand.
#[test]
fn curves_preset_menu_loads_a_preset_and_reads_custom_after_an_edit() {
    let mut h = app_harness("curves", "rgb", 8);
    assert_eq!(preset_shown(&h).as_deref(), Some("Default"), "a new Curves layer is at Default");
    let steps = history_len(&h);
    pick_preset(&mut h, "Strong Contrast");
    let (id, adjustment) = layer(&h);
    match adjustment {
        Adjustment::Curves { master, per_channel, pencil, .. } => {
            assert_eq!(points(&master), [[0.0, 0.0], [72.0, 45.0], [144.0, 142.0], [160.0, 167.0], [192.0, 208.0], [255.0, 255.0]]);
            assert!(per_channel.iter().all(|c| c.is_empty() || points(c) == [[0.0, 0.0], [255.0, 255.0]]), "a tone preset leaves the channels straight");
            assert!(!pencil);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(history_len(&h), steps + 1, "one history step");
    assert_eq!(preset_shown(&h).as_deref(), Some("Strong Contrast"), "the menu shows the preset");
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "points": [[0, 0], [64, 30], [192, 220], [255, 255]]})).unwrap();
    h.run_steps(4);
    assert_eq!(preset_shown(&h).as_deref(), Some("Custom"), "an edited curve is Custom");
    pick_preset(&mut h, "Cross Process");
    match layer(&h).1 {
        Adjustment::Curves { master, per_channel, .. } => {
            assert_eq!(points(&master), [[0.0, 0.0], [255.0, 255.0]], "a colour preset leaves the composite straight");
            assert_eq!(points(&per_channel[1])[1], [32.0, 9.0], "and sets each channel's curve");
        }
        other => panic!("{other:?}"),
    }
}

/// #9221: the presets are RGB curves, so a CMYK or Lab Curves layer has no Preset menu; an RGB or a
/// grayscale one does, and a grayscale one offers only the tone presets.
#[test]
fn curves_preset_menu_only_in_rgb_and_grayscale() {
    for (mode, shown) in [("rgb", true), ("grayscale", true), ("cmyk", false), ("lab", false)] {
        let mut h = app_harness("curves", mode, 8);
        assert!(h.query_all_by_role(Role::ComboBox).next().is_some(), "{mode}: the Curves editor is drawn");
        assert_eq!(preset_shown(&h).is_some(), shown, "{mode}: the Preset menu");
        if mode == "grayscale" {
            h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Preset")).unwrap().click();
            h.run_steps(4);
            assert!(h.query_by_label("Darker").is_some() && h.query_by_label("Cross Process").is_none(), "{mode}: tone presets only");
        }
    }
}

/// #9221: a preset goes through the engine into the layer and the editor, reading the layer back,
/// still names it (the engine keeps the points to 0.01), in RGB and in a grayscale document.
#[test]
fn curves_presets_keep_their_names_through_the_engine() {
    for (mode, gray) in [("rgb", false), ("grayscale", true)] {
        let mut h = app_harness("curves", mode, 8);
        let presets: Vec<&crate::curves_presets::CurvesPreset> = crate::curves_presets::available(gray).collect();
        for preset in presets.iter().skip(1).chain(presets.first()) {
            pick_preset(&mut h, preset.label);
            assert_eq!(preset_shown(&h).as_deref(), Some(preset.label), "{mode}: {}", preset.id);
        }
    }
}

/// CodeRabbit on #9234: after Darker over a grayscale layer that kept a bent Red curve, the picture is what Darker alone
/// makes of the same image (sampled where the image is not white, which no curve moves), and the layer's stored Red,
/// Green and Blue lines are straight again.
#[test]
fn a_preset_over_a_grayscale_layer_with_a_red_curve_leaves_the_stored_channels_straight() {
    let px = |h: &mut Harness<'_, Box<PhotocraftApp>>| h.state_mut().run("document.pixel", json!({"x": 10, "y": 10})).unwrap()[0].as_f64().unwrap();
    let mut alone = app_harness("curves", "rgb", 8);
    alone.state_mut().run("image.mode.grayscale", json!({})).unwrap();
    alone.run_steps(4);
    pick_preset(&mut alone, "Darker");
    let expected = px(&mut alone);
    let mut h = app_harness("curves", "rgb", 8);
    let id = layer(&h).0;
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "red": [[0, 0], [64, 230], [255, 255]]})).unwrap();
    let bent = |h: &Harness<'_, Box<PhotocraftApp>>| match layer(h).1 {
        Adjustment::Curves { per_channel, .. } => per_channel.iter().any(|c| c.len() > 2 || c.iter().any(|p| (p.input - p.output).abs() > 1e-4)),
        other => panic!("{other:?}"),
    };
    assert!(bent(&h), "the Red curve is bent before the mode change");
    h.state_mut().run("image.mode.grayscale", json!({})).unwrap();
    h.run_steps(4);
    pick_preset(&mut h, "Darker");
    assert_eq!(preset_shown(&h).as_deref(), Some("Darker"));
    assert!((px(&mut h) - expected).abs() < 1.0 / 255.0, "Darker alone renders {expected}, got {}", px(&mut h));
    assert!(!bent(&h), "no bent Red, Green or Blue line is left under the Gray curve: {:?}", layer(&h).1);
}

/// CodeRabbit on #9234: Properties records a preset pick as a History step of its own, which it
/// recognises by the preset label: two picks in a row (Darker, then Lighter) are two steps, so
/// Undo returns to Darker rather than skipping past it.
#[test]
fn two_curves_preset_picks_in_a_row_are_two_history_steps() {
    let mut h = app_harness("curves", "grayscale", 8);
    let steps = history_len(&h);
    pick_preset(&mut h, "Darker");
    pick_preset(&mut h, "Lighter");
    assert_eq!(preset_shown(&h).as_deref(), Some("Lighter"));
    assert_eq!(history_len(&h), steps + 2, "each pick is its own step");
    // Undo takes back the second pick only: Darker is what the layer holds and the menu shows.
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(preset_shown(&h).as_deref(), Some("Darker"), "Undo returns to Darker, not past it");
    match layer(&h).1 {
        Adjustment::Curves { master, .. } => assert!((master[1].output * 255.0 - 99.0).abs() < 0.01, "Darker's midpoint: {master:?}"),
        other => panic!("{other:?}"),
    }
}

/// CodeRabbit's second review on #9234: a grayscale layer that kept a bent Red curve shows the Gray curve alone, so
/// its Preset menu reads Custom (the layer does render the Red curve) and picking Default clears the hidden curve.
#[test]
fn default_over_a_grayscale_layer_with_a_hidden_red_curve_clears_it() {
    let mut h = app_harness("curves", "rgb", 8);
    let id = layer(&h).0;
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "red": [[0, 0], [64, 230], [255, 255]]})).unwrap();
    h.state_mut().run("image.mode.grayscale", json!({})).unwrap();
    h.run_steps(4);
    let bent = |h: &Harness<'_, Box<PhotocraftApp>>| match layer(h).1 {
        Adjustment::Curves { per_channel, .. } => per_channel.iter().any(|c| c.len() > 2 || c.iter().any(|p| (p.input - p.output).abs() > 1e-4)),
        other => panic!("{other:?}"),
    };
    assert!(bent(&h), "the Red curve survives the mode change");
    assert_eq!(preset_shown(&h).as_deref(), Some("Custom"), "the layer is not at Default while a Red curve renders");
    let steps = history_len(&h);
    pick_preset(&mut h, "Default");
    assert!(!bent(&h), "Default clears the hidden Red, Green and Blue curves: {:?}", layer(&h).1);
    assert_eq!(preset_shown(&h).as_deref(), Some("Default"));
    assert_eq!(history_len(&h), steps + 1, "one history step");
}

/// CodeRabbit on #9234: a Curves layer made in a Lab document keeps its Lab records through
/// Image › Mode › Grayscale. A preset chosen in its Properties panel turns it into the Gray curve
/// it shows and the image follows (the engine would read the stale `lightness` record instead).
#[test]
fn grayscale_curves_layer_with_lab_records_follows_a_preset() {
    use photocraft_doc::adjust::ToneSpace;
    let mut h = app_harness("curves", "lab", 8);
    h.state_mut().run("image.mode.grayscale", json!({})).unwrap();
    h.run_steps(4);
    assert!(matches!(layer(&h).1, Adjustment::Curves { space: ToneSpace::Lab, .. }), "{:?}", layer(&h).1);
    let gray = |h: &mut Harness<'_, Box<PhotocraftApp>>| h.state_mut().run("document.pixel", json!({"x": 10, "y": 10})).unwrap()[0].as_f64().unwrap();
    let before = gray(&mut h);
    assert_eq!(preset_shown(&h).as_deref(), Some("Default"), "the Preset menu, at Default");
    pick_preset(&mut h, "Darker");
    match layer(&h).1 {
        Adjustment::Curves { space, master, .. } => {
            assert_eq!(space, ToneSpace::Rgb, "the Gray curve's tone space");
            assert!((master[1].input * 255.0 - 128.0).abs() < 0.01 && (master[1].output * 255.0 - 99.0).abs() < 0.01, "Darker: {master:?}");
        }
        other => panic!("{other:?}"),
    }
    let after = gray(&mut h);
    assert!(after < before - 0.02, "Darker darkened the image: {before} -> {after}");
}

/// A Properties commit sends only the keys the user changed (#14444 review): editing the Red curve of a layer
/// that carries an imported composite curve (19 points, or hundredths of a level) leaves that composite curve
/// exactly as the file had it, instead of the command refusing it or truncating it. The commit settings come
/// from `session::commit_params`, the function the panel's commit uses, and go through `layer.setAdjustment`.
#[test]
fn curves_properties_edit_of_red_keeps_an_imported_master_exact() {
    use super::values::{self, ValueCx};
    let nineteen: Vec<[f64; 2]> = (0..19).map(|k| [k as f64 * 14.0, (k as f64 * 14.0 + 6.0).min(255.0)]).collect();
    let hundredths: Vec<[f64; 2]> = vec![[0.0, 0.0], [43.35, 33.2], [255.0, 255.0]];
    for (name, points) in [("19 points", nineteen), ("hundredths of a level", hundredths)] {
        let mut h = app_harness("curves", "rgb", 8);
        let (id, _) = layer(&h);
        let imported = photocraft_engine::adjust_params::from_params("curves", &json!({"points": points}), None, photocraft_color::ColorMode::Rgb).unwrap();
        let Adjustment::Curves { master: file_master, .. } = &imported else { panic!("{imported:?}") };
        let file_master = file_master.clone();
        h.state_mut()
            .session
            .edit("Import", |doc, _| {
                let l = doc.layer_mut(id).ok_or(photocraft_engine::EngineError::NoLayer(id))?;
                l.content = LayerContent::Adjustment(imported.clone());
                Ok(())
            })
            .unwrap();
        let steps = history_len(&h);
        // What the panel holds for the layer, and the same value with a new point on the Red curve.
        let committed_params = photocraft_engine::adjust_params::to_params(&layer(&h).1);
        let vcx = ValueCx::new(photocraft_doc::ColorMode::Rgb, committed_params.clone());
        let committed = values::from_params("curves", &committed_params, &vcx).unwrap();
        let mut edited_params = committed_params.clone();
        edited_params["red"] = json!([[0, 0], [128, 160], [255, 255]]);
        let edited = values::from_params("curves", &edited_params, &vcx).unwrap();
        let mut p = super::session::commit_params(&committed, &edited, &vcx).unwrap();
        assert!(p.get("points").is_none(), "{name}: the untouched composite curve is not sent: {p}");
        p["layer"] = json!(id.0);
        h.state_mut().run("layer.setAdjustment", p).unwrap();
        let (_, after) = layer(&h);
        let Adjustment::Curves { master, per_channel, .. } = &after else { panic!("{after:?}") };
        assert_eq!(per_channel[0].len(), 3, "{name}: the Red curve got its new point");
        assert_eq!(*master, file_master, "{name}: the composite curve is exactly the file's");
        assert_eq!(history_len(&h), steps + 1, "{name}: one history step");
    }
}

/// Moving a point of a curve that itself carries a file's 19 points, or an eyedropper's anchor at hundredths of a
/// level, is an edit the Properties panel makes: the commit keeps every other point as it was instead of the command
/// refusing the 19 points (#14444 review) or truncating the anchor.
#[test]
fn curves_properties_edit_of_an_imported_19_point_red_curve_keeps_its_points() {
    use super::values::{self, ValueCx};
    let nineteen: Vec<[f64; 2]> = (0..19).map(|k| [k as f64 * 14.0, (k as f64 * 14.0 + 6.0).min(255.0)]).collect();
    let hundredths: Vec<[f64; 2]> = vec![[0.0, 0.0], [43.35, 33.2], [128.0, 128.0], [255.0, 255.0]];
    for (name, points) in [("19 points", nineteen), ("hundredths of a level", hundredths)] {
        let mut h = app_harness("curves", "rgb", 8);
        let (id, _) = layer(&h);
        let imported = photocraft_engine::adjust_params::from_params("curves", &json!({"red": points}), None, photocraft_color::ColorMode::Rgb).unwrap();
        let Adjustment::Curves { per_channel: file_curves, .. } = &imported else { panic!("{imported:?}") };
        let file_red = file_curves[0].clone();
        h.state_mut()
            .session
            .edit("Import", |doc, _| {
                let l = doc.layer_mut(id).ok_or(photocraft_engine::EngineError::NoLayer(id))?;
                l.content = LayerContent::Adjustment(imported.clone());
                Ok(())
            })
            .unwrap();
        let steps = history_len(&h);
        // The panel's value with the last point of the Red curve dragged down to 250.
        let committed_params = photocraft_engine::adjust_params::to_params(&layer(&h).1);
        let vcx = ValueCx::new(photocraft_doc::ColorMode::Rgb, committed_params.clone());
        let committed = values::from_params("curves", &committed_params, &vcx).unwrap();
        let mut edited_params = committed_params.clone();
        let red = edited_params["red"].as_array_mut().unwrap();
        *red.last_mut().unwrap() = json!([255, 250]);
        let edited = values::from_params("curves", &edited_params, &vcx).unwrap();
        let mut p = super::session::commit_params(&committed, &edited, &vcx).unwrap();
        p["layer"] = json!(id.0);
        h.state_mut().run("layer.setAdjustment", p).unwrap_or_else(|e| panic!("{name}: the edit is refused: {e}"));
        let (_, after) = layer(&h);
        let Adjustment::Curves { per_channel, .. } = &after else { panic!("{after:?}") };
        let red = &per_channel[0];
        assert_eq!(red.len(), file_red.len(), "{name}: the Red curve keeps all its points");
        assert_eq!(red[..red.len() - 1], file_red[..file_red.len() - 1], "{name}: the points not moved are exactly the file's");
        assert!(red.last().unwrap().output < file_red.last().unwrap().output, "{name}: the moved point went down");
        assert_eq!(history_len(&h), steps + 1, "{name}: one history step");
    }
}

#[track_caller]
fn assert_black_white_preset(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) {
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").accesskit_node().value().as_deref(), Some(name));
}

#[test]
fn black_white_presets_apply_the_authored_weights_and_keep_tint() {
    let mut h = app_harness("blackWhite", "rgb", 8);
    // Leave enough vertical space for the complete dropdown to be visible at once.
    h.set_size(vec2(1440.0, 1350.0));
    let (id, _) = layer(&h);
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "tint": true, "tintColor": "#336699"})).unwrap();
    h.run_steps(4);
    let (_, original) = layer(&h);
    let Adjustment::BlackWhite { tint: original_tint, .. } = &original else { panic!("{original:?}") };
    let history = history_len(&h);

    for (name, expected) in [
        ("Darker", [22.0, 38.0, 25.0, 36.0, 10.0, 50.0]),
        ("Lighter", [60.0, 77.0, 64.0, 78.0, 47.0, 92.0]),
        ("Deep Shadows", [8.0; 6]),
        ("Bright Highlights", [92.0; 6]),
        ("Even Color Weights", [48.0; 6]),
        ("Red Filter", [86.0, 65.0, 33.0, 23.0, 15.0, 72.0]),
        ("Yellow Filter", [64.0, 91.0, 64.0, 41.0, 13.0, 53.0]),
        ("Green Filter", [28.0, 67.0, 91.0, 74.0, 17.0, 45.0]),
        ("Blue Filter", [24.0, 35.0, 45.0, 77.0, 92.0, 53.0]),
        ("Strong Red Filter", [100.0, 73.0, 24.0, 7.0, 5.0, 64.0]),
        ("Strong Blue Filter", [4.0, 12.0, 27.0, 71.0, 100.0, 44.0]),
        ("Infrared Foliage", [58.0, 89.0, 97.0, 38.0, 8.0, 33.0]),
        ("Default", [40.0, 60.0, 40.0, 60.0, 20.0, 80.0]),
    ] {
        h.get_by_role_and_label(Role::ComboBox, "Preset").click();
        for _ in 0..3 {
            h.run_steps(1);
            if h.query_by_role_and_label(Role::ListBoxOption, name).is_some() {
                break;
            }
        }
        h.get_by_role_and_label(Role::ListBoxOption, name).click();
        for _ in 0..4 {
            h.run_steps(1);
            let shows_preset =
                h.query_by_role_and_label(Role::ComboBox, "Preset").is_some_and(|preset| preset.accesskit_node().value().as_deref() == Some(name));
            if shows_preset && history_len(&h) == history + 1 && h.state().live_adjust.is_none() {
                break;
            }
        }

        let (_, applied) = layer(&h);
        let Adjustment::BlackWhite { weights, tint } = applied else { panic!("{applied:?}") };
        assert_eq!(weights, expected, "{name} applies the authored mix");
        assert_black_white_preset(&h, name);
        assert_eq!(&tint, original_tint, "{name} preserves Tint");
        assert_eq!(history_len(&h), history + 1, "{name} joins the preset edits in one history step");
        assert!(h.state().live_adjust.is_none(), "{name} finishes the preview");
    }
    assert_eq!(layer(&h).1, original, "Default restores the original mix");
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
    h.set_size(vec2(1440.0, 1350.0));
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
/// and the editor ended the drag after its first step: the layer kept gamma 1. The black and white handles move in
/// whole steps and were not affected; they are dragged too, as a check that the change keeps them working.
#[test]
fn levels_handles_in_properties_follow_a_drag() {
    for (name, dx) in [("Input Levels, Gamma", 30.0), ("Input Levels, Input black", 30.0), ("Input Levels, Input white", -30.0)] {
        let mut h = app_harness("levels", "rgb", 8);
        let handle = |h: &Harness<'_, Box<PhotocraftApp>>| {
            h.query_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().as_deref() == Some(name)).map(|n| n.rect())
        };
        let r = handle(&h).unwrap_or_else(|| panic!("{name}: the handle"));
        let steps = history_len(&h);
        let (from, to) = (r.center(), r.center() + vec2(dx, 0.0));
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        for i in 1..=3 {
            h.hover_at(from + (to - from) * (i as f32 / 3.0));
            h.run_steps(1);
            assert!(h.state().live_adjust.is_some(), "{name}: the drag is still previewing after step {i}");
        }
        h.drop_at(to);
        h.run_steps(3);
        let Adjustment::Levels { master, .. } = layer(&h).1 else { panic!("{name}: a Levels layer") };
        let moved = match name {
            "Input Levels, Gamma" => master.gamma < 0.85,
            "Input Levels, Input black" => master.in_black > 0.1,
            _ => master.in_white < 0.9,
        };
        assert!(moved, "{name}: the drag's whole distance reached the layer: {master:?}");
        assert_eq!(history_len(&h), steps + 1, "{name}: one history step");
        assert!(h.state().live_adjust.is_none(), "{name}: the preview ended with the gesture");
    }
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
