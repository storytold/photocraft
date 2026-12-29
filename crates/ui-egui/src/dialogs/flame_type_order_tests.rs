//! #30287: the Flame Type menu lists one along the path, several along the path, several in one
//! direction, several directed by the path, several at various angles and candle, in that order.
//! Every value the command accepts keeps drawing the same type, and the dialog remembers the type
//! by its name.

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

/// The values the hashes below were measured with: the defaults before #30277 changed them.
fn with_measured_values(flame_type: &str) -> Value {
    json!({"flameType": flame_type, "length": 150, "width": 40, "interval": 60, "turbulent": 25, "jag": 25, "opacity": 75, "flameLines": 20, "flameBottomAlignment": 20})
}

/// FNV-1a over the bits of the layer's pixels.
fn pixel_hash(app: &PhotocraftApp) -> u64 {
    let st = app.session.active().unwrap();
    let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 64, 64));
    px.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01b3))
}

/// Every value keeps drawing its own type: the primitives and the pixels of each, measured before
/// the reorder, stay the same after it. The pixel hashes were measured again after the flame
/// strength change (strand coverage build-up), which alters the pixels of every type. Candle Light
/// was measured again after it became one tapering candle along each subpath (#30297). Along Path
/// and Path Directions were measured again after #30290 swapped their directions: Path Directions
/// now rises from the path as Along Path did, and Along Path follows the path, which on this small
/// canvas is one flame over the whole default path, the same pixels as One Flame Along Path.
#[test]
fn every_value_still_draws_its_own_type() {
    let mut got = Vec::new();
    for t in ORDER {
        let mut app = new_app();
        let r = app.run(CMD, with_measured_values(t)).unwrap_or_else(|e| panic!("{t}: {e}"));
        got.push((t, r["primitives"].as_u64().unwrap(), pixel_hash(&app)));
    }
    println!("{got:#?}");
    assert_eq!(got, WANT);
}

const WANT: [(&str, u64, u64); 6] = [
    ("oneFlameAlongPath", 246, 4057486162109434106),
    ("multipleFlamesAlongPath", 246, 4057486162109434106),
    ("multipleFlamesOneDirection", 246, 17597321982407985855),
    ("multipleFlamesPathDirections", 246, 12477667100909580927),
    ("multipleFlamesVariousLength", 246, 9669151396126221426),
    ("candleLight", 20, 9081063195701634116),
];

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

/// #30277: the dialog opens on several flames in one direction with the reference numbers.
#[test]
fn the_dialog_opens_with_the_reference_defaults() {
    let mut app = new_app();
    let id = open(&mut app);
    let fields = serde_json::to_value(fields_of(&app, id)).unwrap();
    assert_eq!(fields["flameType"], json!("multipleFlamesOneDirection"));
    for (key, want) in [
        ("length", 100.0),
        ("width", 70.0),
        ("angle", 0.0),
        ("interval", 30.0),
        ("turbulent", 15.0),
        ("jag", 0.0),
        ("opacity", 25.0),
        ("flameLines", 10.0),
        ("flameBottomAlignment", 30.0),
    ] {
        assert_eq!(fields[key].as_f64(), Some(want), "{key}");
    }
}
