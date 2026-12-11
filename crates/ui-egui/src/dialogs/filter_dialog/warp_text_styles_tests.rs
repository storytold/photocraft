//! #3656: Warp Text's Style menu shows an icon beside each style, drawn from the style's own warp,
//! and the styles in the reference application's groups.

use egui::accesskit::Role;
use egui::{Pos2, Rect, Shape};
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

use super::open;
use crate::PhotocraftApp;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// The Warp Text dialog over a new type layer, its Style list open.
fn open_style_list() -> Harness {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.state_mut().run("file.new", json!({"width": 400, "height": 200})).unwrap();
    h.state_mut().run("type.create", json!({"text": "Warp", "x": 20, "y": 120, "size": 60})).unwrap();
    open(h.state_mut(), "type.warpText").unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ComboBox, "Style").click();
    h.run_steps(3);
    h
}

/// The open list's options by name, with `―` where a separator sits, in list order.
fn list_order(h: &Harness) -> Vec<String> {
    h.query_all(by().predicate(|n| n.role() == Role::ListBoxOption || (n.role() == Role::ListItem && n.is_hidden())))
        .map(|n| if n.accesskit_node().role() == Role::ListBoxOption { n.accesskit_node().label().unwrap_or_default() } else { "―".into() })
        .collect()
}

/// The open lines (paths) and the texts, with where each sits, painted in the last frame, flattened out of nested shapes.
fn painted(h: &Harness) -> (Vec<Vec<Pos2>>, Vec<(String, Rect)>) {
    fn walk(shape: &Shape, lines: &mut Vec<Vec<Pos2>>, texts: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, lines, texts)),
            Shape::Path(path) if !path.closed && path.points.len() >= 2 => lines.push(path.points.clone()),
            Shape::LineSegment { points, .. } => lines.push(points.to_vec()),
            Shape::Text(text) => texts.push((text.galley.text().to_owned(), text.visual_bounding_rect())),
            _ => {}
        }
    }
    let (mut lines, mut texts) = (Vec::new(), Vec::new());
    for clipped in &h.output().shapes {
        walk(&clipped.shape, &mut lines, &mut texts);
    }
    (lines, texts)
}

/// How far a line strays from the straight segment between its ends, in points.
fn bow(line: &[Pos2]) -> f32 {
    let (a, b) = (line[0], line[line.len() - 1]);
    let d = b - a;
    let len = d.length();
    if len <= f32::EPSILON {
        return 0.0;
    }
    line.iter().map(|p| ((*p - a).x * d.y - (*p - a).y * d.x).abs() / len).fold(0.0, f32::max)
}

#[test]
fn each_style_has_an_icon_before_its_name_drawn_from_its_warp() {
    let h = open_style_list();
    let (lines, texts) = painted(&h);
    // The rows in view: the list scrolls, its last styles may be below the fold.
    let rows: Vec<(String, Rect)> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect())).collect();
    assert!(rows.len() > 10 && rows[0].0 == "None", "{rows:?}");
    for (style, row) in &rows {
        let (style, row) = (style.as_str(), *row);
        let name = texts.iter().find(|(text, at)| text == style && row.contains_rect(*at)).map(|(_, at)| at.left());
        let name = name.unwrap_or_else(|| panic!("the {style} row shows its name"));
        // The icon's lines sit inside the row, before the name; the current style's check mark is a
        // three-point line.
        let icon: Vec<&Vec<Pos2>> = lines.iter().filter(|l| l.len() > 3 && l.iter().all(|p| row.contains(*p) && p.x < name)).collect();
        assert!(icon.len() >= 4, "the {style} row draws an icon before its name, found {} lines", icon.len());
        let curved = icon.iter().any(|l| bow(l) > 0.5);
        // None is the untouched grid; every preset bends it.
        assert_eq!(curved, style != "None", "the {style} icon's grid is bent only by a warp");
    }
}

#[test]
fn the_styles_are_listed_in_the_reference_groups() {
    let h = open_style_list();
    let order = list_order(&h);
    let expected = [
        "None",
        "―",
        "Arc",
        "Arc Lower",
        "Arc Upper",
        "―",
        "Arch",
        "Bulge",
        "Shell Lower",
        "Shell Upper",
        "―",
        "Flag",
        "Wave",
        "Fish",
        "Rise",
        "―",
        "Fisheye",
        "Inflate",
        "Squeeze",
        "Twist",
    ];
    // The list scrolls: its last styles may be below the fold, but every group start is in view.
    assert!(order.iter().filter(|o| *o == "―").count() == 4, "{order:?}");
    assert_eq!(order, expected[..order.len()]);
}
