//! Render Video writes flat PSD frames (#29398).

use photocraft_geom::Rect;
use serde_json::json;

use super::*;

/// A document with a bottom layer of `background` and two layers, each with a coloured square.
fn three_layers(background: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4, "background": background})).unwrap();
    for (x, color) in [(0, [1.0, 0.0, 0.0, 1.0]), (3, [0.0, 0.0, 1.0, 1.0])] {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("square", |doc, active| {
            let id = (*active).ok_or(EngineError::NoDocument)?;
            let surf = crate::pixels_mut(doc.layer_mut(id).ok_or(EngineError::NoDocument)?)?;
            let paint = photocraft_raster::from_rgba(&surf.format(), color);
            surf.fill_rect(Rect::new(x, 0, x + 2, 2), &paint);
            Ok(())
        })
        .unwrap();
    }
    s
}

/// The one frame Render Video writes as `format`.
fn render(s: &Session, format: &str) -> Vec<u8> {
    let mut out = Vec::new();
    render_video_with(
        s,
        &json!({"format": format, "alpha": "straight"}),
        |_, bytes| {
            out.push(bytes.to_vec());
            Ok(())
        },
        |_, _| true,
    )
    .unwrap();
    assert_eq!(out.len(), 1);
    out.remove(0)
}

fn composite(doc: &Document) -> Vec<[f32; 4]> {
    let bounds = doc.bounds();
    let mut px = vec![[0.0f32; 4]; bounds.width() as usize * bounds.height() as usize];
    crate::file_cmds::flattened(doc, doc.pixel_format()).read_rgba_into(bounds, &mut px);
    px
}

/// The channel count in a PSD header.
fn channels(psd: &[u8]) -> u16 {
    u16::from_be_bytes([psd[12], psd[13]])
}

#[test]
fn a_psd_frame_holds_one_layer_equal_to_the_composite() {
    for (background, planes) in [("white", 3), ("transparent", 4)] {
        let s = three_layers(background);
        let original = s.active().unwrap().doc.clone();
        for format in ["psd", "PSD", ".psd"] {
            let bytes = render(&s, format);
            assert_eq!(channels(&bytes), planes, "{format}, {background}");
            let frame = photocraft_io::import("frame.psd", &bytes).unwrap().document;
            assert_eq!(frame.layers.len(), 1, "{format}, {background}");
            let (got, want) = (composite(&frame), composite(&original));
            for (g, w) in got.iter().zip(&want) {
                assert_eq!(g[3], w[3], "{format}, {background}");
                // The colour under a fully transparent pixel is not part of the picture.
                assert!(w[3] == 0.0 || g == w, "{format}, {background}: {g:?} vs {w:?}");
            }
        }
        assert_eq!(s.active().unwrap().doc.layers.len(), 3, "the open document keeps its layers");
    }
}

#[test]
fn a_psb_frame_keeps_its_layers() {
    let bytes = render(&three_layers("white"), "psb");
    assert_eq!(photocraft_io::import("frame.psb", &bytes).unwrap().document.layers.len(), 3);
}
