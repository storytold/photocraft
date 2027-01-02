//! #25771: the Match Color dialog stands in the reference's three groups, with the Target line, the thumbnail of the
//! chosen source layer, the access keys and the buttons in a column, and still sends the command's own parameters.

use craft::host::target::Os;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, Rect};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::{Color, ColorMode, Document, Layer, LayerMask, SampleType, Size};
use photocraft_engine::Session;
use serde_json::{Value, json};

use super::{MATCH_COLOR, Thumbnail, thumbnail_slot};
use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const BLUE: [f32; 4] = [0.1, 0.2, 0.9, 1.0];
const GREEN: [f32; 4] = [0.1, 0.8, 0.2, 1.0];
const RED: [f32; 4] = [0.9, 0.15, 0.1, 1.0];

/// A blue "Source" document with a green layer "Leaf" over its Background, and the active red "Target" document of
/// `depth`.
fn session(depth: SampleType) -> (Session, u64) {
    let mut session = Session::new();
    let mut source = Document::with_background("Source", Size::new(16, 16), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let area = source.bounds();
    source.layers[0].surface_mut().unwrap().fill_rect(area, &BLUE);
    let mut leaf = Layer::raster("Leaf", source.pixel_format());
    leaf.surface_mut().unwrap().fill_rect(area, &GREEN);
    let leaf_id = leaf.id.0;
    source.layers.push(leaf);
    session.add_document(source, None);
    let mut target = Document::with_background("Target", Size::new(16, 16), ColorMode::Rgb, depth, Color::WHITE);
    let area = target.bounds();
    target.layers[0].surface_mut().unwrap().fill_rect(area, &RED);
    session.add_document(target, None);
    (session, leaf_id)
}

fn open(session: Session) -> (AppHarness, DialogId) {
    let mut app = PhotocraftApp::new(session, Default::default());
    app.sync_views();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    // The access keys are those of Windows and Linux; the test must not follow the machine it runs on.
    craft::ui::testing::windows::set_os(&h.ctx, Os::Windows);
    let id = super::super::open(h.state_mut(), MATCH_COLOR).unwrap();
    h.run_steps(4);
    (h, id)
}

fn set(h: &mut AppHarness, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(3);
}

fn sent(h: &AppHarness, id: DialogId) -> Value {
    super::super::command_params(MATCH_COLOR, h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields())
}

fn labelled(h: &AppHarness, label: &str) -> Rect {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("the dialog shows {label:?}")).rect()
}

/// The node that shows the text `value`.
fn showing(h: &AppHarness, value: &str) -> Rect {
    h.query_all_by_role(Role::Label)
        .find(|node| node.accesskit_node().value().as_deref() == Some(value))
        .unwrap_or_else(|| panic!("the dialog shows {value:?}"))
        .rect()
}

fn control(h: &AppHarness, role: Role, label: &str) -> Rect {
    h.get_by_role_and_label(role, label).rect()
}

/// Alt with `key`, as the user presses an access key.
fn alt(h: &mut AppHarness, key: Key) {
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.event(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::ALT });
    h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::ALT });
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

/// The thumbnail's mean colour, straight RGB in 0..1.
fn thumbnail_colour(h: &AppHarness) -> [f32; 3] {
    let shown = h.ctx.data(|data| data.get_temp::<Thumbnail>(thumbnail_slot())).expect("the dialog has a thumbnail");
    let count = shown.image.pixels.len().max(1) as f32;
    let sum = shown.image.pixels.iter().fold([0.0f32; 3], |sum, p| [sum[0] + f32::from(p.r()), sum[1] + f32::from(p.g()), sum[2] + f32::from(p.b())]);
    sum.map(|channel| channel / count / 255.0)
}

/// Which of the fixture's three colours `colour` is nearest to.
fn nearest(colour: [f32; 3]) -> &'static str {
    let distance = |to: &[f32; 4]| (0..3).map(|i| (colour[i] - to[i]).powi(2)).sum::<f32>();
    [("blue", &BLUE), ("green", &GREEN), ("red", &RED)].into_iter().min_by(|a, b| distance(a.1).total_cmp(&distance(b.1))).map_or("none", |(name, _)| name)
}

#[test]
fn the_rows_stand_in_the_three_groups_in_the_reference_order() {
    let (h, _) = open(session(SampleType::U8).0);
    let rows = [
        control(&h, Role::Heading, "Destination Image"),
        showing(&h, "Target (RGB/8)"),
        control(&h, Role::Heading, "Image Options"),
        control(&h, Role::SpinButton, "Luminance"),
        control(&h, Role::SpinButton, "Color Intensity"),
        control(&h, Role::SpinButton, "Fade"),
        control(&h, Role::CheckBox, "Neutralize"),
        control(&h, Role::Heading, "Image Statistics"),
        control(&h, Role::CheckBox, "Use Selection in Source to Calculate Colors"),
        control(&h, Role::CheckBox, "Use Selection in Target to Calculate Adjustment"),
        control(&h, Role::ComboBox, "Source"),
        control(&h, Role::ComboBox, "Layer"),
    ];
    for pair in rows.windows(2) {
        assert!(pair[0].bottom() <= pair[1].top() + 1.0, "each row stands under the one before it: {rows:?}");
    }
    let thumbnail = labelled(&h, "Target thumbnail");
    assert!(thumbnail.top() >= rows[7].bottom() - 1.0, "the thumbnail is in Image Statistics: {thumbnail:?}");
    assert!(thumbnail.width() > rows[6].height() * 2.0, "the thumbnail is a picture, not an icon: {thumbnail:?}");

    // OK, Cancel and Preview stand in one column beside the groups.
    let (ok, cancel, preview) = (control(&h, Role::Button, "OK"), control(&h, Role::Button, "Cancel"), control(&h, Role::CheckBox, "Preview"));
    assert!(ok.bottom() <= cancel.top() && cancel.bottom() <= preview.top(), "OK, Cancel, then Preview: {ok:?} {cancel:?} {preview:?}");
    assert!(rows.iter().all(|row| row.right() <= ok.left()), "the buttons stand right of the rows: {ok:?} {rows:?}");
}

#[test]
fn the_target_line_names_the_document_with_its_mode_and_depth() {
    for (depth, text) in [(SampleType::U8, "Target (RGB/8)"), (SampleType::U16, "Target (RGB/16)")] {
        let (h, _) = open(session(depth).0);
        let line = showing(&h, text);
        let caption = showing(&h, "Target");
        assert!(line.left() >= caption.right() - 1.0 && line.top() < caption.bottom(), "the text follows its caption: {caption:?} {line:?}");
    }
}

#[test]
fn the_thumbnail_shows_the_chosen_source_layer_and_the_target_without_a_source() {
    let (session, leaf) = session(SampleType::U8);
    let (mut h, id) = open(session);
    assert_eq!(nearest(thumbnail_colour(&h)), "red", "Source None shows the target");

    set(&mut h, id, "source", json!("0"));
    labelled(&h, "Source thumbnail");
    // The merged source is its top layer over the Background.
    assert_eq!(nearest(thumbnail_colour(&h)), "green", "a source shows its merged image");

    let background = h.state().session.documents()[0].doc.layers[0].id.0;
    set(&mut h, id, "sourceLayer", json!(background));
    assert_eq!(nearest(thumbnail_colour(&h)), "blue", "a chosen layer shows alone, without the layer over it");

    set(&mut h, id, "sourceLayer", json!(leaf));
    assert_eq!(nearest(thumbnail_colour(&h)), "green", "the thumbnail follows the Layer menu");

    set(&mut h, id, "source", json!("-1"));
    assert_eq!(nearest(thumbnail_colour(&h)), "red", "back at None it shows the target again");
    assert!(h.state_mut().session.set_active(0));
    h.run_steps(3);
    assert_eq!(nearest(thumbnail_colour(&h)), "red", "Source None keeps the target that opened the dialog");
}

/// Whether the open dialog's thumbnail is the transparency grid of Preferences and nothing else, as an empty picture
/// shows it: as many pixels as the picture is drawn with, and each in the colour of its cell.
fn is_empty_thumbnail(h: &AppHarness) -> bool {
    let shown = h.ctx.data(|data| data.get_temp::<Thumbnail>(thumbnail_slot())).expect("the dialog has a thumbnail");
    let (cell, colors) = crate::canvas::document_display::checker_cells(h.state()).expect("the default Preferences show a grid");
    let cell = cell.round().max(1.0) as usize;
    let side = (f32::from(super::THUMBNAIL_SIDE) * h.ctx.pixels_per_point()).ceil() as usize;
    let [width, height] = shown.image.size;
    width.max(height) == side
        && shown.image.pixels.iter().enumerate().all(|(at, pixel)| {
            let [r, g, b] = colors[(at % width / cell + at / width / cell) % 2];
            pixel.to_array() == [r, g, b, 255]
        })
}

#[test]
fn an_empty_picture_shows_the_grid_as_the_canvas_blends_it() {
    let mut half = egui::ColorImage::new([1, 1], vec![egui::Color32::from_rgba_unmultiplied(0, 0, 0, 128)]);
    let mut same = half.clone();
    let mixed = |float: bool, cells, image: &mut egui::ColorImage| {
        crate::canvas::document_display::mix_cells_under(cells, float, image);
        image.pixels[0].r()
    };
    let white = Some((8.0, [[255; 3]; 2]));
    let linear = mixed(false, white, &mut half);
    assert!(mixed(true, white, &mut same) < linear, "a 32-bit document mixes the encoded values, not the light");
    let mut off = egui::ColorImage::new([1, 1], vec![egui::Color32::from_rgba_unmultiplied(0, 0, 0, 128)]);
    assert!(mixed(false, None, &mut off) < linear, "with the grid off the encoded values are mixed over white");
}

#[test]
fn a_hidden_layer_shows_as_the_command_reads_it() {
    let mut session = Session::new();
    let mut source = Document::with_background("Source", Size::new(16, 16), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let area = source.bounds();
    let mut ids = Vec::new();
    for (name, masked) in [("Plain", false), ("Masked", true)] {
        let mut layer = Layer::raster(name, source.pixel_format());
        layer.surface_mut().unwrap().fill_rect(area, &GREEN);
        layer.visible = false;
        if masked {
            layer.mask = Some(LayerMask::reveal_all());
        }
        ids.push(layer.id.0);
        source.layers.push(layer);
    }
    session.add_document(source, None);
    session.add_document(Document::with_background("Target", Size::new(16, 16), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
    let (mut h, id) = open(session);
    set(&mut h, id, "source", json!("0"));

    set(&mut h, id, "sourceLayer", json!(ids[0]));
    assert!(!is_empty_thumbnail(&h), "a hidden plain raster layer is read as visible");
    assert_eq!(nearest(thumbnail_colour(&h)), "green");
    set(&mut h, id, "sourceLayer", json!(ids[1]));
    assert!(is_empty_thumbnail(&h), "a hidden layer with a mask is read as it is, hidden");
}

#[test]
fn a_float_target_thumbnail_uses_the_canvas_display() {
    use photocraft_engine::color_cmds::ColorExt as _;
    let (h, _) = open(session(SampleType::F32).0);
    let app = h.state();
    let doc = &app.session.active().unwrap().doc;
    let buffer = photocraft_compose::thumbnail_buffer(doc, 100);
    let display = app.session.color().canvas_display(doc).unwrap();
    let expected = display.to_rgba8(&buffer);
    let image = h.ctx.data(|data| data.get_temp::<Thumbnail>(thumbnail_slot())).unwrap().image;
    assert_eq!(image.pixels[0].to_array(), expected.pixels[..4]);
}

#[test]
fn the_access_keys_reach_their_rows_and_the_preview_box() {
    let (mut h, id) = open(session(SampleType::U8).0);
    for (key, role, label) in [
        (Key::C, Role::SpinButton, "Color Intensity"),
        (Key::L, Role::SpinButton, "Luminance"),
        (Key::F, Role::SpinButton, "Fade"),
        (Key::S, Role::ComboBox, "Source"),
    ] {
        alt(&mut h, key);
        let row = h.get_by_role_and_label(role, label).rect();
        let focused = h.query_all(egui_kittest::kittest::By::new()).find(|node| node.is_focused()).map(|node| node.rect());
        assert!(
            focused.is_some_and(|at| at.top() < row.bottom() && at.bottom() > row.top()),
            "Alt+{key:?} moves the focus to the {label} row: {focused:?} {row:?}"
        );
    }

    assert_eq!(sent(&h, id)["neutralize"], false);
    alt(&mut h, Key::N);
    assert_eq!(sent(&h, id)["neutralize"], true, "Alt+N checks Neutralize");

    let preview = |h: &AppHarness| h.get_by_role_and_label(Role::CheckBox, "Preview").accesskit_node().toggled();
    let before = preview(&h);
    alt(&mut h, Key::P);
    assert_ne!(preview(&h), before, "Alt+P toggles Preview");
    assert!(matches!(preview(&h), Some(Toggled::True | Toggled::False)));
    let previewing = |h: &AppHarness| h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().is_previewing();
    let before = previewing(&h);
    crate::dialogs::alerts::alert(h.state_mut(), "Match Color");
    alt(&mut h, Key::P);
    assert_eq!(previewing(&h), before, "an alert keeps the shortcut out of the form");
}

#[test]
fn holding_alt_turns_cancel_into_reset() {
    let (mut h, _) = open(session(SampleType::U8).0);
    h.get_by_role_and_label(Role::Button, "Cancel");
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Reset");
    assert!(h.query_by_role_and_label(Role::Button, "Cancel").is_none(), "Reset stands in Cancel's place");
}

#[test]
fn the_form_sends_only_the_commands_own_parameters() {
    let (session, leaf) = session(SampleType::U8);
    let (mut h, id) = open(session);
    set(&mut h, id, "source", json!("0"));
    set(&mut h, id, "sourceLayer", json!(leaf));
    set(&mut h, id, "luminance", json!(120));
    set(&mut h, id, "intensity", json!(80));
    set(&mut h, id, "fade", json!(25));
    set(&mut h, id, "neutralize", json!(true));
    let params = sent(&h, id);
    for (key, value) in [
        ("source", json!(0)),
        ("sourceLayer", json!(leaf)),
        ("luminance", json!(120.0)),
        ("intensity", json!(80.0)),
        ("fade", json!(25.0)),
        ("neutralize", json!(true)),
    ] {
        assert_eq!(params[key].as_f64(), value.as_f64(), "{key} reaches the command");
        assert_eq!(params[key].as_bool(), value.as_bool(), "{key} reaches the command");
    }
    let spec = photocraft_engine::commands::find(MATCH_COLOR).unwrap().params;
    let stray: Vec<&String> = params.as_object().unwrap().keys().filter(|key| !spec.contains(&format!("\"{key}\""))).collect();
    assert!(stray.is_empty(), "no row of the layout adds a parameter: {stray:?}");
}
