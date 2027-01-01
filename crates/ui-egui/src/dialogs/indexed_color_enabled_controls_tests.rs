//! #29034: the Indexed Color dialog greys the controls that have no effect for the chosen palette, dither or image, and
//! shows Colors as text where the palette fixes the count. Greyed controls keep their values for when they apply again,
//! and what they hold does not reach the preview or OK.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::filter_dialog::{command_params, open};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const CMD: &str = "image.mode.indexedColor";

/// A 32-bit document of `pixels` (straight RGBA, one row) in the dialog's harness.
fn harness(pixels: &[[f32; 4]]) -> H {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": pixels.len(), "height": 1, "depth": 32, "background": "transparent"})).unwrap();
    let data: Vec<f32> = pixels.iter().flatten().copied().collect();
    session
        .edit("fixture", |doc, active| {
            let bounds = doc.bounds();
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_region(bounds, &data);
            Ok(())
        })
        .unwrap();
    let app = PhotocraftApp::new(session, crate::Services::default());
    let h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

/// Four opaque colours: red, green, blue and white.
const FOUR: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0]];

fn open_indexed(h: &mut H) -> DialogId {
    let id = open(h.state_mut(), CMD).unwrap();
    h.run_steps(3);
    id
}

fn fields(h: &H, id: DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Indexed Color is open").fields().clone()
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(3);
}

/// The value and whether it is greyed, of the shown control labelled `label` with `role`.
fn control(h: &H, role: Role, label: &str) -> (String, bool) {
    let node =
        h.query_all_by_role(role).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("a {role:?} labelled {label}"));
    (node.accesskit_node().value().unwrap_or_default(), node.accesskit_node().is_disabled())
}

fn greyed(h: &H, label: &str) -> bool {
    let role = if label == "Transparency" { Role::CheckBox } else { Role::ComboBox };
    control(h, role, label).1
}

/// What Colors shows: the count as text, or `None` for the editable field.
fn colors_text(h: &H) -> Option<String> {
    let text = h.query_all_by_role(Role::Label).filter(|n| n.accesskit_node().label().as_deref() == Some("Colors")).find_map(|n| {
        let value = n.accesskit_node().value().unwrap_or_default();
        (value != "Colors").then_some(value)
    });
    let field = h.query_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().label().as_deref() == Some("Colors"));
    assert!(text.is_some() != field, "Colors is either text or a field: {text:?}, field {field}");
    text
}

#[test]
fn each_palette_greys_the_controls_it_ignores() {
    let mut h = harness(&FOUR);
    let id = open_indexed(&mut h);
    // palette, Colors text, Forced greyed, Transparency greyed, Dither greyed
    let table: [(&str, Option<&str>, bool, bool, bool); 8] = [
        ("exact", Some("5"), false, false, true),
        ("systemMac", Some("256"), true, true, false),
        ("systemWindows", Some("256"), true, true, false),
        ("web", Some("216"), true, false, false),
        ("uniform", None, true, false, false),
        ("perceptual", None, false, false, false),
        ("selective", None, false, false, false),
        ("adaptive", None, false, false, false),
    ];
    for (palette, colors, forced, transparency, dither) in table {
        set(&mut h, id, "palette", json!(palette));
        assert_eq!(colors_text(&h).as_deref(), colors, "{palette}: Colors");
        assert_eq!(greyed(&h, "Forced"), forced, "{palette}: Forced");
        assert_eq!(greyed(&h, "Transparency"), transparency, "{palette}: Transparency");
        assert_eq!(control(&h, Role::ComboBox, "Dither"), (if dither { "None" } else { "Diffusion" }.to_owned(), dither), "{palette}: Dither");
        // The image is opaque: Matte has nothing to blend whatever the palette.
        assert_eq!(control(&h, Role::ComboBox, "Matte"), ("None".to_owned(), true), "{palette}: Matte");
    }
    assert_eq!(fields(&h, id).text("dither"), Some("diffusion"), "the greyed Dither keeps its own value");
}

#[test]
fn exact_and_web_count_the_clear_entry() {
    // Five colours, white among them, and a clear pixel.
    let mut pixels = FOUR.to_vec();
    pixels.push([0.0, 0.0, 0.0, 1.0]);
    pixels.push([0.0; 4]);
    let mut h = harness(&pixels);
    let id = open_indexed(&mut h);
    set(&mut h, id, "forced", json!("none"));
    set(&mut h, id, "palette", json!("exact"));
    assert_eq!(colors_text(&h).as_deref(), Some("6"), "five colours and the clear entry");
    set(&mut h, id, "transparency", json!(false));
    assert_eq!(colors_text(&h).as_deref(), Some("5"), "without Transparency the clear pixel is white");
    set(&mut h, id, "palette", json!("web"));
    assert_eq!(colors_text(&h).as_deref(), Some("216"));
    set(&mut h, id, "transparency", json!(true));
    assert_eq!(colors_text(&h).as_deref(), Some("217"));
    assert!(!greyed(&h, "Matte"), "an image with transparency takes a matte");
}

#[test]
fn amount_is_live_only_with_diffusion() {
    let mut h = harness(&FOUR);
    let id = open_indexed(&mut h);
    set(&mut h, id, "palette", json!("uniform"));
    assert_eq!(control(&h, Role::SpinButton, "Amount"), ("75 %".to_owned(), false));
    for dither in ["none", "pattern", "noise"] {
        set(&mut h, id, "dither", json!(dither));
        assert_eq!(control(&h, Role::SpinButton, "Amount"), (String::new(), true), "{dither}: greyed and empty");
    }
    set(&mut h, id, "dither", json!("diffusion"));
    set(&mut h, id, "palette", json!("exact"));
    assert_eq!(control(&h, Role::SpinButton, "Amount"), (String::new(), true), "Exact's Dither is greyed, and so is Amount");
    set(&mut h, id, "palette", json!("selective"));
    assert_eq!(control(&h, Role::SpinButton, "Amount"), ("75 %".to_owned(), false), "back to Diffusion, the amount is back");

    // Reset leaves the greyed Amount empty: the defaults hold no value for it.
    let spec = photocraft_engine::commands::find(CMD).unwrap();
    let rows = super::filter_dialog::params(h.state_mut(), CMD, spec.params);
    let reset = super::filter_dialog::reset_values(CMD, &rows, &DialogFields::new());
    assert!(super::filter_dialog::rows::INDEXED_AMOUNT_OFF.iter().all(|key| !reset.contains(key)) && reset.contains("amount"));
}

/// The amount typed for Diffusion is hidden for the other dithers and does not reach them.
#[test]
fn a_hidden_amount_does_not_reach_pattern_and_noise() {
    let mut h = harness(&FOUR);
    let id = open_indexed(&mut h);
    set(&mut h, id, "palette", json!("uniform"));
    let sent = |h: &mut H, amount: u32, dither: &str| {
        set(h, id, "dither", json!("diffusion"));
        set(h, id, "amount", json!(amount));
        set(h, id, "dither", json!(dither));
        command_params(CMD, &fields(h, id))
    };
    for dither in ["none", "pattern", "noise"] {
        assert_eq!(sent(&mut h, 20, dither), sent(&mut h, 90, dither), "{dither}");
    }
    assert_ne!(sent(&mut h, 20, "diffusion"), sent(&mut h, 90, "diffusion"));
}

/// The forced colours are entries too: the text is what the conversion writes.
#[test]
fn exact_counts_the_forced_colours() {
    let mut h = harness(&FOUR);
    let id = open_indexed(&mut h);
    set(&mut h, id, "palette", json!("exact"));
    for forced in ["none", "blackWhite", "primaries", "web"] {
        set(&mut h, id, "forced", json!(forced));
        let shown = colors_text(&h).expect("a text").parse::<usize>().unwrap();
        let params = command_params(CMD, &fields(&h, id));
        let app = h.state_mut();
        app.session.execute(CMD, params).unwrap();
        let written = app.session.active().unwrap().doc.color_table.clone().unwrap().colors.len();
        app.session.execute("edit.undo", json!({})).unwrap();
        assert_eq!(shown, written, "{forced}");
    }
}

/// A Grayscale document is not counted: the conversion can change its grays.
#[test]
fn a_grayscale_document_keeps_the_field_for_exact() {
    let mut h = harness(&FOUR);
    h.state_mut().run("image.mode.bits8", json!({})).unwrap();
    h.state_mut().run("image.mode.grayscale", json!({})).unwrap();
    let id = open_indexed(&mut h);
    set(&mut h, id, "palette", json!("exact"));
    assert_eq!(colors_text(&h), None);
    // It is opaque all the same.
    assert!(greyed(&h, "Matte"));
    set(&mut h, id, "palette", json!("web"));
    assert_eq!(colors_text(&h).as_deref(), Some("216"));
}

/// An image too large to read is opaque where it has a Background whose pixels are opaque; without one, or with the
/// Background's locks on a transparent layer, it may have clear pixels.
#[test]
fn a_large_image_is_opaque_with_a_background() {
    let side = (crate::proxy::PREVIEW_PIXELS as f64).sqrt() as u32 + 1;
    for (background, locked, opaque) in [("white", false, true), ("transparent", false, false), ("transparent", true, false)] {
        let mut h = harness(&FOUR);
        h.state_mut().run("file.new", json!({"width": side, "height": side, "background": background})).unwrap();
        if locked {
            h.state_mut().run("layer.setProps", json!({"locks": {"transparency": true, "position": true}})).unwrap();
            assert!(h.state().session.active().unwrap().doc.background().is_some(), "the locks make it a Background");
        }
        let id = open_indexed(&mut h);
        assert_eq!(greyed(&h, "Matte"), opaque, "{background} {locked}");
        set(&mut h, id, "palette", json!("web"));
        assert_eq!(colors_text(&h).is_some(), opaque, "{background} {locked}");
        set(&mut h, id, "palette", json!("exact"));
        assert_eq!(colors_text(&h), None, "{background} {locked}");
    }
}

#[test]
fn greyed_controls_send_no_effect() {
    let mut h = harness(&FOUR);
    let id = open_indexed(&mut h);
    let table = |h: &mut H, forced: &str, palette: &str| {
        // Forced takes input on a computed palette only.
        set(h, id, "palette", json!("selective"));
        set(h, id, "forced", json!(forced));
        set(h, id, "palette", json!(palette));
        let params = command_params(CMD, &fields(h, id));
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 4, "height": 1})).unwrap();
        session.execute(CMD, params.clone()).unwrap();
        (params, session.active().unwrap().doc.color_table.clone().unwrap().colors)
    };
    for palette in ["systemMac", "systemWindows", "web", "uniform"] {
        let (params, none) = table(&mut h, "none", palette);
        let (forced, primaries) = table(&mut h, "primaries", palette);
        assert_eq!(params, forced, "{palette}: the greyed Forced sends nothing of its own");
        assert_eq!(none, primaries, "{palette}: the same table whatever Forced holds");
    }
    set(&mut h, id, "palette", json!("exact"));
    assert_eq!(command_params(CMD, &fields(&h, id))["dither"], json!("none"), "Exact is not dithered");
    set(&mut h, id, "palette", json!("selective"));
    let params = command_params(CMD, &fields(&h, id));
    assert_eq!((&params["forced"], &params["dither"]), (&json!("primaries"), &json!("diffusion")), "live rows send their values");
}

#[test]
fn greyed_controls_keep_the_remembered_values() {
    let mut h = harness(&FOUR);
    let id = open_indexed(&mut h);
    set(&mut h, id, "forced", json!("primaries"));
    set(&mut h, id, "dither", json!("pattern"));
    set(&mut h, id, "palette", json!("uniform"));
    set(&mut h, id, "colors", json!(17));
    set(&mut h, id, "palette", json!("web"));
    set(&mut h, id, "palette", json!("uniform"));
    assert_eq!(control(&h, Role::SpinButton, "Colors").0, "17", "back to Uniform, the typed count is back");
    set(&mut h, id, "palette", json!("systemMac"));
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().doc.mode, photocraft_color::ColorMode::Indexed);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    let id = open_indexed(&mut h);
    let reopened = fields(&h, id);
    assert_eq!((reopened.text("palette"), reopened.text("forced"), reopened.text("dither")), (Some("systemMac"), Some("primaries"), Some("pattern")));
    assert_eq!(reopened.int("colors"), Some(17));
}

#[test]
fn the_clear_entry_follows_the_matte() {
    // A matte fills a pixel below half alpha that is not wholly clear: Web then has no clear entry.
    let mut h = harness(&[[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.25]]);
    let id = open_indexed(&mut h);
    set(&mut h, id, "forced", json!("none"));
    set(&mut h, id, "palette", json!("web"));
    assert_eq!(colors_text(&h).as_deref(), Some("217"), "no matte: the faint pixel is clear");
    set(&mut h, id, "matte", json!("white"));
    assert_eq!(colors_text(&h).as_deref(), Some("216"), "a matte fills the faint pixel");
    set(&mut h, id, "palette", json!("exact"));
    assert_eq!(colors_text(&h), None, "the matte turns the faint pixel into a colour the count does not hold");
    set(&mut h, id, "matte", json!("none"));
    assert_eq!(colors_text(&h).as_deref(), Some("2"), "red and the clear entry");

    // A wholly clear pixel keeps its entry under a matte.
    let mut h = harness(&[[1.0, 0.0, 0.0, 1.0], [0.0; 4]]);
    let id = open_indexed(&mut h);
    set(&mut h, id, "forced", json!("none"));
    set(&mut h, id, "palette", json!("web"));
    set(&mut h, id, "matte", json!("white"));
    assert_eq!(colors_text(&h).as_deref(), Some("217"));
    set(&mut h, id, "palette", json!("exact"));
    assert_eq!(colors_text(&h).as_deref(), Some("2"));
    // Without Transparency a matte fills the clear pixel with its own colour: not counted either.
    set(&mut h, id, "transparency", json!(false));
    assert_eq!(colors_text(&h), None);
    set(&mut h, id, "matte", json!("none"));
    assert_eq!(colors_text(&h).as_deref(), Some("2"), "red and white");
}

#[test]
fn a_greyed_matte_sends_none() {
    let mut h = harness(&FOUR);
    let id = open_indexed(&mut h);
    // A matte remembered from an image with transparency.
    let mut remembered = fields(&h, id);
    remembered.set("matte", craft::ui::patterns::form_dialogs::FieldValue::Text("foreground".into()));
    assert_eq!(command_params(CMD, &remembered)["matte"], json!("none"), "an opaque image takes no matte");

    let mut h = harness(&[[1.0, 0.0, 0.0, 1.0], [0.0; 4]]);
    let id = open_indexed(&mut h);
    set(&mut h, id, "matte", json!("foreground"));
    assert_eq!(command_params(CMD, &fields(&h, id))["matte"], json!("foreground"), "a live Matte sends its choice");
}

#[test]
fn a_wholly_clear_image_counts_its_white() {
    let mut h = harness(&[[0.0; 4]]);
    let id = open_indexed(&mut h);
    set(&mut h, id, "forced", json!("none"));
    set(&mut h, id, "palette", json!("exact"));
    set(&mut h, id, "transparency", json!(false));
    assert_eq!(colors_text(&h).as_deref(), Some("1"), "without Transparency the clear pixel is white, the only colour");
    // An opaque colour and a clear pixel: the colour and white.
    let mut h = harness(&[[1.0, 0.0, 0.0, 1.0], [0.0; 4]]);
    let id = open_indexed(&mut h);
    set(&mut h, id, "forced", json!("none"));
    set(&mut h, id, "palette", json!("exact"));
    set(&mut h, id, "transparency", json!(false));
    assert_eq!(colors_text(&h).as_deref(), Some("2"));
}
