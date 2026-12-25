//! #12500: the Warp style menu starts at Custom (no None), in the reference's order: Custom, the
//! fifteen presets, Cylinder. A warp opened as None shows as Custom; over type a None warp keeps
//! its own reading.

use super::*;

const ORDER: [WarpStyle; 17] = [
    WarpStyle::Custom,
    WarpStyle::Arc,
    WarpStyle::ArcLower,
    WarpStyle::ArcUpper,
    WarpStyle::Arch,
    WarpStyle::Bulge,
    WarpStyle::ShellLower,
    WarpStyle::ShellUpper,
    WarpStyle::Flag,
    WarpStyle::Wave,
    WarpStyle::Fish,
    WarpStyle::Rise,
    WarpStyle::Fisheye,
    WarpStyle::Inflate,
    WarpStyle::Squeeze,
    WarpStyle::Twist,
    WarpStyle::Cylinder,
];

#[test]
fn the_list_starts_at_custom_and_has_no_none() {
    let keys: Vec<String> = style_entries(false).into_iter().map(|e| e.key).collect();
    assert_eq!(keys, ORDER.map(|s| s.id().to_string()));
}

#[test]
fn a_warp_opened_as_none_shows_as_custom() {
    let b = [0.0, 0.0, 40.0, 20.0];
    assert_eq!(warp_values(&SessionWarp::new(Warp::none(b), false)).style, WarpStyle::Custom.id());
    // Over type None is Warp Text's own style, not an untouched grid.
    assert_eq!(warp_values(&SessionWarp::new(Warp::none(b), true)).style, WarpStyle::None.id());
}

/// #29007: the open list in the options bar shows the reference application's six groups, and an icon before every
/// name except Custom's.
#[test]
fn the_open_list_shows_the_groups_and_an_icon_per_style() {
    use egui::accesskit::Role;
    use egui::{Rect, Shape};
    use egui_kittest::kittest::{NodeT, Queryable, by};

    /// The lines (as their bounds) and the texts of a frame.
    fn walk(shape: &Shape, lines: &mut Vec<Rect>, texts: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, lines, texts)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| walk(&clipped.shape, lines, texts)),
            // The current style's check mark is a line of three points.
            Shape::Path(path) if !path.closed && path.points.len() > 3 => lines.push(Rect::from_points(&path.points)),
            Shape::Text(text) => texts.push((text.galley.text().to_owned(), text.visual_bounding_rect())),
            _ => {}
        }
    }

    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 500, "height": 400})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.warp", json!({})).unwrap();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, "Warp").click();
    h.run_steps(4);

    let name = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().unwrap_or_default();
    let listed: Vec<String> = h
        .query_all(by().predicate(|n| n.role() == Role::ListBoxOption || (n.role() == Role::ListItem && n.is_hidden())))
        .map(|n| if n.accesskit_node().role() == Role::ListBoxOption { name(&n) } else { "―".into() })
        .collect();
    let groups: Vec<Vec<&str>> = listed.split(|row| row == "―").map(|group| group.iter().map(String::as_str).collect()).collect();
    let expected: [&[&str]; 6] = [
        &["Custom"],
        &["Arc", "Arc Lower", "Arc Upper"],
        &["Arch", "Bulge", "Shell Lower", "Shell Upper"],
        &["Flag", "Wave", "Fish", "Rise"],
        &["Fisheye", "Inflate", "Squeeze", "Twist"],
        &["Cylinder"],
    ];
    assert_eq!(groups, expected);

    let (mut lines, mut texts) = (Vec::new(), Vec::new());
    h.output().shapes.iter().for_each(|clipped| walk(&clipped.shape, &mut lines, &mut texts));
    for row in h.query_all_by_role(Role::ListBoxOption) {
        let (style, row) = (name(&row), row.rect());
        let left = texts.iter().find(|(text, at)| *text == style && row.contains_rect(*at)).map(|(_, at)| at.left());
        let left = left.unwrap_or_else(|| panic!("the {style} row is in view with its name"));
        let icon = lines.iter().any(|line| row.contains_rect(*line) && line.right() < left);
        assert_eq!(icon, style != "Custom", "the icon before {style}");
    }
}
