use super::*;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Size;

#[test]
fn select_menu_and_execution_respect_indexed_and_bitmap_modes() {
    use ColorMode::{Bitmap, Cmyk, Grayscale, Indexed, Lab, Rgb};

    for mode in [Indexed, Bitmap, Rgb, Lab, Cmyk, Grayscale] {
        let depth = if mode == Rgb { SampleType::F32 } else { SampleType::U8 };
        let mut s = crate::session();
        s.add_document(Document::with_background("test", Size::new(8, 8), mode, depth, Color::rgb(0.5, 0.5, 0.5)), None);
        assert!(!s.is_enabled("select.grow") && !s.is_enabled("select.similar"));
        s.execute("select.all", json!({})).unwrap();
        let st = s.active().unwrap();
        let (doc, history) = (st.doc.clone(), st.history.past_len());
        for cmd in ["select.subject", "select.sky", "select.grow", "select.similar"] {
            let blocked = mode == Bitmap || (mode == Indexed && matches!(cmd, "select.subject" | "select.sky"));
            assert_eq!(s.is_enabled(cmd), !blocked, "{cmd} in {mode:?}");
            if blocked {
                let err = s.execute(cmd, json!({})).unwrap_err();
                assert!(matches!(err, EngineError::Disabled(..)) && err.to_string().contains(mode.short_name()), "{cmd}: {err}");
                let after = s.active().unwrap();
                assert!(std::sync::Arc::ptr_eq(&doc, &after.doc));
                assert_eq!(after.history.past_len(), history);
            }
        }
    }
}
