use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerContent;
use serde_json::json;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A red rectangle, as a vector app copies it: the SVG with a bitmap of it beside.
const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="6" height="4"><rect width="6" height="4" fill="#ff0000"/></svg>"##;

fn bitmap() -> (u32, u32, Vec<u8>) {
    (6, 4, [255, 0, 0, 255].repeat(24))
}

/// An app whose clipboard holds the rectangle's bitmap, with or without its SVG.
fn setup(with_svg: bool) -> Box<PhotocraftApp> {
    setup_with(with_svg, true)
}

/// An app whose clipboard holds the rectangle's SVG and its bitmap, each or not.
fn setup_with(with_svg: bool, with_bitmap: bool) -> Box<PhotocraftApp> {
    let services = crate::Services {
        clipboard_get_svg: Some(Box::new(move || Ok(with_svg.then(|| SVG.to_vec())))),
        clipboard_get_image: Some(Box::new(move || Ok(with_bitmap.then(bitmap)))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 20, "height": 16})).unwrap();
    app
}

fn active_content(app: &PhotocraftApp) -> &LayerContent {
    let st = app.session.active().unwrap();
    &st.doc.layer(st.active_layer.unwrap()).unwrap().content
}

fn layer_count(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

/// Edit › Paste of another app's vector art asks first; each answer makes that kind of layer or a path.
#[test]
fn paste_of_vector_art_asks_and_each_choice_makes_its_kind() {
    for (choice, check) in [
        (None, (|c: &LayerContent| matches!(c, LayerContent::Smart(_))) as fn(&LayerContent) -> bool),
        (Some("shape"), |c| matches!(c, LayerContent::Shape(_))),
        (Some("pixels"), |c| matches!(c, LayerContent::Raster(_))),
    ] {
        let mut app = setup(true);
        let ctx = app.ctx().clone();
        let layers = layer_count(&app);
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "{choice:?}: Paste asks before pasting vector art");
        assert_eq!(layer_count(&app), layers, "{choice:?}: nothing is pasted while the dialog is open");
        let id = app.framework.dialogs.stack().top().unwrap();
        if let Some(choice) = choice {
            app.framework.dialogs.set_json_field(&ctx, id, KEY, json!(choice)).unwrap();
        }
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        assert_eq!(layer_count(&app), layers + 1, "{choice:?}");
        assert!(check(active_content(&app)), "{choice:?}: made {:?}", active_content(&app));
    }
    let mut app = setup(true);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!("path")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.paths.len(), 1, "Path adds a path");
}

#[test]
fn default_vector_paste_centres_on_selection_then_view() {
    use photocraft_engine::actions_cmds::ActionsExt;

    for with_selection in [true, false] {
        let mut app = setup(true);
        let ctx = app.ctx().clone();
        let view_center = [15, 11];
        let i = app.session.active_index().unwrap();
        app.ui.views[i].center = view_center.map(|v| v as f32);
        let expected = if with_selection {
            app.run("select.rect", json!({"x": 2, "y": 3, "width": 8, "height": 6})).unwrap();
            [6, 6]
        } else {
            view_center
        };
        app.run("actions.record", json!({"name": "Paste vector"})).unwrap();
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        let id = app.framework.dialogs.stack().top().unwrap();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

        let state = app.session.active().unwrap();
        let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Smart(_)));
        let bounds = layer.surface().unwrap().content_bounds();
        assert_eq!([bounds.x0 + bounds.x1, bounds.y0 + bounds.y1], expected.map(|v| v * 2), "bounds with selection={with_selection}");
        app.run("actions.stop", json!({})).unwrap();
        let action = app.session.actions().list.actions().iter().find(|action| action.name == "Paste vector").unwrap();
        assert_eq!(action.steps[0].params, json!({KEY: SMART}));
    }
}

#[test]
fn pixels_falling_back_to_the_bitmap_centres_on_selection() {
    let mut app = setup(true);
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 2, "y": 3, "width": 8, "height": 6})).unwrap();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!("pixels")).unwrap();
    app.services.clipboard_get_svg = Some(Box::new(|| Err("the clipboard SVG is busy".into())));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

    let LayerContent::Raster(surface) = active_content(&app) else { panic!("Pixels must paste the bitmap") };
    let bounds = surface.content_bounds();
    assert_eq!([bounds.x0 + bounds.x1, bounds.y0 + bounds.y1], [12, 12], "the bitmap is centred on the selection");
}

/// A choice the art refuses (Shape on art of two shapes) keeps the dialog open with the reason, so another
/// choice can be made; nothing is pasted and nothing remembered.
#[test]
fn a_choice_the_art_refuses_keeps_the_dialog_open() {
    const TWO: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="6" height="4"><rect width="3" height="4" fill="#ff0000"/><rect x="3" width="3" height="4" fill="#0000ff"/></svg>"##;
    let services = crate::Services {
        clipboard_get_svg: Some(Box::new(|| Ok(Some(TWO.to_vec())))),
        clipboard_get_image: Some(Box::new(|| Ok(Some(bitmap())))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 20, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    let layers = layer_count(&app);
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!("shape")).unwrap();
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "Shape is refused for art of two shapes");
    assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "the dialog stays open");
    assert_eq!(layer_count(&app), layers, "nothing is pasted");
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!("pixels")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(layer_count(&app), layers + 1, "another choice pastes");
}

/// A bitmap from another app, and a copy made in PhotoCraft, paste at once as before.
#[test]
fn pixels_without_svg_and_internal_copies_paste_without_asking() {
    let mut app = setup(false);
    let ctx = app.ctx().clone();
    let layers = layer_count(&app);
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    assert!(!app.framework.dialogs.is_open::<HostedParamDialog>());
    assert_eq!(layer_count(&app), layers + 1);
    assert!(matches!(active_content(&app), LayerContent::Raster(_)));

    let mut app = setup(true);
    let ctx = app.ctx().clone();
    // A paste with params (an action step, a script) never asks.
    app.run(COMMAND, json!({"as": "shape"})).unwrap();
    assert!(!app.framework.dialogs.is_open::<HostedParamDialog>());
    app.run("edit.copy", json!({})).unwrap();
    let layers = layer_count(&app);
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    assert!(!app.framework.dialogs.is_open::<HostedParamDialog>(), "an in-app copy is not another app's vector art");
    assert_eq!(layer_count(&app), layers + 1);
}

/// Vector art copied with no bitmap beside it (an SVG-only clipboard) asks too; Paste had nothing
/// to paste from it before.
#[test]
fn an_svg_only_clipboard_asks_and_pastes_the_vector_art() {
    let mut app = setup_with(true, false);
    let ctx = app.ctx().clone();
    let layers = layer_count(&app);
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "Paste asks about SVG copied without a bitmap");
    let id = app.framework.dialogs.stack().top().unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(layer_count(&app), layers + 1);
    assert!(matches!(active_content(&app), LayerContent::Smart(_)), "made {:?}", active_content(&app));
}

/// In the Quick Mask none of the dialog's choices can paste, so Paste takes the bitmap into it at
/// once, as it did before the dialog.
#[test]
fn a_paste_into_the_quick_mask_does_not_ask() {
    let mut app = setup(true);
    let ctx = app.ctx().clone();
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.quick_mask.is_some(), "the fixture is in the Quick Mask");
    let layers = layer_count(&app);
    let steps = app.session.active().unwrap().history.past_len();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    assert!(!app.framework.dialogs.is_open::<HostedParamDialog>(), "no dialog whose every choice is refused here");
    assert_eq!(layer_count(&app), layers, "the bitmap goes into the Quick Mask, not onto a new layer");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "the bitmap is pasted");
}

/// In a locked group, where the dialog's layer choices would be refused after OK, Paste takes the
/// bitmap as it did before it asked (review on #24323).
#[test]
fn a_paste_into_a_locked_group_does_not_ask() {
    let mut app = setup(true);
    let ctx = app.ctx().clone();
    let inner = photocraft_doc::LayerId(app.run("layer.new.layer", json!({"name": "Inner"})).unwrap()["layer"].as_u64().unwrap());
    app.session
        .edit("setup", |doc, _| {
            let layer = doc.remove(inner).unwrap();
            let group = photocraft_doc::Group { children: vec![layer], expanded: true, artboard: None, frame_stroke: None };
            let mut group = photocraft_doc::Layer::new("Locked", LayerContent::Group(group));
            group.locks.all = true;
            doc.layers.push(group);
            Ok(())
        })
        .unwrap();
    app.run("layer.select", json!({"layer": inner.0})).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    assert!(!app.framework.dialogs.is_open::<HostedParamDialog>(), "no dialog whose layer choices are refused here");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "the bitmap is pasted");
}

/// OK pastes what the dialog asked about: another app's newer SVG, or another document made active while the dialog
/// is open, refuses the OK and pastes nothing; the dialog stays open (review on #24323).
#[test]
fn ok_refuses_a_changed_clipboard_or_document() {
    use std::sync::{Arc, Mutex};
    let svg = Arc::new(Mutex::new(SVG.to_vec()));
    let read = svg.clone();
    let services = crate::Services {
        clipboard_get_svg: Some(Box::new(move || Ok(Some(read.lock().unwrap().clone())))),
        clipboard_get_image: Some(Box::new(|| Ok(Some(bitmap())))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 20, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    let layers = layer_count(&app);

    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    *svg.lock().unwrap() = String::from_utf8_lossy(SVG).replace("#ff0000", "#0000ff").into_bytes();
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "the clipboard's SVG is not the one asked about");
    assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "the dialog stays open");
    assert_eq!(layer_count(&app), layers, "nothing is pasted");
    *svg.lock().unwrap() = SVG.to_vec();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(layer_count(&app), layers + 1, "the same SVG pastes");

    let first = app.session.active().unwrap().doc.id;
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    app.run("file.new", json!({"width": 20, "height": 16})).unwrap();
    let other = app.session.active().unwrap().doc.id;
    let (layers_first, layers_other) = (app.session.documents().iter().find(|st| st.doc.id == first).unwrap().doc.layers.len(), layer_count(&app));
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "the active document is not the one asked about");
    assert_eq!(app.session.active().unwrap().doc.id, other);
    assert_eq!(layer_count(&app), layers_other, "nothing is pasted into the other document");
    assert_eq!(app.session.documents().iter().find(|st| st.doc.id == first).unwrap().doc.layers.len(), layers_first);
}

/// A clipboard read that fails says nothing about the clipboard: OK does not report it as "The clipboard changed", and a
/// failed read while the dialog opens does not leave OK refused until the dialog is reopened.
#[test]
fn a_failed_clipboard_read_is_not_reported_as_a_changed_clipboard() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let busy = Arc::new(AtomicBool::new(false));
    // Reads that still succeed before the next failing one; `None` fails none.
    let fail_after: Arc<Mutex<Option<usize>>> = Arc::new(Mutex::new(None));
    let (busy_read, fail_read) = (busy.clone(), fail_after.clone());
    let services = crate::Services {
        clipboard_get_svg: Some(Box::new(move || {
            let mut next = fail_read.lock().unwrap();
            let fails = match next.as_mut() {
                Some(0) => {
                    *next = None;
                    true
                }
                Some(n) => {
                    *n -= 1;
                    false
                }
                None => false,
            };
            if fails || busy_read.load(Ordering::SeqCst) { Err("the clipboard is busy".to_string()) } else { Ok(Some(SVG.to_vec())) }
        })),
        clipboard_get_image: Some(Box::new(|| Ok(Some(bitmap())))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 20, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    let layers = layer_count(&app);

    // The read at OK fails: whatever it answers, it is not that the clipboard changed.
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    busy.store(true, Ordering::SeqCst);
    if let Err(error) = crate::dialogs::confirm(&mut app, &ctx, id) {
        assert!(!error.contains("clipboard changed"), "a failed read is not a change: {error}");
        assert_eq!(layer_count(&app), layers, "a refused OK pastes nothing");
    }
    busy.store(false, Ordering::SeqCst);
    if app.framework.dialogs.is_open::<HostedParamDialog>() {
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    }
    assert_eq!(layer_count(&app), layers + 1, "OK pastes once the read works");

    // Only the dialog's own read fails (the second one, after Paste's): nothing is captured, so OK is not refused for it.
    *fail_after.lock().unwrap() = Some(1);
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(layer_count(&app), layers + 2, "OK pastes although the dialog's read failed");
}

/// The dialog drawn, as a user sees it after Edit › Paste of the rectangle.
fn harness() -> (H, DialogId) {
    let mut app = setup(true);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_max_steps(64)
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    (h, id)
}

/// The Paste As value the dialog `id` holds, as automation and OK read it.
fn chosen(h: &H, id: DialogId) -> Option<String> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|form| form.fields().text(KEY).map(str::to_owned))
}

/// A choice clicked in the dialog is its value and the one OK pastes; after that paste succeeds,
/// the next Paste opens on it.
#[test]
fn the_clicked_choice_is_pasted_and_opens_the_next_paste() {
    let (mut h, id) = harness();
    h.get_by_role_and_label(Role::RadioButton, "Shape Layer").click();
    h.run_steps(4);
    assert_eq!(chosen(&h, id).as_deref(), Some("shape"), "the click sets the dialog's value");
    let layers = layer_count(h.state());
    h.get_by_role_and_label(Role::Dialog, "Paste").get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(!h.state().framework.dialogs.is_open::<HostedParamDialog>(), "OK closes the dialog");
    assert_eq!(layer_count(h.state()), layers + 1);
    assert!(matches!(active_content(h.state()), LayerContent::Shape(_)), "made {:?}", active_content(h.state()));

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(4);
    let id = h.state().framework.dialogs.stack().top().unwrap();
    assert_eq!(chosen(&h, id).as_deref(), Some("shape"), "the next Paste opens on the last successful choice");
}

/// A smart object paste that runs as a background job is remembered only once it lands: a cancelled one leaves the
/// last choice that pasted, one that lands opens the next Paste on Smart Object.
#[test]
fn a_background_smart_paste_is_remembered_only_when_it_lands() {
    let (mut h, _) = harness();
    let ctx = h.ctx.clone();
    let paste = |h: &mut H, choice: &str| {
        h.get_by_role_and_label(Role::RadioButton, choice).click();
        h.run_steps(4);
        h.get_by_role_and_label(Role::Dialog, "Paste").get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
    };
    let reopen = |h: &mut H| {
        crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
        h.run_steps(4);
        h.state().framework.dialogs.stack().top().unwrap()
    };
    let settle = |h: &mut H| {
        // No deadline of its own: the test runner's timeout catches a job that never ends.
        // A cancelled job is gone at once; its end is still reported at the next tick.
        crate::jobs_ui::tick(h.state_mut(), &ctx);
        while h.state().session.has_jobs() {
            std::thread::sleep(std::time::Duration::from_millis(1));
            crate::jobs_ui::tick(h.state_mut(), &ctx);
        }
    };
    paste(&mut h, "Shape Layer");
    h.state_mut().background_jobs = true;

    reopen(&mut h);
    paste(&mut h, "Smart Object");
    let job = h.state().jobs.last_started.filter(|_| h.state().session.has_jobs()).expect("the smart object paste runs in the background");
    assert!(h.state_mut().session.cancel_job(job), "the paste is cancelled");
    settle(&mut h);
    assert!(h.state().jobs.paste_choices.is_empty(), "the job's end ends the wait");
    let id = reopen(&mut h);
    assert_eq!(chosen(&h, id).as_deref(), Some("shape"), "a cancelled paste is not remembered");

    let layers = layer_count(h.state());
    paste(&mut h, "Smart Object");
    settle(&mut h);
    assert_eq!(layer_count(h.state()), layers + 1, "the smart object paste lands");
    let id = reopen(&mut h);
    assert_eq!(chosen(&h, id).as_deref(), Some(SMART), "a paste that landed is remembered");
}

/// A copy made in PhotoCraft that stays off the OS clipboard (Export Clipboard off) is newer than the SVG there when
/// Paste first looks (Copy doesn't read the OS clipboard, so its age is unknown): the copy pastes at once. Vector art
/// another app copies after that read asks.
#[test]
fn svg_copied_after_an_unexported_copy_asks() {
    for observed_before_copy in [false, true] {
        let svg = std::sync::Arc::new(std::sync::Mutex::new(observed_before_copy.then(|| SVG.to_vec())));
        let read = svg.clone();
        let services = crate::Services {
            clipboard_get_svg: Some(Box::new(move || Ok(read.lock().unwrap().clone()))),
            clipboard_get_image: Some(Box::new(|| Ok(None))),
            ..Default::default()
        };
        let mut app = Box::new(PhotocraftApp::new(photocraft_engine::Session::new(), services));
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width": 20, "height": 16})).unwrap();
        if observed_before_copy {
            app.run(COMMAND, json!({"as": "pixels"})).unwrap();
        }
        app.run("select.all", json!({})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        *svg.lock().unwrap() = Some(SVG.to_vec());
        let layers = layer_count(&app);
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        assert!(!app.framework.dialogs.is_open::<HostedParamDialog>(), "the SVG there at the first Paste is older than the copy");
        assert_eq!(layer_count(&app), layers + 1, "the copy pastes at once");
        *svg.lock().unwrap() = Some([SVG, b" "].concat());
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "SVG copied in another app after that read asks");
        assert_eq!(layer_count(&app), layers + 1, "nothing is pasted while the dialog is open");
    }
}

/// Vector art already on the OS clipboard, never pasted, is older than a copy made in PhotoCraft that stays off the
/// OS clipboard (Export Clipboard off): Paste takes the copy at once and doesn't offer the older SVG.
#[test]
fn unseen_svg_from_before_an_unexported_copy_does_not_ask() {
    let mut app = setup_with(true, false);
    let ctx = app.ctx().clone();
    app.session.edit_prefs(|prefs| prefs.general.export_clipboard = false);
    app.run("select.all", json!({})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    let layers = layer_count(&app);
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    assert!(!app.framework.dialogs.is_open::<HostedParamDialog>(), "the SVG there before the copy is older than it");
    assert_eq!(layer_count(&app), layers + 1, "the copy pastes at once");
    assert!(matches!(active_content(&app), LayerContent::Raster(_)), "made {:?}", active_content(&app));
}

/// A copy made in PhotoCraft that reached the OS clipboard replaced its SVG there; vector art another app copies
/// after it asks, even when the bitmap beside it has the same pixels as the copy.
#[test]
fn svg_copied_after_a_mirrored_copy_asks_even_with_the_same_pixels() {
    type Bitmap = Option<(u32, u32, Vec<u8>)>;
    let os_svg = std::sync::Arc::new(std::sync::Mutex::new(None::<Vec<u8>>));
    let os_bitmap = std::sync::Arc::new(std::sync::Mutex::new(None::<(u32, u32, Vec<u8>)>));
    let (svg_read, svg_set, bitmap_read, bitmap_set) = (os_svg.clone(), os_svg.clone(), os_bitmap.clone(), os_bitmap.clone());
    let services = crate::Services {
        clipboard_get_svg: Some(Box::new(move || Ok(svg_read.lock().unwrap().clone()))),
        clipboard_get_image: Some(Box::new(move || Ok::<Bitmap, String>(bitmap_read.lock().unwrap().clone()))),
        clipboard_set_image: Some(Box::new(move |w: u32, h: u32, px: &[u8]| {
            // Writing the clipboard replaces every format on it.
            *svg_set.lock().unwrap() = None;
            *bitmap_set.lock().unwrap() = Some((w, h, px.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = Box::new(PhotocraftApp::new(photocraft_engine::Session::new(), services));
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 6, "height": 4})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    assert_eq!(os_bitmap.lock().unwrap().as_ref().map(|(w, h, _)| (*w, *h)), Some((6, 4)), "the copy reached the OS clipboard");
    let pasted = crate::menus::invoke(&mut app, &ctx, COMMAND, json!({}));
    assert!(pasted.is_ok() && !app.framework.dialogs.is_open::<HostedParamDialog>(), "a mirrored copy pastes at once");

    // Another app copies the same red rectangle: its SVG, and a bitmap with the copy's pixels.
    *os_svg.lock().unwrap() = Some(SVG.to_vec());
    assert_eq!(os_bitmap.lock().unwrap().as_ref().map(|(_, _, px)| px.clone()), Some(bitmap().2), "the bitmaps match");
    let layers = layer_count(&app);
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "SVG copied after the mirrored copy asks");
    assert_eq!(layer_count(&app), layers, "nothing is pasted while the dialog is open");
}

/// Record Again on a recorded Paste step: OK pastes the chosen kind and stores it in the step.
#[test]
fn record_again_on_a_paste_step_pastes_and_stores_the_choice() {
    use craft::automation::ui::actions::{ActionSelection, ActionsPanelCommands};
    use craft::ui::runtime::commands::CommandRef;
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};

    let mut app = setup(true);
    app.background_jobs = false;
    // Recording the step pasted once, which also took the OS clipboard into the session.
    app.run(COMMAND, json!({"as": "shape"})).unwrap();
    let mut action = Action::new("A", vec![ActionStep::new(COMMAND, json!({"as": "shape"}))]);
    action.disabled.insert(0);
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Step(0, 0));
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(3);
    let ctx = h.ctx.clone();
    assert!(crate::actions::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
    h.run_steps(3);
    let id = h.state().framework.dialogs.stack().top().unwrap_or_else(|| panic!("the editor opened: {}", h.state().ui.status));
    assert_eq!(chosen(&h, id).as_deref(), Some("shape"), "the editor opens on the recorded choice");
    let layers = layer_count(h.state());
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, KEY, json!("pixels")).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(!h.state().framework.dialogs.is_open::<HostedParamDialog>(), "OK closes the editor");
    assert_eq!(layer_count(h.state()), layers + 1, "the recorded step pastes");
    assert!(matches!(active_content(h.state()), LayerContent::Raster(_)), "made {:?}", active_content(h.state()));
    let step = h.state().session.actions().list.action(0).unwrap().steps[0].params.clone();
    assert_eq!(step["as"], "pixels", "the step holds the new choice");
}
