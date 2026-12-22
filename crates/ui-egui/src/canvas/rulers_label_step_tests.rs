//! #26013: the rulers label a 1200 × 900 px, 300 ppi document at 100 % every 50 px, 1 in, 1 cm, 5 mm, 12 pt,
//! 1 pica and 5 %; points step in multiples of 12 and picas in whole numbers, and labels never crowd at any zoom.
use craft::behavior::RulerUnits;
use craft::ui::canvas::LABEL_STEP_MIN;
use photocraft_engine::prefs::Unit;
use serde_json::json;

use crate::PhotocraftApp;

const UNITS: [Unit; 7] = [Unit::Pixels, Unit::Inches, Unit::Centimeters, Unit::Millimeters, Unit::Points, Unit::Picas, Unit::Percent];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1200, "height": 900, "resolution": 300})).unwrap();
    app
}

/// The horizontal ruler's units with `unit` chosen in Units & Rulers.
fn ruler(app: &mut PhotocraftApp, unit: Unit) -> RulerUnits {
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": unit})).unwrap();
    crate::canvas::rulers::texts(app, 0).unwrap().0.units
}

/// The labelled step in ruler units at `zoom` (screen points per document pixel).
fn step(units: &RulerUnits, zoom: f64) -> f64 {
    units.step(zoom, LABEL_STEP_MIN).0
}

#[test]
fn labels_at_100_percent_step_as_measured() {
    let mut app = app();
    let measured = [50.0, 1.0, 1.0, 5.0, 12.0, 1.0, 5.0];
    for (unit, want) in UNITS.into_iter().zip(measured) {
        let got = step(&ruler(&mut app, unit), 1.0);
        assert!((got - want).abs() < 1e-9, "{unit:?}: labelled every {got}, measured every {want}");
    }
}

#[test]
fn points_step_in_twelves_and_picas_in_whole_numbers() {
    let mut app = app();
    let (points, picas) = (ruler(&mut app, Unit::Points), ruler(&mut app, Unit::Picas));
    // From far out to 300 %: on a 300 ppi document a pica is then 150 points wide, where a fraction would fit.
    for zoom in (0..40).map(|i| 0.01 * 1.2f64.powi(i)).filter(|zoom| *zoom <= 3.0) {
        let pt = step(&points, zoom);
        if pt >= 12.0 {
            assert!((pt / 12.0 - (pt / 12.0).round()).abs() < 1e-9, "at {zoom}: points labelled every {pt}");
        }
        let pc = step(&picas, zoom);
        assert!((pc - pc.round()).abs() < 1e-9, "at {zoom}: picas labelled every {pc}");
    }
    // Shift snaps a guide to the ticks drawn between those labels, which are whole points.
    let snapped = points.snap_to_tick(100.4, 0.0, 1.0, LABEL_STEP_MIN) * points.per_doc;
    assert!((snapped - snapped.round()).abs() < 1e-9, "a snapped guide sits on a whole point: {snapped}");
}

#[test]
fn labels_never_crowd_at_any_zoom() {
    let mut app = app();
    let pixels = ruler(&mut app, Unit::Pixels);
    // The 100 % pixel labels, 50 points apart, are the closest the measured table puts them.
    let closest = step(&pixels, 1.0) * 1.0 / pixels.per_doc * 0.8;
    for unit in UNITS {
        let units = ruler(&mut app, unit);
        for zoom in (0..50).map(|i| 0.01 * 1.25f64.powi(i)) {
            let apart = step(&units, zoom) * zoom / units.per_doc;
            assert!(apart >= closest, "{unit:?} at {zoom}: labels {apart} points apart");
        }
    }
}
