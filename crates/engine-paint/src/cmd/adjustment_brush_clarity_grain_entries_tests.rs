//! Tests of the Adjustment Brush's Clarity and dehaze and Grain entries (#25442): the layer the first
//! click makes, the strokes that go into its mask, the seed each new Grain layer gets and where both are greyed.

use std::sync::{Mutex, MutexGuard, PoisonError};

use photocraft_doc::{Adjustment, Layer, LayerContent};
use serde_json::{Value, json};

use super::adjustment_brush_cmds::{NEW_LAYER_LABEL, STROKE_LABEL, active_kind, enabled_in};
use crate::Session;

const CMD: &str = "paint.adjustmentBrush";

/// Held by every test here that makes a Grain layer: the seed counter is the process's, and test
/// threads would take each other's numbers.
pub(super) fn hold_seeds() -> MutexGuard<'static, ()> {
    static SEEDS: Mutex<()> = Mutex::new(());
    SEEDS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn doc(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "white", "mode": mode, "depth": depth})).unwrap();
    s
}

fn dab(kind: &str, x: i32) -> Value {
    json!({"kind": kind, "points": [[x, 100, 1.0]], "size": 40, "hardness": 1.0, "opacity": 1.0, "flow": 1.0})
}

fn active(s: &Session) -> &Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn adjustment(s: &Session) -> Adjustment {
    let LayerContent::Adjustment(adj) = &active(s).content else { panic!("an adjustment layer") };
    adj.clone()
}

fn seed(s: &Session) -> i32 {
    let Adjustment::Grain { seed: Some(seed), .. } = adjustment(s) else { panic!("a Grain layer with a seed") };
    seed
}

fn mask_at(s: &Session, x: i32) -> f32 {
    active(s).mask.as_ref().unwrap().surface.sample_channel(x, 100, 0)
}

fn undo_label(s: &Session) -> Option<&str> {
    s.active().unwrap().history.undo_label()
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn a_click_makes_the_layer_and_a_later_one_paints_its_mask() {
    let _seeds = hold_seeds();
    for (kind, name, depth) in
        [("clarityDehaze", "Clarity and dehaze 1", 8), ("clarityDehaze", "Clarity and dehaze 1", 16), ("grain", "Grain 1", 8), ("grain", "Grain 1", 16)]
    {
        let mut s = doc("rgb", depth);
        let (below, before) = (active(&s).id, past(&s));
        assert_eq!(s.execute(CMD, dab(kind, 80)).unwrap()["created"], json!(true));
        assert_eq!((past(&s), undo_label(&s)), (before + 1, Some(NEW_LAYER_LABEL)), "{kind}: one state");
        assert_eq!(active(&s).name, name);
        assert_eq!(s.active().unwrap().doc.layers.iter().map(|l| l.id).collect::<Vec<_>>(), [below, active(&s).id]);
        let made = adjustment(&s);
        let measured = match kind {
            "grain" => matches!(made, Adjustment::Grain { amount: 50.0, size: 25.0, roughness: 50.0, seed: Some(_) }),
            _ => made == Adjustment::ClarityDehaze { clarity: 50.0, dehaze: 50.0 },
        };
        assert!(measured, "{made:?}");
        assert_eq!((mask_at(&s, 80), mask_at(&s, 200)), (1.0, 0.0), "{kind}: black plus the dab");
        assert_eq!((s.tools.foreground, s.tools.background), ([1.0; 4], [0.0, 0.0, 0.0, 1.0]));

        // The dropdown follows the layer, and the next click goes into its mask.
        assert_eq!(active_kind(&s), Some(kind));
        let (id, layers) = (active(&s).id, s.active().unwrap().doc.layers.len());
        assert_eq!(s.execute(CMD, dab(kind, 200)).unwrap()["created"], json!(false));
        assert_eq!((active(&s).id, s.active().unwrap().doc.layers.len()), (id, layers));
        assert_eq!(undo_label(&s), Some(STROKE_LABEL));
        assert_eq!((mask_at(&s, 80), mask_at(&s, 200)), (1.0, 1.0));
        assert_eq!(adjustment(&s), made, "{kind}: values and seed stay");
    }
}

/// One counter for brush and script, across documents; the first edit of a menu layer draws from it too.
#[test]
fn each_new_grain_layer_gets_the_next_seed() {
    let _seeds = hold_seeds();
    let mut s = doc("rgb", 8);
    s.execute(CMD, dab("grain", 80)).unwrap();
    let first = seed(&s);
    // Layers of other kinds in between take no seed.
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute(CMD, dab("grain", 80)).unwrap();
    assert_eq!(seed(&s), first + 1);
    s.execute("layer.newAdjustmentLayer.grain", json!({"amount": 50})).unwrap();
    assert_eq!(seed(&s), first + 2);
    s.execute("layer.newAdjustmentLayer.grain", json!({})).unwrap();
    s.execute("layer.setAdjustment", json!({"amount": 30})).unwrap();
    assert_eq!(seed(&s), first + 3);
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    s.execute(CMD, dab("grain", 80)).unwrap();
    assert_eq!(seed(&s), first + 4);
}

#[test]
fn both_are_greyed_and_refused_outside_8_and_16_bit_rgb() {
    for (mode, depth) in [("grayscale", 8), ("cmyk", 8), ("lab", 8), ("rgb", 32)] {
        for kind in ["clarityDehaze", "grain"] {
            let mut s = doc(mode, depth);
            let st = s.active().unwrap();
            assert!(!enabled_in(kind, st.doc.mode, st.doc.depth), "{kind} {mode} {depth}");
            let before = past(&s);
            let e = s.execute(CMD, dab(kind, 80)).unwrap_err().to_string();
            assert!(e.contains("not available in this document's color mode or bit depth"), "{kind} {mode} {depth}: {e}");
            assert_eq!(past(&s), before);
        }
    }
}
