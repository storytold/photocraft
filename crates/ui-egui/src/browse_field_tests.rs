//! #7942 / #7531: path fields of command dialogs get a Browse… button (Artboards to Files'
//! folder, Install Plug-in…'s .wasm file) that fills the field from the file service.
use crate::PhotocraftApp;
use craft::host::{PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::{Value, json};
use std::sync::Arc;

fn harness(files: Arc<ScriptedFiles>) -> Harness<'static, Box<PhotocraftApp>> {
    // The framework builds its host's file service from the services the app is made with.
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() });
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn field(h: &Harness<'_, Box<PhotocraftApp>>, dialog: DialogId, key: &str) -> Option<Value> {
    let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog)?;
    serde_json::to_value(form.fields()).ok()?.get(key).cloned()
}

fn open(h: &mut Harness<'_, Box<PhotocraftApp>>, command: &str) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    // PLAN: assumed `app.framework.dialogs: DialogHost` and `OpenDialog { id, .. }`
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    dialog
}

/// A folder row asks for a folder and a file row for a `.wasm` file; each answer fills its own row.
#[test]
fn browse_asks_the_file_service_and_fills_the_field() {
    let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec!["/tmp/exports".into()]), Picked::Paths(vec!["/tmp/blur.wasm".into()])]));
    let mut h = harness(files.clone());
    h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
    h.state_mut().sync_views();

    let folder = open(&mut h, "file.export.artboardsToFiles");
    assert!(field(&h, folder, "dir").is_some(), "the dialog has a Dir row");
    h.get_by_label("Browse…").click();
    h.run_steps(4);
    assert_eq!(field(&h, folder, "dir"), Some(json!("/tmp/exports")));
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, folder).unwrap();

    let plugin = open(&mut h, "plugin.install");
    h.get_by_label("Browse…").click();
    h.run_steps(4);
    assert_eq!(field(&h, plugin, "path"), Some(json!("/tmp/blur.wasm")));

    let asked = files.requests();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].kind, PickKind::Folder);
    assert_eq!(asked[1].kind, PickKind::Open);
    assert_eq!(asked[1].filters.iter().flat_map(|f| f.extensions.clone()).collect::<Vec<_>>(), ["wasm"]);
}

/// #27272: OK on a Displace smart filter keeps its embedded map without asking, so the dialog's Map
/// Path row offers Browse…, and the picked file replaces the map.
#[test]
fn browse_replaces_the_map_of_a_displace_smart_filter() {
    use crate::filter_dialog::displace_map_file;
    use crate::smart_filter_dialog::tests as smart_dialog;
    use photocraft_io::smart_map::displace_embedded_map;

    let dir = tempfile::tempdir().unwrap();
    let first = displace_map_file(&dir.path().join("first.png"), 16, "white");
    let second = displace_map_file(&dir.path().join("second.png"), 16, "black");
    let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec![second.clone().into()])]));
    let mut h = harness(files.clone());
    let (mut made, layer) = smart_dialog::app(8, "rgb");
    h.state_mut().session = std::mem::replace(&mut made.session, photocraft_engine::Session::new());
    h.state_mut().background_jobs = false;
    h.state_mut().sync_views();
    h.state_mut().run("filter.distort.displace", json!({"horizontal": 7, "vertical": -3, "mapPath": first})).unwrap();
    let sm = smart_dialog::smart(h.state(), layer).clone();
    let index = sm.smart_filters.len() - 1;
    let old = displace_embedded_map(&sm.smart_filters[index].params).expect("the first map is embedded");

    let ctx = h.ctx.clone();
    crate::smart_ui::open_editor(h.state_mut(), &ctx, layer.0, &sm, index);
    h.run_steps(4);
    let dialog = smart_dialog::newest(h.state());
    h.get_by_label("Browse…").click();
    h.run_steps(4);
    assert_eq!(field(&h, dialog, "mapPath"), Some(json!(second)));
    let asked = files.requests();
    assert_eq!((asked.len(), asked[0].kind, asked[0].filters.len()), (1, PickKind::Open, 0), "any file, as the picker after OK");
    smart_dialog::confirm(h.state_mut(), dialog);
    let params = &smart_dialog::smart(h.state(), layer).smart_filters[index].params;
    assert_eq!((params["horizontal"].as_f64(), params["vertical"].as_f64()), (Some(7.0), Some(-3.0)));
    assert_ne!(displace_embedded_map(params).expect("the picked map is embedded"), old);
    assert_eq!(files.requests().len(), 1, "OK didn't ask again");
}

/// A Displace smart filter linked to its map's file, as older documents have it: OK keeps the link, also after a cancelled
/// dialog in which the file was picked, and picking that file with Browse…, or when OK asks for one, embeds it (#27272).
#[test]
fn browse_embeds_the_file_a_displace_smart_filter_is_linked_to() {
    use crate::filter_dialog::displace_map_file;
    use crate::smart_filter_dialog::tests as smart_dialog;
    use photocraft_io::smart_map::displace_embedded_map;

    let dir = tempfile::tempdir().unwrap();
    let file = displace_map_file(&dir.path().join("map.png"), 16, "white");
    for asked_by_ok in [false, true] {
        let files = Arc::new(ScriptedFiles::answering(vec![Picked::Paths(vec![file.clone().into()]); 2]));
        let mut h = harness(files.clone());
        let (mut made, layer) = smart_dialog::app(8, "rgb");
        h.state_mut().session = std::mem::replace(&mut made.session, photocraft_engine::Session::new());
        h.state_mut().background_jobs = false;
        h.state_mut().sync_views();
        h.state_mut().run("filter.distort.displace", json!({"horizontal": 7, "vertical": -3, "mapPath": file})).unwrap();
        let index = smart_dialog::smart(h.state(), layer).smart_filters.len() - 1;
        h.state_mut()
            .session
            .edit("Linked map", |doc, _| {
                let Some(photocraft_doc::LayerContent::Smart(sm)) = doc.layer_mut(layer).map(|l| &mut l.content) else { panic!("a smart object") };
                sm.smart_filters[index].params = json!({"horizontal": 7, "vertical": -3, "mapPath": file});
                Ok(())
            })
            .unwrap();
        let ctx = h.ctx.clone();
        let open = |h: &mut Harness<'_, Box<PhotocraftApp>>| {
            let sm = smart_dialog::smart(h.state(), layer).clone();
            crate::smart_ui::open_editor(h.state_mut(), &ctx, layer.0, &sm, index);
            h.run_steps(4);
            smart_dialog::newest(h.state())
        };
        let embedded =
            |h: &Harness<'_, Box<PhotocraftApp>>| displace_embedded_map(&smart_dialog::smart(h.state(), layer).smart_filters[index].params).is_some();

        let dialog = open(&mut h);
        h.get_by_label("Browse…").click();
        h.run_steps(4);
        assert_eq!(files.requests().len(), 1);
        crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
        h.run_steps(4);
        let dialog = open(&mut h);
        smart_dialog::confirm(h.state_mut(), dialog);
        assert!(!embedded(&h), "no file was picked in this dialog");

        let dialog = open(&mut h);
        if asked_by_ok {
            smart_dialog::set(h.state_mut(), dialog, "mapPath", json!(""));
        } else {
            h.get_by_label("Browse…").click();
            h.run_steps(4);
        }
        smart_dialog::confirm(h.state_mut(), dialog);
        h.state_mut().poll_file_dialog();
        assert_eq!(files.requests().len(), 2);
        assert!(embedded(&h), "asked by OK {asked_by_ok}");
    }
}
