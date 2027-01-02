use super::decode_source;
use photocraft_color::{BlendMode, Color};
use photocraft_doc::{Artboard, Effect, FxCommon, FxPaint, Gradient, Layer, LayerContent, LayerId, SmartSource, StrokeFx, StrokePosition};
use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn converted_artboard_group_renders_the_same_stroke_after_decoding_contents() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 40, "height": 200, "background": "transparent"})).unwrap();
    let (group_id, other_id) = session
        .edit("setup", |doc, active| {
            let mut rectangle = Layer::raster("rectangle", doc.pixel_format());
            rectangle.surface_mut().unwrap().fill_rect(Rect::new(5, 170, 35, 190), &[1.0; 4]);
            let mut group = Layer::group("gradient group", vec![rectangle]);
            group.effects.items = vec![Effect::Stroke(StrokeFx {
                common: FxCommon::new(BlendMode::Normal, 1.0),
                size: 5.0,
                position: StrokePosition::Inside,
                paint: FxPaint::Gradient(Gradient {
                    stops: vec![(0.0, Color::BLACK), (1.0, Color::rgb(151.0 / 255.0, 36.0 / 255.0, 34.0 / 255.0))],
                    angle: 90.0,
                    align: true,
                    ..Gradient::default()
                }),
                overprint: false,
                fill: Default::default(),
            })];
            // Another selected layer makes the contents' crop taller than the group's rectangle,
            // so a canvas-framed gradient would have different colours after decoding.
            let mut other = Layer::raster("other", doc.pixel_format());
            other.surface_mut().unwrap().fill_rect(Rect::new(6, 20, 10, 24), &[1.0; 4]);
            let ids = (group.id, other.id);
            let mut board = Layer::group("artboard", vec![other, group]);
            if let LayerContent::Group(g) = &mut board.content {
                g.artboard = Some(Artboard::new(doc.bounds()));
            }
            doc.layers.clear();
            doc.layers.push(board);
            *active = Some(ids.0);
            Ok(ids)
        })
        .unwrap();
    session.execute("layer.select", json!({"layers": [group_id.0, other_id.0]})).unwrap();
    let area = Rect::from_xywh(20, 170, 1, 1);
    let shown = photocraft_compose::render(&session.active().unwrap().doc, area).px[0];
    assert!(shown[0] > 0.4, "the group uses its own frame: {shown:?}");
    let id = LayerId(session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap());
    let layer = session.active().unwrap().doc.layer(id).unwrap();
    let LayerContent::Smart(smart) = &layer.content else { panic!("expected smart object") };
    let SmartSource::Embedded { file_name, bytes } = &smart.source else { panic!("expected embedded contents") };
    let cached = smart.cache.as_ref().unwrap().rgba(20, 170);
    let contents = decode_source(file_name, bytes, None).unwrap();
    let group = contents.layers.iter().find(|l| l.name == "gradient group").unwrap();
    assert!(contents.in_artboard(group.id), "the decoded contents retain the group's ancestry");
    let local = area.translate(-(smart.transform.m[4] as i32), -(smart.transform.m[5] as i32));
    let decoded = photocraft_compose::render(&contents, local).px[0];
    for (before, after) in [(shown, cached), (cached, decoded)] {
        assert!(before.iter().zip(after).all(|(a, b)| (a - b).abs() <= 2.0 / 255.0), "{before:?} vs {after:?}");
    }
}
