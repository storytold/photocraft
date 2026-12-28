//! #30287: the Flame Type menu lists one along the path, several along the path, several in one
//! direction, several directed by the path, several at various angles and candle, in that order.
//! Every value the command accepts draws a type of its own, and the dialog remembers the type by
//! its name.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, ParamKind};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const CMD: &str = "filter.render.flame";

/// The reference order, as command values.
const ORDER: [&str; 6] = [
    "oneFlameAlongPath",
    "multipleFlamesAlongPath",
    "multipleFlamesOneDirection",
    "multipleFlamesPathDirections",
    "multipleFlamesVariousLength",
    "candleLight",
];

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let id = crate::dialogs::filter_dialog::open(app, CMD).unwrap();
    passes(app, 2);
    id
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn flame_type(app: &PhotocraftApp, id: DialogId) -> Value {
    serde_json::to_value(fields_of(app, id)).unwrap().get("flameType").cloned().unwrap_or(Value::Null)
}

#[test]
fn the_menu_lists_the_six_types_in_the_reference_order() {
    let mut app = new_app();
    let spec = photocraft_engine::commands::find(CMD).unwrap();
    let rows = crate::dialogs::filter_dialog::params(&mut app, CMD, spec.params);
    let row = rows.into_iter().find(|p| p.key == "flameType").expect("a Flame Type row");
    let ParamKind::Choice { options, .. } = row.kind else { panic!("Flame Type is a menu") };
    let ids: Vec<String> = options.into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, ORDER.map(String::from).to_vec());
}

/// FNV-1a over the bits of the layer's pixels.
fn pixel_hash(app: &PhotocraftApp) -> u64 {
    let st = app.session.active().unwrap();
    let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 64, 64));
    px.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01b3))
}

/// Every value draws its own type: each one changes the layer, and no two of the six draw the
/// same pixels. This does not depend on the exact pixels, so changes to how Flame draws keep it.
#[test]
fn every_value_still_draws_its_own_type() {
    let blank = pixel_hash(&new_app());
    let mut got: Vec<(&str, u64)> = Vec::new();
    for t in ORDER {
        let mut app = new_app();
        app.run(CMD, json!({"flameType": t})).unwrap_or_else(|e| panic!("{t}: {e}"));
        let hash = pixel_hash(&app);
        assert_ne!(hash, blank, "{t} draws something");
        if let Some((other, _)) = got.iter().find(|(_, h)| *h == hash) {
            panic!("{t} draws the same pixels as {other}");
        }
        got.push((t, hash));
    }
}

#[test]
fn a_remembered_type_stays_selected_by_name() {
    for t in ORDER {
        let mut app = new_app();
        let id = open(&mut app);
        let ctx = app.ctx().clone();
        app.framework.dialogs.set_json_field(&ctx, id, "flameType", json!(t)).unwrap();
        passes(&mut app, 1);
        let before = app.session.active().unwrap().history.past_len();
        let _ = crate::dialogs::confirm(&mut app, &ctx, id);
        passes(&mut app, 3);
        assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "{t}: OK applied");
        let again = open(&mut app);
        assert_eq!(flame_type(&app, again), json!(t), "{t} is selected again");
    }
}
