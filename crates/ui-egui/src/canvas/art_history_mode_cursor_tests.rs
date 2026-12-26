use serde_json::json;

use super::tests::{blocked, small_app};
use crate::state::Tool;

#[test]
fn art_history_is_refused_only_in_indexed_and_bitmap() {
    for (mode, refused) in [("rgb", false), ("grayscale", false), ("cmyk", false), ("lab", false), ("indexedColor", true), ("bitmap", true)] {
        let mut app = small_app();
        if mode == "bitmap" {
            app.run("image.mode.grayscale", json!({})).unwrap();
            app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        } else if mode != "rgb" {
            app.run(&format!("image.mode.{mode}"), json!({})).unwrap();
        }
        assert_eq!(blocked(&mut app, Tool::ArtHistoryBrush), refused, "{mode}");
        assert!(!blocked(&mut app, Tool::Pencil), "the Pencil can still paint in {mode}");
    }
}
