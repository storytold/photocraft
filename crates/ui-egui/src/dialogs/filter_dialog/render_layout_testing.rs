//! What the layout tests of Flame (#30309) and Picture Frame (#31603) share: one function per "Done when" line, run
//! by each filter's test file with its own command, rows and values.

#![cfg(not(target_arch = "wasm32"))]

use craft::ui::dialog::{DialogId, dialog_id};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamLayout};
use egui::accesskit::Role;
use egui::{Key, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use serde_json::{Map, Value, json};

use super::{ADVANCED, BASIC, RESET, TAB, drawing, footer, owns, shown_tab, tabbed, tabbed_for};
use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};

pub(crate) type H = Harness<'static, Box<PhotocraftApp>>;

/// The window the dialogs are drawn in: the size the screenshots of the app use.
const WINDOW: egui::Vec2 = egui::vec2(1440.0, 900.0);

/// One filter's dialog, its rows as the reference application orders them, and the values its tests use.
pub(crate) struct Case {
    pub(crate) command: &'static str,
    /// The keys of the Basic tab, top to bottom.
    pub(crate) basic: &'static [&'static str],
    /// The keys of the Advanced tab, top to bottom, our own rows last.
    pub(crate) advanced: &'static [&'static str],
    /// Our own rows: the ones the reference application does not have.
    pub(crate) own: &'static [&'static str],
    /// A field of the Basic tab and one of the Advanced tab, each with a value that is not its default.
    pub(crate) edits: [(&'static str, Value); 2],
}

/// The filter's dialog on a new document, drawn in a window of [`WINDOW`].
pub(crate) fn open(command: &str) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 96, "height": 96})).unwrap();
    let id = crate::dialogs::filter_dialog::open(&mut app, command).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(WINDOW)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(6);
    (h, id)
}

/// Every node the dialog draws, as `role "label" = value @ rect`, for a failure message.
fn tree(h: &H) -> String {
    h.query_all(By::new().predicate(|_| true))
        .filter(|n| n.accesskit_node().bounding_box().is_some())
        .map(|n| {
            let node = n.accesskit_node();
            format!("{:?} {:?} = {:?} @ {:?}", node.role(), node.label().unwrap_or_default(), node.value().unwrap_or_default(), n.rect())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The rectangle of the node with `role` named `label`, if the dialog draws one.
fn find(h: &H, role: Role, label: &str) -> Option<Rect> {
    h.query_all(By::new().role(role).label(label)).find(|n| n.accesskit_node().bounding_box().is_some()).map(|n| n.rect())
}

fn rect(h: &H, role: Role, label: &str) -> Rect {
    find(h, role, label).unwrap_or_else(|| panic!("no {role:?} named {label:?}:\n{}", tree(h)))
}

/// The rows the command's parameter text gives, before the tabs sort them.
fn rows(h: &mut H, command: &str) -> Vec<Param> {
    let spec = photocraft_engine::commands::find(command).unwrap();
    crate::dialogs::filter_dialog::params(h.state_mut(), command, spec.params)
}

/// The label of the row `key`.
fn label_of(rows: &[Param], key: &str) -> String {
    rows.iter().find(|row| row.key == key).unwrap_or_else(|| panic!("no row {key}")).label.as_str().to_owned()
}

/// The dialog's values as JSON, the keys starting with `__` included.
fn fields(h: &H, id: DialogId) -> Map<String, Value> {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    match serde_json::to_value(&fields).unwrap() {
        Value::Object(map) => map,
        other => panic!("fields are a map: {other}"),
    }
}

fn is_open(h: &H, id: DialogId) -> bool {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some()
}

/// The tab the dialog shows, as its value says.
fn tab(h: &H, id: DialogId) -> String {
    fields(h, id).get(TAB).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// `ui.dialog.set`, as a script sends it.
fn set(h: &mut H, id: DialogId, field: &str, value: Value) {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new("ui.dialog.set", json!({"dialog": id.value().to_string(), "field": field, "value": value}));
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("ui.dialog.set should reply immediately") };
    h.run_steps(3);
    assert_eq!(reply["ok"], true, "{field} = {value}: {reply}");
}

/// Clicks the tab titled `title`.
fn click_tab(h: &mut H, title: &str) {
    h.get_by_role_and_label(Role::Tab, title).click();
    h.run_steps(4);
}

fn near(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| near(x, y)),
        _ => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() < 0.003,
            _ => a == b,
        },
    }
}

/// The default of every row that has one, by key, as the command's parameter text gives it.
fn defaults(rows: &[Param]) -> Map<String, Value> {
    rows.iter()
        .filter(|row| !row.key.starts_with("__"))
        .filter_map(|row| Some((row.key.clone(), serde_json::to_value(row.kind.default_value()?).unwrap())))
        .collect()
}

/// The rectangles of the labels of the rows `keys`, in that order; panics when one is not drawn.
fn label_rects(h: &H, rows: &[Param], keys: &[&str]) -> Vec<(String, Rect)> {
    keys.iter()
        .map(|key| {
            let label = label_of(rows, key);
            let rect = rect(h, Role::Label, &label);
            (label, rect)
        })
        .collect()
}

/// Asserts the rows `shown` are drawn top to bottom in that order under the tab strip, and none of `hidden` is drawn.
fn assert_tab_drawn(h: &H, rows: &[Param], shown: &[&str], hidden: &[&str], why: &str) {
    let strip = rect(h, Role::TabList, &title_of(h));
    let drawn = label_rects(h, rows, shown);
    let mut above = strip.bottom();
    for (label, rect) in &drawn {
        assert!(rect.top() >= above - 0.5, "{why}: {label} stands under the row before it ({} >= {above}):\n{}", rect.top(), tree(h));
        above = rect.bottom();
    }
    for key in hidden {
        let label = label_of(rows, key);
        assert!(find(h, Role::Label, &label).is_none(), "{why}: {label} belongs to the other tab:\n{}", tree(h));
    }
}

/// The dialog's title: the name of its tab strip.
fn title_of(h: &H) -> String {
    h.query_all_by_role(Role::Dialog).next().and_then(|n| n.accesskit_node().label()).expect("an open dialog with a title")
}

/// Done when 1, first half: the fields are on a Basic and an Advanced tab in the reference order, the Preset menu
/// above the tabs.
pub(crate) fn the_fields_stand_on_basic_and_advanced_tabs_in_the_reference_order(case: &Case) {
    let (mut h, id) = open(case.command);
    let rows = rows(&mut h, case.command);
    // The rows as the dialog gets them: the Preset menu, the tab strip, Basic's rows, Advanced's rows.
    let mut want = vec!["__preset", TAB];
    want.extend(case.basic);
    want.extend(case.advanced);
    for (shown, hidden) in [(Some(BASIC), case.advanced), (Some(ADVANCED), case.basic), (None, &[][..])] {
        let sorted = tabbed_for(case.command, rows.clone(), shown);
        let keys: Vec<&str> = sorted.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, want, "{shown:?}");
        let not_shown: Vec<&str> = sorted.iter().filter(|row| !row.shown).map(|row| row.key.as_str()).collect();
        assert_eq!(not_shown, hidden, "the rows hidden with {shown:?} shown");
    }
    // Outside a drawing pass the form gets every row as shown, whatever tab the values name; in one, the tab's rows.
    let mut advanced = DialogFields::new();
    advanced.set(TAB, FieldValue::Text(ADVANCED.to_owned()));
    assert!(tabbed(case.command, rows.clone(), &advanced).iter().all(|row| row.shown));
    {
        let _drawing = drawing();
        let drawn: Vec<String> = tabbed(case.command, rows.clone(), &advanced).into_iter().filter(|row| !row.shown).map(|row| row.key).collect();
        assert_eq!(drawn, case.basic);
    }
    assert!(tabbed(case.command, rows.clone(), &advanced).iter().all(|row| row.shown), "the guard ends with its scope");
    // The drawn dialog: two tabs named Basic and Advanced, in that order, under the Preset menu.
    let (basic, advanced) = (rect(&h, Role::Tab, "Basic"), rect(&h, Role::Tab, "Advanced"));
    assert!(basic.right() <= advanced.left() + 0.5, "Basic stands before Advanced: {basic:?} {advanced:?}");
    assert_eq!(h.query_all_by_role(Role::Tab).count(), 2);
    let preset = rect(&h, Role::ComboBox, "Preset");
    assert!(preset.bottom() <= basic.top() + 0.5, "the Preset menu stands above the tabs: {preset:?} {basic:?}");
    assert_eq!(tab(&h, id), BASIC, "the dialog opens on Basic");
    assert_tab_drawn(&h, &rows, case.basic, case.advanced, "Basic");
    click_tab(&mut h, "Advanced");
    assert_eq!(tab(&h, id), ADVANCED);
    assert_tab_drawn(&h, &rows, case.advanced, case.basic, "Advanced");
    // A script shows a tab by its value.
    set(&mut h, id, TAB, json!(BASIC));
    assert_tab_drawn(&h, &rows, case.basic, case.advanced, "Basic by script");
    set(&mut h, id, TAB, json!(ADVANCED));
    assert_tab_drawn(&h, &rows, case.advanced, case.basic, "Advanced by script");
}

/// Done when 1, second half: the preview stands beside the fields, the buttons in a column beside it, and every row
/// of either tab lies inside the dialog, which lies inside the window, without a scroll bar.
pub(crate) fn the_preview_stands_beside_the_fields_and_nothing_scrolls(case: &Case) {
    let (mut h, _id) = open(case.command);
    let rows = rows(&mut h, case.command);
    for (title, keys) in [("Basic", case.basic), ("Advanced", case.advanced)] {
        click_tab(&mut h, title);
        let window = Rect::from_min_size(egui::Pos2::ZERO, WINDOW);
        let dialog = h.query_all_by_role(Role::Dialog).next().expect("the dialog").rect();
        assert!(window.contains_rect(dialog), "{title}: the dialog fits the window: {dialog:?}");
        let preview = rect(&h, Role::Group, "Preview");
        let labels = label_rects(&h, &rows, keys);
        let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
        for (label, row) in &labels {
            assert!(dialog.contains_rect(*row), "{title}: {label} is inside the dialog: {row:?} in {dialog:?}");
            assert!(row.right() <= preview.left(), "{title}: {label} stands left of the preview: {row:?} {preview:?}");
            (top, bottom) = (top.min(row.top()), bottom.max(row.bottom()));
        }
        assert!(dialog.contains_rect(preview), "{title}: the preview is inside the dialog");
        assert!(
            preview.top() < bottom && preview.bottom() > top,
            "{title}: the preview stands beside the rows, not under them: {preview:?}, rows {top}..{bottom}"
        );
        // OK, Reset and Cancel in a column right of the preview, the Preview box under them.
        let buttons = ["OK", "Reset", "Cancel"].map(|name| rect(&h, Role::Button, name));
        let check = rect(&h, Role::CheckBox, "Preview");
        let mut above = f32::NEG_INFINITY;
        for button in buttons.iter().chain([&check]) {
            assert!(dialog.contains_rect(*button), "{title}: {button:?} is inside the dialog");
            assert!(button.left() >= preview.right(), "{title}: the buttons stand right of the preview: {button:?} {preview:?}");
            assert!(button.top() >= above, "{title}: OK, Reset, Cancel, Preview from the top: {button:?}");
            above = button.bottom();
        }
        assert_eq!(h.query_all_by_role(Role::ScrollBar).count(), 0, "{title}: nothing scrolls:\n{}", tree(&h));
    }
}

/// Done when 2: the visible Reset button restores the defaults on both tabs and keeps the dialog open.
pub(crate) fn the_reset_button_restores_both_tabs_and_keeps_the_dialog_open(case: &Case) {
    let (mut h, id) = open(case.command);
    let rows = rows(&mut h, case.command);
    let defaults = defaults(&rows);
    for (key, value) in &case.edits {
        assert!(!near(&defaults[*key], value), "{key}: the test's value is not the default");
        set(&mut h, id, key, value.clone());
    }
    // Basic shows: the script set a field of the hidden Advanced tab too.
    assert_eq!(tab(&h, id), BASIC);
    // Seed is one of our own rows on the Advanced tab: Reset sets it back to 0 (#36084).
    assert!(!near(&defaults["seed"], &json!(7)), "seed: the test's value is not the default");
    set(&mut h, id, "seed", json!(7));
    // New Layer is the document's, not a setting of the filter: Reset leaves it.
    set(&mut h, id, "newLayer", json!(true));
    let before = fields(&h, id);
    for (key, value) in case.edits.iter().chain([&("seed", json!(7))]) {
        assert!(near(&before[*key], value), "{key} took {value}: {}", before[*key]);
    }
    // Reset is pressed with the Advanced tab shown: the field on the hidden Basic tab goes back too.
    click_tab(&mut h, "Advanced");
    let (journal, history) = (h.state().session.journal.len(), h.state().session.active().unwrap().history.past_len());
    h.get_by_role_and_label(Role::Button, "Reset").click();
    h.run_steps(4);
    assert!(is_open(&h, id), "Reset keeps the dialog open");
    let after = fields(&h, id);
    for (key, default) in &defaults {
        if key == "newLayer" {
            continue;
        }
        assert!(near(&after[key], default), "{key} is back at {default}: {}", after[key]);
    }
    assert_eq!(after["newLayer"], json!(true));
    assert_eq!(after[TAB], json!(ADVANCED), "the shown tab stays");
    assert_eq!(after["__preset"], json!("default"), "the Preset menu shows Default");
    let state = h.state();
    assert_eq!((state.session.journal.len(), state.session.active().unwrap().history.past_len()), (journal, history), "Reset runs no command");
}

/// Alt+Cancel is still Reset: it sets the fields of both tabs back to their defaults and shows the Basic tab again; the
/// dialog stays open.
pub(crate) fn alt_cancel_resets_both_tabs_and_shows_basic(case: &Case) {
    let (mut h, id) = open(case.command);
    let rows = rows(&mut h, case.command);
    let defaults = defaults(&rows);
    for (key, value) in &case.edits {
        set(&mut h, id, key, value.clone());
    }
    set(&mut h, id, "seed", json!(7));
    // The form's own Reset restores every row, so unlike the visible Reset it takes New Layer back too.
    set(&mut h, id, "newLayer", json!(true));
    click_tab(&mut h, "Advanced");
    assert_eq!(tab(&h, id), ADVANCED);
    let before = fields(&h, id);
    for (key, value) in case.edits.iter().chain([&("seed", json!(7))]) {
        assert!(near(&before[*key], value), "{key} took {value}: {}", before[*key]);
    }
    assert_eq!(before["newLayer"], json!(true));
    h.get_by_role_and_label(Role::Button, "Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(4);
    assert!(is_open(&h, id), "Alt+Cancel keeps the dialog open");
    let after = fields(&h, id);
    for key in case.edits.iter().map(|(key, _)| *key).chain(["seed"]) {
        assert!(near(&after[key], &defaults[key]), "{key} is back at its default: {}", after[key]);
    }
    assert_eq!(after["newLayer"], json!(false), "Alt+Cancel also resets New Layer");
    assert_eq!(after[TAB], json!(BASIC), "the Basic tab shows again");
}

/// Done when 3: the dialog reopens on Basic, whichever tab was used last, after Cancel and after OK.
pub(crate) fn the_dialog_reopens_on_basic(case: &Case) {
    let (mut h, id) = open(case.command);
    let rows = rows(&mut h, case.command);
    for ok in [false, true] {
        let id = if is_open(&h, id) { id } else { crate::dialogs::filter_dialog::open(h.state_mut(), case.command).unwrap() };
        h.run_steps(6);
        assert_eq!(tab(&h, id), BASIC, "opens on Basic (after OK: {ok})");
        assert_tab_drawn(&h, &rows, case.basic, case.advanced, "reopened");
        click_tab(&mut h, "Advanced");
        assert_eq!(tab(&h, id), ADVANCED);
        let ctx = h.ctx.clone();
        if ok {
            crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        } else {
            crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
        }
        h.run_steps(6);
        assert!(!is_open(&h, id), "the dialog closed");
    }
    let id = crate::dialogs::filter_dialog::open(h.state_mut(), case.command).unwrap();
    h.run_steps(6);
    assert_eq!(tab(&h, id), BASIC, "opens on Basic after OK on Advanced");
    assert_tab_drawn(&h, &rows, case.basic, case.advanced, "reopened after OK");
}

/// Done when 4: our own rows and the Preview box are still there, on the Advanced tab, inside the dialog.
pub(crate) fn our_own_rows_stay_reachable(case: &Case) {
    let (mut h, _id) = open(case.command);
    let rows = rows(&mut h, case.command);
    for key in case.own {
        assert!(case.advanced.contains(key), "{key} is on the Advanced tab");
    }
    assert!(case.advanced.ends_with(case.own), "our own rows come last");
    click_tab(&mut h, "Advanced");
    let dialog = h.query_all_by_role(Role::Dialog).next().expect("the dialog").rect();
    for (label, row) in label_rects(&h, &rows, case.own) {
        assert!(dialog.contains_rect(row), "{label} is inside the dialog: {row:?} in {dialog:?}");
    }
    for title in ["Basic", "Advanced"] {
        click_tab(&mut h, title);
        let dialog = h.query_all_by_role(Role::Dialog).next().expect("the dialog").rect();
        let check = rect(&h, Role::CheckBox, "Preview");
        assert!(dialog.contains_rect(check), "{title}: the Preview box is inside the dialog");
        assert!(check.top() >= rect(&h, Role::Button, "Cancel").bottom(), "{title}: the Preview box stands under the buttons");
    }
    assert_eq!(h.query_all_by_role(Role::ScrollBar).count(), 0);
}

/// Done when 5: a value set on one tab is kept when the other tab is shown, and the OK button sends the values of
/// both, whichever tab shows when it is pressed.
pub(crate) fn values_survive_switching_tabs_and_ok_sends_both(case: &Case) {
    for shown in ["Basic", "Advanced"] {
        let (mut h, id) = open(case.command);
        let [(basic, basic_value), (advanced, advanced_value)] = &case.edits;
        set(&mut h, id, basic, basic_value.clone());
        click_tab(&mut h, "Advanced");
        assert!(near(&fields(&h, id)[*basic], basic_value), "{basic} is kept while Advanced shows");
        set(&mut h, id, advanced, advanced_value.clone());
        click_tab(&mut h, "Basic");
        click_tab(&mut h, "Advanced");
        click_tab(&mut h, shown);
        let held = fields(&h, id);
        assert!(near(&held[*basic], basic_value) && near(&held[*advanced], advanced_value), "both kept: {held:?}");
        // The drawn OK button, pressed while the rows of the other tab are hidden.
        let start = h.state().session.journal.len();
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(6);
        assert!(!is_open(&h, id), "{shown}: OK closed the dialog");
        let ran = h.state().session.journal.get(start..).unwrap_or_default().iter().find(|(name, _)| name == case.command);
        let (_, sent) = ran.unwrap_or_else(|| panic!("{shown}: OK ran the filter"));
        assert!(near(&sent[*basic], basic_value), "{shown}: {basic}: {sent}");
        assert!(near(&sent[*advanced], advanced_value), "{shown}: {advanced}: {sent}");
        assert!(sent.as_object().unwrap().keys().all(|key| !key.starts_with("__")), "the command gets no key of the dialog's own: {sent}");
    }
}

/// Presses Tab until the node with `role` named `label` has the focus.
fn focus(h: &mut H, role: Role, label: &str) {
    for _ in 0..200 {
        if h.query_all(By::new().role(role).label(label)).any(|n| n.is_focused()) {
            return;
        }
        h.key_press(Key::Tab);
        h.run_steps(1);
    }
    panic!("Tab never reaches {role:?} {label:?}:\n{}", tree(h));
}

/// Done when 6: the tabs and Reset work by keyboard and have names a screen reader announces.
pub(crate) fn the_tabs_and_reset_work_by_keyboard_and_have_names(case: &Case) {
    let (mut h, id) = open(case.command);
    let rows = rows(&mut h, case.command);
    // The names: a tab list named after the dialog with the tabs Basic and Advanced, and a button named Reset.
    let title = title_of(&h);
    rect(&h, Role::TabList, &title);
    rect(&h, Role::Tab, "Basic");
    rect(&h, Role::Tab, "Advanced");
    rect(&h, Role::Button, "Reset");
    let (key, value) = &case.edits[0];
    set(&mut h, id, key, value.clone());
    // Tab reaches the strip on its shown tab; the right arrow steps to Advanced and Space shows it, as in the app's
    // other tab strips; the left arrow and Space show Basic again.
    focus(&mut h, Role::Tab, "Basic");
    h.key_press(Key::ArrowRight);
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(4);
    assert_eq!(tab(&h, id), ADVANCED, "the right arrow and Space show Advanced:\n{}", tree(&h));
    assert_tab_drawn(&h, &rows, case.advanced, case.basic, "Advanced by keyboard");
    h.key_press(Key::ArrowLeft);
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(4);
    assert_eq!(tab(&h, id), BASIC, "the left arrow and Space show Basic");
    assert_tab_drawn(&h, &rows, case.basic, case.advanced, "Basic by keyboard");
    assert!(is_open(&h, id));
    // Tab reaches Reset; Space presses it.
    focus(&mut h, Role::Button, "Reset");
    h.key_press(Key::Space);
    h.run_steps(4);
    assert!(is_open(&h, id), "Reset keeps the dialog open");
    let after = fields(&h, id);
    assert!(near(&after[*key], &defaults(&rows)[*key]), "{key} is back at its default: {}", after[*key]);
    assert_eq!(after["__preset"], json!("default"));
}

/// Done when 7: the other filter dialogs keep their layout, their rows and their buttons.
pub(crate) fn other_filter_dialogs_keep_their_layout() {
    use crate::dialogs::filter_dialog::layout_of;
    assert_eq!(layout_of("filter.render.flame"), ParamLayout::Beside);
    assert_eq!(layout_of("filter.render.pictureFrame"), ParamLayout::Beside);
    let others = [
        ("edit.fade", ParamLayout::Below),
        ("image.adjustments.replaceColor", ParamLayout::Below),
        ("edit.colorSettings", ParamLayout::Document),
        ("filter.render.tree", ParamLayout::Stacked),
        ("filter.render.fibers", ParamLayout::Stacked),
        ("filter.blur.gaussianBlur", ParamLayout::Stacked),
    ];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    for (command, layout) in others {
        assert!(!owns(command), "{command}");
        assert_eq!(layout_of(command), layout, "{command}");
        let spec = photocraft_engine::commands::find(command).unwrap();
        let rows = crate::dialogs::filter_dialog::params(&mut app, command, spec.params);
        let _drawing = drawing();
        assert_eq!(tabbed(command, rows.clone(), &DialogFields::new()), rows, "{command} keeps its rows");
    }
    // Drawn: Tree and Gaussian Blur have no tabs and no Reset button, and their buttons stay at the foot.
    for command in ["filter.render.tree", "filter.blur.gaussianBlur"] {
        let (h, _id) = open(command);
        assert_eq!(h.query_all_by_role(Role::Tab).count(), 0, "{command}:\n{}", tree(&h));
        assert!(find(&h, Role::Button, "Reset").is_none(), "{command}");
        let (ok, cancel) = (rect(&h, Role::Button, "OK"), rect(&h, Role::Button, "Cancel"));
        assert!((ok.top() - cancel.top()).abs() < 1.0, "{command}: OK and Cancel in one line at the foot: {ok:?} {cancel:?}");
    }
}

/// Rule 9: no row list, tab value or footer call makes the layout panic, and every row keeps exactly one place.
pub(crate) fn a_missing_or_unknown_row_does_not_panic(case: &Case) {
    // No rows: the tab strip alone.
    let keys = |rows: &[Param]| rows.iter().map(|row| row.key.clone()).collect::<Vec<_>>();
    assert_eq!(keys(&tabbed_for(case.command, Vec::new(), Some(BASIC))), [TAB]);
    // Only rows no table names: all on Advanced, in their order.
    let unknown = Param::parse_list(r#"{"zebra":bool,"__own":bool,"apple":1..10=5}"#);
    let sorted = tabbed_for(case.command, unknown, Some(BASIC));
    assert_eq!(keys(&sorted), ["__own", TAB, "zebra", "apple"]);
    assert_eq!(sorted.iter().map(|row| row.shown).collect::<Vec<_>>(), [true, true, false, false]);
    // A key that comes twice: both rows stay, each once.
    let (mut h, id) = open(case.command);
    let mut twice = rows(&mut h, case.command);
    let first = twice.iter().find(|row| row.key == case.basic[0]).unwrap().clone();
    twice.push(first);
    let sorted = tabbed_for(case.command, twice.clone(), Some("zebra"));
    assert_eq!(sorted.len(), twice.len() + 1, "every row and the tab strip");
    for row in &twice {
        let (had, has) = (twice.iter().filter(|r| r.key == row.key).count(), sorted.iter().filter(|r| r.key == row.key).count());
        assert_eq!(had, has, "{}", row.key);
    }
    // A tab value that names no tab shows Basic; the drawn dialog puts Basic's value back.
    for value in [json!(7), json!("zebra"), json!(null), json!({"a": [1]}), json!("")] {
        let mut held = DialogFields::new();
        held.set(TAB, FieldValue::Json(value.clone()));
        assert_eq!(shown_tab(&held), BASIC, "{value}");
        let ctx = h.ctx.clone();
        let _ = h.state_mut().framework.dialogs.set_json_field(&ctx, id, TAB, value.clone());
        h.run_steps(3);
        assert_eq!(tab(&h, id), BASIC, "{value}");
    }
    assert_eq!(shown_tab(&DialogFields::new()), BASIC);
    // A footer action for a dialog that is not open, an unknown action, and Reset twice in a row.
    let ctx = h.ctx.clone();
    footer(h.state_mut(), &ctx, dialog_id("no such dialog"), RESET);
    footer(h.state_mut(), &ctx, id, "zebra");
    footer(h.state_mut(), &ctx, id, RESET);
    footer(h.state_mut(), &ctx, id, RESET);
    h.run_steps(3);
    assert!(is_open(&h, id));
}
