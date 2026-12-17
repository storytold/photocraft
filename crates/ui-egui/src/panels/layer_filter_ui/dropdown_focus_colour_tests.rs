//! #18650: after a mouse pick in the Layers panel's filter-type dropdown, its 1 px focus edge in PhotoCraft's four
//! grey themes starts from the blue measured in the reference application, and keeps the 3:1 focus contrast on every
//! surface it marks.

use craft::layers::ui::filter::FilterBy;
use craft::theme::{Appearance, Contrast, Mode, Rgba, Size, TextSize, builtins, contrast_ratio, resolve};
use craft::ui::runtime::env::Env;
use egui::accesskit::Role;
use egui::epaint::Shape;
use egui::{Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::click;
use crate::theme::AppTheme;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The type select's name: the type its face shows, then what the select is. It starts on Kind.
const FILTER_TYPE: &str = "Kind filter type";
/// The same select after the pick of Smart Object.
const PICKED_FILTER_TYPE: &str = "Smart Object filter type";
const SMART_OBJECT: &str = "Smart Object";

/// How close the Light theme's edge comes to its measured blue, in levels per channel.
const FEW_LEVELS: u8 = 3;

/// PhotoCraft's four grey themes, darkest first, with the focus blue measured in the reference application.
fn themes() -> [(&'static str, AppTheme, &'static str); 4] {
    [
        ("Dark", AppTheme::pro(), "#0f64d2"),
        ("Medium Dark", AppTheme::pro_medium(), "#0f64d2"),
        ("Medium Light", AppTheme::pro_light_gray(), "#1473e6"),
        ("Light", AppTheme::pro_light(), "#1e76e3"),
    ]
}

/// The real app in `theme`, with one document and the Layers panel's filter row shown.
fn app(theme: &AppTheme) -> AppHarness {
    let theme = theme.clone();
    let mut session = Session::new();
    session.edit_prefs(|prefs| prefs.general.auto_show_home_screen = false);
    session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        app.set_theme(&cc.egui_ctx, theme);
        app
    });
    let ctx = h.ctx.clone();
    let (request, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color", "properties", "history", "navigator"]}}));
    crate::control::handle(h.state_mut(), &ctx, &request);
    h.state_mut().ui.layers_settings.show_filters = true;
    h.run_steps(8);
    h
}

/// The colour `c` painted, as the theme's colour type.
fn rgba(c: egui::Color32) -> Rgba {
    Rgba([c.r(), c.g(), c.b(), c.a()])
}

/// The colours of every outline the last frame painted around `field`: its edge, and a ring when one is drawn.
fn outlines(h: &AppHarness, field: Rect) -> Vec<Rgba> {
    fn collect(shape: &Shape, field: Rect, out: &mut Vec<Rgba>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, field, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, field, out)),
            Shape::Rect(rect)
                if field.expand(4.0).contains_rect(rect.rect)
                    && rect.rect.width() >= field.width() * 0.5
                    && rect.stroke.width > 0.0
                    && rect.stroke.color.a() > 0 =>
            {
                out.push(rgba(rect.stroke.color));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, field, &mut out));
    out
}

/// The summed per-channel distance between two opaque colours.
fn distance(a: Rgba, b: Rgba) -> u32 {
    a.0.iter().zip(b.0.iter()).take(3).map(|(x, y)| u32::from(x.abs_diff(*y))).sum()
}

/// The focus colour the suite gives `theme` for apps without PhotoCraft's own measurements.
fn suite_focus(theme: &AppTheme) -> Rgba {
    let def = builtins().iter().find(|def| def.id == *theme.id()).expect("a built-in theme");
    let mode = if theme.is_dark() { Mode::Dark } else { Mode::Light };
    let appearance = Appearance { mode, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
    resolve(def, appearance, None).tokens.color.line.focus
}

#[test]
fn a_mouse_pick_in_the_filter_type_dropdown_shows_the_focus_edge_from_the_measured_blue_at_three_to_one() {
    for (name, theme, measured) in themes() {
        let measured = Rgba::from_hex(measured).expect("a measured colour");
        let mut h = app(&theme);
        assert_eq!(h.state().ui.theme, theme, "{name}: the app shows the theme");

        let field = h.get_by_role_and_label(Role::ComboBox, FILTER_TYPE).rect();
        click(&mut h, field.center(), Modifiers::NONE);
        let entry = h
            .query_all_by_label(SMART_OBJECT)
            .find(|n| n.accesskit_node().role() != Role::ComboBox)
            .unwrap_or_else(|| panic!("{name}: the Smart Object entry of the open list"))
            .rect()
            .center();
        click(&mut h, entry, Modifiers::NONE);
        assert_eq!(h.state().ui.layer_filter.by, FilterBy::SmartObject, "{name}: the mouse picked Smart Object");

        let colors = Env::of_root(&h.ctx).tokens.color;
        let focus = colors.line.focus;
        let field = h.get_by_role_and_label(Role::ComboBox, PICKED_FILTER_TYPE).rect();
        let painted = outlines(&h, field);
        assert!(painted.contains(&focus), "{name}: the dropdown's edge after the pick is line.focus {focus:?}; painted {painted:?}");

        for surface in [colors.surface.background, colors.surface.panel, colors.surface.chrome, colors.surface.raised, colors.surface.sunken] {
            let ratio = contrast_ratio(focus, surface);
            assert!(ratio >= 3.0, "{name}: the focus edge {focus:?} reaches 3:1 on {surface:?}, not {ratio:.2}");
        }

        let suite = suite_focus(&theme);
        let (ours, theirs) = (distance(focus, measured), distance(suite, measured));
        assert!(ours <= theirs, "{name}: the focus edge {focus:?} lies no farther from the measured {measured:?} than the suite's {suite:?}");
        match name {
            "Light" => {
                let off = focus.0.iter().zip(measured.0.iter()).take(3).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
                assert!(off <= FEW_LEVELS, "{name}: the measured blue already reaches 3:1, so the edge is {measured:?}, not {focus:?}");
            }
            "Dark" | "Medium Light" => {
                assert!(ours < theirs, "{name}: the focus edge {focus:?} moves toward the measured {measured:?} from the suite's {suite:?}");
            }
            // Every blue of the measured hue that reaches 3:1 on this mid-grey panel is as light as the suite's.
            _ => {}
        }
    }
}
