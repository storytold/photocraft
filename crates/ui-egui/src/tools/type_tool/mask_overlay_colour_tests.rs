//! #12083: while a Type Mask is typed, its red tint is Quick Mask's colour at Quick Mask's opacity blended in linear
//! light, as the reference application shows it: at 100 % over white 255, 187, 187 and over 220, 30, 30 about 238, 19,
//! 19 (each channel within 2), the glyphs left clear. With Quick Mask Options changed (not measured) the tint is
//! blended as before, by the painter. The canvas is drawn by the real canvas pass, clicked and read back from the
//! screen.

mod gpu_tests {
    use egui::{Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
    use egui_kittest::Harness;
    use photocraft_geom::Rect as DocRect;
    use serde_json::json;

    use crate::PhotocraftApp;
    use crate::canvas::{CanvasHost, canvas_view};
    use crate::state::Tool;

    /// The document's size and the view's centre, at 100 %.
    const SIZE: [u32; 2] = [400, 240];
    const CENTER: [f32; 2] = [200.0, 120.0];
    /// The measured document's red square, as x, y, width, height.
    const SQUARE: [u32; 4] = [260, 40, 110, 160];
    /// Where the mask's text starts: left of the square, on white.
    const TEXT_AT: [f32; 2] = [40.0, 150.0];

    /// A white document with a (220, 30, 30) square and the Horizontal Type Mask in hand, Quick Mask Options changed by
    /// `options` first (`None`: the defaults).
    fn app(options: Option<serde_json::Value>) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": SIZE[0], "height": SIZE[1], "background": "white"})).unwrap();
        let [x, y, width, height] = SQUARE;
        app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
        app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        if let Some(options) = options {
            let before = app.session.quick_mask_options;
            app.run("channel.options", options).unwrap();
            assert_ne!(app.session.quick_mask_options, before, "the Quick Mask Options changed");
        }
        app.sync_views();
        app.ui.extras.snap = false;
        // The Contextual Task Bar would cover the open white the tint is read from.
        app.ui.panels.context_task_bar = false;
        app.ui.tool_options.type_size = 72.0;
        app.ui.tool = Tool::HorizontalTypeMask;
        app
    }

    /// What the screen showed while "MM" was typed into a Type Mask.
    struct Shown {
        /// The read-back screen, row by row, and its width.
        pixels: Vec<[u8; 4]>,
        width: usize,
        canvas: Rect,
        /// The mask's glyphs' bounds in the document.
        glyphs: DocRect,
    }

    impl Shown {
        /// The screen point of a document point at 100 %.
        fn at(&self, x: f32, y: f32) -> Pos2 {
            self.canvas.center() + vec2(x - CENTER[0], y - CENTER[1])
        }

        fn rgb(&self, p: Pos2) -> [u8; 3] {
            let [r, g, b, _] = self.pixels[p.y as usize * self.width + p.x as usize];
            [r, g, b]
        }
    }

    /// `app`'s canvas at 100 % on a software adapter: a click there starts the mask, "MM" is typed, and the screen is
    /// read back. `None` on a machine without an adapter. Every frame runs in the harness, so its renderer sees every
    /// texture the canvas makes.
    fn rendered(app: Box<PhotocraftApp>) -> Option<Shown> {
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(SIZE[0] as f32 + 40.0, SIZE[1] as f32 + 40.0));
        let ctx = app.ctx().clone();
        // `wgpu()` creates the render state and panics when no adapter is found.
        let builder = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Harness::<Box<PhotocraftApp>>::builder().with_context(ctx).with_size(canvas.size()).with_pixels_per_point(1.0).with_max_steps(64).wgpu()
        }));
        let Ok(builder) = builder else {
            eprintln!("skipping the Type Mask tint readback: no graphics adapter");
            return None;
        };
        let mut h = builder.build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                let mut view = app.ui.views[0].clone();
                view.zoom = 1.0;
                view.center = CENTER;
                view.clear_pending();
                canvas_view(app, ui, CanvasHost::main(0), canvas, view, true);
            },
            app,
        );
        h.run_steps(4);
        let press = canvas.center() + vec2(TEXT_AT[0] - CENTER[0], TEXT_AT[1] - CENTER[1]);
        h.hover_at(press);
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: press, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        assert!(h.state().ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "the click started a Type Mask");
        super::super::host::type_text(h.state_mut(), "MM");
        h.run_steps(6);
        let app = h.state();
        let layer = photocraft_doc::LayerId(app.ui.text_edit.as_ref().expect("still typing").layer);
        let glyphs = super::super::text_layer(&app.session.active().unwrap().doc, layer)
            .and_then(|t| t.cache.as_ref())
            .map(photocraft_raster::Surface::content_bounds)
            .expect("the mask's glyphs");
        let image = h.render().expect("render");
        let (width, pixels) = (image.width() as usize, image.pixels().map(|p| p.0).collect());
        Some(Shown { pixels, width, canvas, glyphs })
    }

    fn near(got: [u8; 3], want: [u8; 3], within: u8) -> bool {
        got.iter().zip(want).all(|(&g, w)| g.abs_diff(w) <= within)
    }

    /// Open white well away from the text and the square.
    const WHITE_SPOT: [f32; 2] = [150.0, 40.0];

    #[test]
    fn the_tint_has_the_measured_colours_with_the_glyphs_clear() {
        let _gpu = photocraft_testkit::gpu_lock();
        let Some(shown) = rendered(app(None)) else { return };

        let over_white = shown.rgb(shown.at(WHITE_SPOT[0], WHITE_SPOT[1]));
        assert!(near(over_white, [255, 187, 187], 2), "over white: {over_white:?} (the painter's blend gives about 255, 127, 127)");
        let [x, y, width, height] = SQUARE.map(|v| v as f32);
        let over_red = shown.rgb(shown.at(x + width / 2.0, y + height / 2.0));
        assert!(near(over_red, [238, 19, 19], 2), "over the 220, 30, 30 square: {over_red:?}");

        // Inside the glyphs' box the white shows through where the glyphs are: untinted white pixels.
        let g = shown.glyphs;
        let (from, to) = (shown.at(g.x0 as f32, g.y0 as f32), shown.at(g.x1 as f32, g.y1 as f32));
        let clear = (from.y as u32..to.y as u32)
            .flat_map(|y| (from.x as u32..to.x as u32).map(move |x| pos2(x as f32, y as f32)))
            .filter(|&p| shown.rgb(p) == [255, 255, 255])
            .count();
        assert!(clear > 50, "the glyphs stay clear (255, 255, 255): {clear} white pixels in {g:?}");
    }

    #[test]
    fn changed_quick_mask_options_keep_the_painters_blend() {
        let _gpu = photocraft_testkit::gpu_lock();
        // 70 % red: blended by the painter, white's green and blue are 255 · 0.3 ≈ 77; in linear light they would be
        // about 149.
        let Some(shown) = rendered(app(Some(json!({"channel": "quickMask", "opacity": 70})))) else { return };
        let over_white = shown.rgb(shown.at(WHITE_SPOT[0], WHITE_SPOT[1]));
        assert!(near(over_white, [255, 77, 77], 3), "over white with Quick Mask at 70 %: {over_white:?}");
    }
}
