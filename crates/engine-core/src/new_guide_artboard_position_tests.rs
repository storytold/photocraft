use photocraft_doc::{Artboard, Layer, LayerContent, Rect};
use serde_json::json;

#[test]
fn new_guide_uses_the_selected_board_origin_but_document_percentages() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let (board, child, outside) = s
        .edit("Setup", |doc, active| {
            let pixel = Layer::raster("Inside", doc.pixel_format());
            let child = pixel.id;
            let mut board = Layer::group("Board", vec![pixel]);
            let LayerContent::Group(group) = &mut board.content else { panic!("expected group") };
            group.artboard = Some(Artboard::new(Rect::new(28, 28, 198, 156)));
            let outside = Layer::raster("Outside", doc.pixel_format());
            let ids = (board.id, child, outside.id);
            doc.layers = vec![board, outside].into();
            *active = Some(ids.0);
            Ok(ids)
        })
        .unwrap();
    for selected in [board, child, outside] {
        s.execute("layer.select", json!({"layer": selected.0})).unwrap();
        let offset = if selected == outside { 0.0 } else { 28.0 };
        for (orientation, position, document_px) in [
            ("vertical", json!(50), 50.0),
            ("horizontal", json!("10 px"), 10.0),
            ("vertical", json!("50%"), 200.0),
            ("horizontal", json!("5%"), 15.0),
            ("horizontal", json!("7%"), 21.0),
        ] {
            s.execute("view.newGuide", json!({"orientation": orientation, "position": position, "origin": "artboard"})).unwrap();
            let guides = &s.active().unwrap().doc.guides;
            let list = if orientation == "vertical" { &guides.vertical } else { &guides.horizontal };
            assert_eq!(list.last(), Some(&(document_px + offset)));
        }
        s.execute("view.newGuide", json!({"orientation": "vertical", "position": 50})).unwrap();
        assert_eq!(s.active().unwrap().doc.guides.vertical.last(), Some(&50.0));
    }
}
