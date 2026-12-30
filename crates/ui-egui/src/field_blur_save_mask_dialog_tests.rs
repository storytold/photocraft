//! #29925: Field Blur's "Save Mask to Channels" checkbox. It is off on every opening, also after OK with it ticked; ticked,
//! OK adds the "Blur Mask" channel and the preview shows the blur alone.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = crate::blur_pins::COMMAND;
const LABEL: &str = "Save Mask to Channels";

/// Red stripes on white, on request in a smart object, with the dialogs on screen.
fn app(smart: bool) -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    app.session
        .edit("stripes", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for x in (0..80).step_by(8) {
                surface.fill_rect(Rect::new(x, 0, x + 4, 60), &[1.0, 0.0, 0.0, 1.0]);
            }
            Ok(())
        })
        .unwrap();
    if smart {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1300.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), COMMAND).expect("the dialog opens");
    h.run_steps(4);
    id
}

fn ticked(h: &App) -> bool {
    let node = h.get_by_role_and_label(Role::CheckBox, LABEL);
    node.accesskit_node().toggled() == Some(Toggled::True)
}

/// What the open dialog gives its command for Save Mask to Channels.
fn sent(h: &App, id: DialogId) -> Option<Value> {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    crate::filter_dialog::command_params(COMMAND, dialog.fields()).get("saveMask").cloned()
}

fn masks(h: &App) -> usize {
    h.state().session.active().unwrap().doc.channels.iter().filter(|c| c.name == photocraft_engine::filters::BLUR_MASK).count()
}

#[test]
fn the_checkbox_is_off_on_every_opening_and_ok_saves_the_mask() {
    let mut h = app(false);
    let id = open(&mut h);
    assert!(!ticked(&h), "off on the first opening");
    assert_ne!(sent(&h, id), Some(json!(true)));
    h.get_by_role_and_label(Role::CheckBox, LABEL).click();
    h.run_steps(4);
    assert!(ticked(&h));
    assert_eq!(sent(&h, id), Some(json!(true)));
    h.get_by_label("OK").click();
    h.run_steps(5);
    assert_eq!(masks(&h), 1, "OK added the channel");

    let id = open(&mut h);
    assert!(!ticked(&h), "off again after OK with it ticked");
    assert_ne!(sent(&h, id), Some(json!(true)));
    h.get_by_label("OK").click();
    h.run_steps(5);
    assert_eq!(masks(&h), 1, "OK without it adds no channel");
}

#[test]
fn cancel_adds_no_channel() {
    let mut h = app(false);
    open(&mut h);
    h.get_by_role_and_label(Role::CheckBox, LABEL).click();
    h.run_steps(4);
    h.get_by_label("Cancel").click();
    h.run_steps(5);
    assert_eq!(masks(&h), 0);
}

/// The preview leaves the mask to OK, so a Smart Object still previews its blur with the box ticked.
#[test]
fn the_preview_shows_the_blur_on_a_smart_object_with_the_box_ticked() {
    let mut h = app(true);
    open(&mut h);
    h.get_by_role_and_label(Role::CheckBox, LABEL).click();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx).expect("a preview");
    let result = h.state().filter_preview.as_ref().and_then(|preview| preview.result.clone());
    let result = result.expect("the filter ran in the preview");
    assert!(result.channels.iter().all(|c| c.name != photocraft_engine::filters::BLUR_MASK), "the preview adds no channel");
    // The blur ran: the pixel at a stripe's edge (red up to x = 3, white from x = 4) is no longer the source's.
    let source = photocraft_compose::flatten(&h.state().session.active().unwrap().doc);
    let shown = photocraft_compose::flatten(&result);
    let at = 30 * 80 + 4;
    assert_ne!(shown.px[at], source.px[at], "the preview blurs the stripes");
}
