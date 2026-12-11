//! #14949: `layer.layerStyle.outerGlow` takes Outer Glow's Jitter (0..100 %, default 0; the
//! reference application puts 150 at 100), and Jitter survives a PSD and a `.pcraft` save.

use super::*;
use crate::Session;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn outer_glow(doc: &photocraft_doc::Document) -> Glow {
    doc.layers.iter().flat_map(|l| &l.effects.items).find_map(|e| if let Effect::OuterGlow(g) = e { Some(g.clone()) } else { None }).expect("an outer glow")
}

#[test]
fn the_outer_glow_command_sets_jitter_within_its_range() {
    let mut s = session();
    s.execute("layer.layerStyle.outerGlow", json!({})).unwrap();
    assert_eq!(outer_glow(&s.active().unwrap().doc).jitter, 0.0, "a new glow has no jitter");
    s.execute("layer.layerStyle.outerGlow", json!({"jitter": 40})).unwrap();
    let forty = outer_glow(&s.active().unwrap().doc).jitter;
    assert!(forty > 0.0 && forty < 1.0, "Jitter 40 stored as {forty}");
    s.execute("layer.layerStyle.outerGlow", json!({"jitter": 150})).unwrap();
    let most = outer_glow(&s.active().unwrap().doc).jitter;
    assert!(most > forty && most <= 1.0, "Jitter 150 stored as {most}, past the slider's end");
}

#[test]
fn jitter_round_trips_through_psd_and_pcraft() {
    let mut s = session();
    s.execute("layer.layerStyle.outerGlow", json!({"jitter": 40})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let stored = outer_glow(&doc).jitter;

    let psd = photocraft_io::document_to_psd(&doc).unwrap().to_bytes().unwrap();
    let (from_psd, _) = photocraft_io::psd_to_document(&craft_psd::PsdFile::from_bytes(&psd).unwrap());
    assert!((outer_glow(&from_psd).jitter - stored).abs() < 1e-3, "PSD: {} for {stored}", outer_glow(&from_psd).jitter);

    let pcraft = photocraft_format::save_to_bytes(&doc, &photocraft_format::SaveOptions::default()).unwrap();
    let from_pcraft = photocraft_format::load_from_bytes(&pcraft).unwrap();
    assert_eq!(outer_glow(&from_pcraft).jitter, stored, ".pcraft");
}
