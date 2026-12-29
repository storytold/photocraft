//! #29354: the History Eraser on Indexed Color pixels restores whole source pixels.

use super::{GREEN, GREY, RED, bitmap_session, doc_pixels, indexed_session, rgb8, snapshot_pixels};
use crate::retouch_cmds::{LiveRetouch, LiveRetouchExt};
use serde_json::json;

#[test]
fn the_indexed_history_eraser_previews_and_restores_whole_pixels_from_half_opacity() {
    let cmd = "paint.historyBrush";
    let mut reference = indexed_session();
    let before = snapshot_pixels(&reference);
    let mut p = json!({"points": [[20, 40], [60, 40]], "size": 20, "hardness": 100, "snapshot": 0});
    reference.execute(cmd, p.clone()).unwrap();
    let restored = snapshot_pixels(&reference);
    assert_eq!(rgb8(&reference, 30, 40), GREY);
    assert_eq!(rgb8(&reference, 50, 40), GREEN);
    assert_eq!(rgb8(&reference, 40, 10), RED);
    assert!(restored.iter().all(|px| [GREY, GREEN, RED].contains(px)));

    p["eraseToHistory"] = json!(true);
    for (hardness, flow, opacity) in [(0, 100, 100), (100, 10, 100), (0, 1, 50), (100, 100, 49)] {
        let mut s = indexed_session();
        let steps = s.active().unwrap().history.past_len();
        p["hardness"] = json!(hardness);
        p["flow"] = json!(flow);
        p["opacity"] = json!(opacity);
        let expected = if opacity < 50 { &before } else { &restored };
        let live = LiveRetouch::begin(&s, cmd, &p).unwrap();
        assert!(&doc_pixels(&live.doc) == expected, "preview for {p}");
        s.offer_live_retouch(live).unwrap();
        s.execute(cmd, p.clone()).unwrap();
        assert!(&snapshot_pixels(&s) == expected, "commit for {p}");
        let history = &s.active().unwrap().history;
        assert_eq!(history.past_len(), steps + 1, "{p}");
        assert_eq!(history.undo_label(), Some("History Eraser"));
    }
}

#[test]
fn the_history_eraser_keeps_blending_in_bitmap_mode() {
    let mut s = bitmap_session("#ffffff");
    s.execute("paint.historyBrush", json!({"eraseToHistory": true, "points": [[20, 40]], "size": 20, "opacity": 49, "snapshot": 0})).unwrap();
    let gray = rgb8(&s, 20, 40)[0];
    assert!(gray > 0 && gray < 255, "Bitmap keeps its previous blend, got {gray}");
}
