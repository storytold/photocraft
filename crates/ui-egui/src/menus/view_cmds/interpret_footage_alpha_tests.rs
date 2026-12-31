//! #27141: Interpret Footage dialog — Alpha Channel group, order, defaults, greyed states, and Matte Color picker.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const INTERPRET: &str = "layer.videoLayers.interpretFootage";

fn tmpdir(tag: &str) -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("pc-interpret-alpha-ui-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

fn write_png(path: &str, with_alpha: bool) {
    let img = if with_alpha {
        let mut data = Vec::with_capacity(4 * 2 * 4);
        for _y in 0..2 {
            for x in 0..4 {
                data.extend_from_slice(if x < 2 { &[100, 0, 0, 128] } else { &[0, 0, 0, 0] });
            }
        }
        Image::from_u8(4, 2, ChannelLayout::Rgba, data).unwrap()
    } else {
        Image::from_u8(4, 2, ChannelLayout::Rgb, [102, 51, 25].repeat(8)).unwrap()
    };
    let bytes = photocraft_codecs::encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn harness(path: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let path = path.to_owned();
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
        app.run("layer.videoLayers.newVideoLayerFromFile", json!({"path": path})).unwrap();
        app
    });
    h.run_steps(3);
    h
}

fn open(h: &mut Harness<'_, Box<PhotocraftApp>>) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, INTERPRET, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open");
    h.run_steps(4);
    id
}

fn fields(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).unwrap()
}

fn disabled(h: &Harness<'_, Box<PhotocraftApp>>, role: Role, label: &str) -> bool {
    h.get_by_role_and_label(role, label).accesskit_node().is_disabled()
}

#[test]
fn footage_without_alpha_greys_group_and_shows_ignore() {
    let dir = tmpdir("no-alpha");
    let f = format!("{dir}/frame_001.png");
    write_png(&f, false);

    let mut h = harness(&f);
    let id = open(&mut h);

    assert_eq!(fields(h.state(), id)["alpha"], json!("ignore"));
    for label in ["Ignore", "Straight - Unmatted", "Premultiplied - Matte"] {
        assert!(disabled(&h, Role::RadioButton, label), "{label} must be disabled without alpha");
    }
    assert!(disabled(&h, Role::ColorWell, "Matte Color"), "Matte Color swatch must be disabled without alpha");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn footage_with_alpha_order_defaults_swatch_enablement_and_commit_on_ok() {
    let dir = tmpdir("with-alpha");
    let f = format!("{dir}/frame_001.png");
    write_png(&f, true);

    let mut h = harness(&f);
    let id = open(&mut h);

    // Order of radios in the Interpret Footage dialog: Ignore, Straight - Unmatted, Premultiplied - Matte.
    let dialog = h.get_by_role_and_label(Role::Dialog, "Interpret Footage");
    let radios: Vec<String> = dialog.query_all_by_role(Role::RadioButton).filter_map(|n| n.accesskit_node().label()).collect();
    assert_eq!(radios, vec!["Ignore", "Straight - Unmatted", "Premultiplied - Matte"]);

    // Fresh layer shows Straight - Unmatted, group enabled, swatch disabled.
    assert_eq!(fields(h.state(), id)["alpha"], json!("straight"));
    for label in ["Ignore", "Straight - Unmatted", "Premultiplied - Matte"] {
        assert!(!disabled(&h, Role::RadioButton, label), "{label} must be enabled with alpha");
    }
    assert!(disabled(&h, Role::ColorWell, "Matte Color"), "Matte Color swatch disabled on Straight");

    // Switching to Ignore keeps swatch disabled.
    h.get_by_role_and_label(Role::RadioButton, "Ignore").click();
    h.run_steps(2);
    assert!(disabled(&h, Role::ColorWell, "Matte Color"), "Matte Color swatch disabled on Ignore");

    // Switching to Premultiplied - Matte enables swatch, does NOT change canvas yet.
    let before_doc = h.state().session.active().unwrap().doc.clone();
    h.get_by_role_and_label(Role::RadioButton, "Premultiplied - Matte").click();
    h.run_steps(2);
    assert!(!disabled(&h, Role::ColorWell, "Matte Color"), "Matte Color swatch enabled on Premultiplied");
    assert!(std::sync::Arc::ptr_eq(&h.state().session.active().unwrap().doc, &before_doc), "changing dialog does not edit canvas before OK");

    // Clicking the swatch opens Color Picker (Matte Color).
    h.get_by_role_and_label(Role::ColorWell, "Matte Color").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Dialog, "Color Picker (Matte Color)").is_some(), "swatch opens Color Picker (Matte Color)");

    // Close picker and set matte via dialog field, then confirm OK.
    let picker = h.state().framework.dialogs.open_dialogs().into_iter().last().unwrap().id;
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, picker).unwrap();
    h.run_steps(2);

    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "matte", json!([1.0, 1.0, 1.0])).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);

    // Re-opening shows stored Premultiplied setting and white matte.
    let id2 = open(&mut h);
    assert_eq!(fields(h.state(), id2)["alpha"], json!("premultiplied"));
    assert_eq!(fields(h.state(), id2)["matte"], json!([1.0, 1.0, 1.0]));
    assert!(!disabled(&h, Role::ColorWell, "Matte Color"), "swatch enabled when reopening on Premultiplied");

    let _ = std::fs::remove_dir_all(&dir);
}
