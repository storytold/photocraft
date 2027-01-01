//! The compositor keeps a copy of the last document it drew with a Dehaze layer (#22746), one per
//! process, so these tests take turns on it.
use std::sync::Arc;
use std::time::{Duration, Instant};

use photocraft_engine::{CoreSession, Session};
use serde_json::json;

#[test]
/// A session without a renderer (the CLI, the automation server) lets go of a closed document too.
fn closing_a_document_releases_the_copy_kept_for_dehaze() {
    let _serial = crate::lock(&crate::PROCESS);
    for close in ["file.close", "file.closeAll"] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
        s.execute("layer.newAdjustmentLayer.clarityDehaze", json!({"dehaze": 50})).unwrap();
        let doc = &s.active().unwrap().doc;
        photocraft_compose::flatten(doc);
        let tile = Arc::downgrade(doc.layers[0].surface().unwrap().tiles().next().expect("the fill has pixels").1);
        s.execute(close, json!({})).unwrap();
        // The document is freed on its own thread.
        let start = Instant::now();
        while CoreSession::documents_being_released() > 0 {
            assert!(start.elapsed() < Duration::from_secs(30), "{close}: the closed document was not freed");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(tile.upgrade().is_none(), "{close}: the closed document's pixels are still held");
    }
}
