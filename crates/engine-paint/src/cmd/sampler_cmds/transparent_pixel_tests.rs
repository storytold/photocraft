//! BUG-COLOR-SAMPLER-TRANSPARENT-PIXEL-READS-BLACK (#33282): a sampler on a fully transparent
//! pixel has no colour, which the list tells from black.

use super::*;

fn first(s: &mut Session, size: u32) -> Value {
    s.execute("view.colorSamplers.list", json!({"size": size})).unwrap()["samplers"][0].clone()
}

fn fill_red(s: &mut Session, x: i32) {
    s.execute("select.rect", json!({"x": x, "y": 20, "width": 1, "height": 1})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
}

#[test]
fn a_transparent_pixel_has_no_colour_until_something_is_painted_there() {
    for mode in ["rgb", "cmyk"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 48, "mode": mode, "background": "transparent"})).unwrap();
        let added = s.execute("view.colorSamplers.add", json!({"x": 32, "y": 20})).unwrap();
        assert!(added["point"]["rgb"].is_null() && added["point"]["cmyk"].is_null(), "{mode}: {added}");
        for size in [1, 31] {
            let point = first(&mut s, size);
            assert!(point["rgb"].is_null() && point["cmyk"].is_null(), "{mode}, size {size}: {point}");
        }

        // One opaque pixel beside the point: the average has a colour although its 8-bit alpha
        // rounds to 0, while the point's own pixel stays clear.
        fill_red(&mut s, 40);
        let average = first(&mut s, 31);
        assert!(first(&mut s, 1)["rgb"].is_null(), "{mode}: the pixel itself is still clear");

        fill_red(&mut s, 32);
        let painted = first(&mut s, 1);
        assert!(painted["rgb"].is_array() && painted["cmyk"].is_array(), "{mode}: {painted}");
        assert_eq!(average, painted, "{mode}: the box read the colour of its one opaque pixel");
    }
}
