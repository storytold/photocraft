use super::*;

#[test]
fn actual_card_selection_and_double_activation_emit_only_the_enabled_generic_events() {
    let mut h = harness(mixed_tree(), vec2(520.0, 900.0));
    let card = h.get_by_label("A card 1").rect().center();
    h.event(Event::PointerMoved(card));
    h.event(Event::PointerButton { pos: card, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: card, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(matches!(h.state().1.as_slice(), [BrowserAction::SelectItem { group, key, .. }] if group == "A" && key == "a1"));
}

#[test]
fn domain_active_item_does_not_select_a_card_in_a_fresh_browser() {
    let groups = vec![group("A", vec![item("a1", "A card 1", &[])])];
    let mut initial_state = PresetUi::default();
    initial_state.set_selected_item(PANEL, "A", &[], "a1");
    initial_state.layout.expanded_groups.insert(format!("{PANEL}/A"));
    let mut h = Harness::builder().with_size(vec2(520.0, 520.0)).build_ui_state(
        move |ui, state: &mut (PresetUi, Vec<bool>)| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            let (preset_ui, painted_selection) = state;
            let mut paint_item = |_: &egui::Ui, _: Rect, _: usize, _: usize, state: ItemPaintState| {
                if let ItemPaintState::Item { selected } = state {
                    painted_selection.push(selected);
                }
            };
            let mut adapter = BrowserAdapter {
                panel: PANEL,
                groups: &groups,
                projection_keys: None,
                options: BrowserOptions {
                    canvas: Rect::NOTHING,
                    flush: false,
                    center_grid: false,
                    compact_context_menus: false,
                    domain_hierarchy_actions: false,
                    root_item_group: None,
                },
                capabilities: BrowserCapabilities {
                    item_drag: false,
                    item_drop: false,
                    group_drag: false,
                    selection: true,
                    activation: true,
                    ..Default::default()
                },
                item_context_menu: None,
                group_context_menu: None,
                nested_group_context_menu: None,
                canonical_hierarchy_move: None,
                rekey_hierarchy_after_move: None,
                hierarchy_item_move: None,
                hierarchy_group_move: None,
                paint_group: None,
                paint_item: &mut paint_item,
                paint_list_item: None,
            };
            let _ = browser(ui, preset_ui, &mut adapter, 300.0);
        },
        (initial_state, Vec::new()),
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
    h.run_steps(3);

    let painted_selection = &h.state().1;
    assert!(!painted_selection.is_empty(), "the browser should paint its item cards");
    assert!(!painted_selection.iter().any(|selected| *selected), "the active preset belongs to the domain, not the browser's transient selection");
}

#[test]
fn browser_selection_clears_only_when_empty_browser_space_is_clicked() {
    let groups = nested_group_tree();
    let mut initial_state = PresetUi::default();
    initial_state
        .layout
        .expanded_groups
        .extend(groups.iter().map(|group| format!("{PANEL}/{}", crate::pickers::state::escape_hierarchy_key_part(&group.name))));
    let mut h = Harness::builder().with_size(vec2(520.0, 520.0)).build_ui_state(
        move |ui, state: &mut UiTestState| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            ui.label("Shell header");
            let mut paint_item = |_: &egui::Ui, _: Rect, _: usize, _: usize, _: ItemPaintState| {};
            let (preset_ui, actions, item_moves) = state;
            let mut commit_item_move = |_: &str, _: &str, _: &str, _: usize| Ok(());
            let mut adapter = BrowserAdapter {
                panel: PANEL,
                groups: &groups,
                projection_keys: None,
                options: BrowserOptions {
                    canvas: Rect::NOTHING,
                    flush: false,
                    center_grid: false,
                    compact_context_menus: false,
                    domain_hierarchy_actions: false,
                    root_item_group: None,
                },
                capabilities: BrowserCapabilities {
                    item_drag: false,
                    item_drop: false,
                    group_drag: false,
                    selection: true,
                    activation: true,
                    ..Default::default()
                },
                item_context_menu: None,
                group_context_menu: None,
                nested_group_context_menu: None,
                canonical_hierarchy_move: None,
                rekey_hierarchy_after_move: None,
                hierarchy_item_move: Some(&mut commit_item_move),
                hierarchy_group_move: None,
                paint_group: None,
                paint_item: &mut paint_item,
                paint_list_item: None,
            };
            actions.extend(browser(ui, preset_ui, &mut adapter, 300.0));
            ui.label("Shell footer");
            let _ = item_moves;
        },
        (initial_state, Vec::new(), Vec::new()),
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
    h.run_steps(3);

    let card = h.get_by_label("A card 1").rect().center();
    h.event(Event::PointerMoved(card));
    h.event(Event::PointerButton { pos: card, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: card, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(!h.state().0.browser_selection.get(PANEL).is_none_or(|selection| selection.is_empty()));

    let header = h.get_by_label("Shell header").rect().center();
    h.event(Event::PointerMoved(header));
    h.event(Event::PointerButton { pos: header, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: header, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(
        !h.state().0.browser_selection.get(PANEL).is_none_or(|selection| selection.is_empty()),
        "shell header is outside the browser selection-clear region"
    );

    let footer = h.get_by_label("Shell footer").rect().center();
    h.event(Event::PointerMoved(footer));
    h.event(Event::PointerButton { pos: footer, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: footer, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(
        !h.state().0.browser_selection.get(PANEL).is_none_or(|selection| selection.is_empty()),
        "shell footer is outside the browser selection-clear region"
    );

    let browser = super::last_browser_rect(&h.ctx, PANEL).expect("browser viewport is recorded");
    let empty = pos2(browser.right() - 8.0, browser.bottom() - 8.0);
    h.event(Event::PointerMoved(empty));
    h.event(Event::PointerButton { pos: empty, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: empty, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(h.state().0.browser_selection.get(PANEL).is_none_or(|selection| selection.is_empty()), "empty space within the browser viewport clears selection");
}
