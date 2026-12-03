//! #19911: a Gradient fill layer with a Classic gradient at Smoothness 100 follows the reference
//! application's eased curve instead of a straight ramp, whether it is made by
//! `layer.newFillLayer.gradient`, played from a recorded Make (`Intr` 4096) or read back from a
//! PSD. Measured on a 100x60 document, black to white, Linear, angle 0, dither off.

use craft_psd::atn::{self, AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Class, Descriptor, Id, ReferenceItem, UnicodeString, Value as D};
use photocraft_engine::Session;
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

/// Columns sampled on the middle row, with the reference application's grey at each.
const MEASURED: [(usize, f32); 5] = [(5, 7.0), (15, 27.0), (25, 52.0), (50, 128.0), (99, 254.0)];
const ROW: usize = 30;

fn doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 60})).unwrap();
    s
}

fn black_to_white(extra: Value) -> Value {
    let mut p = json!({"from": "#000000", "to": "#ffffff", "angle": 0, "style": "linear"});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

/// The flattened red channel of the middle row, 0..255.
fn row(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    let out = photocraft_compose::flatten(doc);
    let w = doc.size.width as usize;
    (0..w).map(|x| out.px[ROW * w + x][0] * 255.0).collect()
}

fn assert_measured(row: &[f32], what: &str) {
    for (x, want) in MEASURED {
        let got = row[x];
        assert!((got - want).abs() <= 1.0, "{what}: x {x} reads {got}, the reference reads {want}");
    }
}

fn assert_same(a: &[f32], b: &[f32], what: &str) {
    let worst = a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(worst <= 0.5, "{what}: rows differ by up to {worst}");
}

#[test]
fn new_fill_layer_at_smoothness_100_follows_the_reference_curve() {
    let mut s = doc();
    s.execute("layer.newFillLayer.gradient", black_to_white(json!({"smoothness": 100}))).unwrap();
    assert_measured(&row(&s), "smoothness 100");
    // Without Smoothness the stops still render as they are: a straight ramp, lighter in the
    // shadows than the eased curve.
    let mut plain = doc();
    plain.execute("layer.newFillLayer.gradient", black_to_white(json!({}))).unwrap();
    let (eased, straight) = (row(&s), row(&plain));
    assert!(straight[5] > eased[5] + 3.0 && straight[25] > eased[25] + 3.0, "plain {straight:?}");
}

/// A method given with the new layer renders as `gradient.fill.set` gives it afterwards.
#[test]
fn explicit_methods_render_as_gradient_fill_set_does() {
    for method in ["perceptual", "linear", "smooth"] {
        let mut made = doc();
        made.execute("layer.newFillLayer.gradient", black_to_white(json!({"method": method, "smoothness": 100}))).unwrap();
        let mut set = doc();
        set.execute("layer.newFillLayer.gradient", black_to_white(json!({}))).unwrap();
        set.execute("gradient.fill.set", json!({"method": method, "smoothness": 100})).unwrap();
        assert_same(&row(&made), &row(&set), method);
    }
}

fn enm(ty: &str, value: &str) -> D {
    D::Enumerated { type_id: Id::new(ty), value: Id::new(value) }
}

fn stop(at: i32, grey: f64) -> D {
    let c = Descriptor::new("RGBC").with("Rd  ", D::Double(grey)).with("Grn ", D::Double(grey)).with("Bl  ", D::Double(grey));
    D::Descriptor(
        Descriptor::new("Clrt").with("Clr ", D::Descriptor(c)).with("Type", enm("Clry", "UsrS")).with("Lctn", D::Integer(at)).with("Mdpn", D::Integer(50)),
    )
}

fn opaque(at: i32) -> D {
    D::Descriptor(Descriptor::new("TrnS").with("Opct", D::UnitFloat { unit: *b"#Prc", value: 100.0 }).with("Lctn", D::Integer(at)).with("Mdpn", D::Integer(50)))
}

/// A recorded Make of a black-to-white Classic Gradient Fill layer with `Intr` `intr`.
fn recorded_make(intr: f64) -> Vec<u8> {
    let grad = Descriptor::new("Grdn")
        .with("Nm  ", D::Text(UnicodeString::new_nul("Custom")))
        .with("GrdF", enm("GrdF", "CstS"))
        .with("Intr", D::Double(intr))
        .with("Clrs", D::List(vec![stop(0, 0.0), stop(4096, 255.0)]))
        .with("Trns", D::List(vec![opaque(0), opaque(4096)]));
    let layer = Descriptor::new("gradientLayer")
        .with("gradientsInterpolationMethod", enm("gradientInterpolationMethodType", "Gcls"))
        .with("Angl", D::UnitFloat { unit: *b"#Ang", value: 0.0 })
        .with("Type", enm("GrdT", "Lnr "))
        .with("Grad", D::Descriptor(grad));
    let class_ref = ReferenceItem::Class(Class { name: UnicodeString::new_nul(""), class_id: Id::new("contentLayer") });
    let make = Descriptor::new("null")
        .with("null", D::Reference(vec![class_ref]))
        .with("Usng", D::Descriptor(Descriptor::new("contentLayer").with("Type", D::Descriptor(layer))));
    atn::write(&AtnFile {
        name: UnicodeString::new_nul("Set"),
        actions: vec![AtnAction {
            name: UnicodeString::new_nul("A"),
            items: vec![AtnItem { event: AtnEvent::Code(*b"Mk  "), dictionary: b"Make".to_vec(), descriptor: Some(make), ..Default::default() }],
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap()
}

fn played(intr: f64) -> Session {
    let mut s = doc();
    let loaded = s.execute("actions.load", json!({"data": photocraft_paint::tile::b64_encode(&recorded_make(intr))})).unwrap();
    assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
    assert_eq!(s.actions().list.actions()[0].steps[0].command, "layer.newFillLayer.gradient");
    let r = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(r.get("failed").is_none(), "{r}");
    s
}

#[test]
fn recorded_classic_make_at_smoothness_100_plays_the_same_curve() {
    let mut made = doc();
    made.execute("layer.newFillLayer.gradient", black_to_white(json!({"smoothness": 100}))).unwrap();
    let s = played(4096.0);
    assert_measured(&row(&s), "played Intr 4096");
    assert_same(&row(&s), &row(&made), "played Intr 4096");
    // Smoothness 0 (`Intr` 0) plays the straight ramp the command draws without Smoothness.
    let mut plain = doc();
    plain.execute("layer.newFillLayer.gradient", black_to_white(json!({}))).unwrap();
    assert_same(&row(&played(0.0)), &row(&plain), "played Intr 0");
}

#[test]
fn smoothed_fill_layer_reads_back_from_a_psd_with_the_same_pixels() {
    let mut s = doc();
    s.execute("layer.newFillLayer.gradient", black_to_white(json!({"smoothness": 100}))).unwrap();
    let out = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap();
    let mut reopened = Session::new();
    reopened.add_document(photocraft_io::import("x.psd", &out.bytes).unwrap().document, None);
    assert_measured(&row(&reopened), "reopened PSD");
    assert_same(&row(&reopened), &row(&s), "reopened PSD");
}
