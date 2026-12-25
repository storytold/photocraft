//! Edit › Preferences › Units & Rulers (#26003): the four groups in two columns, the point size's radio buttons, the
//! hover texts and the search.
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::PointSize;
use serde_json::json;

use crate::PhotocraftApp;
use crate::prefs_ui::{apply_window, open_preferences};

type H = Harness<'static, Box<PhotocraftApp>>;

const POSTSCRIPT: &str = "PostScript (72 points/inch)";
const TRADITIONAL: &str = "Traditional (72.27 points/inch)";

fn page(density: &str) -> H {
    let density = density.to_owned();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.execute("prefs.set", json!({"values": {"interface.language": "en", "interface.density": density}})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default());
        app.background_jobs = false;
        open_preferences(&mut app, "unitsAndRulers");
        app
    });
    h.run_steps(5);
    h
}

fn wide() -> H {
    page("compact")
}

/// The boxes of the four groups: Units, Column Size, the resolutions, the point size.
fn boxes(h: &H) -> [egui::Rect; 4] {
    // The radio group inside the last box has the box's name too; the box is the outer one.
    ["Units", "Column Size", "New Document Preset Resolutions", "Point/Pica Size"].map(|title| {
        h.query_all_by_role_and_label(Role::Group, title)
            .map(|node| node.rect())
            .max_by(|a, b| a.area().total_cmp(&b.area()))
            .unwrap_or_else(|| panic!("no group {title}"))
    })
}

fn is_on(h: &H, radio: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, radio).accesskit_node().toggled() == Some(Toggled::True)
}

#[test]
fn the_four_groups_stand_in_two_columns_with_their_controls() {
    for density in ["compact", "comfortable"] {
        let h = page(density);
        let [units, column, resolutions, points] = boxes(&h);
        assert!(units.bottom() <= column.top() && resolutions.bottom() <= points.top(), "{density}: {units:?} {column:?} {resolutions:?} {points:?}");
        for (left, right) in [(units, resolutions), (units, points), (column, resolutions), (column, points)] {
            assert!(left.right() <= right.left(), "{density}: {left:?} is left of {right:?}");
        }
        assert!((units.top() - resolutions.top()).abs() < 1.0, "{density}: the columns start level");
        for (group, role, first, second) in [
            (units, Role::ComboBox, "Rulers", "Type"),
            (column, Role::SpinButton, "Width", "Gutter"),
            (resolutions, Role::SpinButton, "Print Resolution", "Screen Resolution"),
            (points, Role::RadioButton, POSTSCRIPT, TRADITIONAL),
        ] {
            let rects = [first, second].map(|label| control(&h, role, label).rect());
            assert!(rects.iter().all(|rect| group.contains_rect(*rect)), "{density}: {first} and {second} are in their group");
            assert!(rects[0].bottom() <= rects[1].top(), "{density}: {first} is over {second}");
        }
    }
}

/// The control named `label`, with or without the colon its field shows.
fn control<'a>(h: &'a H, role: Role, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(role)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("no {role:?} {label}"))
}

#[test]
fn whole_numbers_show_without_a_decimal_part() {
    let h = wide();
    for (label, value) in [("Width", "180"), ("Gutter", "12"), ("Print Resolution", "300"), ("Screen Resolution", "72")] {
        assert_eq!(control(&h, Role::SpinButton, label).accesskit_node().value().as_deref(), Some(value), "{label}");
    }
}

#[test]
fn the_point_size_radio_buttons_edit_the_draft_and_ok_stores_it() {
    let mut h = wide();
    assert!(is_on(&h, POSTSCRIPT) && !is_on(&h, TRADITIONAL), "PostScript is the default");
    h.get_by_role_and_label(Role::RadioButton, TRADITIONAL).click();
    h.run_steps(3);
    assert!(is_on(&h, TRADITIONAL) && !is_on(&h, POSTSCRIPT));
    assert_eq!(h.state().session.prefs().units_and_rulers.point_size, PointSize::PostScript, "nothing is stored before OK");
    apply_window(h.state_mut()).unwrap();
    assert_eq!(h.state().session.prefs().units_and_rulers.point_size, PointSize::Traditional);
}

#[test]
fn the_controls_show_their_hover_texts() {
    let mut h = wide();
    for (role, label, tip) in [
        (Role::ComboBox, "Type", "Units to use for type"),
        (Role::SpinButton, "Width", "Column size used for Crop and Image Size"),
        (Role::SpinButton, "Gutter", "Gutter width used for Crop and Image Size"),
        (Role::SpinButton, "Print Resolution", "Set the resolution for new document presets destined for print"),
        (Role::SpinButton, "Screen Resolution", "Set the resolution for new document presets destined for the screen"),
        (Role::RadioButton, POSTSCRIPT, "Pica size definition"),
        (Role::RadioButton, TRADITIONAL, "Pica size definition"),
    ] {
        assert_eq!(hover_tips(&mut h, role, label), [tip], "{label}");
    }
}

/// The tooltips shown once the pointer has rested on the control past the tooltip delay.
fn hover_tips(h: &mut H, role: Role, label: &str) -> Vec<String> {
    fn wait(h: &mut H, seconds: f64) {
        let now = h.ctx.input(|input| input.time);
        h.input_mut().time = Some(now + seconds);
        h.step();
        h.input_mut().time = None;
    }
    let center = control(h, role, label).rect().center();
    h.hover_at(egui::pos2(5.0, 995.0));
    h.step();
    wait(h, 0.25);
    h.hover_at(center);
    h.step();
    wait(h, 0.75);
    h.step();
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).filter(|tip| !tip.is_empty()).collect()
}

/// The search shows only the rows a label matches; a group's title, or a name a row had before the page got its
/// groups, brings up the page.
#[test]
fn the_search_finds_the_rows_and_the_page() {
    for (query, role, found, hidden) in [
        ("gutter", Role::SpinButton, "Gutter", Some("Print Resolution")),
        ("screen resolution", Role::SpinButton, "Screen Resolution", Some("Gutter")),
        ("column size", Role::SpinButton, "Width", None),
        ("column width", Role::SpinButton, "Width", None),
        ("type units", Role::ComboBox, "Type", None),
        ("point size", Role::RadioButton, TRADITIONAL, None),
    ] {
        let mut h = wide();
        h.get_by_label("Search settings").click();
        h.run_steps(2);
        h.get_by_label("Search settings").type_text(query);
        h.run_steps(5);
        control(&h, role, found);
        if let Some(hidden) = hidden {
            assert!(h.query_all_by_role_and_label(Role::SpinButton, hidden).next().is_none(), "{query}: {hidden} does not match");
        }
    }
}
