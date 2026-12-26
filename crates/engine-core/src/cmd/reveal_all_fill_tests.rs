use super::*;

#[test]
fn reveal_all_extends_only_the_background_in_white() {
    for background in ["white", "transparent"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 200, "height": 100, "background": background})).unwrap();
        s.tools.background = [0.0, 200.0 / 255.0, 0.0, 1.0];
        let swatch = s.tools.background;
        s.execute("layer.new.layer", json!({})).unwrap();
        crate::tests::fill_active(&mut s, Some(Rect::new(190, 90, 220, 120)), "#ff0000");
        s.execute("image.revealAll", json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.bounds(), Rect::new(0, 0, 220, 120));
        let base = doc.layers[0].surface().unwrap();
        for (x, y) in [(210, 10), (10, 110)] {
            if background == "white" {
                assert_eq!(base.rgba(x, y), [1.0; 4]);
            } else {
                assert_eq!(base.rgba(x, y)[3], 0.0);
            }
        }
        assert_eq!(doc.layers[1].surface().unwrap().rgba(210, 110), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(s.tools.background, swatch);
    }
}
