//! Original synthetic UI fixtures for #13466; no external images or proprietary assets.
use super::*;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

type H = Harness<'static, Box<PhotocraftApp>>;

#[test]
fn shape_panel_key_tracks_library_and_defined_outlines() -> Result<(), String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    let before = panel_key(&app, SHAPES.id);
    app.session.presets_mut().shapes[0].items[0].name.push_str(" renamed");
    let renamed = panel_key(&app, SHAPES.id);
    assert_ne!(before, renamed);
    app.run("path.set", json!({"name":"work", "path":{"subpaths":[{"closed":true,"knots":[[1,1],[30,1],[15,30]]}]}}))?;
    app.run("edit.defineCustomShape", json!({"name":"Triangle"}))?;
    let defined = panel_key(&app, SHAPES.id);
    assert_ne!(renamed, defined);
    app.session.edit_state.custom_shapes[0].path.inverted = true;
    let inverted = panel_key(&app, SHAPES.id);
    assert_ne!(defined, inverted);
    assert_eq!(inverted, panel_key(&app, SHAPES.id));
    Ok(())
}

#[test]
fn shape_keywords_cover_builtins_and_skip_top_level_shapes() {
    let mut rows = Vec::new();
    for group in photocraft_engine::presets::shapes::builtin() {
        rows.push(PresetRow::group((), group.name, 0));
        rows.extend(group.items.into_iter().map(|item| PresetRow::item((), item.name, 1)));
    }
    rows.push(PresetRow::item((), "Summation", 0));
    add_shape_keywords(&mut rows);
    for row in rows {
        assert_eq!(row.keywords.is_empty(), row.depth == 0, "{}", row.label);
    }
}

fn picker(canvas: bool) -> Result<(H, String, String, String), String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    app.ui.tool = Tool::CustomShape;
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let group = groups.iter().find(|group| group.items.len() >= 6).ok_or("fixture needs six shapes in one group")?;
    let names = (group.name.clone(), group.items[0].name.clone(), group.items[1].name.clone());
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if canvas {
                show_shape_popover(ui, app);
            } else {
                shape_picker(app, ui);
            }
        },
        app,
    );
    h.run_steps(4);
    open(&mut h, canvas);
    Ok((h, names.0, names.1, names.2))
}

fn button(h: &mut H, at: Pos2, button: PointerButton, down: bool) {
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button, pressed: down, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn click(h: &mut H, label: &str, button_kind: PointerButton) {
    let at = h.get_by_label(label).rect().center();
    button(h, at, button_kind, true);
    button(h, at, button_kind, false);
    h.run_steps(3);
}

fn click_group(h: &mut H, label: &str) {
    use craft::ui::contract::{Component as _, Meta as _};
    use craft::ui::list::ListRow;
    use craft::ui::style::StyleCx;
    // TileGrid exposes the expandable header, not its node(false) disclosure face. Its real TOGGLE part
    // occupies ListRow::disclosure_at; a click at the header centre selects rather than expands it.
    let headers: Vec<_> = h
        .query_all_by_label(label)
        .filter(|node| matches!(node.accesskit_node().role(), Role::Heading | Role::ListBoxOption) && node.accesskit_node().data().is_expanded().is_some())
        .collect();
    assert_eq!(headers.len(), 1, "one actual expandable header named {label}");
    let rect = headers[0].rect();
    let at = StyleCx::with_root(&h.ctx, |cx| {
        let row = ListRow::new(label.to_owned()).heading().group(false).disclosure_by_host();
        let style = ListRow::style(cx, row.style_key());
        row.disclosure_at(&style, rect, false, &|_| 0.0).map(|rect| rect.center())
    });
    assert!(at.is_some(), "the folder has a disclosure column");
    let Some(at) = at else { return };
    button(h, at, PointerButton::Primary, true);
    button(h, at, PointerButton::Primary, false);
    h.run_steps(3);
}

fn open(h: &mut H, canvas: bool) {
    if canvas {
        open_shape_popover(h.state(), [200.0, 160.0]);
        h.run_steps(4);
    } else {
        click(h, "Shape", PointerButton::Primary);
    }
}

fn escape(h: &mut H) {
    h.key_press(Key::Escape);
    h.run_steps(4);
}

fn popup(h: &H) -> Result<Rect, String> {
    h.query_all_by_role(Role::Dialog).next().map(|node| node.rect()).ok_or_else(|| "the actual Shape popover is missing".into())
}

#[test]
fn shape_search_matches_aliases_without_renaming_the_selection() -> Result<(), String> {
    for (canvas, query, name) in [(false, "house", "Home"), (true, "spanner", "Wrench")] {
        let (mut h, _, _, _) = picker(canvas)?;
        h.event(Event::Text(query.into()));
        h.run_steps(4);
        click(&mut h, name, PointerButton::Primary);
        assert_eq!(h.state().ui.presets_ui.shape(), name);
    }
    Ok(())
}

#[test]
fn search_finds_a_shape_in_a_closed_folder_at_either_entrypoint() -> Result<(), String> {
    for canvas in [false, true] {
        let (mut h, _, _, _) = picker(canvas)?;
        assert!(h.query_all_by_label("Lighthouse").next().is_none());
        h.event(Event::Text("lighth".into()));
        h.run_steps(4);
        assert!(h.query_all_by_label("Camping Tent").next().is_none());
        click(&mut h, "Lighthouse", PointerButton::Primary);
        assert_eq!(h.state().ui.presets_ui.shape(), "Lighthouse");
        escape(&mut h);
        open(&mut h, canvas);
        assert!(h.query_all_by_label("Lighthouse").next().is_none());
        assert_eq!(h.state().ui.presets_ui.shape(), "Lighthouse");
    }
    Ok(())
}

#[test]
fn groups_start_closed_and_expansion_survives_escape_and_reopen() -> Result<(), String> {
    let (mut h, group, first, _) = picker(false)?;
    assert!(h.query_all_by_label(first.as_str()).next().is_none(), "first open hides the folder's thumbnails");
    click_group(&mut h, &group);
    assert!(h.query_all_by_label(first.as_str()).next().is_some());
    escape(&mut h);
    open(&mut h, false);
    assert!(h.query_all_by_label(first.as_str()).next().is_some(), "the same folder stays expanded");
    click_group(&mut h, &group);
    escape(&mut h);
    open(&mut h, false);
    assert!(h.query_all_by_label(first.as_str()).next().is_none(), "a collapsed folder stays collapsed");
    Ok(())
}

#[test]
fn accesskit_opens_the_shape_folder_at_either_entrypoint() -> Result<(), String> {
    for canvas in [false, true] {
        let (mut h, group, first, _) = picker(canvas)?;
        let expanded = |h: &H| h.query_all_by_label(&group).find_map(|node| node.accesskit_node().data().is_expanded());
        assert_eq!(expanded(&h), Some(false), "folder starts closed");
        let (target_node, target_tree) = h.get_by_role_and_label(Role::Heading, &group).accesskit_node().locate();
        h.event(Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Expand,
            target_node,
            target_tree,
            data: None,
        }));
        h.run_steps(3);
        assert_eq!(expanded(&h), Some(true), "the AccessKit Expand request opens the folder; canvas={canvas}");
        assert!(h.query_all_by_label(&first).next().is_some(), "the opened folder exposes its thumbnails");
    }
    Ok(())
}

#[test]
fn keyboard_opens_the_folder_in_the_shape_grid() -> Result<(), String> {
    for canvas in [false, true] {
        let (mut h, group, first, _) = picker(canvas)?;
        let expanded = |h: &H| h.query_all_by_label(&group).find_map(|node| node.accesskit_node().data().is_expanded());
        assert_eq!(expanded(&h), Some(false), "folder starts closed");
        h.get_by_role_and_label(Role::ListBox, "Shape").focus();
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::ListBox, "Shape").is_focused(), "keyboard focus reached the grid");
        h.key_press(Key::ArrowDown);
        h.run_steps(3);
        h.key_press(Key::ArrowRight);
        h.run_steps(3);
        assert_eq!(expanded(&h), Some(true), "Right opens the focused folder");
        assert!(h.query_all_by_label(&first).next().is_some(), "the opened folder exposes its thumbnails");
    }
    Ok(())
}

#[test]
fn single_click_picks_without_closing_and_secondary_click_does_not_pick_at_either_entrypoint() -> Result<(), String> {
    for canvas in [false, true] {
        let (mut h, group, first, second) = picker(canvas)?;
        // Use the other thumbnail if the first already names the tool's starting shape.
        let (chosen, other) = if h.state().ui.presets_ui.shape() == first { (second, first) } else { (first, second) };
        assert_ne!(h.state().ui.presets_ui.shape(), chosen, "the test must pick a different shape");
        let history = h.state().session.active().ok_or("missing document")?.history.entries().len();
        click_group(&mut h, &group);
        click(&mut h, &chosen, PointerButton::Primary);
        assert_eq!(h.state().ui.presets_ui.shape(), chosen);
        assert!(h.query_all_by_label(other.as_str()).next().is_some(), "the actual picker stays open after selecting");
        escape(&mut h);
        assert!(h.query_all_by_role(Role::Dialog).next().is_none());
        assert_eq!(h.state().ui.presets_ui.shape(), chosen, "Escape retains the chosen shape");
        open(&mut h, canvas);
        assert!(h.query_all_by_label(other.as_str()).next().is_some(), "the folder remains open at this entrypoint");
        click(&mut h, &other, PointerButton::Secondary);
        assert_eq!(h.state().ui.presets_ui.shape(), chosen, "right-click does not select another shape");
        // The standard preset row menu is a separate top overlay: its Escape closes that menu,
        // not its parent picker. Test that real routing first, then the picker's own outside dismissal.
        assert_eq!(h.query_all_by_role(Role::Menu).count(), 1, "secondary click opens the standard row menu");
        escape(&mut h);
        assert!(h.query_all_by_role(Role::Menu).next().is_none(), "Escape closes the nested row menu");
        let parent = popup(&h)?;
        assert_eq!(h.state().ui.presets_ui.shape(), chosen, "cancelling the menu keeps the chosen shape");
        let outside = Pos2::new(1190.0, 890.0);
        assert!(!parent.contains(outside), "the dismissal press is outside the actual picker: {parent:?}");
        button(&mut h, outside, PointerButton::Primary, true);
        button(&mut h, outside, PointerButton::Primary, false);
        h.run_steps(4);
        assert!(h.query_all_by_role(Role::Dialog).next().is_none(), "outside press closes the picker at either entrypoint");
        assert_eq!(h.state().session.active().ok_or("missing document")?.history.entries().len(), history);
        if canvas {
            assert!(shape_popover_at(h.state()).is_none());
        }
    }
    Ok(())
}

#[test]
fn the_lower_right_grip_resizes_the_popup_and_the_extent_is_retained() -> Result<(), String> {
    let (mut h, _, _, _) = picker(false)?;
    let before = popup(&h)?;
    let at = before.max - vec2(2.0, 2.0);
    button(&mut h, at, PointerButton::Primary, true);
    h.event(Event::PointerMoved(at + vec2(100.0, 80.0)));
    h.run_steps(3);
    button(&mut h, at + vec2(100.0, 80.0), PointerButton::Primary, false);
    h.run_steps(4);
    let resized = popup(&h)?;
    assert!(
        resized.width() > before.width() + 20.0 && resized.height() > before.height() + 20.0,
        "actual grip changes popup bounds: {before:?} -> {resized:?}"
    );
    escape(&mut h);
    open(&mut h, false);
    assert!((popup(&h)?.size() - resized.size()).length() <= 1.0, "the stable size key restores the resized extent");
    Ok(())
}

#[test]
fn shape_group_keys_round_trip_without_changing_other_picker_toggles() {
    let mut presets = PresetUi::default();
    let mut state = PresetState::new();
    state.toggled.insert(format!("{SHAPE_GROUP}Synthetic group"));
    state.filter = "synthetic".into();
    keep_picker_state(&mut presets, SHAPE_PICKER, state);
    assert!(presets.browsers[SHAPE_PICKER].toggled.contains(&PresetKey::Group("Synthetic group".into())));
    let restored = picker_state(&presets, SHAPE_PICKER);
    assert!(restored.toggled.contains(&format!("{SHAPE_GROUP}Synthetic group")));
    assert_eq!(restored.filter, "synthetic");
    let unrelated = presets.browsers.entry("gradientPicker".into()).or_default();
    unrelated.toggled.insert(PresetKey::Group("Unrelated".into()));
    keep_picker_state(&mut presets, "gradientPicker", PresetState::new());
    assert!(presets.browsers["gradientPicker"].toggled.contains(&PresetKey::Group("Unrelated".into())));
}

#[test]
fn the_default_shape_popup_places_five_thumbnails_on_each_row() -> Result<(), String> {
    let (mut h, group, _, _) = picker(false)?;
    let names: Vec<_> = photocraft_engine::presets::shapes::all_groups(&h.state().session)
        .into_iter()
        .find(|g| g.name == group)
        .ok_or("missing fixture group")?
        .items
        .into_iter()
        .take(6)
        .map(|shape| shape.name)
        .collect();
    click_group(&mut h, &group);
    let boxes: Vec<_> = names.iter().map(|name| h.get_by_label(name.as_str()).rect()).collect();
    assert_eq!(boxes.len(), 6);
    for pair in boxes[..5].windows(2) {
        assert!((pair[0].center().y - pair[1].center().y).abs() <= 1.0, "the first five actual thumbnails share a row: {boxes:?}");
        assert!(pair[1].center().x > pair[0].center().x);
    }
    assert!(boxes[5].center().y > boxes[0].center().y + 1.0, "the sixth actual thumbnail starts the next row: {boxes:?}");
    Ok(())
}
