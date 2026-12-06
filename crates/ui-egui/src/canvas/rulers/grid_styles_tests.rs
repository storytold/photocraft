use super::*;

#[test]
fn rgb_eight_bit_grid_uses_pixel_strokes_without_changing_guide_styles() {
    for (style, pixel_line, themed_line) in [
        (LineStyle::Lines, GridLine::SolidWithPixelDashes, GridLine::Solid),
        (LineStyle::Dashed, GridLine::PixelDashes, GridLine::Dashed),
        (LineStyle::Dots, GridLine::PixelCrossings, GridLine::Dots),
    ] {
        assert_eq!(grid_line(style, ColorMode::Rgb, SampleType::U8), pixel_line);
        assert_eq!(grid_line(style, ColorMode::Rgb, SampleType::U16), themed_line);
        assert_eq!(grid_line(style, ColorMode::Cmyk, SampleType::U8), themed_line);
        assert_eq!(GridLine::from(guide_line(style)), themed_line);
    }
}

#[test]
fn only_the_measured_grid_color_uses_the_measured_minor_and_edge_inks() {
    let minor = Some(Color32::from_gray(195));
    let edge = Some(Color32::from_gray(86));
    assert_eq!(grid_inks(GridLine::SolidWithPixelDashes, [130; 3]), (minor, edge));
    assert_eq!(grid_inks(GridLine::PixelDashes, [130; 3]), (minor, None));
    assert_eq!(grid_inks(GridLine::PixelCrossings, [130; 3]), (None, None));
    assert_eq!(grid_inks(GridLine::SolidWithPixelDashes, [140; 3]), (None, None));
    assert_eq!(grid_inks(GridLine::SolidWithPixelDashes, [42, 60, 110]), (None, None));
    assert_eq!(grid_inks(GridLine::Solid, [130; 3]), (None, None));
}
