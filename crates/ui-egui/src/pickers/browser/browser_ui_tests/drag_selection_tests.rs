use super::*;

#[test]
fn dragging_an_unselected_group_selects_it_after_the_drop() {
    let mut h = harness(mixed_tree(), vec2(520.0, 900.0));
    let source = h.get_by_label("C").rect().center();
    let target = h.get_by_label("A").rect().center();

    assert!(!h.state().0.browser_node_selected(PANEL, &PickerId::group("C")));
    pointer_drag(&mut h, source, target);

    assert!(h.state().0.browser_node_selected(PANEL, &PickerId::group("C")), "the dragged group should become selected when its drop finishes");
}

#[test]
fn dragging_an_unselected_card_selects_it_after_the_drop() {
    let mut h = harness(nested_group_tree(), vec2(520.0, 900.0));
    let source = h.get_by_label("A card 2").rect().center();
    let target = h.get_by_label("A card 1").rect().center();
    let dragged = PickerId::item("A", "a2");

    assert!(!h.state().0.browser_node_selected(PANEL, &dragged));
    pointer_drag(&mut h, source, target);

    assert!(h.state().0.browser_node_selected(PANEL, &dragged), "the dragged card should become selected when its drop finishes");
    assert!(h.state().0.is_selected_item(PANEL, "A", &[], "a2"), "the dragged card should become the domain-selected preset");
}

#[test]
fn dropping_a_card_into_a_folder_selects_it_at_its_new_location() {
    let groups = vec![group("A", vec![item("folder-card", "Folder card", &["Folder"])]), group("B", vec![item("b1", "B card 1", &[])])];
    let mut h = harness_with_intent_capture(groups, vec2(520.0, 900.0), PresetUi::default(), false);
    let source = h.get_by_label("B card 1").rect().center();
    let target = h.get_by_label("Folder").rect().center();

    pointer_drag(&mut h, source, target);

    assert!(
        h.state().0.is_selected_item(PANEL, "A", &["Folder".into()], "b1"),
        "the dropped card must be selected using its destination group and folder path"
    );
}

#[test]
fn group_header_left_border_is_visible_in_rendered_pixels() {
    let mut h = harness(mixed_tree(), vec2(520.0, 900.0));
    let header = h.get_by_label("A").rect();
    let border = crate::theme::Tokens::get(&h.ctx).card_border;
    let image = h.render().expect("render group header");
    let x = (header.left() * h.ctx.pixels_per_point()).round() as u32;
    let y = (header.center().y * h.ctx.pixels_per_point()).round() as u32;
    let actual = image.get_pixel(x, y).0;

    assert_eq!(actual[..3], border.to_array()[..3], "the header's left border should reach its one-pixel tree inset; header={header:?}, pixel=({x}, {y})");
}

#[test]
fn canonical_group_drop_outline_left_edge_is_visible_in_rendered_pixels() {
    let mut h = harness(mixed_tree(), vec2(520.0, 900.0));
    let source = h.get_by_label("C").rect().center();
    let target = h.get_by_label("A").rect();
    let pointer = target.center();

    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (pointer - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    let accent = crate::theme::Tokens::get(&h.ctx).accent;
    let ppp = h.ctx.pixels_per_point();
    let image = h.render().expect("render active group-drop preview");
    let browser_clip = h.ctx.data(|data| data.get_temp::<Rect>(egui::Id::new(("preset-browser-rect", PANEL))));
    let pixel_is_accent = |x: f32, y: f32| {
        let x = (x * ppp).round() as u32;
        let y = (y * ppp).round() as u32;
        x < image.width() && y < image.height() && image.get_pixel(x, y).0[..3] == accent.to_array()[..3]
    };
    let left_edge = (0..4).any(|dy| pixel_is_accent(target.left(), target.top() + dy as f32));
    let top_edge = (0..4).any(|dx| pixel_is_accent(target.left() + dx as f32, target.top() + 1.0));

    assert!(
        left_edge,
        "left edge missing from rendered drop outline: target={target:?}, clip={browser_clip:?}, accent={accent:?}, ppp={ppp}, pixels={:?}",
        (0..6).map(|x| image.get_pixel(x, (target.top() + 1.0) as u32).0).collect::<Vec<_>>()
    );
    assert!(top_edge, "top edge missing from rendered drop outline: target={target:?}, accent={accent:?}, ppp={ppp}");
}

#[test]
fn item_drag_preview_presses_against_asset_browser_viewport_edge() {
    let groups = vec![group("A", vec![item("a1", "A card", &[])])];
    let ghost_rect = std::rc::Rc::new(std::cell::Cell::new(None::<Rect>));
    let ghost_rect_ui = ghost_rect.clone();
    let mut initial_state = PresetUi::default();
    initial_state.layout.expanded_groups.insert(format!("{PANEL}/A"));
    initial_state.display_modes.insert(PANEL.to_owned(), crate::pickers::state::PickerDisplayMode::SmallList);
    let mut h = Harness::builder().with_size(vec2(420.0, 420.0)).build_ui_state(
        move |ui, state: &mut (PresetUi, Vec<BrowserAction>)| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            let picker_clip = Rect::from_min_size(pos2(32.0, 24.0), vec2(300.0, 220.0));
            ui.set_clip_rect(ui.clip_rect().intersect(picker_clip));
            ui.add_space(24.0);
            let mut paint_item = |ui: &egui::Ui, rect: Rect, _: usize, _: usize, state: ItemPaintState| {
                if matches!(state, ItemPaintState::Item { .. }) {
                    ghost_rect_ui.set(Some(rect));
                    ui.painter().rect_filled(rect, 0.0, egui::Color32::from_rgb(255, 0, 255));
                }
            };
            let mut paint_list_item = |ui: &egui::Ui, rect: Rect, _: usize, _: usize, _: bool| {
                ghost_rect_ui.set(Some(rect));
                ui.painter().rect_filled(rect, 0.0, egui::Color32::from_rgb(255, 0, 255));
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
                    item_drag: true,
                    item_drop: false,
                    group_drag: false,
                    selection: false,
                    activation: false,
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
                paint_list_item: Some(&mut paint_list_item),
            };
            let (preset_ui, actions) = state;
            actions.extend(browser(ui, preset_ui, &mut adapter, 180.0));
        },
        (initial_state, Vec::new()),
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
    h.run_steps(3);

    let source = h.get_by_label("A card").rect();
    let browser_clip = h.ctx.data(|data| data.get_temp::<Rect>(egui::Id::new(("preset-browser-rect", PANEL)))).expect("browser viewport");
    let picker_clip = Rect::from_min_size(pos2(32.0, 24.0), vec2(300.0, 220.0));
    let app_clip = h.ctx.content_rect();
    let pointer = pos2(source.center().x, browser_clip.bottom() - 8.0);
    assert!(browser_clip.contains(source.center()));
    assert!(browser_clip.contains(pointer), "test pointer must remain inside the asset-browser viewport: {browser_clip:?}, pointer={pointer:?}");
    assert!(picker_clip.contains(pointer), "test pointer must remain inside the picker shell: {picker_clip:?}, pointer={pointer:?}");
    assert!(app_clip.contains(pointer), "test pointer must remain inside the app window: {app_clip:?}, pointer={pointer:?}");

    h.event(Event::PointerMoved(source.center()));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    let drag_start = source.center() + vec2(12.0, 0.0);
    h.event(Event::PointerMoved(drag_start));
    h.run_steps(1);
    h.event(Event::PointerMoved(pointer));
    h.run_steps(2);

    let expected = Rect::from_min_size(pos2(source.center().x - source.width() * 0.5, browser_clip.bottom() - source.height()), source.size());
    assert_eq!(ghost_rect.get(), Some(expected), "list ghost should reuse the complete source row and remain clamped inside the asset-browser viewport");
    let image = h.render().expect("render dragged item preview against picker edge");
    let x = (expected.center().x * h.ctx.pixels_per_point()).round() as u32;
    let y = (expected.center().y * h.ctx.pixels_per_point()).round() as u32;
    let edge_pixel = image.get_pixel(x, y).0;
    assert!(ghost_rect.get().is_some(), "the adapter's drag-preview painter should run outside the ScrollArea");
    assert!(
        edge_pixel[0] > edge_pixel[1] && edge_pixel[2] > edge_pixel[1],
        "drag preview should remain visible while pressed against the asset-browser viewport edge; picker={picker_clip:?}, browser={browser_clip:?}, pointer={pointer:?}, edge_pixel={edge_pixel:?}"
    );
}

#[test]
fn item_drag_preview_follows_cursor_with_original_pickup_offset_after_leaving_asset_browser_viewport() {
    let groups = vec![group("A", vec![item("a1", "A card", &[])])];
    let ghost_rect = std::rc::Rc::new(std::cell::Cell::new(None::<Rect>));
    let ghost_rect_ui = ghost_rect.clone();
    let mut initial_state = PresetUi::default();
    initial_state.layout.expanded_groups.insert(format!("{PANEL}/A"));
    let mut h = Harness::builder().with_size(vec2(420.0, 420.0)).build_ui_state(
        move |ui, state: &mut (PresetUi, Vec<BrowserAction>)| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            // Reset every frame so the assertion below proves the ghost was painted again,
            // rather than observing a rectangle retained from the previous frame.
            ghost_rect_ui.set(None);
            let picker_clip = Rect::from_min_size(pos2(32.0, 24.0), vec2(300.0, 220.0));
            ui.set_clip_rect(ui.clip_rect().intersect(picker_clip));
            ui.add_space(24.0);
            let mut paint_item = |ui: &egui::Ui, rect: Rect, _: usize, _: usize, state: ItemPaintState| {
                if matches!(state, ItemPaintState::Item { .. }) {
                    ghost_rect_ui.set(Some(rect));
                    ui.painter().rect_filled(rect, 0.0, egui::Color32::from_rgb(255, 0, 255));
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
                    item_drag: true,
                    item_drop: false,
                    group_drag: false,
                    selection: false,
                    activation: false,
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
            let (preset_ui, actions) = state;
            actions.extend(browser(ui, preset_ui, &mut adapter, 180.0));
        },
        (initial_state, Vec::new()),
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
    h.run_steps(3);

    let source = h.get_by_label("A card").rect();
    let app_clip = h.ctx.content_rect();
    let picker_clip = Rect::from_min_size(pos2(32.0, 24.0), vec2(300.0, 220.0));
    let browser_clip = h.ctx.data(|data| data.get_temp::<Rect>(egui::Id::new(("preset-browser-rect", PANEL)))).expect("browser viewport");
    let pointer = pos2(source.center().x, browser_clip.bottom() + 8.0);
    assert!(!browser_clip.contains(pointer), "test pointer must be outside the ScrollArea: {browser_clip:?}, pointer={pointer:?}");
    assert!(picker_clip.contains(pointer), "test pointer must remain inside the picker shell, in its footer region: pointer={pointer:?}");
    assert!(app_clip.contains(pointer));
    h.event(Event::PointerMoved(source.center()));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerMoved(source.center() + vec2(12.0, 0.0)));
    h.run_steps(1);
    h.event(Event::PointerMoved(pointer));
    h.run_steps(2);
    let expected_outside = Rect::from_min_size(pointer - source.size() * 0.5, source.size());
    assert_eq!(
        ghost_rect.get(),
        Some(expected_outside),
        "outside the asset-browser viewport, the ghost must follow the cursor while preserving the original center grab offset"
    );

    // Also cover the native PointerGone event path. Do not first send an artificial out-of-bounds
    // PointerMoved event here; the preceding assertion already covers leaving the browser viewport.
    h.remove_cursor();
    h.run_steps(2);
    assert_eq!(
        ghost_rect.get(),
        Some(source),
        "without a pointer position, the ghost falls back to its pickup bounds; app={app_clip:?}, picker={picker_clip:?}"
    );
    let image = h.render().expect("render dragged item preview after PointerGone");
    let source_center = source.center();
    let ppp = h.ctx.pixels_per_point();
    let x = (source_center.x * ppp).round() as u32;
    let y = (source_center.y * ppp).round() as u32;
    let snapped_pixel = image.get_pixel(x, y).0;
    assert!(
        snapped_pixel[0] > snapped_pixel[1] && snapped_pixel[2] > snapped_pixel[1],
        "drag preview should fall back to its pickup position when PointerGone removes the cursor; source={source:?}, app={app_clip:?}, picker={picker_clip:?}, pixel={snapped_pixel:?}"
    );
}
