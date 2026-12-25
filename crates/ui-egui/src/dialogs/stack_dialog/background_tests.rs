//! #27611: OK in Load Files into Stack loads the files on a worker while the window keeps drawing.

use super::two_files_tests::{harness, source};
use super::*;

#[test]
fn ok_loads_the_files_in_the_background() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "#406080"})).unwrap();
    let paths: Vec<String> = ["a.png", "b.png"].iter().map(|n| dir.path().join(n).to_string_lossy().into_owned()).collect();
    for path in &paths {
        s.execute("file.saveACopy", json!({"path": path})).unwrap();
    }
    let mut h = harness();
    h.state_mut().background_jobs = true;
    let id = open(h.state_mut());
    h.run_steps(3);
    source(&mut h, id, &paths, None);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    assert!(h.state().session.has_jobs(), "the files load on a worker");
    assert!(h.state().session.documents().is_empty(), "the stack is added when the job lands");
    let started = std::time::Instant::now();
    while h.state().session.has_jobs() {
        assert!(started.elapsed().as_secs() < 60, "the job never landed");
        h.run_steps(1);
    }
    let app = h.state();
    assert_eq!(app.session.active().map(|st| st.doc.layers.len()), Some(2));
    assert!(!app.ui.status_error, "{}", app.ui.status);
}
