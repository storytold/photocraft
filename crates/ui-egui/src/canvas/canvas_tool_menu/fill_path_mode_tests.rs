//! #29225: the Fill Path dialog has a Mode blend-mode dropdown above Opacity, reusing Edit › Fill's document mode
//! rules and painting-mode entries, with Threshold first in Indexed Color and Bitmap documents. Behind, Clear and
//! Dissolve (outside Indexed Color and Bitmap documents) stay greyed while `path.fill` still fills like Normal for them.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::BlendMode;
use serde_json::{Value, json};

use super::tests::{choose_open, dialog_open};
use crate::PhotocraftApp;
use crate::dialogs::blend_options::{BEHIND, CLEAR};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// All Mode keys in Fill Path's list, in reference order: Normal, Dissolve, Behind, Clear, then the rest of
/// `BlendMode::LAYER_MODES`.
fn all_mode_keys() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = BlendMode::LAYER_MODES.iter().map(|m| m.key()).collect();
    let after_dissolve = keys.iter().position(|k| *k == BlendMode::Dissolve.key()).map_or(keys.len(), |i| i + 1);
    keys.splice(after_dissolve..after_dissolve, [BEHIND, CLEAR]);
    keys
}

/// The reference Mode list labels for RGB/Lab/Grayscale/CMYK/Multichannel documents.
const REFERENCE_LABELS: [&str; 29] = [
    "Normal",
    "Dissolve",
    "Behind",
    "Clear",
    "Darken",
    "Multiply",
    "Color Burn",
    "Linear Burn",
    "Darker Color",
    "Lighten",
    "Screen",
    "Color Dodge",
    "Linear Dodge (Add)",
    "Lighter Color",
    "Overlay",
    "Soft Light",
    "Hard Light",
    "Vivid Light",
    "Linear Light",
    "Pin Light",
    "Hard Mix",
    "Difference",
    "Exclusion",
    "Subtract",
    "Divide",
    "Hue",
    "Saturation",
    "Color",
    "Luminosity",
];

/// Indices in `REFERENCE_LABELS` that begin a new separator-bounded group.
const GROUP_STARTS: [usize; 5] = [4, 9, 14, 21, 25];

/// Builds a document with a closed Work Path covering `(0, 0)..(60, 20)` and opens the Fill Path dialog.
fn dialog(new_params: Value, setup: &[(&str, Value)]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", new_params).unwrap();
    app.run("tools.setColors", json!({"foreground": "#c81e1e", "background": "#0000ff"})).unwrap();
    let rect = json!({"closed": true, "knots": [[0, 0], [60, 0], [60, 20], [0, 20]]});
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [rect]}})).unwrap();
    app.ui.tool = Tool::Pen;
    for (command, params) in setup {
        app.run(command, params.clone()).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let ctx = app.ctx().clone();
    let draw = |ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui);
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 1400.0)).with_context(ctx).build_ui_state(draw, app);
    open(&mut h);
    h
}

fn open(h: &mut H) {
    choose_open(h.state_mut(), "path.fill");
    assert!(dialog_open(h.state()), "Fill Path… opened its dialog");
    h.run_steps(4);
}

fn open_mode_dropdown(h: &mut H) {
    let combo =
        h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Mode")).expect("the Mode dropdown");
    combo.click();
    h.run_steps(3);
}

fn choose_mode(h: &mut H, label: &str) {
    open_mode_dropdown(h);
    h.get_by_role_and_label(Role::ListBoxOption, label).click();
    h.run_steps(4);
}

fn click_ok(h: &mut H) {
    h.get_by_label("OK").click();
    h.run_steps(3);
}

fn mode_value(h: &H) -> Option<String> {
    let dialogs = &h.state().framework.dialogs;
    let dialog = dialogs.stack().ids().find_map(|id| dialogs.get_by_id::<HostedParamDialog>(id)).expect("Fill Path is open");
    dialog.fields().text("mode").map(str::to_string)
}

fn choosable(h: &mut H, key: &str) -> bool {
    let ctx = h.ctx.clone();
    let dialogs = &mut h.state_mut().framework.dialogs;
    let id = dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some()).expect("Fill Path is open");
    dialogs.set_json_field(&ctx, id, "mode", json!(key)).is_ok()
}

fn rgba_u8(app: &PhotocraftApp, x: i32, y: i32) -> [u8; 4] {
    let st = app.session.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    pixels.rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

/// Paints the three reference test stripes on the active transparent 60×20 layer:
/// `(255, 0, 0)` opaque on `0..20`, `(0, 128, 255)` alpha `128` on `20..40`, transparent on `40..60`.
fn paint_multiply_backdrop(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000", "opacity": 100.0})).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 0, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#0080ff", "opacity": 128.0 * 100.0 / 255.0})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    assert_eq!(rgba_u8(app, 10, 10), [255, 0, 0, 255]);
    assert_eq!(rgba_u8(app, 30, 10), [0, 128, 255, 128]);
    assert_eq!(rgba_u8(app, 50, 10), [0, 0, 0, 0]);
}

#[test]
fn mode_sits_above_opacity_with_reference_order_separators_and_normal_default() {
    let mut h = dialog(json!({"width": 60, "height": 20, "background": "transparent"}), &[]);
    let rows = ["Contents", "Blending", "Mode", "Opacity", "Preserve Transparency", "Rendering"];
    let tops = rows.map(|label| h.get_all_by_label(label).next().unwrap().rect().top());
    assert!(tops.is_sorted(), "Mode must sit between Blending and Opacity: {tops:?}");
    assert_eq!(mode_value(&h).as_deref(), Some("normal"), "default mode is Normal");

    // Verify all 29 entries and their exact reference order in the Mode row.
    let mode_row = super::pen_dialogs::fill_params(h.state()).into_iter().find(|p| p.key == "mode").expect("Mode row");
    let craft::ui::patterns::form_dialogs::ParamKind::Blend { modes, .. } = &mode_row.kind else {
        panic!("Mode must be a blend row");
    };
    let labels: Vec<&str> = modes.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(labels, REFERENCE_LABELS, "Mode entries must match reference order");

    // Open the dropdown and verify group separators between visible groups (Clear->Darken, Darker Color->Lighten, Lighter Color->Overlay).
    open_mode_dropdown(&mut h);
    let visible = &REFERENCE_LABELS[..21];
    let ys: Vec<f32> = visible.iter().map(|label| h.get_by_role_and_label(Role::ListBoxOption, label).rect().center().y).collect();
    let step = ys[1] - ys[0];
    assert!(step > 0.0, "entries are ordered top to bottom: {ys:?}");
    for i in 1..ys.len() {
        assert!(ys[i] > ys[i - 1], "{} must follow {}", visible[i], visible[i - 1]);
        let has_separator = ys[i] - ys[i - 1] > step + 1.0;
        assert_eq!(has_separator, GROUP_STARTS.contains(&i), "separator between {} and {}: {ys:?}", visible[i - 1], visible[i]);
    }
}

#[test]
fn greyed_entries_match_document_and_layer_type_and_cannot_be_chosen() {
    use BlendMode as B;
    // Dissolve is greyed too, except in Indexed Color and Bitmap documents, where `path.fill` paints it.
    let always_greyed: &[&str] = &[B::Dissolve.key(), BEHIND, CLEAR];
    let rgb32_greyed: &[&str] = &[
        B::ColorBurn.key(),
        B::LinearBurn.key(),
        B::Screen.key(),
        B::ColorDodge.key(),
        B::Overlay.key(),
        B::SoftLight.key(),
        B::HardLight.key(),
        B::VividLight.key(),
        B::LinearLight.key(),
        B::PinLight.key(),
        B::HardMix.key(),
        B::Exclusion.key(),
    ];
    let lab8_greyed: &[&str] = &[
        B::Darken.key(),
        B::ColorBurn.key(),
        B::Lighten.key(),
        B::ColorDodge.key(),
        B::Difference.key(),
        B::Exclusion.key(),
        B::Subtract.key(),
        B::Divide.key(),
    ];
    let gray_or_multi_greyed: &[&str] = &[B::DarkerColor.key(), B::LighterColor.key(), B::Hue.key(), B::Saturation.key(), B::Color.key(), B::Luminosity.key()];

    type ModeCase<'a> = (&'a str, Value, Vec<(&'a str, Value)>, Vec<&'a str>);
    let cases: Vec<ModeCase<'_>> = vec![
        ("rgb 8 transparent", json!({"width": 60, "height": 20, "mode": "rgb", "depth": 8, "background": "transparent"}), vec![], always_greyed.to_vec()),
        ("rgb 8 background", json!({"width": 60, "height": 20, "mode": "rgb", "depth": 8, "background": "white"}), vec![], always_greyed.to_vec()),
        (
            "rgb 8 locked transparency",
            json!({"width": 60, "height": 20, "mode": "rgb", "depth": 8, "background": "transparent"}),
            vec![("layer.setProps", json!({"locks": {"transparency": true}}))],
            always_greyed.to_vec(),
        ),
        // A targeted layer mask takes no colour-only mode, so `path.fill` would refuse them.
        (
            "rgb 8 layer mask targeted",
            json!({"width": 60, "height": 20, "mode": "rgb", "depth": 8, "background": "transparent"}),
            vec![("layer.layerMask.revealAll", json!({})), ("channel.target", json!({"channel": "mask"}))],
            always_greyed.iter().chain(gray_or_multi_greyed).copied().collect(),
        ),
        (
            "rgb 32",
            json!({"width": 60, "height": 20, "mode": "rgb", "depth": 32, "background": "transparent"}),
            vec![],
            always_greyed.iter().chain(rgb32_greyed).copied().collect(),
        ),
        (
            "lab 8",
            json!({"width": 60, "height": 20, "mode": "lab", "depth": 8, "background": "white"}),
            vec![],
            always_greyed.iter().chain(lab8_greyed).copied().collect(),
        ),
        (
            "grayscale 8",
            json!({"width": 60, "height": 20, "mode": "grayscale", "depth": 8, "background": "white"}),
            vec![],
            always_greyed.iter().chain(gray_or_multi_greyed).copied().collect(),
        ),
        (
            "multichannel 8",
            json!({"width": 60, "height": 20, "mode": "rgb", "depth": 8, "background": "white"}),
            vec![("image.mode.multichannel", json!({}))],
            always_greyed.iter().chain(gray_or_multi_greyed).copied().collect(),
        ),
        (
            "indexed",
            json!({"width": 60, "height": 20, "mode": "rgb", "depth": 8, "background": "white"}),
            vec![("image.mode.indexedColor", json!({}))],
            all_mode_keys().into_iter().filter(|k| !matches!(*k, "normal" | "dissolve")).collect(),
        ),
        (
            "bitmap",
            json!({"width": 60, "height": 20, "mode": "bitmap", "depth": 1, "background": "white"}),
            vec![],
            all_mode_keys().into_iter().filter(|k| !matches!(*k, "normal" | "dissolve" | "darken" | "lighten")).collect(),
        ),
        // Unmeasured document types keep today's behaviour (only Dissolve/Behind/Clear greyed).
        ("rgb 16", json!({"width": 60, "height": 20, "mode": "rgb", "depth": 16, "background": "transparent"}), vec![], always_greyed.to_vec()),
        ("cmyk 8", json!({"width": 60, "height": 20, "mode": "cmyk", "depth": 8, "background": "white"}), vec![], always_greyed.to_vec()),
    ];

    let keys = all_mode_keys();
    for (label, new_params, setup, greyed) in cases {
        let mut h = dialog(new_params, &setup);
        for &key in &keys {
            assert_eq!(choosable(&mut h, key), !greyed.contains(&key), "{label}: mode `{key}`");
        }
    }
}

#[test]
fn indexed_and_bitmap_label_the_first_entry_threshold() {
    for (name, new_params, setup) in [
        ("indexed", json!({"width": 60, "height": 20, "mode": "rgb", "depth": 8, "background": "white"}), vec![("image.mode.indexedColor", json!({}))]),
        ("bitmap", json!({"width": 60, "height": 20, "mode": "bitmap", "depth": 1, "background": "white"}), vec![]),
    ] {
        let mut h = dialog(new_params, &setup);
        open_mode_dropdown(&mut h);
        let threshold_y = h.get_by_role_and_label(Role::ListBoxOption, "Threshold").rect().center().y;
        let dissolve_y = h.get_by_role_and_label(Role::ListBoxOption, "Dissolve").rect().center().y;
        assert!(threshold_y < dissolve_y, "{name}: Threshold must be the first entry");
        assert!(h.query_by_role_and_label(Role::ListBoxOption, "Normal").is_none(), "{name}: Normal replaced by Threshold");
    }

    let mut rgb = dialog(json!({"width": 60, "height": 20, "mode": "rgb", "depth": 8, "background": "transparent"}), &[]);
    open_mode_dropdown(&mut rgb);
    assert!(rgb.query_by_role_and_label(Role::ListBoxOption, "Normal").is_some(), "RGB keeps Normal");
    assert!(rgb.query_by_role_and_label(Role::ListBoxOption, "Threshold").is_none(), "RGB does not show Threshold");
}

#[test]
fn multiply_reaches_path_fill_and_blends_pixels_as_specified() {
    let mut h = dialog(json!({"width": 60, "height": 20, "background": "transparent"}), &[]);
    paint_multiply_backdrop(h.state_mut());

    choose_mode(&mut h, "Multiply");
    click_ok(&mut h);

    let (id, params) = h.state().session.journal.last().cloned().unwrap();
    assert_eq!(id, "path.fill");
    assert_eq!(params["mode"], json!("multiply"));

    assert_eq!(rgba_u8(h.state(), 10, 10), [200, 0, 0, 255], "opaque red multiplied by (200, 30, 30)");
    let semi = rgba_u8(h.state(), 30, 10);
    assert_eq!(semi[3], 255, "semi-transparent pixel becomes opaque: {semi:?}");
    for (ch, want) in [0usize, 1, 2].into_iter().zip([100u8, 22, 30]) {
        assert!(semi[ch].abs_diff(want) <= 1, "channel {ch}: got {}, want {want}±1 ({semi:?})", semi[ch]);
    }
    assert_eq!(rgba_u8(h.state(), 50, 10), [200, 30, 30, 255], "transparent becomes foreground opaque");
}

#[test]
fn ok_without_touching_mode_fills_as_normal_and_remembers_confirmed_mode() {
    let mut h = dialog(json!({"width": 60, "height": 20, "background": "transparent"}), &[]);
    paint_multiply_backdrop(h.state_mut());

    click_ok(&mut h);
    let (id, params) = h.state().session.journal.last().cloned().unwrap();
    assert_eq!(id, "path.fill");
    assert_eq!(params["mode"], json!("normal"));
    for x in [10, 30, 50] {
        assert_eq!(rgba_u8(h.state(), x, 10), [200, 30, 30, 255], "Normal overwrites stripe at x={x}");
    }

    // Choosing Multiply and confirming remembers it; reopening in Indexed Color (where Multiply is greyed) falls back to Normal.
    open(&mut h);
    choose_mode(&mut h, "Multiply");
    click_ok(&mut h);
    open(&mut h);
    assert_eq!(mode_value(&h).as_deref(), Some("multiply"), "confirmed mode is remembered");
    h.get_by_label("Cancel").click();
    h.run_steps(3);

    h.state_mut().run("image.mode.indexedColor", json!({})).unwrap();
    open(&mut h);
    assert_eq!(mode_value(&h).as_deref(), Some("normal"), "remembered greyed mode falls back to Normal");
}
