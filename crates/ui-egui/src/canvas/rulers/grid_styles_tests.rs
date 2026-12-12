//! #18990: the grid's three styles, read back from the rendered canvas. On 2 cm / 4 at 72 ppi (majors 0, 56, 113;
//! subdivisions 14, 28, 42) Lines draws solid majors, pixel-dotted subdivisions in a lighter tint and a darker canvas
//! edge, Dashed Lines draws every line one pixel on, one off, and Dots draws a single pixel only where a major line
//! crosses a subdivision line.

use egui::vec2;
use photocraft_engine::prefs::{LineStyle, Unit};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;

type AppHarness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// A white 300×200 document at 72 ppi at 100 %, rulers off, the grid on in `style`; `None` without a GPU adapter.
fn grid_harness(style: LineStyle) -> Option<AppHarness> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200, "resolution": 72, "background": "white"})).unwrap();
    app.session.edit_prefs(|p| {
        let g = &mut p.guides_grid_and_slices;
        (g.grid_color, g.grid_style, g.gridline_every, g.grid_unit, g.subdivisions) = ("#828282".into(), style, 2.0, Unit::Centimeters, 4);
    });
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.extras.grid = true;
    let ctx = app.ctx().clone();
    let builder = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        egui_kittest::Harness::<Box<PhotocraftApp>>::builder().with_context(ctx).with_size(vec2(1000.0, 700.0)).with_pixels_per_point(1.0).wgpu()
    }))
    .ok()?;
    let mut h = builder.build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    (v.zoom, v.center) = (1.0, [150.0, 100.0]);
    v.clear_pending();
    h.run_steps(4);
    Some(h)
}

/// The rendered colour of each document pixel `(x, y)` of `pixels`.
fn colours(h: &mut AppHarness, pixels: &[(u32, u32)]) -> Vec<[u8; 3]> {
    let image = h.render().expect("the frame rendered");
    pixels
        .iter()
        .map(|&(x, y)| {
            let at = testing::to_screen(h.state(), [f64::from(x) + 0.5, f64::from(y) + 0.5]);
            let [r, g, b, _] = image.get_pixel(at.x.floor() as u32, at.y.floor() as u32).0;
            [r, g, b]
        })
        .collect()
}

/// Whether each document pixel `(x, y)` of `pixels` shows something over the white image.
fn inked(h: &mut AppHarness, pixels: &[(u32, u32)]) -> Vec<bool> {
    colours(h, pixels).into_iter().map(|rgb| rgb != [255, 255, 255]).collect()
}

fn column(x: u32, rows: std::ops::Range<u32>) -> Vec<(u32, u32)> {
    rows.map(|y| (x, y)).collect()
}

/// The sum of a colour's channels: lower is darker.
fn lightness([r, g, b]: [u8; 3]) -> u32 {
    u32::from(r) + u32::from(g) + u32::from(b)
}

#[test]
fn grid_styles_draw_pixel_dotted_subdivisions_pixel_dashes_and_crossing_dots() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = grid_harness(LineStyle::Lines) else {
        eprintln!("skipping grid readback: no GPU adapter");
        return;
    };
    // Lines: the major column 56 is solid between rows 1 and 13; the subdivision column 14 shows the image every
    // other pixel there.
    let major = inked(&mut h, &column(56, 1..14));
    assert!(major.iter().all(|&on| on), "Lines: major column 56 is solid: {major:?}");
    let minor = inked(&mut h, &column(14, 1..14));
    assert!(minor.windows(2).all(|w| w[0] != w[1]), "Lines: subdivision column 14 alternates line / image: {minor:?}");
    // Row 0 and column 0 of the canvas get a line.
    let edges = inked(&mut h, &[(20, 0), (0, 20)]);
    assert!(edges.iter().all(|&on| on), "Lines: row 0 and column 0 are drawn: {edges:?}");
    // Subdivisions are lighter than majors, and the canvas edge darker.
    let major_ink = colours(&mut h, &[(56, 5)])[0];
    let minor_ink = colours(&mut h, &column(14, 1..3)).into_iter().find(|&rgb| rgb != [255, 255, 255]).expect("a subdivision pixel");
    assert!(lightness(minor_ink) > lightness(major_ink), "Lines: subdivision {minor_ink:?} is lighter than major {major_ink:?}");
    for edge in colours(&mut h, &[(20, 0), (0, 20)]) {
        assert!(lightness(edge) < lightness(major_ink), "Lines: canvas edge {edge:?} is darker than major {major_ink:?}");
    }

    // Dashed Lines: majors and subdivisions alternate one pixel on, one off.
    let mut h = grid_harness(LineStyle::Dashed).unwrap();
    for x in [56, 14] {
        let col = inked(&mut h, &column(x, 1..14));
        assert!(col.windows(2).all(|w| w[0] != w[1]), "Dashed: column {x} alternates 1 on / 1 off: {col:?}");
    }

    // Dots: along major column 56 only the subdivision crossings (rows 14, 28, 42) are inked; nothing on a
    // subdivision line between crossings, nothing between lines.
    let mut h = grid_harness(LineStyle::Dots).unwrap();
    let col = inked(&mut h, &column(56, 1..56));
    let on: Vec<u32> = (1..56).zip(&col).filter(|&(_, &on)| on).map(|(y, _)| y).collect();
    assert_eq!(on, [14, 28, 42], "Dots: major column 56 is inked only at the subdivision crossings");
    let off = inked(&mut h, &[(14, 20), (20, 14), (30, 30)]);
    assert!(off.iter().all(|&on| !on), "Dots: nothing between crossings: {off:?}");
}
