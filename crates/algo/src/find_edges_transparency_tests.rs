use super::*;
use photocraft_color::PixelFormat;

const AREA: Rect = Rect::new(0, 0, 12, 12);
const BLOCK: Rect = Rect::new(3, 3, 9, 9);

fn edges(src: &Surface) -> Surface {
    apply_in(src, &FilterParams::FindEdges, AREA, AREA, None, AREA)
}

#[test]
fn empty_neighbors_outline_dark_blocks_independently_of_hidden_color() {
    for hidden in [[0.0; 4], [1.0, 0.4, 0.2, 0.0]] {
        for (gray, alpha) in [(0.0, 1.0), (0.5, 1.0), (0.5, 0.5), (1.0, 1.0)] {
            let mut src = Surface::new(PixelFormat::RGBA8);
            src.fill_rect(AREA, &hidden);
            src.fill_rect(BLOCK, &[gray, gray, gray, alpha]);
            let result = edges(&src);
            for y in 0..12 {
                for x in 0..12 {
                    let pixel = result.pixel(x, y);
                    assert_eq!(pixel[3], src.pixel(x, y)[3]);
                    if BLOCK.contains(x, y) {
                        let border = x == 3 || y == 3 || x == 8 || y == 8;
                        let expected = if border && gray < 1.0 { 0.0 } else { 1.0 };
                        assert_eq!(pixel[..3], [expected; 3], "x={x} y={y}");
                    }
                }
            }
        }
    }
}

#[test]
fn partial_coverage_still_supplies_its_stored_color() {
    let mut src = Surface::new(PixelFormat::RGBA8);
    src.fill_rect(AREA, &[0.0, 0.0, 0.0, 0.5]);
    src.fill_rect(BLOCK, &[0.0, 0.0, 0.0, 1.0]);
    assert_eq!(edges(&src).pixel(8, 5)[..3], [1.0; 3]);
    src.fill_rect(Rect::new(6, 0, 12, 12), &[0.0; 4]);
    assert_eq!(edges(&src).pixel(5, 5)[..3], [0.0; 3]);
}

#[test]
fn empty_cmyk_neighbors_supply_no_ink() {
    let mut src = Surface::new(PixelFormat::CMYKA8);
    src.fill_rect(AREA, &[1.0, 1.0, 1.0, 1.0, 0.0]);
    src.fill_rect(BLOCK, &[0.0, 0.0, 0.0, 1.0, 1.0]);
    let result = edges(&src);
    assert_eq!(result.pixel(8, 5), [0.0, 0.0, 0.0, 1.0, 1.0]);
    assert_eq!(result.pixel(5, 5), [0.0, 0.0, 0.0, 0.0, 1.0]);
}
