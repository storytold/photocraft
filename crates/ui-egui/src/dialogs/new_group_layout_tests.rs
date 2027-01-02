//! #26474: the New Group dialogs' two-row layout, closed Color chip, seven-group Mode list and Tab order, as measured
//! in the reference application.

use egui::accesskit::Role;
use egui::{Color32, Rect, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LabelColor;
use serde_json::json;

use super::{FROM_LAYERS, NEW_GROUP};
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{set, top};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The New Group dialog for `command` over a new document with a layer, in a window `height` points tall.
fn dialog(command: &str, height: f32) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({"name": "A"})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1280.0, height))
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn rect(h: &H, role: Role, label: &str) -> Rect {
    h.get_by_role_and_label(role, label).rect()
}

fn same_row(a: Rect, b: Rect) -> bool {
    (a.center().y - b.center().y).abs() < 1.0
}

fn filled_rects(h: &H) -> Vec<(Rect, Color32)> {
    fn walk(shape: &Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => out.push((rect.rect, rect.fill)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.output().shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

fn label_swatch(color: LabelColor) -> Color32 {
    let rgba = crate::panels::layers_tree::ui_label(color).expect("a colour swatch").swatch().0;
    Color32::from_rgb(rgba[0], rgba[1], rgba[2])
}

#[test]
fn rows_follow_the_reference_and_ok_and_cancel_stand_in_a_column_on_the_right() {
    for command in [NEW_GROUP, FROM_LAYERS] {
        let h = dialog(command, 800.0);
        let name = rect(&h, Role::TextInput, "Name");
        let color = rect(&h, Role::ComboBox, "Color");
        let mode = rect(&h, Role::ComboBox, "Mode");
        let opacity = rect(&h, Role::SpinButton, "Opacity");
        let ok = rect(&h, Role::Button, "OK");
        let cancel = rect(&h, Role::Button, "Cancel");

        assert!(same_row(name, color) && name.right() <= color.left(), "{command}: Color {color:?} stands right of Name {name:?}");
        assert!(color.bottom() <= mode.top() && same_row(mode, opacity) && mode.right() <= opacity.left(), "{command}: Mode, then Opacity, on the second row");

        let body_right = [name, color, mode, opacity].iter().map(|r| r.right()).fold(f32::MIN, f32::max);
        assert!(ok.left() >= body_right && cancel.left() >= body_right, "{command}: OK and Cancel stand right of every row");
        assert!((ok.left() - cancel.left()).abs() < 1.0 && ok.bottom() <= cancel.top(), "{command}: OK over Cancel in one column");
        assert!(ok.top() <= name.bottom(), "{command}: the column starts at the top of the rows");
    }
}

#[test]
fn closed_color_dropdown_shows_the_chosen_colors_chip() {
    for command in [NEW_GROUP, FROM_LAYERS] {
        let mut h = dialog(command, 800.0);
        let id = top(h.state());
        for color in [LabelColor::Red, LabelColor::Blue] {
            set(h.state_mut(), id, "color", json!(color.id())).unwrap();
            h.run_steps(4);
            let box_rect = rect(&h, Role::ComboBox, "Color");
            let want = label_swatch(color);
            let painted = filled_rects(&h).into_iter().any(|(r, fill)| fill == want && box_rect.expand(1.0).contains_rect(r));
            assert!(painted, "{command} {color:?}: closed Color dropdown paints its chip inside {box_rect:?}");
        }
    }
}

#[test]
fn the_mode_list_separates_its_seven_groups_with_pass_through_alone_first() {
    for command in [NEW_GROUP, FROM_LAYERS] {
        let mut h = dialog(command, 2000.0);
        // The tall window shows all 28 modes and 6 group separators down to Luminosity.
        h.get_by_role_and_label(Role::ComboBox, "Mode").click();
        h.run_steps(4);
        let list = h.get_by_role_and_label(Role::ListBox, "Mode");
        let mut groups: Vec<Vec<String>> = vec![Vec::new()];
        for n in list.children_recursive() {
            let a = n.accesskit_node();
            match a.role() {
                Role::ListBoxOption => groups.last_mut().unwrap().extend(a.label()),
                Role::ListItem if a.label().is_none() => groups.push(Vec::new()),
                _ => {}
            }
        }
        // An empty group would be a leading or doubled separator, so none is dropped here.
        let firsts: Vec<_> = groups.iter().map(|g| g.first().map_or("(empty group)", String::as_str)).collect();
        let lasts: Vec<_> = groups.iter().map(|g| g.last().map_or("(empty group)", String::as_str)).collect();
        assert_eq!(firsts, ["Pass Through", "Normal", "Darken", "Lighten", "Overlay", "Difference", "Hue"], "{command}: {groups:?}");
        assert_eq!(lasts, ["Pass Through", "Dissolve", "Darker Color", "Lighter Color", "Hard Mix", "Divide", "Luminosity"], "{command}: {groups:?}");
    }
}

#[test]
fn tab_visits_the_controls_in_the_reference_order() {
    for command in [NEW_GROUP, FROM_LAYERS] {
        let mut h = dialog(command, 800.0);
        assert!(h.get_by_role_and_label(Role::TextInput, "Name").is_focused(), "{command}: the dialog opens on Name");
        let mut stops = Vec::new();
        let mut wrapped = false;
        for _ in 0..10 {
            h.key_press(egui::Key::Tab);
            h.run_steps(2);
            let focused = h.root().children_recursive().find(|n| n.is_focused()).expect("a control has the focus");
            let a = focused.accesskit_node();
            let stop = a.label().unwrap_or_default().to_string();
            if a.role() == Role::TextInput && stop == "Name" {
                wrapped = true;
                break;
            }
            stops.push(stop);
        }
        // The window's own close button in the title band, which every dialog has, is the one stop besides the reference's.
        let body: Vec<_> = stops.iter().map(String::as_str).filter(|s| *s != "Close").collect();
        assert_eq!(body, ["Color", "Mode", "Opacity", "OK", "Cancel"], "{command} Tab stops: {stops:?}");
        assert!(stops.iter().skip_while(|s| *s != "Cancel").skip(1).all(|s| s == "Close"), "{command}: Name follows Cancel: {stops:?}");
        assert!(wrapped, "{command}: Tab returns to Name: {stops:?}");
    }
}
