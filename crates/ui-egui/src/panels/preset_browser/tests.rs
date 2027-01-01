use super::*;
use craft::behavior::{EditEvent, Mixed};
use craft::keymap::Mods;
use craft::ui::contract::{MemoKey, ReorderMove};
use photocraft_engine::presets::PresetsExt;
use std::sync::Arc;

fn group(name: &str) -> PresetKey {
    PresetKey::Group(name.into())
}

fn item(key: &str) -> PresetKey {
    PresetKey::Item(key.into())
}

fn reorder(key: PresetKey, to: usize) -> PresetEvent<PresetKey> {
    let mv = ReorderMove::new(key.clone(), vec![key], to, false);
    PresetEvent::Reorder(EditEvent::set(Mixed::Same(mv.clone()), mv, Arc::from("Reorder"), None))
}

fn run(command: &str, params: Value) -> Option<Act> {
    Some(Act::Run(command.into(), params))
}

/// Every browser event of the shared mapping, for each engine prefix that takes `{prefix}.edit` and `{prefix}.new`:
/// the command and params it runs, or the folder move it makes.
#[test]
fn each_preset_event_runs_its_edit_command_for_every_prefix() {
    // Folder A holds a1 and a2, folder B holds b1.
    let rows = [group("A"), item("a1"), item("a2"), group("B"), item("b1")];
    for prefix in ["gradient.presets", "pattern.presets", "style.presets", "shape.presets", "tool.presets"] {
        let panel = PresetPanel { id: "panel", label: "Panel", prefix, new_params: || json!({"name": "New"}), rename_new: true };
        let edit = format!("{prefix}.edit");
        let cases: Vec<(PresetEvent<PresetKey>, Option<Act>)> = vec![
            (PresetEvent::rename(item("a1"), "b"), run(&edit, json!({"action": "rename", "preset": "a1", "name": "b"}))),
            (PresetEvent::rename(group("A"), "C"), run(&edit, json!({"action": "renameGroup", "group": "A", "name": "C"}))),
            (PresetEvent::Delete(item("a1")), run(&edit, json!({"action": "delete", "preset": "a1"}))),
            (PresetEvent::Delete(group("A")), run(&edit, json!({"action": "deleteGroup", "group": "A"}))),
            (PresetEvent::move_to(item("a1"), group("B")), run(&edit, json!({"action": "move", "preset": "a1", "to": "B"}))),
            (PresetEvent::Footer(PresetFooterEvent::NewGroup), run(&edit, json!({"action": "newGroup", "name": "Group"}))),
            (PresetEvent::Footer(PresetFooterEvent::New), run(&format!("{prefix}.new"), json!({"name": "New"}))),
            (PresetEvent::Footer(PresetFooterEvent::Delete), run(&edit, json!({"action": "delete", "preset": "a2"}))),
            // a1 lands after b1: the end of B.
            (reorder(item("a1"), 4), run(&edit, json!({"action": "move", "preset": "a1", "to": "B", "index": 1}))),
            // a2 lands first in A.
            (reorder(item("a2"), 1), run(&edit, json!({"action": "move", "preset": "a2", "to": "A", "index": 0}))),
            // B goes before A; A after B is the last place.
            (reorder(group("B"), 0), Some(Act::MoveFolder { from: "B".into(), before: Some("A".into()) })),
            (reorder(group("A"), 2), Some(Act::MoveFolder { from: "A".into(), before: None })),
            (PresetEvent::Action(0), None),
        ];
        for (event, expected) in cases {
            assert_eq!(act(panel, &event, &rows, Some("a2")), expected, "{prefix}: {event:?}");
        }
    }
}

#[test]
fn delete_group_event_runs_once_before_its_menu_command_report() {
    use craft::ui::patterns::presets::PresetItemCommands;
    use craft::ui::runtime::commands::{CommandRef, CommandSet, FirePhase, FireSource, Fired};

    let mut app = app();
    let name = app.run("gradient.presets.edit", json!({"action": "newGroup", "name": "Menu route test"})).unwrap()["group"]
        .as_str()
        .expect("the new group has a target")
        .to_owned();
    let before = app.session.presets().gradients.len();
    let ctx = app.ctx().clone();

    apply(&mut app, &ctx, GRADIENTS, &[], &[], vec![PresetEvent::Delete(group(&name))]);
    assert_eq!(app.session.presets().gradients.len(), before - 1, "the browser event executes the group deletion");
    assert!(!app.session.presets().gradients.iter().any(|entry| entry.name == name));

    let fired = Fired::new(CommandRef::new(PresetItemCommands::DeleteGroup.id()), FireSource::Menu, FirePhase::Press, 0.0);
    crate::shortcut_dispatch::run_fired(&mut app, &ctx, &[fired]);
    assert_eq!(app.session.presets().gradients.len(), before - 1, "the browser's companion command does not execute it again");
    assert!(!app.ui.status_error, "the handled menu command does not report an unavailable-command error");
}

/// After a successful move the panel's selection follows the preset into its new folder, qualified
/// key and all, so the footer Delete still reaches the preset where it now stands.
#[test]
fn after_a_move_the_selection_follows_the_preset() {
    let panel = PresetPanel { id: "gradients", label: "Gradients", prefix: "gradient.presets", new_params: || json!({"name": "New"}), rename_new: true };
    let ctx = egui::Context::default();
    let gold = format!("Legacy Gradients{SUBGROUP_SEP}Metals{SUBGROUP_SEP}Gold");
    let rows = [group("A"), item("a1"), item("a2"), group("B"), item("b1")];

    let mut app1 = app();
    app1.ui.presets_ui.selected.insert(panel.id.into(), gold.clone());
    let event = PresetEvent::move_to(item(&gold), group(&format!("Legacy Gradients{SUBGROUP_SEP}Photographic Toning")));
    after(&mut app1, &ctx, panel, &event, &json!({}), &rows);
    assert_eq!(
        app1.ui.presets_ui.selected.get(panel.id).map(String::as_str),
        Some(format!("Legacy Gradients{SUBGROUP_SEP}Photographic Toning{SUBGROUP_SEP}Gold").as_str()),
        "the selection rebuilds from the destination subgroup"
    );

    // A reorder into another subgroup rebuilds the key the same way.
    let sub_rows = [
        group("Legacy Gradients"),
        group(&format!("Legacy Gradients{SUBGROUP_SEP}Metals")),
        item(&gold),
        group(&format!("Legacy Gradients{SUBGROUP_SEP}Pastels")),
        item(&format!("Legacy Gradients{SUBGROUP_SEP}Pastels{SUBGROUP_SEP}Pink")),
    ];
    let mut app2 = app();
    app2.ui.presets_ui.selected.insert(panel.id.into(), gold.clone());
    after(&mut app2, &ctx, panel, &reorder(item(&gold), 4), &json!({}), &sub_rows);
    assert_eq!(
        app2.ui.presets_ui.selected.get(panel.id).map(String::as_str),
        Some(format!("Legacy Gradients{SUBGROUP_SEP}Pastels{SUBGROUP_SEP}Gold").as_str()),
        "the selection follows a reorder into Pastels"
    );

    // A top-level move keeps the bare name.
    let mut app3 = app();
    app3.ui.presets_ui.selected.insert(panel.id.into(), "a1".into());
    after(&mut app3, &ctx, panel, &PresetEvent::move_to(item("a1"), group("B")), &json!({}), &rows);
    assert_eq!(app3.ui.presets_ui.selected.get(panel.id).map(String::as_str), Some("a1"));
}

/// After a subgroup is renamed, a selected preset inside it keeps a key that still resolves: the
/// folder path prefix is rewritten with the new name.
#[test]
fn after_a_subgroup_rename_the_selection_follows() {
    let panel = PresetPanel { id: "gradients", label: "Gradients", prefix: "gradient.presets", new_params: || json!({"name": "New"}), rename_new: true };
    let ctx = egui::Context::default();
    let gold = format!("Legacy Gradients{SUBGROUP_SEP}Metals{SUBGROUP_SEP}Gold");
    let subgroup = format!("Legacy Gradients{SUBGROUP_SEP}Metals");

    let mut app1 = app();
    app1.ui.presets_ui.selected.insert(panel.id.into(), gold.clone());
    after(&mut app1, &ctx, panel, &PresetEvent::rename(group(&subgroup), "Shiny Metals"), &json!({}), &[]);
    assert_eq!(
        app1.ui.presets_ui.selected.get(panel.id).map(String::as_str),
        Some(format!("Legacy Gradients{SUBGROUP_SEP}Shiny Metals{SUBGROUP_SEP}Gold").as_str()),
        "the selection's subgroup path follows the rename"
    );

    // A preset outside the renamed subgroup is untouched.
    let mut app2 = app();
    app2.ui.presets_ui.selected.insert(panel.id.into(), "Spectrum".into());
    after(&mut app2, &ctx, panel, &PresetEvent::rename(group(&subgroup), "Shiny Metals"), &json!({}), &[]);
    assert_eq!(app2.ui.presets_ui.selected.get(panel.id).map(String::as_str), Some("Spectrum"));

    // A top-level preset named like the renamed group is a preset, not the folder: it keeps its key.
    let mut app3 = app();
    app3.ui.presets_ui.selected.insert(panel.id.into(), "Foreground to Background".into());
    after(&mut app3, &ctx, panel, &PresetEvent::rename(group("Foreground to Background"), "Black, White"), &json!({}), &[]);
    assert_eq!(app3.ui.presets_ui.selected.get(panel.id).map(String::as_str), Some("Foreground to Background"));
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.sync_views();
    app
}

/// Shows the 64 x 48 document at 100 % with its centre (32, 24) at the centre of the view, set by hand: Overscroll is
/// on, so no clamp moves it. A drop at the centre of the canvas's content rect lands on (32, 24).
fn known_view(app: &mut PhotocraftApp) {
    app.session.prefs.edit(|prefs| prefs.tools.overscroll = true);
    crate::canvas::testing::frame(app);
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (1.0, [32.0, 24.0]);
    view.clear_pending();
    crate::canvas::testing::frame(app);
}

/// The events that use a preset: Patterns select on a click and fill on a double click or a drop; Styles apply,
/// Shift adding the effects, and a drop styles the active layer; Gradients select, rename on a double click (#17724)
/// and apply on a drop; Shapes pick, place and place at a drop; Tool Presets apply.
#[test]
fn each_panel_uses_a_preset_its_own_way() {
    let mut app = app();
    known_view(&mut app);
    let shift = Mods { shift: true, ..Mods::default() };
    let none = Mods::default();
    let at = pos2(10.0, 20.0);
    let cases: Vec<(PresetPanel, PresetEvent<PresetKey>, Option<Act>)> = vec![
        (PATTERNS, PresetEvent::select(item("p"), none), run("pattern.presets.select", json!({"pattern": "p"}))),
        (PATTERNS, PresetEvent::activate(item("p"), none), Some(Act::Rename("p".into()))),
        (STYLES, PresetEvent::select(item("s"), none), run("style.presets.apply", json!({"preset": "s", "add": false}))),
        (STYLES, PresetEvent::select(item("s"), shift), run("style.presets.apply", json!({"preset": "s", "add": true}))),
        (STYLES, PresetEvent::drop_at(item("s"), at, shift), run("style.presets.apply", json!({"preset": "s"}))),
        (STYLES, PresetEvent::select(group("G"), none), None),
        (GRADIENTS, PresetEvent::select(item("g"), none), run("gradient.presets.select", json!({"preset": "g", "presetPath": ["g"]}))),
        (GRADIENTS, PresetEvent::activate(item("g"), none), Some(Act::Rename("g".into()))),
        (SHAPES, PresetEvent::select(item("Star"), none), Some(Act::CustomShapeTool)),
        (
            SHAPES,
            PresetEvent::activate(item("Star"), none),
            run("shape.presets.place", json!({"preset": "Star", "fill": shape_fill(&app), "useAlignedRendering": app.ui.tool_options.align_edges})),
        ),
        (TOOL_PRESETS, PresetEvent::select(item("T"), none), Some(Act::ToolPreset("T".into()))),
        (TOOL_PRESETS, PresetEvent::activate(item("T"), none), Some(Act::ToolPreset("T".into()))),
        (TOOL_PRESETS, PresetEvent::drop_at(item("T"), at, none), None),
    ];
    for (panel, event, expected) in cases {
        assert_eq!(panel_act(&app, panel, &event), expected, "{}: {event:?}", panel.id);
    }
    let gradient_drop = canvas_drop_rect(&app).center();
    let point = crate::canvas::document_display::doc_point_at(&app, gradient_drop).expect("the drop is on the canvas");
    assert_eq!(
        panel_act(&app, GRADIENTS, &PresetEvent::drop_at(item("g"), gradient_drop, none)),
        run("gradient.presets.apply", json!({"preset": "g", "presetPath": ["g"], "at": [point.x.floor() as i32, point.y.floor() as i32]}))
    );
    assert_eq!(
        panel_act(&app, PATTERNS, &PresetEvent::drop_at(item("p"), gradient_drop, none)),
        run("pattern.presets.apply", json!({"pattern": "p", "at": [point.x.floor() as i32, point.y.floor() as i32]}))
    );
    let canvas = canvas_drop_rect(&app).shrink(2.0);
    let bounds = app.session.active().unwrap().doc.bounds();
    let pasteboard = [canvas.left_top(), canvas.right_top(), canvas.left_bottom(), canvas.right_bottom()]
        .into_iter()
        .find(|p| crate::canvas::document_display::doc_point_at(&app, *p).is_some_and(|doc| !bounds.contains(doc.x.floor() as i32, doc.y.floor() as i32)))
        .expect("the canvas shows pasteboard around the small document");
    assert_eq!(panel_act(&app, GRADIENTS, &PresetEvent::drop_at(item("g"), pasteboard, none)), None);
    assert_eq!(panel_act(&app, PATTERNS, &PresetEvent::drop_at(item("p"), pasteboard, none)), None);
    // A shape dropped on the canvas lands in a square centred on the drop, of 30 % of the shorter side, as one
    // "Make Shape from Path" step (#31961).
    let drop = canvas_drop_rect(&app).center();
    let c = craft::behavior::kurbo::Point::new(32.0, 24.0);
    let side = (48.0_f64 * 0.3).max(8.0);
    let expected = json!({"preset": "Star", "fill": shape_fill(&app), "useAlignedRendering": app.ui.tool_options.align_edges, "rect": [c.x - side / 2.0, c.y - side / 2.0, side, side], "historyName": "Make Shape from Path"});
    assert_eq!(panel_act(&app, SHAPES, &PresetEvent::drop_at(item("Star"), drop, none)), run("shape.presets.place", expected));
}

/// #31574 (measured): a pick in the Patterns panel sets the Pattern Stamp's own choice (#12868) whatever tool is active,
/// also with no document open, and the shared selection follows it. A pick in another tool's options bar leaves it alone.
#[test]
fn a_pattern_panel_pick_sets_the_pattern_stamps_choice_with_any_tool() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let other = app.session.patterns.items.iter().find(|p| p.name == "Bricks").unwrap().id.clone();
    let held = app.session.patterns.items.iter().find(|p| p.name == "Checkerboard").unwrap().id.clone();
    let event = PresetEvent::select(item(&other), Mods::default());
    let ctx = app.ctx().clone();
    for tool in [Tool::Move, Tool::PaintBucket, Tool::PatternStamp] {
        app.ui.tool = tool;
        app.run("pattern.presets.select", json!({"pattern": held, "applyToLayer": false})).unwrap();
        app.ui.tool_options.pattern_stamp_pattern = Some(held.clone());
        apply(&mut app, &ctx, PATTERNS, &[], &[], vec![event.clone()]);
        assert_eq!(crate::retouch_ui::pattern_stamp_pattern_id(&app).as_deref(), Some(other.as_str()), "{tool:?}");
        assert_eq!(photocraft_engine::presets::patterns::current(&app.session).map(|p| p.id.as_str()), Some(other.as_str()), "{tool:?}");
    }
    // What the options bars of the other tools run.
    app.ui.tool = Tool::PaintBucket;
    app.run("pattern.presets.select", json!({"pattern": held, "applyToLayer": false})).unwrap();
    assert_eq!(crate::retouch_ui::pattern_stamp_pattern_id(&app).as_deref(), Some(other.as_str()));
}

/// Regression: preset drops mapped the pointer through the raw widget rect, ignoring the rulers' inset — a dropped
/// shape landed off the pointer, and a drop on the ruler strip counted as a canvas drop. Drops map through, and
/// target, the same content rect the canvas draws with.
#[test]
fn preset_drops_map_through_the_ruler_inset() {
    let mut app = app();
    app.ui.extras.rulers = true;
    known_view(&mut app);
    let rect = canvas_drop_rect(&app);
    let centre = rect.center();
    assert!(rect.contains(centre));
    assert!(!rect.contains(pos2(rect.left() - 4.0, centre.y)), "the ruler strip is no drop target");
    let doc = crate::canvas::document_display::doc_point_at(&app, centre).expect("the canvas centre is on the document");
    assert!((doc.x - 32.0).abs() < 1.0 && (doc.y - 24.0).abs() < 1.0, "the centre of the rect inside the rulers is the view's centre: {doc:?}");
}

/// Runs one egui pass of `ctx` with `f`.
fn pass(ctx: &egui::Context, f: impl FnMut(&mut egui::Ui)) {
    let mut out = ctx.run_ui(egui::RawInput::default(), f);
    out.textures_delta.clear();
}

/// #16221: a swatch kept past a texture-store eviction (Fill holds its pattern swatches from when it opened) paints
/// a live texture: it asks the store again and the picture loads anew, instead of drawing the freed id it was built
/// with.
#[test]
fn a_swatch_reloads_a_texture_the_store_dropped() {
    let ctx = egui::Context::default();
    let pattern = Arc::new(photocraft_engine::pattern_cmds::builtin().remove(0));
    let swatch = pattern_swatch(&pattern);
    let mut first = None;
    pass(&ctx, |ui| first = Some(swatch.texture(ui.ctx())));
    let first = first.unwrap();
    assert!(ctx.tex_manager().read().meta(first).is_some());
    // Later passes fill the store past its capacity without the swatch, so its texture goes.
    pass(&ctx, |ui| {
        for i in 0..TextureCache::CAPACITY + 8 {
            TextureCache::texture(ui.ctx(), ("filler", i), || ColorImage::new([1, 1], vec![Color32::RED]));
        }
    });
    assert!(ctx.tex_manager().read().meta(first).is_none(), "the swatch's first texture was dropped");
    let mut again = None;
    pass(&ctx, |ui| again = Some(swatch.texture(ui.ctx())));
    assert!(ctx.tex_manager().read().meta(again.unwrap()).is_some(), "the swatch paints a live texture");
}

/// #16221: a swatch draws nothing until it paints, so building a browser's swatches loads no textures; only the rows
/// a browser shows load theirs.
#[test]
fn building_swatches_loads_no_texture() {
    let ctx = egui::Context::default();
    let patterns: Vec<_> = photocraft_engine::pattern_cmds::builtin().into_iter().map(Arc::new).collect();
    let mut swatches = Vec::new();
    pass(&ctx, |_| swatches = patterns.iter().map(pattern_swatch).collect::<Vec<_>>());
    assert_eq!(TextureCache::len(&ctx), 0);
    pass(&ctx, |ui| {
        let _ = swatches[0].texture(ui.ctx());
    });
    assert_eq!(TextureCache::len(&ctx), 1, "only the painted swatch loads");
}

/// #16221: a pattern replaced under the same id (an imported `.pat` whose id is in the library) keys a new picture.
#[test]
fn a_pattern_replaced_under_its_id_keys_a_new_picture() {
    let mut patterns = photocraft_engine::pattern_cmds::builtin();
    let first = patterns.remove(0);
    let mut replaced = patterns.remove(0);
    replaced.id = first.id.clone();
    replaced.name = first.name.clone();
    assert_ne!(pattern_key(&first), pattern_key(&replaced));
    assert_eq!(pattern_key(&first), pattern_key(&first.clone()), "a clone holds the same pixels");
}

/// A pattern swatch drawn while a pattern tile failed to read shows zeros: once the tile reads again (no new
/// generation), the swatch keys a new picture, and so do the style thumbnails drawn over the patterns.
#[test]
fn pattern_and_style_pictures_follow_a_scratch_read_error_transition() {
    let mut app = app();
    let pattern = app.session.patterns.items[0].clone();
    let (swatch, library) = (pattern_key(&pattern), StyleLibrary::held(&mut app));
    assert_eq!(pattern_key(&pattern), swatch);
    assert!(Arc::ptr_eq(&library, &StyleLibrary::held(&mut app)));
    crate::scratch_reads::tests::simulate_read_error_transition();
    assert_ne!(pattern_key(&pattern), swatch, "the swatch draws again");
    let after = StyleLibrary::held(&mut app);
    assert!(!Arc::ptr_eq(&library, &after), "the style library is taken again");
    let stamps = |library: &StyleLibrary| library.styles.iter().map(|(stamp, _)| *stamp).collect::<Vec<_>>();
    assert!(!stamps(&library).is_empty());
    assert!(stamps(&library).iter().zip(stamps(&after)).all(|(before, now)| *before != now), "every style thumbnail draws again");
}

/// The flat list of the app's style presets.
fn styles(app: &PhotocraftApp) -> Vec<StylePreset> {
    app.session.presets().styles.iter().flat_map(|group| group.items.iter().cloned()).collect()
}

/// #16221: a style's picture key covers its effect values and the patterns' pixels: a same-named style with as many
/// effects, the same blend and the same fill opacity but other effect values draws anew, as it does over other
/// pattern pixels.
#[test]
fn a_style_key_covers_its_effect_values_and_the_pattern_pixels() {
    let mut app = app();
    for (name, size) in [("Thin", 2), ("Thick", 9)] {
        let effects = json!([["stroke", {"size": size, "color": "#123456"}]]);
        app.run("style.presets.new", json!({"name": name, "effects": effects, "blend": "Multiply", "fillOpacity": 40})).unwrap();
    }
    let all = styles(&app);
    let thin = all.iter().find(|style| style.name == "Thin").unwrap().clone();
    let mut thick = all.iter().find(|style| style.name == "Thick").unwrap().clone();
    thick.name = thin.name.clone();
    assert_eq!((thin.effects.len(), thin.blend, thin.fill_opacity), (thick.effects.len(), thick.blend, thick.fill_opacity));
    assert_ne!(style_stamp(&thin, 1), style_stamp(&thick, 1), "other effect values");
    assert_ne!(style_stamp(&thin, 1), style_stamp(&thin, 2), "other pattern pixels");
    assert_eq!(style_stamp(&thin, 1), style_stamp(&thin.clone(), 1));
}

/// #16221: the Styles views read one held library while the styles and patterns are unchanged, so their memo keys
/// settle between passes; a style edit or a replaced pattern gives a new one.
#[test]
fn the_style_library_is_held_until_styles_or_patterns_change() {
    let mut app = app();
    let first = StyleLibrary::held(&mut app);
    let again = StyleLibrary::held(&mut app);
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(MemoKey::of(&first), MemoKey::of(&again), "an unchanged library keys the same");
    app.run("style.presets.new", json!({"name": "Fresh", "effects": [["stroke", {"size": 3, "color": "#000000"}]]})).unwrap();
    let edited = StyleLibrary::held(&mut app);
    assert!(!Arc::ptr_eq(&first, &edited), "a new style");
    assert_ne!(MemoKey::of(&first), MemoKey::of(&edited));
    let mut replacement = app.session.patterns.items[1].clone();
    replacement.id = app.session.patterns.items[0].id.clone();
    app.session.patterns.upsert(replacement);
    assert!(!Arc::ptr_eq(&edited, &StyleLibrary::held(&mut app)), "a pattern replaced under its id");
}

/// #16221: the preset views share one held copy of the patterns while the library is unchanged.
#[test]
fn the_patterns_are_held_until_the_library_changes() {
    let mut app = app();
    let first = held_patterns(&mut app);
    assert!(Arc::ptr_eq(&first, &held_patterns(&mut app)));
    let mut extra = app.session.patterns.items[0].clone();
    extra.id = "held-test-extra".into();
    app.session.patterns.items.push(extra);
    let grown = held_patterns(&mut app);
    assert!(!Arc::ptr_eq(&first, &grown));
    assert!(grown.iter().any(|pattern| pattern.id == "held-test-extra"));
}

#[test]
fn selecting_a_shape_preset_commits_the_displayed_background_bucket_mode() {
    for behind in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
        app.ui.tool = Tool::PaintBucket;
        app.ui.tool_options.bucket_clear = !behind;
        app.ui.tool_options.bucket_behind = behind;
        let ctx = app.ctx().clone();
        apply(&mut app, &ctx, SHAPES, &[], &[item("Star")], vec![PresetEvent::select(item("Star"), Mods::NONE)]);
        assert_eq!(app.ui.tool, Tool::CustomShape);
        assert_eq!(app.ui.presets_ui.custom_shape, "Star");
        assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id).map(String::as_str), Some("Star"));
        assert!(!app.ui.tool_options.bucket_clear && !app.ui.tool_options.bucket_behind);
    }
}

/// #9176 review: a shape placed from the Shapes panel takes the tool's own fill with its alpha,
/// as one drawn with the Shape tool does, not the foreground colour (#6695).
#[test]
fn a_shapes_panel_preset_keeps_the_tool_fill_alpha() {
    let mut app = app();
    app.ui.tool_options.shape_fill = true;
    app.ui.tool_options.shape_fill_color = [1.0, 0.0, 0.0, 0.5];
    let fill = shape_fill(&app);
    app.run("shape.presets.place", json!({"preset": "Heart", "rect": [10, 10, 30, 20], "fill": fill})).unwrap();
    let d = app.session.active().unwrap();
    let photocraft_doc::LayerContent::Shape(sh) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    assert_eq!(sh.fill, Some(photocraft_doc::Fill::Solid(photocraft_doc::Color::rgba(1.0, 0.0, 0.0, 0.5))));
}

#[test]
fn inline_tool_rename_updates_both_selection_stores() {
    use super::*;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = egui::Context::default();
    let created = app.run("tool.presets.new", json!({"name": "Inline Test", "tool": "brush", "options": {}})).unwrap();
    let name = created["name"].as_str().unwrap();
    tool_presets::remember_selection(&mut app, name);
    let renamed = app.run("tool.presets.edit", json!({"action": "rename", "preset": name, "name": "Inline Renamed"})).unwrap();
    after(&mut app, &ctx, TOOL_PRESETS, &PresetEvent::rename(PresetKey::Item(name.into()), "Inline Renamed"), &renamed, &[]);
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some("Inline Renamed"));
    assert!(tool_presets::selection_is_current(&app));
}

/// #32118: New in the Styles panel adds the style after all groups, at the left edge, and selects it. It can be dragged
/// into a group; a drop below it is in no group, so nothing moves.
#[test]
fn a_new_style_stands_after_the_groups_and_can_be_dragged_into_one() {
    let mut app = app();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let ctx = app.ctx().clone();
    let rows = |app: &PhotocraftApp| {
        let inputs = PanelInputs::new(&app.ui.presets_ui, STYLES, style_folders(app), ()).top(styles_outside(app));
        panel_rows(&inputs, &Env::of_root(app.ctx()))
    };
    let folders = rows(&app).len();
    let names = names_of(&style_folders(&app));
    for _ in 0..2 {
        apply(&mut app, &ctx, STYLES, &names, &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]);
    }
    let shown = rows(&app);
    let outside = styles_outside(&app);
    assert_eq!(names_of(&style_folders(&app)), names, "no folder is added");
    assert_eq!(shown.len(), folders + 2);
    assert_eq!(shown[folders..].iter().map(|row| (row.key.clone(), row.depth)).collect::<Vec<_>>(), [(item(&outside[0].0), 0), (item(&outside[1].0), 0)]);
    assert_eq!(app.ui.presets_ui.selected.get(STYLES.id), Some(&outside[1].0));

    let keys: Vec<PresetKey> = shown.iter().map(|row| row.key.clone()).collect();
    assert!(drops_outside(&reorder(keys[1].clone(), folders), &keys, &outside), "below the first of them");
    let into = reorder(keys[folders].clone(), 1);
    assert!(!drops_outside(&into, &keys, &outside));
    apply(&mut app, &ctx, STYLES, &names, &keys, vec![into]);
    assert_eq!(app.session.presets().styles[0].items[0].name, outside[0].0);
    assert_eq!(styles_outside(&app), outside[1..]);
}

// A Patterns reorder lands in the folder the drop names (`ReorderMove::parent`), at its place among that folder's own
// patterns: a folder draws its subgroups, with their patterns, before its own patterns, so the last folder row above
// the landing row is not always the folder the pattern lands in.

fn subgroup_library() -> Vec<photocraft_engine::presets::Group<String>> {
    let mut legacy = photocraft_engine::presets::Group::new("Legacy", vec!["a".to_string(), "b".to_string()]);
    legacy.subgroups = vec![photocraft_engine::presets::Group::new("Halftones", vec!["s1".to_string(), "s2".to_string()])];
    vec![legacy]
}

fn subgroup_rows() -> Vec<PresetKey> {
    let sub = format!("Legacy{SUBGROUP_SEP}Halftones");
    vec![
        PresetKey::Group("Legacy".into()),
        PresetKey::Group(sub),
        PresetKey::Item("s1".into()),
        PresetKey::Item("s2".into()),
        PresetKey::Item("a".into()),
        PresetKey::Item("b".into()),
    ]
}

#[test]
fn a_direct_pattern_dragged_before_another_stays_in_its_folder() {
    let rows = subgroup_rows();
    // `b` before `a`: the rows left are Legacy, Halftones, s1, s2, a, so `a` is at 4.
    let mv = ReorderMove::new(PresetKey::Item("b".into()), vec![PresetKey::Item("b".into())], 4, false).in_group(Some(PresetKey::Group("Legacy".into())));
    let params = pattern_move_params(&subgroup_library(), &mv, &rows).expect("a move");
    assert_eq!(params["to"], "Legacy", "not the subgroup above the row");
    assert!(params.get("parent").is_none());
    assert_eq!(params["index"], 0, "only the folder's own patterns count");
}

#[test]
fn a_pattern_dropped_into_a_subgroup_names_it() {
    let rows = subgroup_rows();
    let sub = PresetKey::Group(format!("Legacy{SUBGROUP_SEP}Halftones"));
    // `b` between `s1` and `s2`.
    let mv = ReorderMove::new(PresetKey::Item("b".into()), vec![PresetKey::Item("b".into())], 3, false).in_group(Some(sub));
    let params = pattern_move_params(&subgroup_library(), &mv, &rows).expect("a move");
    assert_eq!((params["to"].as_str(), params["parent"].as_str(), params["index"].as_u64()), (Some("Halftones"), Some("Legacy"), Some(1)));
}

#[test]
fn a_folder_without_subgroups_counts_every_row_below_it() {
    let library = vec![photocraft_engine::presets::Group::new("Basics", vec!["x".to_string(), "y".to_string()])];
    let rows = vec![PresetKey::Group("Basics".into()), PresetKey::Item("x".into()), PresetKey::Item("y".into())];
    let mv = ReorderMove::new(PresetKey::Item("y".into()), vec![PresetKey::Item("y".into())], 2, false).in_group(Some(PresetKey::Group("Basics".into())));
    let params = pattern_move_params(&library, &mv, &rows).expect("a move");
    assert_eq!((params["to"].as_str(), params["index"].as_u64()), (Some("Basics"), Some(1)));
}

#[test]
fn a_reorder_that_reports_no_folder_keeps_a_direct_pattern_out_of_the_last_subgroup() {
    // The Grid view reports no `parent`: the landing place's neighbour says where the pattern lands.
    let rows = subgroup_rows();
    // `b` before `a`.
    let mv = ReorderMove::new(PresetKey::Item("b".into()), vec![PresetKey::Item("b".into())], 4, false);
    let params = pattern_move_params(&subgroup_library(), &mv, &rows).expect("a move");
    assert_eq!((params["to"].as_str(), params.get("parent"), params["index"].as_u64()), (Some("Legacy"), None, Some(0)));
    // `a` after `b`: the last place of the folder's own patterns.
    let mv = ReorderMove::new(PresetKey::Item("a".into()), vec![PresetKey::Item("a".into())], 5, false);
    let params = pattern_move_params(&subgroup_library(), &mv, &rows).expect("a move");
    assert_eq!((params["to"].as_str(), params["index"].as_u64()), (Some("Legacy"), Some(1)));
    // `b` before `s2`: into the subgroup, between its patterns.
    let mv = ReorderMove::new(PresetKey::Item("b".into()), vec![PresetKey::Item("b".into())], 3, false);
    let params = pattern_move_params(&subgroup_library(), &mv, &rows).expect("a move");
    assert_eq!((params["to"].as_str(), params["parent"].as_str(), params["index"].as_u64()), (Some("Halftones"), Some("Legacy"), Some(1)));
}

#[test]
fn a_pattern_subgroup_named_with_the_separator_keeps_its_own_row_and_command_names() {
    let mut legacy = photocraft_engine::presets::Group::new("Legacy", Vec::new());
    legacy.subgroups = vec![photocraft_engine::presets::Group::new(&format!("X{SUBGROUP_SEP}Halftones"), Vec::new())];
    let folder = pattern_folder(&legacy, "", &[]);
    let sub = &folder.subgroups[0];
    assert_ne!(sub.key, format!("Legacy{SUBGROUP_SEP}Halftones"), "not the key of the real Halftones subgroup");
    assert_eq!(panel_group_parts(PATTERNS, &sub.key), (format!("X{SUBGROUP_SEP}Halftones"), Some("Legacy".to_string())));
}
