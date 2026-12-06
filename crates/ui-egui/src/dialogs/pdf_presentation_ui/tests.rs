//! PDF Presentation's dialog: OK needs at least one file in the Source Files list, and the
//! list keeps the rows in the order the user arranged them, which is the merge's page order.

use std::sync::Arc;

use craft::host::ScriptedFiles;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

fn pngs(tag: &str, names: &[&str]) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("photocraft-pdfpres-ui-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "#406080"})).unwrap();
    names
        .iter()
        .map(|n| {
            let p = dir.join(n).to_string_lossy().into_owned();
            s.execute("file.saveACopy", json!({"path": p})).unwrap();
            p
        })
        .collect()
}

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let files: Arc<dyn craft::host::Files> = Arc::new(ScriptedFiles::answering(vec![]));
    Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() })
    })
}

fn fields<'a>(h: &'a Harness<'_, Box<PhotocraftApp>>, id: DialogId) -> &'a DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields()
}

/// Puts `files` in the Files row and lets the dialog redraw.
fn source(h: &mut Harness<'_, Box<PhotocraftApp>>, id: DialogId, files: &[String]) {
    let ctx = h.ctx.clone();
    let value = json!({"files": files, "folder": "", "useFolder": false});
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "files", value).unwrap();
    h.run_steps(3);
}

fn disabled(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn ok_needs_at_least_one_file() {
    let paths = pngs("ok", &["a.png", "b.png"]);
    let mut h = harness();
    let id = open(h.state_mut());
    h.run_steps(3);
    source(&mut h, id, &[]);
    assert!(disabled(&h, "OK"), "OK disabled with an empty list");
    source(&mut h, id, &paths[..1]);
    assert!(!disabled(&h, "OK"), "one file merges: OK enabled");
    source(&mut h, id, &paths);
    assert!(!disabled(&h, "OK"), "OK enabled with two files");
}

#[test]
fn the_list_keeps_the_user_arranged_order() {
    let paths = pngs("order", &["a.png", "b.png", "c.png"]);
    let mut h = harness();
    let id = open(h.state_mut());
    h.run_steps(3);
    // Set the list in a non-alphabetical order: the rows are the merge's page order, so the
    // field must keep it exactly.
    let arranged: Vec<String> = [paths[2].clone(), paths[0].clone(), paths[1].clone()].into();
    source(&mut h, id, &arranged);
    let listed: Vec<String> = fields(&h, id)
        .list("files")
        .expect("the list is set")
        .iter()
        .filter_map(|v| if let FieldValue::Text(p) = v { Some(p.clone()) } else { None })
        .collect();
    assert_eq!(listed, arranged, "row order is page order");
}

/// Files dropped on the window while the dialog is open join the Source Files list, in the
/// drop's order, without duplicating what is already there.
#[test]
fn dropped_files_join_the_source_files_list() {
    let paths = pngs("drop", &["a.png", "b.png", "c.png"]);
    let mut h = harness();
    let id = open(h.state_mut());
    h.run_steps(3);
    // One file is already in the list (as Browse would add it); the drop repeats it and adds two more.
    source(&mut h, id, &paths[..1]);
    let os_file = |p: &str| {
        let mut f = craft::ui::runtime::drag::OsFile::default();
        f.name = p.to_owned();
        f.path = Some(p.into());
        f
    };
    let drop: Vec<craft::ui::runtime::drag::OsFile> = paths.iter().map(|p| os_file(p)).collect();
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    assert!(feed_dropped(app, &ctx, &drop), "the open dialog takes the drop");
    h.run_steps(3);
    let listed: Vec<String> = fields(&h, id)
        .list("files")
        .expect("the list is set")
        .iter()
        .filter_map(|v| if let FieldValue::Text(p) = v { Some(p.clone()) } else { None })
        .collect();
    assert_eq!(listed, paths, "the repeat did not duplicate; the new two appended in order");
}

/// With no PDF Presentation dialog open, a drop is not taken: it opens or places as before.
#[test]
fn without_the_dialog_a_drop_is_not_taken() {
    let mut h = harness();
    h.run_steps(3);
    let ctx = h.ctx.clone();
    let mut x = craft::ui::runtime::drag::OsFile::default();
    x.name = "x.png".into();
    x.path = Some("/tmp/x.png".into());
    let drop = vec![x];
    assert!(!feed_dropped(h.state_mut(), &ctx, &drop));
}
