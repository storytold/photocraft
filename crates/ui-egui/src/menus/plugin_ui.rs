//! Filter › Plug-ins: one menu item per installed WebAssembly filter plug-in (`plugin.*` engine
//! commands), with a generated dialog and live preview for plug-ins that take parameters.

use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use craft::menu::Row;

/// Menu ids of installed plug-ins: `plugin.filter.<plug-in id>`.
const PREFIX: &str = "plugin.filter.";

/// Plugins › Manage Plugins….
pub(crate) const MANAGE: &str = "plugin.manage";

/// Plugins › Plugins Panel.
pub(super) const PANEL_COMMAND: &str = "window.panel.plugins";

/// The menu id of the installed plug-in `id`.
pub(crate) fn command_id(id: &str) -> String {
    format!("{PREFIX}{id}")
}

/// The engine command behind menu id `id`: `plugin.run` for an installed plug-in's entry, else `id` itself.
pub(crate) fn engine_id(id: &str) -> &str {
    if id.starts_with(PREFIX) { photocraft_engine::plugin_cmds::RUN } else { id }
}

/// An installed plug-in as the Plugins panel and Manage Plugins… list it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub(crate) struct Listed {
    pub(crate) id: String,
    /// Its name, with the id after it when another plug-in has the same name, ignoring case.
    pub(crate) name: String,
    /// Whether it asks for parameters before it runs.
    pub(crate) asks: bool,
    /// Whether its entry takes an ellipsis after the name: it asks for parameters and its own manifest name does not
    /// already end in '…'.
    #[serde(skip)]
    pub(crate) dots: bool,
}

/// The installed plug-ins by name.
pub(crate) fn by_name() -> Vec<Listed> {
    let mut plugins = photocraft_plugins::registry::list();
    plugins.sort_by_cached_key(|plugin| plugin.manifest().name.to_lowercase());
    let listed = plugins.iter().map(|plugin| {
        let (id, name) = (plugin.id(), &plugin.manifest().name);
        let shared = plugins.iter().filter(|other| other.manifest().name.to_lowercase() == name.to_lowercase()).count() > 1;
        let asks = !plugin.manifest().params.is_empty();
        let dots = asks && !name.ends_with('…');
        let name = if shared { format!("{name} ({id})") } else { name.clone() };
        Listed { id: id.to_owned(), name, asks, dots }
    });
    listed.collect()
}

/// Held by tests that install a plug-in and by tests that compare two builds of the menus. The
/// plug-in registry is shared by the whole test process, so an install between two builds adds a
/// Filter › Plug-ins row to the second one only.
#[cfg(test)]
pub(crate) fn registry_guard() -> std::sync::MutexGuard<'static, ()> {
    REGISTRY.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The mutex [`registry_guard`] holds.
#[cfg(test)]
pub(crate) static REGISTRY: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// [`registry_guard`] with no plug-in installed.
#[cfg(test)]
pub(crate) fn empty_registry_guard() -> std::sync::MutexGuard<'static, ()> {
    let guard = registry_guard();
    for plugin in photocraft_plugins::registry::list() {
        photocraft_plugins::registry::remove(plugin.id());
    }
    guard
}

/// The example plug-in, "Invert (WebAssembly)", which takes no parameters.
#[cfg(test)]
pub(crate) fn invert_wasm_path() -> std::path::PathBuf {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
    std::path::Path::new(&manifest_dir).join("../plugins/tests/fixtures/invert.wasm")
}

/// Inserts the installed plug-ins into Filter › Plug-ins, above "Install Plug-in…".
pub fn rows(app: &PhotocraftApp, rows: &mut Vec<Row>) {
    let plugins = photocraft_plugins::registry::list();
    let Some(at) = rows.iter().position(|r| r.command.id == "plugin.install") else { return };
    // `Row::path` is the untranslated English path from the command's engine spec: the bar groups
    // rows by it and translates only titles afterwards. Translating it here left the plug-in rows
    // under a path no menu node matched, so under any non-English language they were never drawn
    // (#2540). Borrow the path of "Install Plug-in…", the item we sit above.
    let path: Vec<String> = rows[at].path.clone();
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let enabled = app.session.is_enabled("plugin.run");
    let mut extra: Vec<Row> = plugins
        .iter()
        .map(|p| {
            let m = p.manifest();
            let dots = if m.params.is_empty() || m.name.ends_with('…') { "" } else { "…" };
            Row::new(&path, command_id(&m.id).as_str(), format!("{}{dots}", m.name)).enabled(enabled)
        })
        .collect();
    if !extra.is_empty() {
        extra.push(Row::separator(&path));
    }
    for (k, it) in extra.into_iter().enumerate() {
        rows.insert(at + k, it);
    }
}

/// Enabled state of a plug-in menu item (`None` for other ids).
pub fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    // The Plugins menu's own entries work with and without a document.
    if matches!(id, MANAGE | PANEL_COMMAND) {
        return Some(true);
    }
    let pid = id.strip_prefix(PREFIX)?;
    Some(photocraft_plugins::registry::get(pid).is_some() && app.session.is_enabled("plugin.run"))
}

/// Runs a plug-in menu item: straight away when it has no parameters (or params were given),
/// else through its dialog. "Install Plug-in…" without params opens its path dialog.
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let given = params.as_object().is_some_and(|o| !o.is_empty());
    if id == "plugin.install" && !given {
        return Some(crate::filter_dialog::open(app, "plugin.install").map(|d| json!({"dialog": d.value().to_string()})));
    }
    if id == MANAGE {
        return Some(Ok(json!({"dialog": crate::dialogs::manage_plugins::open(app).value().to_string()})));
    }
    let pid = id.strip_prefix(PREFIX)?;
    let Some(plugin) = photocraft_plugins::registry::get(pid) else { return Some(Err(format!("no plug-in {pid:?} is installed"))) };
    let m = plugin.manifest();
    if m.params.is_empty() || given {
        let mut p = params.as_object().cloned().unwrap_or_default();
        p.insert("id".into(), json!(pid));
        return Some(app.run("plugin.run", Value::Object(p)));
    }
    let mut fixed = Map::new();
    fixed.insert("id".into(), json!(pid));
    let d = crate::filter_dialog::open_with_spec(app, "plugin.run", &m.name, &m.params_notation(), fixed);
    Some(Ok(json!({"dialog": d.value().to_string()})))
}

/// Reopens the dialog of a plug-in smart filter recorded with `recorded` (`{"id", "params"}`) on its
/// recorded values, with the smart-filter `target` as the dialog's captured value, so OK edits the
/// filter (#17074). `None` when the plug-in takes no parameters: it has no dialog to reopen.
pub fn open_smart_filter(app: &mut PhotocraftApp, recorded: &Value, target: Value) -> Result<Option<craft::ui::dialog::DialogId>, String> {
    let pid = recorded.get("id").and_then(Value::as_str).unwrap_or_default();
    if pid.is_empty() {
        return Err(tl!("This filter's record names no plug-in.").to_string());
    }
    let Some(plugin) = photocraft_plugins::registry::get(pid) else {
        return Err(crate::i18n::fmt(tl!("The plug-in {id} is not installed."), &[("id", pid)]));
    };
    let m = plugin.manifest();
    if m.params.is_empty() {
        return Ok(None);
    }
    // The dialog opens on what the filter renders with: the recorded values resolved against the
    // manifest (a narrower range clamps them). Values the manifest refuses stay as recorded.
    let recorded_params = recorded.get("params").unwrap_or(&Value::Null);
    let mut values = match m.resolve_params(recorded_params) {
        Ok(resolved) => resolved,
        Err(_) => recorded_params.as_object().cloned().unwrap_or_default(),
    };
    values.insert("id".into(), json!(pid));
    Ok(Some(crate::filter_dialog::open_smart_edit_with_spec(app, photocraft_engine::plugin_cmds::RUN, &m.name, &m.params_notation(), &values, target)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Installs a plug-in with one number parameter `param` (default 50) that sets every sample from the length of
    /// the parameters it is given, so amounts written with different digit counts render differently.
    pub(crate) fn install_amount_plugin(app: &mut PhotocraftApp, id: &str, param: &str) {
        install_named_amount_plugin(app, id, param, "Amount");
    }

    /// [`install_amount_plugin`] under the manifest name `name`.
    fn install_named_amount_plugin(app: &mut PhotocraftApp, id: &str, param: &str, name: &str) {
        let manifest = format!(
            r#"{{"id":"{id}","name":"{name}","version":"1","kind":"filter","params":{{"{param}":{{"type":"number","min":0,"max":100,"default":50}}}}}}"#
        );
        let src = format!(
            r#"(module
  (memory (export "memory") 1)
  (data (i32.const 16) "{data}")
  (func (export "pc_abi_version") (result i32) (i32.const 1))
  (func (export "pc_manifest") (result i64) (i64.or (i64.shl (i64.const {len}) (i64.const 32)) (i64.const 16)))
  (func (export "pc_alloc") (param $n i32) (result i32) (local $old i32)
    (local.set $old (memory.grow (i32.shr_u (i32.add (local.get $n) (i32.const 65535)) (i32.const 16))))
    (if (result i32) (i32.eq (local.get $old) (i32.const -1)) (then (i32.const 0)) (else (i32.mul (local.get $old) (i32.const 65536)))))
  (func (export "pc_filter") (param $buf i32) (param $len i32) (param $w i32) (param $h i32)
    (param $ch i32) (param $fmt i32) (param $pp i32) (param $pl i32) (result i32) (local $i i32) (local $v f32)
    (local.set $v (f32.div (f32.convert_i32_u (i32.rem_u (local.get $pl) (i32.const 16))) (f32.const 16)))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
      (f32.store (i32.add (local.get $buf) (local.get $i)) (local.get $v))
      (local.set $i (i32.add (local.get $i) (i32.const 4)))
      (br $l)))
    (i32.const 0)))"#,
            data = manifest.replace('"', "\\\""),
            len = manifest.len()
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("amount.wasm");
        std::fs::write(&path, wat::parse_str(src).unwrap()).unwrap();
        app.run("plugin.install", json!({"path": path.to_str().unwrap()})).unwrap();
    }

    /// The ellipsis follows the plug-in's own name: a shared name that gets its id after it, and a name that already ends
    /// in '…', take none of their own.
    #[test]
    fn the_ellipsis_follows_the_manifest_name_not_the_one_shown() {
        let _registry = empty_registry_guard();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        install_named_amount_plugin(&mut app, "test.ui.dots.a", "amount", "Foo…");
        install_named_amount_plugin(&mut app, "test.ui.dots.b", "amount", "Foo…");
        install_named_amount_plugin(&mut app, "test.ui.dots.c", "amount", "Bar");
        let shown: Vec<(String, bool)> = by_name().into_iter().map(|plugin| (plugin.name, plugin.dots)).collect();
        assert_eq!(shown, [("Bar".to_owned(), true), ("Foo… (test.ui.dots.a)".to_owned(), false), ("Foo… (test.ui.dots.b)".to_owned(), false)]);
    }

    /// #17074: double-clicking a plug-in's smart filter reopens the plug-in's dialog on the recorded values. Cancel
    /// keeps the filter; OK edits it rather than stacking another, and it renders as the plug-in run with the new
    /// value does.
    #[test]
    fn a_plugin_smart_filter_reopens_its_dialog_and_ok_edits_it() {
        reopen_and_edit("amount");
    }

    /// A plug-in parameter named `params` is a parameter like any other, not the nested parameter object.
    #[test]
    fn a_plugin_parameter_named_params_edits_like_any_other() {
        reopen_and_edit("params");
    }

    /// A recorded value outside the installed manifest's range opens as the clamped value the filter renders with, not
    /// the default; a record naming no plug-in says so.
    #[test]
    fn a_reopened_dialog_shows_the_value_the_filter_renders_with() {
        let _registry = registry_guard();
        const ID: &str = "test.ui.smartfilter.clamped";
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        install_amount_plugin(&mut app, ID, "amount");
        let dialog = open_smart_filter(&mut app, &json!({"id": ID, "params": {"amount": 250.0}}), json!({})).unwrap().expect("a dialog");
        crate::dialogs::testing::show(&mut app);
        let open = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == dialog).expect("the dialog is open");
        assert_eq!(open.fields.as_ref().and_then(|f| f["amount"].as_f64()), Some(100.0), "clamped into the manifest's range");
        crate::dialogs::testing::cancel(&mut app, dialog).unwrap();

        for recorded in [json!({"params": {}}), json!({"id": 3}), json!({"id": ""})] {
            let e = open_smart_filter(&mut app, &recorded, json!({})).unwrap_err();
            assert!(e.contains("names no plug-in"), "{recorded}: {e}");
        }
    }

    fn reopen_and_edit(param: &str) {
        let _registry = registry_guard();
        const ID: &str = "test.ui.smartfilter.amount";
        let smart_object = |amount: f64| {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            install_amount_plugin(&mut app, ID, param);
            app.run("file.new", json!({"width": 16, "height": 16, "background": "#ffffff"})).unwrap();
            app.run("layer.new.layer", json!({})).unwrap();
            app.run("edit.fill", json!({"contents": "color", "color": "#2060c0"})).unwrap();
            let id = app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
            app.run("plugin.run", json!({"id": ID, "params": {param: amount}})).unwrap();
            (app, photocraft_doc::LayerId(id))
        };
        let filters = |app: &PhotocraftApp, id| match &app.session.active().unwrap().doc.layer(id).unwrap().content {
            photocraft_doc::LayerContent::Smart(sm) => sm.clone(),
            other => panic!("expected a smart object, got {other:?}"),
        };
        let render = |app: &PhotocraftApp| photocraft_compose::flatten(&app.session.active().unwrap().doc).px.clone();
        let (mut app, id) = smart_object(5.0);
        let (direct, _) = smart_object(87.0);
        let before = render(&app);
        let wanted = render(&direct);
        assert!(before != wanted, "the two amounts render differently");
        let ctx = app.ctx().clone();
        let reopen = |app: &mut PhotocraftApp| {
            let sm = filters(app, id);
            crate::smart_ui::open_editor(app, &ctx, id.0, &sm, 0);
            crate::dialogs::testing::show(app);
            let open = app.framework.dialogs.open_dialogs().pop().expect("the plug-in's dialog opened");
            assert_eq!(open.fields.as_ref().and_then(|f| f[param].as_f64()), Some(5.0), "the recorded value, not the default");
            app.framework.dialogs.set_json_field(&ctx, open.id, param, json!(87.0)).unwrap();
            open.id
        };

        let dialog = reopen(&mut app);
        crate::dialogs::testing::cancel(&mut app, dialog).unwrap();
        assert!(render(&app) == before, "Cancel keeps the filter as recorded");

        let dialog = reopen(&mut app);
        crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
        assert_eq!(filters(&app, id).smart_filters.len(), 1, "no filter was stacked");
        assert!(render(&app) == wanted, "the edited filter renders as the plug-in run with the new amount");
    }

    #[test]
    fn installed_plugins_appear_under_filter_plugins_and_run() {
        let _registry = registry_guard();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        let path = invert_wasm_path();
        app.run("plugin.install", json!({"path": path})).unwrap();
        let rows = crate::menus::menu_rows(&app);
        let pi: Vec<&Row> = rows.iter().filter(|r| r.path == ["Filter", "Plug-ins"]).collect();
        let at = |id: &str| pi.iter().position(|r| r.command.id == id);
        let me = pi.iter().find(|r| r.command.id == "plugin.filter.org.photocraft.example.invert").expect("plug-in listed");
        assert_eq!(me.label, "Invert (WebAssembly)");
        assert!(!me.enabled, "no document yet");
        assert!(at("plugin.filter.org.photocraft.example.invert") < at("plugin.install"), "plug-ins sit above Install Plug-in…");
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        assert!(crate::menus::is_enabled(&app, "plugin.filter.org.photocraft.example.invert"));
        let px = |app: &PhotocraftApp| app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(1, 1);
        let before = px(&app);
        crate::menus::invoke(&mut app, &ctx, "plugin.filter.org.photocraft.example.invert", json!({})).unwrap();
        assert!((px(&app)[0] - (1.0 - before[0])).abs() < 1e-6);
        assert!(crate::menus::invoke(&mut app, &ctx, "plugin.filter.not.installed", json!({})).is_err());
        // Install Plug-in… without params opens its dialog instead of failing.
        let r = crate::menus::invoke(&mut app, &ctx, "plugin.install", json!({})).unwrap();
        assert!(r.get("dialog").is_some());
    }

    /// Plug-in rows carry the untranslated English menu path like every other item, so they still
    /// land under Filter › Plug-ins when the UI language translates those menu names (#2540).
    #[test]
    fn plugin_menu_path_stays_untranslated_in_other_languages() {
        if !crate::i18n::needs_catalogs() {
            return;
        }
        let _registry = registry_guard();
        let ja = crate::i18n::Lang::from_code("ja").expect("registered language");
        let _lang = crate::i18n::language_scope(ja);
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let path = invert_wasm_path();
        app.run("plugin.install", json!({"path": path})).unwrap();
        let rows = crate::menus::menu_rows(&app);
        let me = crate::menus::row(&rows, "plugin.filter.org.photocraft.example.invert").expect("plug-in listed");
        assert_eq!(me.path, ["Filter", "Plug-ins"], "plug-in row sits where the menu renderer looks for it");
        let install = crate::menus::row(&rows, "plugin.install").expect("Install Plug-in… listed");
        assert_eq!(me.path, install.path, "same submenu as Install Plug-in…");
    }
}
