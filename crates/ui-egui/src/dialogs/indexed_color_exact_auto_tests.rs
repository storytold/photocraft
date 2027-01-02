//! #29024: the Indexed Color dialog opens on Exact for an image with at most 256 colours, without replacing the palette
//! it remembers, and greys Exact for an image with more.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "image.mode.indexedColor";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app
}

/// A new RGB document with `colors` different colours, none of them black or white.
fn image(app: &mut PhotocraftApp, colors: usize) {
    let pixels: Vec<f32> = (0..400).flat_map(|i| [(i % colors) as f32 % 256.0 / 255.0, ((i % colors) / 256) as f32 / 255.0, 0.4, 1.0]).collect();
    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
    app.session
        .edit("fixture", |doc, active| {
            let bounds = doc.bounds();
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_region(bounds, &pixels);
            Ok(())
        })
        .unwrap();
    app.sync_views();
}

/// A new empty document without a background.
fn transparent(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 20, "height": 20, "background": "transparent"})).unwrap();
    app.sync_views();
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).expect("the command opens its dialog");
    crate::dialogs::testing::show(app);
    let dialog = app.framework.dialogs.get::<HostedParamDialog>().expect("the dialog is open");
    assert_eq!(dialog.key(), Some(COMMAND));
    dialog.id()
}

/// The palette, the number of colours and the forced colours the dialog shows.
fn shown(app: &PhotocraftApp, id: DialogId) -> (String, i64, String) {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields();
    let text = |key: &str| fields.text(key).unwrap_or_default().to_owned();
    (text("palette"), fields.int("colors").unwrap_or_default(), text("forced"))
}

fn is(palette: &str, colors: i64, forced: &str) -> (String, i64, String) {
    (palette.into(), colors, forced.into())
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e:?}"));
}

fn close(app: &mut PhotocraftApp, id: DialogId, confirm: bool) {
    let ctx = app.ctx().clone();
    if confirm {
        crate::dialogs::confirm(app, &ctx, id).expect("OK");
    } else {
        crate::dialogs::cancel(app, &ctx, id).expect("Cancel");
    }
    crate::dialogs::testing::show(app);
    assert!(app.framework.dialogs.get_dyn(id).is_none(), "the dialog closed");
}

/// Confirms `palette` with 32 colours on an image with too many for Exact, so that the dialog remembers it.
fn remember(app: &mut PhotocraftApp, palette: &str) {
    image(app, 300);
    let id = open(app);
    set(app, id, "palette", json!(palette));
    set(app, id, "colors", json!(32));
    close(app, id, true);
}

#[test]
fn an_image_with_at_most_256_colours_opens_on_exact() {
    let mut app = app();
    for remembered in [None, Some("adaptive"), Some("web")] {
        if let Some(palette) = remembered {
            remember(&mut app, palette);
        }
        for colors in [4, 254, 255, 256] {
            image(&mut app, colors);
            let id = open(&mut app);
            // Black and white do not fit beside 255 or 256 colours, and OK must not be refused.
            let forced = if colors <= 254 { "blackWhite" } else { "none" };
            assert_eq!(shown(&app, id), is("exact", colors as i64, forced), "{colors} colours, remembered {remembered:?}");
            close(&mut app, id, true);
            assert_eq!(app.session.active().unwrap().doc.mode, photocraft_color::ColorMode::Indexed, "{colors} colours: OK converts");
        }
    }
}

#[test]
fn an_automatic_exact_does_not_replace_the_remembered_values() {
    let mut app = app();
    for (palette, colors) in [("selective", 256), ("adaptive", 32)] {
        if palette == "adaptive" {
            remember(&mut app, palette);
        }
        for (few, confirm) in [(4, false), (4, true), (256, false), (256, true)] {
            image(&mut app, few);
            let id = open(&mut app);
            close(&mut app, id, confirm);
            image(&mut app, 257);
            let id = open(&mut app);
            assert_eq!(shown(&app, id), is(palette, colors, "blackWhite"), "after {few} colours, OK: {confirm}");
            close(&mut app, id, false);
        }
    }
}

#[test]
fn values_chosen_by_hand_on_a_small_image_are_remembered() {
    let mut app = app();
    image(&mut app, 4);
    let id = open(&mut app);
    set(&mut app, id, "forced", json!("primaries"));
    close(&mut app, id, true);
    image(&mut app, 300);
    let id = open(&mut app);
    assert_eq!(shown(&app, id), is("selective", 256, "primaries"));
    close(&mut app, id, false);

    image(&mut app, 4);
    let id = open(&mut app);
    set(&mut app, id, "palette", json!("perceptual"));
    set(&mut app, id, "colors", json!(16));
    close(&mut app, id, true);
    image(&mut app, 300);
    let id = open(&mut app);
    assert_eq!(shown(&app, id), is("perceptual", 16, "primaries"));
}

/// Forced opens on None where the remembered one has no room. A choice made there is remembered, None left as it is isn't.
#[test]
fn a_forced_choice_replaces_the_one_that_did_not_fit() {
    for (chosen, remembered) in [(Some("blackWhite"), "blackWhite"), (Some("primaries"), "primaries"), (None, "web")] {
        let mut app = app();
        image(&mut app, 300);
        let id = open(&mut app);
        set(&mut app, id, "forced", json!("web"));
        close(&mut app, id, true);
        image(&mut app, 200);
        let id = open(&mut app);
        assert_eq!(shown(&app, id), is("exact", 200, "none"));
        if let Some(chosen) = chosen {
            set(&mut app, id, "forced", json!(chosen));
        }
        close(&mut app, id, true);
        image(&mut app, 300);
        let id = open(&mut app);
        assert_eq!(shown(&app, id), is("selective", 256, remembered), "{chosen:?}");
    }
}

/// Another palette is remembered without the number of colours and the None that Exact came with, and each of those by itself.
#[test]
fn another_palette_keeps_the_other_remembered_values() {
    for (colors, forced, remembered) in [(None, None, (32, "web")), (Some(16), None, (16, "web")), (None, Some("primaries"), (32, "primaries"))] {
        let mut app = app();
        image(&mut app, 300);
        let id = open(&mut app);
        for (key, value) in [("palette", json!("adaptive")), ("colors", json!(32)), ("forced", json!("web"))] {
            set(&mut app, id, key, value);
        }
        close(&mut app, id, true);
        image(&mut app, 200);
        let id = open(&mut app);
        assert_eq!(shown(&app, id), is("exact", 200, "none"));
        set(&mut app, id, "palette", json!("perceptual"));
        if let Some(colors) = colors {
            set(&mut app, id, "colors", json!(colors));
        }
        if let Some(forced) = forced {
            set(&mut app, id, "forced", json!(forced));
        }
        close(&mut app, id, true);
        image(&mut app, 300);
        let id = open(&mut app);
        assert_eq!(shown(&app, id), is("perceptual", remembered.0, remembered.1), "{colors:?} {forced:?}");
        close(&mut app, id, false);
    }
}

/// An image with transparency was not measured: it opens as before, and an Exact chosen there is remembered.
#[test]
fn an_image_with_transparency_opens_on_the_remembered_palette() {
    let mut app = app();
    transparent(&mut app);
    let id = open(&mut app);
    assert_eq!(shown(&app, id), is("selective", 256, "blackWhite"));
    set(&mut app, id, "palette", json!("exact"));
    close(&mut app, id, true);
    transparent(&mut app);
    let id = open(&mut app);
    assert_eq!(shown(&app, id).0, "exact");
    close(&mut app, id, false);
    image(&mut app, 300);
    let id = open(&mut app);
    assert_eq!(shown(&app, id).0, "selective", "not on a greyed Exact");
}

/// A remembered Exact gives way where it is greyed. It comes back on the next image that can have it, unless another
/// palette was picked meanwhile.
#[test]
fn a_remembered_exact_survives_an_image_that_greys_it() {
    for (picked, confirm, remembered) in [(None, true, "exact"), (None, false, "exact"), (Some("adaptive"), true, "adaptive")] {
        let mut app = app();
        transparent(&mut app);
        let id = open(&mut app);
        set(&mut app, id, "palette", json!("exact"));
        close(&mut app, id, true);
        image(&mut app, 300);
        let id = open(&mut app);
        assert_eq!(shown(&app, id).0, "selective", "not on a greyed Exact");
        if let Some(picked) = picked {
            set(&mut app, id, "palette", json!(picked));
        }
        close(&mut app, id, confirm);
        transparent(&mut app);
        let id = open(&mut app);
        assert_eq!(shown(&app, id).0, remembered, "{picked:?}, OK: {confirm}");
    }
}

/// Whether Exact can be picked in the Palette list of an image with `colors` colours, and what its entry says besides.
fn exact_entry(colors: usize) -> (bool, Option<String>) {
    let app = app();
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    image(h.state_mut(), colors);
    super::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    let list = |value: &str| h.query_all_by_role(Role::ComboBox).find(|node| node.value().as_deref() == Some(value));
    list("Exact").or_else(|| list("Local (Selective)")).expect("the Palette list").click();
    h.run_steps(3);
    let exact = h.query_all_by_role(Role::ListBoxOption).find(|n| n.accesskit_node().label().as_deref() == Some("Exact")).expect("Exact is listed");
    let node = exact.accesskit_node();
    (!node.is_disabled(), node.description())
}

#[test]
fn exact_is_greyed_above_256_colours() {
    let why = "The image has more than 256 colors";
    for (colors, entry) in [(4, (true, None)), (256, (true, None)), (257, (false, Some(why))), (300, (false, Some(why)))] {
        let (enabled, said) = exact_entry(colors);
        assert_eq!((enabled, said.as_deref()), entry, "{colors} colours");
    }
    let mut app = app();
    image(&mut app, 257);
    let error = app.run(COMMAND, json!({"palette": "exact"})).unwrap_err();
    assert!(error.contains("Exact needs 256 or fewer"), "{error}");
}

/// The editor of an action's step shows the values of the step, whatever image is open.
#[test]
fn a_recorded_step_opens_on_its_own_values() {
    let step = json!({"palette": "adaptive", "colors": 32, "forced": "primaries"});
    for colors in [4, 300] {
        let mut app = app();
        image(&mut app, colors);
        let id = crate::panels::actions::open_recorded_editor(&mut app, COMMAND, &step).unwrap();
        assert_eq!(shown(&app, id), is("adaptive", 32, "primaries"), "{colors} colours");
        close(&mut app, id, false);
        let id = crate::panels::actions::open_recorded_editor(&mut app, COMMAND, &json!({"palette": "exact"})).unwrap();
        assert_eq!(shown(&app, id).0, "exact", "{colors} colours");
        close(&mut app, id, false);
        let id = crate::panels::actions::open_recorded_editor(&mut app, COMMAND, &json!({})).unwrap();
        assert_eq!(shown(&app, id).0, "selective", "{colors} colours: a step without a palette");
    }
}

/// Exact can't hold more than 256 opaque colours, whatever the clear pixels count as and wherever they are.
#[test]
fn more_than_256_opaque_colours_grey_exact_beside_clear_pixels_too() {
    let mut app = app();
    for clear in [0, 399] {
        for (colors, palette) in [(300, "selective"), (200, "exact")] {
            app.run("file.new", json!({"width": 20, "height": 20, "background": "transparent"})).unwrap();
            app.sync_views();
            let id = open(&mut app);
            set(&mut app, id, "palette", json!("exact"));
            close(&mut app, id, true);
            image(&mut app, colors);
            app.run("layer.new.layerFromBackground", json!({})).unwrap();
            app.session
                .edit("fixture", |doc, active| {
                    doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(clear % 20, clear / 20, &[0.0; 4]);
                    Ok(())
                })
                .unwrap();
            app.sync_views();
            let id = open(&mut app);
            assert_eq!(shown(&app, id).0, palette, "{colors} colours, clear pixel {clear}");
            close(&mut app, id, false);
        }
    }
}
