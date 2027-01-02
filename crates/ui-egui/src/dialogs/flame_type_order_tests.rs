//! #30287: the Flame Type menu lists one along the path, several along the path, several in one
//! direction, several directed by the path, several at various angles and candle, in that order.
//! Every value the command accepts draws a type of its own, and the dialog remembers the type by
//! its name.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, ParamKind};
use photocraft_doc::{Path, Subpath};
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

const SIDE: i32 = 400;

/// What a type drew on a 400 x 400 canvas along a straight work path from (50, 320) to (350, 320),
/// with one thin line per flame and no turbulence: the primitives, and the ink (pixels that differ
/// from the blank layer) as its extent and the highest ink row per 20-pixel column.
struct Drawn {
    primitives: u64,
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
    tops: Vec<i32>,
}

fn draw_on_large_canvas(params: Value) -> Drawn {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": SIDE, "height": SIDE})).unwrap();
    let mut params = params;
    params["turbulent"] = json!(0);
    params["jag"] = json!(0);
    params["flameLines"] = json!(1);
    params["flameBottomAlignment"] = json!(0);
    params["width"] = json!(10);
    params["length"] = json!(100);
    app.session
        .edit("flame path", |doc, _| {
            doc.work_path = Some(Path::new(vec![Subpath::polyline(&[(50.0, 320.0), (350.0, 320.0)])]));
            Ok(())
        })
        .unwrap();
    let area = photocraft_geom::Rect::new(0, 0, SIDE, SIDE);
    let layer_pixels = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(area)
    };
    let blank = layer_pixels(&app);
    let r = app.run(CMD, params).unwrap();
    let px = layer_pixels(&app);
    let (mut left, mut right, mut top, mut bottom) = (SIDE, -1, SIDE, -1);
    let mut tops = vec![SIDE; (SIDE / 20) as usize];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let i = ((y * SIDE + x) * 4) as usize;
            if (0..4).any(|k| (px[i + k] - blank[i + k]).abs() > 0.02) {
                (left, right, top, bottom) = (left.min(x), right.max(x), top.min(y), bottom.max(y));
                let c = (x / 20) as usize;
                tops[c] = tops[c].min(y);
            }
        }
    }
    Drawn { primitives: r["primitives"].as_u64().unwrap(), left, right, top, bottom, tops }
}

impl Drawn {
    /// The spread of the flame tops: highest minus lowest top among the columns that have ink.
    fn top_spread(&self) -> i32 {
        let inked = self.tops.iter().filter(|t| **t < SIDE);
        inked.clone().max().unwrap() - inked.min().unwrap()
    }
}

const PATH_Y: i32 = 320;

/// Each name draws its own type, told apart without exact pixels: how many primitives it makes,
/// where its ink lies against the path, and how alike its flames' heights are.
#[test]
fn every_name_draws_the_type_it_names() {
    let draw = |t: &str, angle: i32| draw_on_large_canvas(json!({"flameType": t, "angle": angle}));
    let one = draw("oneFlameAlongPath", 0);
    let along = draw("multipleFlamesAlongPath", 0);
    let one_direction = draw("multipleFlamesOneDirection", 180);
    let path_directions = draw("multipleFlamesPathDirections", 0);
    let various = draw("multipleFlamesVariousLength", 0);
    let candle = draw("candleLight", 0);

    // One flame whose spine is the path: it lies along the horizontal path and does not rise.
    assert!(one.top >= PATH_Y - 20 && one.right - one.left > 150, "oneFlameAlongPath lies along the path: {:?}", (one.top, one.left, one.right));
    assert!(one.primitives < along.primitives, "oneFlameAlongPath is one flame, multipleFlamesAlongPath is several");

    // Several flames along the path rise from it, all as tall as each other.
    assert!(along.top <= PATH_Y - 60, "multipleFlamesAlongPath rises from the path: {}", along.top);
    assert!(along.top_spread() <= 15, "multipleFlamesAlongPath flames are as tall as each other: {}", along.top_spread());
    assert!(along.right - along.left > 250, "multipleFlamesAlongPath flames are spread along the path");

    // Several in one direction point where the angle says: 180 degrees is down, away from the rising flames.
    assert!(one_direction.bottom >= PATH_Y + 60, "multipleFlamesOneDirection points at its angle: {}", one_direction.bottom);
    assert!(one_direction.top >= PATH_Y - 20, "multipleFlamesOneDirection does not rise at 180 degrees: {}", one_direction.top);
    assert_eq!(one_direction.primitives, along.primitives, "multipleFlamesOneDirection draws as many flames as multipleFlamesAlongPath");

    // Several directed by the path point along it, past its end, and do not rise.
    assert!(path_directions.right >= 370, "multipleFlamesPathDirections points along the path: {}", path_directions.right);
    assert!(path_directions.top >= PATH_Y - 20, "multipleFlamesPathDirections does not rise from a horizontal path: {}", path_directions.top);

    // Several at various lengths: as many flames as multipleFlamesAlongPath, of unequal height.
    assert!(various.top <= PATH_Y - 40, "multipleFlamesVariousLength rises from the path: {}", various.top);
    assert_eq!(various.primitives, along.primitives, "multipleFlamesVariousLength draws as many flames as multipleFlamesAlongPath");
    assert!(various.top_spread() >= 25, "multipleFlamesVariousLength flames differ in height: {}", various.top_spread());

    // Candle: a single narrow flame at the start of the path, rising from it.
    assert!(candle.right - candle.left <= 40 && candle.left < 80 && candle.right < 120, "candleLight is at the path start: {:?}", (candle.left, candle.right));
    assert!(candle.top <= PATH_Y - 40, "candleLight rises from the path: {}", candle.top);
    assert!(candle.primitives < one.primitives, "candleLight is a short flame");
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
