//! Transparency & Gamut (#25985): the swatches and the page sample follow the unsaved grid.
use craft::ui::patterns::preferences::PrefValue;
use craft::ui::primitives::{Checker, CheckerArea};
use craft::ui::style::{DataColor, StyleCx, rgba_color};
use egui::accesskit::Role;
use egui::{Color32, CornerRadius, Shape, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{CheckerColors, TransparencyAndGamut};
use serde_json::json;

use crate::prefs_ui::tests::{app_with_store, prefs_harness};
use crate::prefs_ui::{apply_window, set_draft};

type H = Harness<'static, Box<crate::PhotocraftApp>>;
const FIRST: &str = "First transparency background color";
const SECOND: &str = "Second transparency background color";
const SIZE: &str = "transparencyAndGamut.gridSize";

fn page() -> H {
    let (_, files) = app_with_store();
    prefs_harness(&files, "transparencyAndGamut", egui::vec2(1400.0, 1000.0), |app| {
        app.background_jobs = false;
        app.run(
            "prefs.set",
            json!({"values": {
                "interface.language": "en",
                "transparencyAndGamut.customLight": "#123456",
                "transparencyAndGamut.customDark": "#abcdef"
            }}),
        )
        .unwrap();
    })
}

#[test]
fn groups_expose_the_controls_and_their_hover_descriptions() {
    let mut h = page();
    let grid = h.get_by_role_and_label(Role::Group, "Transparency Settings");
    let gamut = h.get_by_role_and_label(Role::Group, "Gamut Warning");
    assert!(grid.rect().bottom() <= gamut.rect().top());
    for label in ["Grid Size:", "Grid Colors:", "Color:", "Opacity:", "%"] {
        assert!(painted(&h, &|shape| matches!(shape, Shape::Text(t) if t.galley.text() == label)), "missing {label}");
    }
    assert!(grid.query_all_by_role(Role::ComboBox).any(|n| n.accesskit_node().label().is_some_and(|s| s.trim_end_matches(':') == "Grid Size")));
    for (group, role, label, tip) in [
        (&grid, Role::ComboBox, "Grid Colors", "Colors to use for the transparency background"),
        (&grid, Role::ColorWell, FIRST, FIRST),
        (&grid, Role::ColorWell, SECOND, SECOND),
        (&gamut, Role::ColorWell, "Color", "Color to use for out of gamut image areas"),
        (&gamut, Role::SpinButton, "Gamut warning opacity", "Opacity for the out of gamut colored areas"),
    ] {
        // A tip that only repeats the control's name is not read out a second time as its description.
        if tip != label {
            let node = group.get_by_role_and_label(role, label);
            assert_eq!(node.accesskit_node().description().as_deref(), Some(tip), "{label}");
        }
    }
    for (role, label, tip) in [
        (Role::ComboBox, "Grid Colors", "Colors to use for the transparency background"),
        (Role::ColorWell, FIRST, FIRST),
        (Role::ColorWell, SECOND, SECOND),
        (Role::ColorWell, "Color", "Color to use for out of gamut image areas"),
        (Role::SpinButton, "Gamut warning opacity", "Opacity for the out of gamut colored areas"),
    ] {
        assert_eq!(hover_tips(&mut h, role, label), [tip], "{label}");
    }
}

/// The tooltips shown once the pointer has rested on the control past the tooltip delay.
fn hover_tips(h: &mut H, role: Role, label: &str) -> Vec<String> {
    fn tips(h: &H) -> Vec<String> {
        h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).filter(|tip| !tip.is_empty()).collect()
    }
    fn wait(h: &mut H, seconds: f64) {
        let now = h.ctx.input(|input| input.time);
        h.input_mut().time = Some(now + seconds);
        h.step();
        h.input_mut().time = None;
    }
    let center = h.get_by_role_and_label(role, label).rect().center();
    h.hover_at(egui::pos2(5.0, 995.0));
    h.step();
    wait(h, 0.25);
    assert!(tips(h).is_empty(), "{label}: no tooltip away from the controls");
    h.hover_at(center);
    h.step();
    wait(h, 0.75);
    h.step();
    tips(h)
}

fn painted(h: &H, matches: &dyn Fn(&Shape) -> bool) -> bool {
    fn contains(shape: &Shape, matches: &dyn Fn(&Shape) -> bool) -> bool {
        match shape {
            Shape::Vec(items) => items.iter().any(|s| contains(s, matches)),
            Shape::PaintChunk(items) => items.iter().any(|s| contains(&s.shape, matches)),
            _ => matches(shape),
        }
    }
    h.output().shapes.iter().any(|s| contains(&s.shape, matches))
}

/// Whether a rectangle filled with `color` is painted inside `area`.
fn fills_inside(h: &H, area: egui::Rect, color: Color32) -> bool {
    painted(h, &|shape| matches!(shape, Shape::Rect(r) if r.fill == color && area.contains_rect(r.rect)))
}

/// The theme's blank well in `area`: the sunken fill and the red diagonal, with no other opaque filled rectangle inside it
/// (the disabled swatch also gets a translucent dimming layer over it).
fn blank_well_painted(h: &H, area: egui::Rect) -> Result<(), String> {
    let (sunken, mark) = StyleCx::with_root(&h.ctx, |cx| (rgba_color(cx.tokens.color.surface.sunken), rgba_color(cx.tokens.color.status.bad.solid)));
    let inside = |rect: &egui::Rect| area.contains_rect(*rect);
    let other_fill = painted(h, &|shape| matches!(shape, Shape::Rect(r) if inside(&r.rect) && r.fill.a() == 255 && r.fill != sunken));
    let sunken_fill = painted(h, &|shape| matches!(shape, Shape::Rect(r) if inside(&r.rect) && r.fill == sunken));
    let diagonal = painted(h, &|shape| match shape {
        Shape::LineSegment { points: [a, b], stroke } => stroke.color == mark && inside(&egui::Rect::from_two_pos(*a, *b)) && a.x != b.x && a.y != b.y,
        Shape::Path(path) => {
            let [a, b] = path.points[..] else { return false };
            path.stroke.color == egui::epaint::ColorMode::Solid(mark) && inside(&egui::Rect::from_two_pos(a, b)) && a.x != b.x && a.y != b.y
        }
        _ => false,
    });
    match (other_fill, sunken_fill, diagonal) {
        (false, true, true) => Ok(()),
        state => {
            let rects = std::cell::RefCell::new(vec![]);
            painted(h, &|shape| {
                if let Shape::Rect(r) = shape
                    && inside(&r.rect)
                {
                    rects.borrow_mut().push(format!("{:?} {:?}", r.rect, r.fill));
                }
                false
            });
            Err(format!("{state:?} {:?} sunken {sunken:?}", rects.borrow()))
        }
    }
}

/// Compare the painted sample's texture and repeats with the requested pair and cell size.
fn check_sample(h: &H, pair: [[u8; 3]; 2], side: Option<f32>) {
    let preview = h.get_by_role_and_label(Role::Image, "Transparency preview").rect();
    assert_eq!(preview.size(), Vec2::splat(94.0));
    for (label, [r, g, b]) in [FIRST, SECOND].into_iter().zip(pair) {
        let well = h.get_by_role_and_label(Role::ColorWell, label);
        assert_eq!(well.rect().size(), Vec2::splat(42.0));
        assert!(well.rect().right() <= preview.left());
        let node = well.accesskit_node();
        assert_eq!(node.is_disabled(), side.is_none());
        let color = Color32::from_rgb(r, g, b);
        if side.is_some() {
            assert_eq!(node.value(), Some(format!("#{r:02x}{g:02x}{b:02x}")));
            assert!(fills_inside(h, well.rect(), color), "{label} paints {color:?}");
        } else {
            assert!(!node.value().is_some_and(|v| v.starts_with('#')));
            assert!(!fills_inside(h, well.rect(), color), "{label} is blank but paints {color:?}");
            assert_eq!(blank_well_painted(h, well.rect()), Ok(()), "{label} is not the blank well");
        }
    }
    let expected = if let Some(side) = side {
        let [light, dark] = pair.map(|[r, g, b]| DataColor::new(Color32::from_rgb(r, g, b)));
        let checker = Checker::new().size(side).colors(light, dark);
        StyleCx::with_root(&h.ctx, |cx| checker.shape(&h.ctx, cx.tokens, CheckerArea::Rect(preview, CornerRadius::ZERO), preview.min))
    } else {
        Shape::rect_filled(preview, 0.0, Color32::WHITE)
    };
    assert!(painted(h, &|shape| *shape == expected), "missing {expected:?}");
}

#[test]
fn every_preset_and_custom_update_the_sample_before_apply() {
    use CheckerColors::*;
    let mut h = page();
    let saved = h.state().session.prefs().transparency_and_gamut.clone();
    for choice in [Light, Medium, Dark, Red, Orange, Green, Blue, Purple, Custom] {
        assert!(set_draft(h.state_mut(), super::GRID_COLORS, PrefValue::Text(choice.name().into())));
        h.run_steps(3);
        let expected = TransparencyAndGamut { grid_colors: choice, ..saved.clone() };
        check_sample(&h, expected.colors(), Some(8.0));
        assert_eq!(h.state().session.prefs().transparency_and_gamut, saved);
    }
    apply_window(h.state_mut()).unwrap();
    let applied = &h.state().session.prefs().transparency_and_gamut;
    assert_eq!(applied.grid_colors, Custom);
    assert_eq!(applied.colors(), [[0x12, 0x34, 0x56], [0xab, 0xcd, 0xef]]);
}

#[test]
fn none_blanks_and_disables_the_pair_then_the_selected_colors_return() {
    let mut h = page();
    let pair = h.state().session.prefs().transparency_and_gamut.colors();
    for (size, side) in [("small", Some(4.0)), ("none", None), ("large", Some(16.0))] {
        assert!(set_draft(h.state_mut(), SIZE, PrefValue::Choice(size.into())));
        h.run_steps(3);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Grid Colors").accesskit_node().is_disabled(), side.is_none());
        check_sample(&h, pair, side);
    }
}

/// Opens the Color Picker from the grid swatch `label` and sets `hex` in it.
fn pick(h: &mut H, label: &str, hex: &str) -> craft::ui::dialog::DialogId {
    h.get_by_role_and_label(Role::ColorWell, label).click();
    h.run_steps(4);
    let picker = h.state().framework.dialogs.open_dialogs().last().unwrap().id;
    crate::color_picker_ui::testing::set_color(h.state_mut(), picker, hex);
    picker
}

#[test]
fn a_colour_picked_over_a_preset_chooses_custom_and_keeps_the_other_shown_colour() {
    let red = TransparencyAndGamut { grid_colors: CheckerColors::Red, ..Default::default() }.colors();
    let picked = [0x2a, 0x5d, 0x3c];
    for (label, expected) in [(FIRST, [picked, red[1]]), (SECOND, [red[0], picked])] {
        let mut h = page();
        assert!(set_draft(h.state_mut(), super::GRID_COLORS, PrefValue::Text(CheckerColors::Red.name().into())));
        h.run_steps(3);
        let ctx = h.ctx.clone();

        let before = crate::prefs_ui::transparency_grid_preview(h.state()).expect("Preferences is open");
        let picker = pick(&mut h, label, "#2a5d3c");
        crate::dialogs::cancel(h.state_mut(), &ctx, picker).unwrap();
        h.run_steps(4);
        check_sample(&h, red, Some(8.0));
        // The stored custom pair and Grid Colors are untouched, not only what the sample shows.
        assert_eq!(before.grid_colors, CheckerColors::Red);
        assert_eq!(crate::prefs_ui::transparency_grid_preview(h.state()), Some(before));

        let picker = pick(&mut h, label, "#2a5d3c");
        crate::dialogs::confirm(h.state_mut(), &ctx, picker).unwrap();
        h.run_steps(4);
        check_sample(&h, expected, Some(8.0));
        apply_window(h.state_mut()).unwrap();
        let applied = &h.state().session.prefs().transparency_and_gamut;
        assert_eq!(applied.grid_colors, CheckerColors::Custom);
        assert_eq!(applied.colors(), expected);
    }
}
