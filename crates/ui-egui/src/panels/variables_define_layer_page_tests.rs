//! #26709: the Define page of Image › Variables edits one layer at a time. It lists every layer but the Background,
//! top to bottom, opens on the active layer, shows a checkbox and a Name field per variable type the layer's kind
//! takes, and Method, Alignment and Clip to Bounding Box for Pixel Replacement. OK saves every layer visited.
//! Variables the document already holds outside those rules stay reachable, so they can be removed.

use super::*;
use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{PixelAlign, PixelMethod, VarKind};

type H = Harness<'static, Box<PhotocraftApp>>;

const TYPE_NAMES: [&str; 3] = ["Visibility", "Pixel Replacement", "Text Replacement"];

/// A document with a Background and, above it, the layers `build` adds.
fn harness(build: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    build(&mut app);
    app.sync_views();
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

/// Adds a pixel layer named `name` above the active layer and returns its id.
fn pixel(app: &mut PhotocraftApp, name: &str) -> u64 {
    let id = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.renameLayer", json!({"layer": id, "name": name})).unwrap();
    id
}

/// The id of the active layer, which a command that adds a layer leaves on the new one.
fn active(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().active_layer.unwrap().0
}

fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "image.variables.define", json!({})).unwrap();
    let dialog = h.state().top_dialog().expect("the Variables dialog is open");
    h.run_steps(4);
    dialog
}

/// What `ui.inspect` lists for the dialog.
fn fields(h: &mut H) -> Value {
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().json_fields().unwrap()
}

/// Sets a field as `ui.dialog.set` does, then draws.
fn try_set(h: &mut H, dialog: DialogId, key: &str, v: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let answer = h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, key, v);
    h.run_steps(4);
    answer
}

fn set(h: &mut H, dialog: DialogId, key: &str, v: Value) {
    try_set(h, dialog, key, v).unwrap_or_else(|e| panic!("{key}: {e}"));
}

/// Answers the dialog with OK, as `ui.dialog.confirm` does.
fn confirm(h: &mut H, dialog: DialogId) {
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    assert!(h.state().ui.status.is_empty(), "OK reports no error: {}", h.state().ui.status);
    h.run_steps(2);
}

fn click(h: &mut H, role: Role, name: &str) {
    h.get_by_role_and_label(role, name).click();
    h.run_steps(4);
}

/// The variable type checkboxes the page shows, top to bottom.
fn types_shown(h: &H) -> Vec<String> {
    let mut boxes: Vec<_> = h.query_all_by_role(Role::CheckBox).filter_map(|n| Some((n.rect().top(), n.accesskit_node().label()?))).collect();
    boxes.retain(|(_, label)| TYPE_NAMES.contains(&label.as_str()));
    boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
    boxes.into_iter().map(|(_, label)| label).collect()
}

/// The document's variables as (name, layer, kind).
fn stored(h: &H) -> Vec<(String, u64, VarKind)> {
    h.state().session.active().unwrap().doc.variables.defs.iter().map(|d| (d.name.clone(), d.layer.0, d.kind.clone())).collect()
}

#[test]
fn the_layer_list_is_flat_top_to_bottom_without_the_background_and_its_arrows_wrap() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut ids = [0; 4];
    let mut h = harness(|app| {
        let bottom = pixel(app, "Bottom");
        let inner = pixel(app, "Inner");
        let top = pixel(app, "Top");
        app.run("layer.select", json!({"layer": inner})).unwrap();
        app.run("layer.groupLayers", json!({})).unwrap();
        let group = active(app);
        ids = [top, group, inner, bottom];
    });
    let [top, group, inner, bottom] = ids;
    let dialog = open(&mut h);

    let listed: Vec<u64> = fields(&mut h)["layers"].as_array().unwrap().iter().map(|l| l["id"].as_u64().unwrap()).collect();
    assert_eq!(listed, [top, group, inner, bottom], "the group is a row before its layer, the Background is not listed");

    // A layer with a variable carries the mark, in the list's closed box too.
    set(&mut h, dialog, "layer", json!(inner));
    let shown = |h: &H| h.get_by_role_and_label(Role::ComboBox, "Layer").accesskit_node().value().unwrap_or_default();
    assert_eq!(shown(&h), "Inner");
    click(&mut h, Role::CheckBox, "Visibility");
    assert_eq!(shown(&h), "Inner *");

    set(&mut h, dialog, "layer", json!(bottom));
    click(&mut h, Role::Button, "Next Layer");
    assert_eq!(fields(&mut h)["layer"], json!(top), "next on the bottom row wraps to the top row");
    click(&mut h, Role::Button, "Previous Layer");
    assert_eq!(fields(&mut h)["layer"], json!(bottom), "previous on the top row wraps to the bottom row");
    click(&mut h, Role::Button, "Previous Layer");
    assert_eq!(fields(&mut h)["layer"], json!(inner));
}

#[test]
fn the_page_opens_on_the_active_layer_the_top_one_for_the_background_and_the_last_of_several_selected() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut ids = [0; 3];
    let mut h = harness(|app| ids = [pixel(app, "One"), pixel(app, "Two"), pixel(app, "Three")]);
    let [one, two, three] = ids;
    let background = h.state().session.active().unwrap().doc.background().unwrap().id.0;
    let opens_on = |h: &mut H, select: &[Value]| {
        for params in select {
            h.state_mut().run("layer.select", params.clone()).unwrap();
        }
        let dialog = open(h);
        let layer = fields(h)["layer"].as_u64().unwrap();
        crate::dialogs::testing::cancel(h.state_mut(), dialog).unwrap();
        h.run_steps(2);
        layer
    };
    assert_eq!(opens_on(&mut h, &[json!({"layer": two})]), two);
    assert_eq!(opens_on(&mut h, &[json!({"layer": background})]), three, "the Background is not listed: the top layer shows");
    assert_eq!(opens_on(&mut h, &[json!({"layer": three}), json!({"layer": one, "mode": "add"})]), one);
    assert_eq!(opens_on(&mut h, &[json!({"layer": one}), json!({"layer": two, "mode": "add"})]), two);
    // A range is stored top to bottom whichever end was clicked: the clicked end is the one selected last.
    assert_eq!(opens_on(&mut h, &[json!({"layer": one}), json!({"layer": three, "mode": "range"})]), three, "a range selected upward");
    assert_eq!(opens_on(&mut h, &[json!({"layer": three}), json!({"layer": one, "mode": "range"})]), one, "a range selected downward");
}

#[test]
fn a_stored_variable_on_the_background_or_of_a_type_the_layer_no_longer_takes_can_be_removed() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut smart = 0;
    let mut h = harness(|app| {
        let background = app.session.active().unwrap().doc.background().unwrap().id.0;
        app.run("layer.newFillLayer.solidColor", json!({"color": "#2828c8"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        smart = active(app);
        let defs = json!([{"name": "Paper", "layer": background, "type": "visibility"}, {"name": "Photo", "layer": smart, "type": "pixelReplacement"}]);
        app.run("image.variables.define", json!({"defs": defs})).unwrap();
        app.run("layer.select", json!({"layer": background})).unwrap();
    });
    let background = h.state().session.active().unwrap().doc.background().unwrap().id.0;
    let dialog = open(&mut h);
    let now = fields(&mut h);
    let listed: Vec<u64> = now["layers"].as_array().unwrap().iter().map(|l| l["id"].as_u64().unwrap()).collect();
    assert_eq!(listed, [smart, background], "a Background that holds a variable is listed, last");
    assert_eq!(now["layer"], json!(smart), "the page still opens on the top layer when the Background is active");
    assert_eq!(types_shown(&h), ["Visibility", "Pixel Replacement"], "the smart object shows the type it holds a variable of");
    click(&mut h, Role::CheckBox, "Pixel Replacement");

    set(&mut h, dialog, "layer", json!(background));
    assert_eq!(types_shown(&h), ["Visibility"], "the Background shows only the type it holds a variable of");
    assert!(try_set(&mut h, dialog, "pixelReplacement", json!(true)).is_err(), "the Background takes no new type");
    click(&mut h, Role::CheckBox, "Visibility");
    confirm(&mut h, dialog);
    assert_eq!(stored(&h), [], "OK removes both");

    open(&mut h);
    let listed = fields(&mut h)["layers"].as_array().unwrap().len();
    assert_eq!(listed, 1, "without a variable the Background is not listed again");
    assert_eq!(types_shown(&h), ["Visibility"], "nor does the smart object show Pixel Replacement");
}

#[test]
fn one_checkbox_turns_every_variable_of_its_type_on_the_layer_off_and_on() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut layer = 0;
    let mut h = harness(|app| {
        layer = pixel(app, "Art");
        let defs = json!([{"name": "First", "layer": layer, "type": "visibility"}, {"name": "Second", "layer": layer, "type": "visibility"}]);
        app.run("image.variables.define", json!({"defs": defs})).unwrap();
    });
    let names = |h: &H| stored(h).into_iter().map(|(name, _, _)| name).collect::<std::collections::BTreeSet<_>>();
    let both = names(&h);

    let dialog = open(&mut h);
    set(&mut h, dialog, "visibility", json!(false));
    assert_eq!(fields(&mut h)["visibility"], json!(false), "one untick turns the type off");
    set(&mut h, dialog, "visibility", json!(true));
    confirm(&mut h, dialog);
    assert_eq!(names(&h), both, "turned on again, both variables are kept");

    let dialog = open(&mut h);
    click(&mut h, Role::CheckBox, "Visibility");
    confirm(&mut h, dialog);
    assert_eq!(stored(&h), [], "one untick and OK leaves neither");
}

#[test]
fn each_variable_of_one_type_on_a_layer_has_a_name_field_of_its_own() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut layer = 0;
    let mut h = harness(|app| {
        layer = pixel(app, "Art");
        let defs = json!([{"name": "First", "layer": layer, "type": "visibility"}, {"name": "Second", "layer": layer, "type": "visibility"}]);
        app.run("image.variables.define", json!({"defs": defs})).unwrap();
    });
    let dialog = open(&mut h);
    let second = h.query_all_by_role(Role::TextInput).rfind(|n| n.accesskit_node().value().as_deref() == Some("Second"));
    let second = second.expect("the second Visibility variable has a Name field");
    second.click();
    h.run_steps(4);
    h.query_all_by_role(Role::TextInput).rfind(|n| n.accesskit_node().is_focused()).expect("the clicked Name field has focus").type_text("x");
    h.run_steps(4);
    confirm(&mut h, dialog);
    let names: Vec<String> = stored(&h).into_iter().map(|(name, _, _)| name).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&"First".to_owned()), "the first variable keeps its name: {names:?}");
    assert!(!names.contains(&"Second".to_owned()), "typing in the second Name field renames the second variable: {names:?}");
}

#[test]
fn a_variable_handed_in_through_defs_shows_its_controls_without_reopening() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut smart = 0;
    let mut h = harness(|app| {
        app.run("layer.newFillLayer.solidColor", json!({"color": "#2828c8"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        smart = active(app);
    });
    let background = h.state().session.active().unwrap().doc.background().unwrap().id.0;
    let dialog = open(&mut h);
    assert_eq!(types_shown(&h), ["Visibility"]);
    assert!(try_set(&mut h, dialog, "layer", json!(background)).is_err(), "a Background without a variable is not listed");

    let defs = json!([{"name": "Paper", "layer": background, "type": "visibility"}, {"name": "Photo", "layer": smart, "type": "pixelReplacement"}]);
    set(&mut h, dialog, "defs", defs);
    assert_eq!(types_shown(&h), ["Visibility", "Pixel Replacement"], "the smart object shows the type it was handed a variable of");
    let now = fields(&mut h);
    assert_eq!((&now["pixelReplacement"], &now["pixelReplacementName"]), (&json!(true), &json!("Photo")));
    set(&mut h, dialog, "pixelReplacement", json!(false));
    assert_eq!(types_shown(&h), ["Visibility", "Pixel Replacement"], "turned off, the type stays so it can be turned on again");

    set(&mut h, dialog, "layer", json!(background));
    assert_eq!(types_shown(&h), ["Visibility"]);
    set(&mut h, dialog, "visibility", json!(false));
    confirm(&mut h, dialog);
    assert_eq!(stored(&h), [], "OK removes both");
}

#[test]
fn an_arrow_shows_the_next_layers_controls_in_the_pass_that_takes_the_click() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(|app| {
        pixel(app, "Art");
        app.run("type.create", json!({"x": 2, "y": 20, "text": "I", "size": 12})).unwrap();
    });
    open(&mut h);
    assert_eq!(types_shown(&h), ["Visibility", "Text Replacement"], "opens on the text layer");
    h.get_by_role_and_label(Role::Button, "Next Layer").click();
    h.step();
    assert_eq!(types_shown(&h), ["Visibility", "Pixel Replacement"]);
}

/// Presses the arrow named `name` and returns what the live region said while the page settled.
fn spoken_after(h: &mut H, name: &str) -> Vec<String> {
    h.get_by_role_and_label(Role::Button, name).click();
    let mut spoken = Vec::new();
    for _ in 0..4 {
        h.step();
        spoken.extend(craft::ui::runtime::frame::take_output(&h.ctx).announcements);
    }
    spoken
}

#[test]
fn an_arrow_announces_the_layer_it_moved_to_and_keeps_the_focus() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(|app| {
        pixel(app, "Art");
        pixel(app, "Logo");
    });
    open(&mut h);
    h.get_by_role_and_label(Role::Button, "Next Layer").focus();
    h.run_steps(2);
    craft::ui::runtime::frame::take_output(&h.ctx);
    // The list is top to bottom and wraps: Logo, Art, then Logo again.
    assert_eq!(spoken_after(&mut h, "Next Layer"), ["Art"], "the layer moved to is said once");
    assert!(h.get_by_role_and_label(Role::Button, "Next Layer").is_focused(), "the focus stays on the arrow");
    assert_eq!(spoken_after(&mut h, "Previous Layer"), ["Logo"]);
}

#[test]
fn a_type_turned_on_again_takes_a_new_name_when_another_variable_took_its_name() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut ids = [0; 2];
    let mut h = harness(|app| {
        ids = [pixel(app, "A"), pixel(app, "B")];
        app.run("image.variables.define", json!({"defs": [{"name": "title", "layer": ids[0], "type": "visibility"}]})).unwrap();
    });
    let [a, b] = ids;
    let dialog = open(&mut h);
    set(&mut h, dialog, "layer", json!(a));
    set(&mut h, dialog, "visibility", json!(false));
    set(&mut h, dialog, "layer", json!(b));
    set(&mut h, dialog, "visibility", json!(true));
    set(&mut h, dialog, "visibilityName", json!("title"));
    set(&mut h, dialog, "layer", json!(a));
    set(&mut h, dialog, "visibility", json!(true));
    // `confirm` checks that OK reported no error: the engine refuses the whole list for a duplicate name.
    confirm(&mut h, dialog);
    let saved = stored(&h);
    assert!(saved.contains(&("title".to_owned(), b, VarKind::Visibility)), "{saved:?}");
    assert!(saved.iter().any(|(name, layer, _)| *layer == a && name != "title"), "{saved:?}");
}

#[test]
fn a_new_name_for_a_taken_one_leaves_the_other_returning_variables_their_names() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut ids = [0; 2];
    let mut h = harness(|app| {
        ids = [pixel(app, "A"), pixel(app, "B")];
        // The second name is the one a new variable would get first.
        let defs = json!([
            {"name": "title", "layer": ids[0], "type": "pixelReplacement", "method": "fit"},
            {"name": "var2", "layer": ids[0], "type": "pixelReplacement", "method": "fill"},
        ]);
        app.run("image.variables.define", json!({"defs": defs})).unwrap();
    });
    let [a, b] = ids;
    let dialog = open(&mut h);
    set(&mut h, dialog, "layer", json!(a));
    set(&mut h, dialog, "pixelReplacement", json!(false));
    set(&mut h, dialog, "layer", json!(b));
    set(&mut h, dialog, "visibility", json!(true));
    set(&mut h, dialog, "visibilityName", json!("title"));
    set(&mut h, dialog, "layer", json!(a));
    set(&mut h, dialog, "pixelReplacement", json!(true));
    confirm(&mut h, dialog);
    let saved = stored(&h);
    let method_of = |name: &str| {
        saved.iter().find_map(|(n, layer, kind)| match kind {
            VarKind::PixelReplacement { method, .. } if n == name && *layer == a => Some(*method),
            _ => None,
        })
    };
    assert_eq!(method_of("var2"), Some(PixelMethod::Fill), "the variable whose name nobody took keeps it: {saved:?}");
    assert!(saved.contains(&("title".to_owned(), b, VarKind::Visibility)), "{saved:?}");
    assert_eq!(saved.len(), 3, "{saved:?}");
}

#[test]
fn each_layer_kind_shows_only_the_types_it_takes() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut kinds = Vec::new();
    let mut h = harness(|app| {
        let pixels = &["Visibility", "Pixel Replacement"][..];
        kinds.push(("pixel", pixel(app, "Pixels"), pixels));
        app.run("type.create", json!({"x": 2, "y": 20, "text": "I", "size": 12})).unwrap();
        kinds.push(("text", active(app), &["Visibility", "Text Replacement"][..]));
        app.run("layer.newFillLayer.solidColor", json!({"color": "#c82828"})).unwrap();
        kinds.push(("fill", active(app), pixels));
        app.run("shape.create", json!({"kind": "rect", "rect": [4, 4, 18, 9], "fill": "#ff8800"})).unwrap();
        kinds.push(("shape", active(app), pixels));
        app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
        kinds.push(("adjustment", active(app), &["Visibility"][..]));
        app.run("layer.new.group", json!({})).unwrap();
        kinds.push(("group", active(app), &["Visibility"][..]));
        app.run("layer.newFillLayer.solidColor", json!({"color": "#2828c8"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        kinds.push(("smart object", active(app), &["Visibility"][..]));
    });
    let dialog = open(&mut h);
    for (kind, layer, types) in kinds {
        set(&mut h, dialog, "layer", json!(layer));
        assert_eq!(types_shown(&h), types, "{kind} layer");
    }
}

#[test]
fn a_type_turned_off_greys_its_name_keeps_the_text_and_ok_removes_the_variable() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut layer = 0;
    let mut h = harness(|app| {
        layer = pixel(app, "Art");
        app.run("image.variables.define", json!({"defs": [{"name": "Shown", "layer": layer, "type": "visibility"}]})).unwrap();
    });
    let dialog = open(&mut h);
    // The first Name field is Visibility's, the second Pixel Replacement's, which opens off.
    let names = |h: &H| {
        let mut names: Vec<_> = h
            .query_all_by_role(Role::TextInput)
            .map(|n| (n.rect().top(), n.accesskit_node().is_disabled(), n.accesskit_node().value().unwrap_or_default()))
            .collect();
        names.sort_by(|a, b| a.0.total_cmp(&b.0));
        // A text field is two nodes of the role, the field and its editor: one row each.
        names.dedup_by(|a, b| a.0 == b.0);
        names.into_iter().map(|(_, disabled, text)| (disabled, text)).collect::<Vec<_>>()
    };
    let ticked = |h: &H, name: &str| h.get_by_role_and_label(Role::CheckBox, name).accesskit_node().toggled() == Some(Toggled::True);
    assert!(ticked(&h, "Visibility") && !ticked(&h, "Pixel Replacement"));
    assert_eq!(names(&h), [(false, "Shown".to_owned()), (true, String::new())]);

    click(&mut h, Role::CheckBox, "Visibility");
    assert!(!ticked(&h, "Visibility"));
    assert_eq!(names(&h)[0], (true, "Shown".to_owned()), "greyed, with its text");
    assert!(try_set(&mut h, dialog, "visibilityName", json!("Other")).is_err(), "a greyed Name takes no input");

    click(&mut h, Role::CheckBox, "Visibility");
    assert_eq!(names(&h)[0], (false, "Shown".to_owned()), "turned on again, the kept name is the variable's");
    click(&mut h, Role::CheckBox, "Visibility");
    confirm(&mut h, dialog);
    assert_eq!(stored(&h), [], "OK removes the variable of the type turned off");
}

#[test]
fn pixel_placement_greys_by_method_and_ok_stores_the_greyed_values() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut layer = 0;
    let mut h = harness(|app| layer = pixel(app, "Art"));
    let dialog = open(&mut h);
    let disabled = |h: &H, role: Role, name: &str| h.get_by_role_and_label(role, name).accesskit_node().is_disabled();
    let placement =
        |h: &H| [disabled(h, Role::ComboBox, "Method"), disabled(h, Role::RadioGroup, "Alignment"), disabled(h, Role::CheckBox, "Clip to Bounding Box")];
    assert_eq!(placement(&h), [true, true, true], "all greyed while Pixel Replacement is off");
    assert!(try_set(&mut h, dialog, "method", json!("fill")).is_err());

    click(&mut h, Role::CheckBox, "Pixel Replacement");
    let now = fields(&mut h);
    assert_eq!((&now["method"], &now["align"], &now["clip"]), (&json!("fit"), &json!("center"), &json!(false)));
    assert_eq!(placement(&h), [false, false, true], "Fit aligns and does not clip");
    assert!(try_set(&mut h, dialog, "clip", json!(true)).is_err(), "the greyed Clip takes no input");

    // The picker's own points, not the automation field: a corner that a swapped row or column would move.
    click(&mut h, Role::RadioButton, "Top right");
    assert_eq!(fields(&mut h)["align"], json!("topRight"));
    click(&mut h, Role::RadioButton, "Bottom left");
    assert_eq!(fields(&mut h)["align"], json!("bottomLeft"));

    set(&mut h, dialog, "method", json!("asIs"));
    assert_eq!(placement(&h), [false, false, false]);
    set(&mut h, dialog, "align", json!("bottomRight"));
    set(&mut h, dialog, "clip", json!(true));
    set(&mut h, dialog, "method", json!("fill"));
    assert_eq!(placement(&h), [false, false, false]);
    set(&mut h, dialog, "method", json!("conform"));
    assert_eq!(placement(&h), [false, true, true], "Conform neither aligns nor clips");
    assert!(try_set(&mut h, dialog, "align", json!("topLeft")).is_err(), "the greyed Alignment takes no input");
    assert!(try_set(&mut h, dialog, "method", json!("stretch")).is_err());
    set(&mut h, dialog, "pixelReplacementName", json!("Photo"));

    confirm(&mut h, dialog);
    let kept = VarKind::PixelReplacement { method: PixelMethod::Conform, align: PixelAlign::BottomRight, clip: true };
    assert_eq!(stored(&h), [("Photo".to_owned(), layer, kept)], "the greyed alignment and clip are stored as they stood");

    open(&mut h);
    let again = fields(&mut h);
    assert_eq!((&again["layer"], &again["pixelReplacement"], &again["pixelReplacementName"]), (&json!(layer), &json!(true), &json!("Photo")));
    assert_eq!((&again["method"], &again["align"], &again["clip"]), (&json!("conform"), &json!("bottomRight"), &json!(true)));
}

#[test]
fn ok_saves_every_layer_visited_and_cancel_saves_none() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut ids = [0; 2];
    let mut h = harness(|app| {
        ids[0] = pixel(app, "Art");
        app.run("type.create", json!({"x": 2, "y": 20, "text": "I", "size": 12})).unwrap();
        ids[1] = active(app);
    });
    let [art, title] = ids;
    let visit = |h: &mut H, dialog: DialogId| {
        set(h, dialog, "layer", json!(art));
        click(h, Role::CheckBox, "Visibility");
        click(h, Role::CheckBox, "Pixel Replacement");
        assert!(try_set(h, dialog, "textReplacement", json!(true)).is_err(), "a pixel layer takes no Text Replacement");
        set(h, dialog, "layer", json!(title));
        set(h, dialog, "textReplacement", json!(true));
        set(h, dialog, "textReplacementName", json!("Headline"));
    };

    let dialog = open(&mut h);
    visit(&mut h, dialog);
    crate::dialogs::testing::cancel(h.state_mut(), dialog).unwrap();
    h.run_steps(2);
    assert_eq!(stored(&h), [], "Cancel discards the changes of both layers");

    let dialog = open(&mut h);
    visit(&mut h, dialog);
    confirm(&mut h, dialog);
    let saved = stored(&h);
    let on = |layer: u64| saved.iter().filter(|(_, l, _)| *l == layer).map(|(_, _, kind)| std::mem::discriminant(kind)).collect::<Vec<_>>();
    assert_eq!(on(art).len(), 2, "{saved:?}");
    assert!(on(art).contains(&std::mem::discriminant(&VarKind::Visibility)));
    assert!(saved.contains(&("Headline".to_owned(), title, VarKind::TextReplacement)), "{saved:?}");
    let names: std::collections::HashSet<_> = saved.iter().map(|(name, _, _)| name).collect();
    assert_eq!(names.len(), 3, "each new variable has a name of its own: {saved:?}");
}

#[test]
fn one_of_several_variables_of_a_type_can_be_removed_alone() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut layer = 0;
    let mut h = harness(|app| {
        layer = pixel(app, "Art");
        let defs = json!([
            {"name": "First", "layer": layer, "type": "pixelReplacement", "method": "fill"},
            {"name": "Second", "layer": layer, "type": "pixelReplacement", "method": "asIs"},
        ]);
        app.run("image.variables.define", json!({"defs": defs})).unwrap();
    });
    let dialog = open(&mut h);
    let removers = |h: &H| h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().as_deref() == Some("Remove Variable")).count();
    assert_eq!(removers(&h), 2, "each of the two has a button");
    let lower = h
        .query_all_by_role(Role::Button)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("Remove Variable"))
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("a Remove Variable button");
    lower.click();
    h.run_steps(4);
    assert_eq!(removers(&h), 0, "a single variable goes by its checkbox");
    confirm(&mut h, dialog);
    let kept = VarKind::PixelReplacement { method: PixelMethod::Fill, align: PixelAlign::Center, clip: false };
    assert_eq!(stored(&h), [("First".to_owned(), layer, kept)], "the other variable stays, with its settings");
}

#[test]
fn defs_take_both_spellings_of_a_type_and_refuse_what_the_page_cannot_show() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut layer = 0;
    let mut h = harness(|app| layer = pixel(app, "Art"));
    let dialog = open(&mut h);
    set(&mut h, dialog, "defs", json!([{"name": "Photo", "layer": layer, "type": "pixel"}, {"name": "Line", "layer": layer, "type": "text"}]));
    assert_eq!(types_shown(&h), TYPE_NAMES, "the layer shows the types it was handed a variable of");
    let now = fields(&mut h);
    assert_eq!((&now["pixelReplacement"], &now["pixelReplacementName"]), (&json!(true), &json!("Photo")));
    assert_eq!((&now["textReplacement"], &now["textReplacementName"]), (&json!(true), &json!("Line")));

    assert!(try_set(&mut h, dialog, "defs", json!([{"name": "X", "layer": layer, "type": "colour"}])).is_err(), "an unknown type");
    let absent = fields(&mut h)["layers"].as_array().unwrap().iter().filter_map(|l| l["id"].as_u64()).max().unwrap() + 1000;
    assert!(try_set(&mut h, dialog, "defs", json!([{"name": "X", "layer": absent, "type": "visibility"}])).is_err(), "a layer the document lacks");
    assert_eq!(fields(&mut h)["defs"], now["defs"], "a refused list leaves the definitions as they were");

    set(&mut h, dialog, "pixelReplacement", json!(false));
    set(&mut h, dialog, "textReplacement", json!(false));
    confirm(&mut h, dialog);
    assert_eq!(stored(&h), [], "what the checkboxes turned off is not saved");
}

#[test]
fn apply_stops_offering_a_removed_variable_of_a_type_its_layer_does_not_take() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut art = 0;
    let mut h = harness(|app| {
        let background = app.session.active().unwrap().doc.background().unwrap().id.0;
        art = pixel(app, "Art");
        let defs = json!([{"name": "Paper", "layer": background, "type": "visibility"}, {"name": "Shown", "layer": art, "type": "visibility"}]);
        let sets = json!([{"name": "One", "values": [{"variable": "Shown", "kind": "visibility", "value": true}]}]);
        app.run("image.variables.define", json!({"defs": defs, "dataSets": sets})).unwrap();
    });
    let background = h.state().session.active().unwrap().doc.background().unwrap().id.0;
    let dialog = open(&mut h);
    set(&mut h, dialog, "layer", json!(background));
    set(&mut h, dialog, "visibility", json!(false));
    // Turned off on a layer whose kind takes the type, the kept name stays through Apply.
    set(&mut h, dialog, "layer", json!(art));
    set(&mut h, dialog, "pixelReplacement", json!(true));
    set(&mut h, dialog, "pixelReplacementName", json!("Photo"));
    set(&mut h, dialog, "pixelReplacement", json!(false));

    set(&mut h, dialog, "page", json!("dataSets"));
    click(&mut h, Role::Button, "Apply");
    assert!(h.state().ui.status.is_empty(), "Apply reports no error: {}", h.state().ui.status);
    assert_eq!(stored(&h).len(), 1, "Apply saved the removal");
    set(&mut h, dialog, "page", json!("define"));
    let now = fields(&mut h);
    let listed: Vec<u64> = now["layers"].as_array().unwrap().iter().filter_map(|l| l["id"].as_u64()).collect();
    assert_eq!(listed, [art], "the Background is not listed again");
    assert_eq!(now["pixelReplacementName"], json!("Photo"), "an unticked type the layer takes keeps its greyed name");
}

#[test]
fn a_new_name_skips_one_that_data_set_values_still_go_by() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut ids = [0; 2];
    let mut h = harness(|app| {
        ids = [pixel(app, "A"), pixel(app, "B")];
        let defs = json!([{"name": "title", "layer": ids[0], "type": "visibility"}, {"name": "var3", "layer": ids[1], "type": "visibility"}]);
        let values = json!([{"variable": "title", "kind": "visibility", "value": true}, {"variable": "var3", "kind": "visibility", "value": false}]);
        app.run("image.variables.define", json!({"defs": defs, "dataSets": [{"name": "One", "values": values}]})).unwrap();
    });
    let [a, b] = ids;
    let dialog = open(&mut h);
    set(&mut h, dialog, "layer", json!(a));
    set(&mut h, dialog, "visibility", json!(false));
    set(&mut h, dialog, "layer", json!(b));
    set(&mut h, dialog, "visibilityName", json!("title"));
    set(&mut h, dialog, "layer", json!(a));
    set(&mut h, dialog, "visibility", json!(true));
    let now = fields(&mut h);
    let valued: Vec<&Value> = now["dataSets"].as_array().unwrap().iter().flat_map(|set| set["values"].as_array().unwrap()).map(|v| &v["variable"]).collect();
    assert!(valued.contains(&&json!("var3")), "the vacated name still has a value: {valued:?}");
    assert!(!valued.contains(&&now["visibilityName"]), "the new name has no value of another variable's: {}", now["visibilityName"]);
}

#[test]
fn inspection_names_no_layer_when_the_page_lists_none() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(|_| {});
    let background = h.state().session.active().unwrap().doc.background().unwrap().id.0;
    let dialog = open(&mut h);
    set(&mut h, dialog, "defs", json!([{"name": "Paper", "layer": background, "type": "visibility"}]));
    set(&mut h, dialog, "layer", json!(background));
    assert_eq!(fields(&mut h)["layer"], json!(background));
    set(&mut h, dialog, "defs", json!([]));
    let now = fields(&mut h);
    assert_eq!(now["layers"], json!([]));
    assert!(now.get("layer").is_none(), "no layer is shown: {}", now["layer"]);
}
