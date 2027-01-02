use serde_json::json;

use crate::PhotocraftApp;

/// Read the first histogram supplied to the editor, then cancel without changing any pixels.
fn dialog_bins(app: &mut PhotocraftApp, kind: &str) -> Vec<(usize, u32)> {
    let ctx = app.ctx().clone();
    let id = crate::adjust_dialog::open(app, &format!("image.adjustments.{kind}")).unwrap();
    let bins = app.adjust_open.as_ref().unwrap().setup.lock().unwrap().histograms[0];
    crate::dialogs::cancel(app, &ctx, id).unwrap();
    bins.into_iter().enumerate().filter(|&(_, count)| count > 0).collect()
}

#[test]
fn threshold_histogram_follows_the_selection_on_reopen() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 32, "height": 4})).unwrap();
    for i in 0..8 {
        let gray = i * 16;
        session.execute("select.rect", json!({"x": i * 4, "y": 0, "width": 4, "height": 4})).unwrap();
        session.execute("edit.fill", json!({"color": format!("#{gray:02x}{gray:02x}{gray:02x}")})).unwrap();
    }
    session.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 4})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    let whole = [(0, 16), (16, 16), (32, 16), (48, 16), (64, 16), (80, 16), (96, 16), (112, 16)];
    assert_eq!(dialog_bins(&mut app, "levels"), whole);
    assert_eq!(dialog_bins(&mut app, "curves"), whole);
    assert_eq!(dialog_bins(&mut app, "threshold"), whole[..5]);

    app.session.execute("select.rect", json!({"x": 20, "y": 0, "width": 12, "height": 4})).unwrap();
    assert_eq!(dialog_bins(&mut app, "threshold"), whole[5..]);
    app.session.execute("select.deselect", json!({})).unwrap();
    assert_eq!(dialog_bins(&mut app, "threshold"), whole);
}

#[test]
fn threshold_on_large_document_with_large_selection_uses_reduced_copy() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 6000, "height": 3000})).unwrap();
    // Paint a narrow strip black, then invert so the remaining 5800x3000 (> 16 MP exact_limit) white region is selected.
    session.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 3000})).unwrap();
    session.execute("edit.fill", json!({"color": "#000000"})).unwrap();
    session.execute("select.inverse", json!({})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    let ctx = app.ctx().clone();
    let id = crate::adjust_dialog::open(&mut app, "image.adjustments.threshold").unwrap();
    let bins = app.adjust_open.as_ref().unwrap().setup.lock().unwrap().histograms[0];
    let level = app.tone_hist.as_ref().expect("threshold cached its histogram").3.level;
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();

    assert!(level > 1, "expected reduced-copy histogram for a large selection, got level {level}");
    assert!(bins[255] > 0 && bins[0] == 0, "histogram follows the selected white region");
    let counted: u64 = bins.iter().map(|&c| u64::from(c)).sum();
    assert!(counted < 5800 * 3000, "expected proxy pixel count, got {counted}");
}
