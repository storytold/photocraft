//! #30280: Flame greys the fields that do nothing for the chosen type. One flame along the path and the candle grey
//! Length, Randomize Length, Angle, Interval and Adjust Interval For Loops; several flames along the path grey only
//! Angle; the other three types grey nothing. The swatch is greyed while Use Custom Color is off. A greyed field keeps
//! its value (Adjust Interval For Loops stays ticked), and the command still takes every parameter with every type.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const CMD: &str = "filter.render.flame";
const LABELS: [&str; 6] = ["Length", "Randomize Length", "Angle", "Interval", "Adjust Interval For Loops", "Color"];

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let h = Harness::builder()
        .with_size(egui::vec2(1200.0, 1400.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    id
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(2);
}

/// Whether every control labelled `label` is enabled; the label must name at least one control.
fn enabled(h: &H, label: &str) -> bool {
    let nodes: Vec<_> = h.query_all_by_label(label).collect();
    assert!(!nodes.is_empty(), "no control labelled {label}");
    let live = nodes.iter().filter(|n| !n.accesskit_node().is_disabled()).count();
    assert!(live == 0 || live == nodes.len(), "{label}: some of its controls are greyed and some are not");
    live > 0
}

/// The fields greyed now, among [`LABELS`] except the swatch.
fn greyed(h: &H) -> Vec<&'static str> {
    LABELS[..5].iter().copied().filter(|l| !enabled(h, l)).collect()
}

#[test]
fn each_type_greys_the_fields_that_do_nothing_for_it() {
    let mut h = harness();
    let id = open(&mut h);
    let all = ["Length", "Randomize Length", "Angle", "Interval", "Adjust Interval For Loops"];
    let cases: [(&str, &[&str]); 6] = [
        ("oneFlameAlongPath", &all),
        ("candleLight", &all),
        ("multipleFlamesAlongPath", &["Angle"]),
        ("multipleFlamesOneDirection", &[]),
        ("multipleFlamesPathDirections", &[]),
        ("multipleFlamesVariousLength", &[]),
    ];
    for (flame_type, want) in cases {
        set(&mut h, id, "flameType", json!(flame_type));
        assert_eq!(greyed(&h), want, "{flame_type}");
    }
}

#[test]
fn greyed_fields_keep_their_values_when_the_type_changes_back() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "flameType", json!("multipleFlamesOneDirection"));
    set(&mut h, id, "length", json!(333));
    set(&mut h, id, "interval", json!(77));
    set(&mut h, id, "angle", json!(120));
    set(&mut h, id, "flameType", json!("oneFlameAlongPath"));
    assert!(!enabled(&h, "Length"));
    // The dialog's field interface (control channel, scripts) refuses a greyed field too.
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "length", json!(5)).is_err());
    let ticked = |h: &H| h.get_by_role_and_label(Role::CheckBox, "Adjust Interval For Loops").accesskit_node().toggled() == Some(Toggled::True);
    assert!(ticked(&h), "Adjust Interval For Loops stays ticked while greyed");
    set(&mut h, id, "flameType", json!("multipleFlamesOneDirection"));
    let fields =
        serde_json::to_value(h.state().framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).unwrap().fields().clone())
            .unwrap();
    for (key, want) in [("length", 333.0), ("interval", 77.0), ("angle", 120.0)] {
        assert_eq!(fields[key].as_f64(), Some(want), "{key}");
    }
    assert!(ticked(&h));
    assert!(greyed(&h).is_empty());
}

#[test]
fn the_swatch_is_greyed_while_use_custom_color_is_off() {
    let mut h = harness();
    let id = open(&mut h);
    assert!(!enabled(&h, "Color"), "off by default");
    set(&mut h, id, "useCustomColor", json!(true));
    assert!(enabled(&h, "Color"));
    set(&mut h, id, "useCustomColor", json!(false));
    assert!(!enabled(&h, "Color"));
}

#[test]
fn the_command_still_takes_every_parameter_with_every_type() {
    for flame_type in [
        "oneFlameAlongPath",
        "multipleFlamesAlongPath",
        "multipleFlamesOneDirection",
        "multipleFlamesPathDirections",
        "multipleFlamesVariousLength",
        "candleLight",
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        let params = json!({"flameType": flame_type, "length": 80, "randomizeLength": true, "angle": 45, "interval": 40, "adjustIntervalForLoops": false});
        app.run(CMD, params).unwrap_or_else(|e| panic!("{flame_type}: {e}"));
    }
}

/// `ui.inspect` lists the same fields as greyed as the accessibility tree shows, for every type with Use Custom Color
/// on and off.
#[test]
fn ui_inspect_lists_the_fields_the_accessibility_tree_shows_greyed() {
    let mut h = harness();
    let id = open(&mut h);
    let keys = [
        ("Length", "length"),
        ("Randomize Length", "randomizeLength"),
        ("Angle", "angle"),
        ("Interval", "interval"),
        ("Adjust Interval For Loops", "adjustIntervalForLoops"),
        ("Color", "color"),
    ];
    let listed = |h: &H| -> Vec<String> {
        let inspected = crate::control::inspect(h.state(), &h.ctx);
        let entry = inspected["dialogs"].as_array().unwrap().iter().find(|d| d["key"] == CMD).expect("the Flame dialog is listed").clone();
        let mut disabled: Vec<String> =
            entry["disabled"].as_array().expect("the entry lists its greyed fields").iter().map(|k| k.as_str().unwrap().to_owned()).collect();
        disabled.sort();
        disabled
    };
    for flame_type in [
        "oneFlameAlongPath",
        "multipleFlamesAlongPath",
        "multipleFlamesOneDirection",
        "multipleFlamesPathDirections",
        "multipleFlamesVariousLength",
        "candleLight",
    ] {
        for custom in [false, true] {
            set(&mut h, id, "flameType", json!(flame_type));
            set(&mut h, id, "useCustomColor", json!(custom));
            let mut shown: Vec<String> = keys.iter().filter(|(label, _)| !enabled(&h, label)).map(|(_, key)| (*key).to_owned()).collect();
            shown.sort();
            assert_eq!(listed(&h), shown, "{flame_type}, custom colour {custom}");
        }
    }
}
