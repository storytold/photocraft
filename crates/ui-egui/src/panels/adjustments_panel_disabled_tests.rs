//! The Adjustments panel greys each button whose command can't run now, and follows the document (#26481, #27419).

use craft::imaging::ui::adjust::AdjustmentKind;
use craft::layers::ui::tree::LayerTree;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type Panel = Harness<'static, Box<PhotocraftApp>>;

/// The Adjustments panel over `session`.
fn panel(session: photocraft_engine::Session) -> Panel {
    let app = PhotocraftApp::new(session, Default::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(320.0, 400.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            crate::i18n::with_language(crate::i18n::Lang::EN, || super::properties::adjustments::panel(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// Runs `commands` and shows the frames after them.
fn run(h: &mut Panel, commands: &[(&str, Value)]) {
    for (id, params) in commands {
        h.state_mut().session.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    h.run_steps(4);
}

/// Each kind whose button is greyed.
fn greyed(h: &Panel) -> Vec<AdjustmentKind> {
    let buttons: Vec<_> = h.get_all_by_role(Role::Button).map(|b| b.accesskit_node().is_disabled()).collect();
    assert_eq!(buttons.len(), AdjustmentKind::ALL.len(), "one button per kind");
    AdjustmentKind::ALL.into_iter().zip(buttons).filter_map(|(kind, off)| off.then_some(kind)).collect()
}

fn layers(h: &Panel) -> usize {
    h.state().session.active().unwrap().doc.layers.len()
}

const NEW: &str = "file.new";

/// One panel through documents of each mode: a button is greyed exactly when its command is refused, without
/// reopening the panel.
#[test]
fn the_buttons_follow_their_commands_through_document_and_mode_changes() {
    let mut h = panel(photocraft_engine::Session::new());
    assert_eq!(greyed(&h).len(), AdjustmentKind::ALL.len(), "no document: every button is greyed");

    let size = |mode: &str| json!({"width": 16, "height": 16, "mode": mode});
    let indexed = ("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"}));
    let bitmap = ("image.mode.bitmap", json!({"method": "threshold"}));
    // The document, and whether it takes a Color Balance layer.
    let documents = [
        ("RGB", vec![(NEW, size("rgb"))], true),
        ("CMYK", vec![(NEW, size("cmyk"))], true),
        ("Lab", vec![(NEW, size("lab"))], true),
        ("Grayscale", vec![(NEW, size("grayscale"))], false),
        ("Bitmap, from the Grayscale document", vec![bitmap], false),
        ("Indexed", vec![(NEW, size("rgb")), indexed], false),
        ("Multichannel", vec![(NEW, size("cmyk")), ("image.mode.multichannel", json!({}))], false),
    ];
    for (name, commands, balance) in documents {
        run(&mut h, &commands);
        let greyed = greyed(&h);
        let refused: Vec<_> =
            AdjustmentKind::ALL.into_iter().filter(|k| !crate::menus::is_enabled(h.state(), &format!("layer.newAdjustmentLayer.{}", k.key()))).collect();
        assert_eq!(greyed, refused, "{name}");
        assert_eq!(greyed.contains(&AdjustmentKind::ColorBalance), !balance, "{name}: Color Balance");
    }
}

/// A greyed button tells why, and a click on it adds nothing; an enabled one still adds its layer.
#[test]
fn a_greyed_button_says_why_and_adds_no_layer() {
    let mut h = panel(photocraft_engine::Session::new());
    run(&mut h, &[(NEW, json!({"width": 16, "height": 16, "mode": "grayscale"}))]);
    let before = layers(&h);
    let why = h.state().session.disabled_reason("layer.newAdjustmentLayer.colorBalance").expect("Grayscale refuses Color Balance");
    let balance = h.get_by_role_and_label(Role::Button, "Color Balance");
    assert_eq!(balance.accesskit_node().description(), Some(why), "the command's reason");
    balance.click();
    h.run_steps(4);
    assert_eq!(layers(&h), before, "the greyed button adds nothing");
    h.get_by_role_and_label(Role::Button, "Levels").click();
    h.run_steps(4);
    assert_eq!(layers(&h), before + 1, "Levels is live in Grayscale");
    let st = h.state().session.active().unwrap();
    let added = &st.doc.layer(st.active_layer.unwrap()).unwrap().name;
    assert!(added.starts_with("Levels"), "the Levels button adds a Levels layer, not {added}");
}

/// An open transform box greys every kind, as it greys the Layer menu; the panel's buttons and the Layers panel's
/// new-adjustment menu both tell to finish it first.
#[test]
fn an_open_transform_box_greys_every_kind_and_says_why() {
    let mut h = panel(photocraft_engine::Session::new());
    run(&mut h, &[(NEW, json!({"width": 16, "height": 16})), ("layer.new.layer", json!({})), ("edit.fill", json!({"color": "#b04020"}))]);
    assert!(greyed(&h).is_empty(), "RGB takes every kind");
    let live = super::region_versions::panel(h.state(), "adjustments");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "Free Transform opens a box");

    let why = crate::transform_tool::COMMIT_FIRST;
    assert_eq!(greyed(&h).len(), AdjustmentKind::ALL.len());
    for button in h.get_all_by_role(Role::Button) {
        assert_eq!(button.accesskit_node().description().as_deref(), Some(why));
    }
    let app = h.state();
    let tree = super::layers_tree::PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
    let menu = tree.footer().adjustment_menu;
    for entry in menu.iter().filter(|e| e.value().is_some()) {
        assert_eq!(entry.why_disabled().map(|l| l.as_str()), Some(why), "{:?}", entry.value());
    }

    // The dock replays a panel whose version stands, and Cancel runs no command.
    let shut = super::region_versions::panel(h.state(), "adjustments");
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    assert!(greyed(&h).is_empty(), "cancelled: every kind is live again");
    assert_ne!(super::region_versions::panel(h.state(), "adjustments"), shut, "the dock draws the panel again");
    assert_ne!(live, shut);
}

/// The reason names the running job, so the panel is drawn again when another job takes its place without a command
/// or a document edit, as when a queued place fails and the next one starts.
#[test]
fn the_reason_follows_the_job_that_runs_now() {
    let mut h = panel(photocraft_engine::Session::new());
    run(&mut h, &[(NEW, json!({"width": 16, "height": 16}))]);
    // A stepped job stays running until it is polled, which the panel alone does not do.
    h.state_mut().session.set_cooperative_jobs(true);
    let mut shown = Vec::new();
    for name in ["first.png", "second.png"] {
        let session = &mut h.state_mut().session;
        if let Some(job) = session.active_job() {
            assert!(session.cancel_job(job.id), "the job before is cancelled");
        }
        session.start_place_bytes(name, Vec::new(), None, json!({})).unwrap();
        h.run_steps(4);
        let why = h.state().session.disabled_reason("layer.newAdjustmentLayer.levels").expect("a running job refuses Levels");
        assert!(why.contains(name), "{why}");
        let levels = h.get_by_role_and_label(Role::Button, "Levels");
        assert_eq!(levels.accesskit_node().description(), Some(why));
        shown.push(super::region_versions::panel(h.state(), "adjustments"));
    }
    assert_ne!(shown[0], shown[1], "the dock draws the panel again");
}
