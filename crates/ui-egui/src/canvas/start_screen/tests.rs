//! #15527: the Home screen uses the framework's Home layout, with Home and Learn in a left rail beside the content,
//! the community links at the bottom of that rail and the PhotoCraft title above the page.
use crate::PhotocraftApp;
use crate::theme::AppTheme;
use craft::theme::{Rgba, contrast_ratio};
use craft::ui::style::{StyleCx, SurroundLook};
use egui::{Color32, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type H = Harness<'static, Box<PhotocraftApp>>;

const DROP_HINT: &str = "Drop an image or PSD anywhere to open it.";

fn harness() -> H {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let mut h = Harness::builder()
        .with_size(egui::vec2(1100.0, 700.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::start_screen(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

/// The rectangle of the first node labelled `label`.
fn rect(h: &H, label: &str) -> egui::Rect {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("{label} is shown")).rect()
}

#[test]
fn home_and_the_links_sit_in_a_rail_left_of_the_content_at_desktop_width() {
    let h = harness();
    let hint = rect(&h, DROP_HINT);
    let title = rect(&h, "PhotoCraft");
    for label in ["Home", "Learn", "Website", "Discord", "GitHub"] {
        let link = rect(&h, label);
        assert!(link.right() <= hint.left(), "{label} {link:?} must be in the rail left of the drop hint {hint:?}");
        assert!(link.right() <= title.left(), "{label} {link:?} must be left of the title {title:?}");
    }
    assert!(rect(&h, "Home").bottom() <= rect(&h, "Learn").top(), "Learn follows Home");
    let middle = h.ctx.content_rect().center().y;
    for label in ["Website", "Discord", "GitHub"] {
        assert!(rect(&h, label).top() > middle, "{label} sits at the bottom of the rail");
    }
    assert!(title.bottom() <= hint.top(), "the title is above the page");
}

/// The fill Home stands on: the topmost plain rectangle over most of the window (the theme's dot pattern is a textured
/// one over it).
fn room_fill(h: &H) -> Color32 {
    fn find(shape: &Shape, window: egui::Vec2) -> Option<Color32> {
        match shape {
            Shape::Vec(shapes) => shapes.iter().rev().find_map(|shape| find(shape, window)),
            Shape::Rect(r) if r.brush.is_none() && r.fill.is_opaque() && r.rect.width() > window.x / 2.0 && r.rect.height() > window.y / 2.0 => Some(r.fill),
            _ => None,
        }
    }
    let window = h.ctx.content_rect().size();
    h.output().shapes.iter().rev().find_map(|clipped| find(&clipped.shape, window)).expect("Home fills its room")
}

/// #25943: the darker pasteboard greys do not reach Home, whose rail links and drop hint are drawn straight on its
/// fill and would fall below 4.5:1 contrast on them in the light brightnesses.
#[test]
fn home_text_keeps_its_contrast_where_the_pasteboard_is_darker() {
    // Each brightness, and whether its Home grey differs from its pasteboard (the medium one's are the same).
    let themes = [
        (AppTheme::pro(), "dark", "craft.pro", true),
        (AppTheme::pro_medium(), "dark", "craft.pro-medium-gray", false),
        (AppTheme::pro_light_gray(), "light", "craft.pro-light-gray", true),
        (AppTheme::pro_light(), "light", "craft.pro", true),
    ];
    for (theme, mode, id, own_grey) in themes {
        let mut h = harness();
        h.state_mut()
            .run("prefs.set", serde_json::json!({"values": {"interface.appearanceMode": mode, "interface.darkTheme": id, "interface.lightTheme": id}}))
            .expect("pick the brightness theme");
        // The app's frame hook is what hands the picked theme to the runtime.
        let ctx = h.ctx.clone();
        for _ in 0..4 {
            h.state_mut().framework_before_input(&ctx);
            h.step();
        }
        let fill = room_fill(&h);
        let (pasteboard, inks) = StyleCx::with_root(&h.ctx, |cx| (SurroundLook::of(cx.tokens).fill, [cx.tokens.color.text.normal, cx.tokens.color.text.muted]));
        assert_eq!(pasteboard, theme.tokens().canvas, "{theme:?} is the theme on screen");
        for ink in inks {
            let ratio = contrast_ratio(ink, Rgba::from(fill));
            assert!(ratio >= 4.5, "{id} {mode}: {ink:?} on Home's {fill:?} is {ratio:.2}:1");
        }
        if own_grey {
            assert!(fill.r() > pasteboard.r(), "{id} {mode}: Home {fill:?} must stay lighter than the pasteboard {pasteboard:?}");
        }
    }
}

/// The width of the first recent card on a Home screen `width` points wide, with six recent files.
fn card_width(width: f32) -> f32 {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    for n in 1..=6 {
        app.push_recent(&format!("/tmp/photocraft-home/card-{n}.png"));
    }
    let mut h = Harness::builder()
        .with_size(egui::vec2(width, 700.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::start_screen(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    // A card is named for the file without its extension, then its age and type.
    h.query_all_by_label_contains("card-6, ").next().expect("card-6 is shown").rect().width()
}

/// #16172: the recent cards keep one size, as many to a row as fit, as before the framework move; they do not grow
/// to fill a wider window.
#[test]
fn recent_cards_keep_one_size_in_a_wider_window() {
    let (narrow, wide) = (card_width(1100.0), card_width(1600.0));
    assert!((narrow - wide).abs() < 1.0, "a card is {narrow} points wide at 1100 and {wide} at 1600");
    assert!(wide < 300.0, "a card is a card, not a share of the row: {wide}");
}
