//! Quitting, Close All and Close Others ask about unsaved Edit Contents documents before the
//! document that holds their smart object, so that Save still reaches it.

use super::*;
use photocraft_engine::smart_cmds::{contents_of, decode_source};
use std::cell::RefCell;
use std::rc::Rc;

/// Every document written, as it was when it was saved.
type Written = Rc<RefCell<Vec<photocraft_doc::Document>>>;

/// A design with its own file whose smart object holds another one, `depth` Edit Contents
/// documents open one inside the other, and only the innermost edited. The design is `dirty` too.
fn editing_contents(depth: usize, dirty: bool) -> (Box<PhotocraftApp>, Written) {
    let mut app = app_with_docs(1);
    for _ in 0..depth {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    let design = app.session.active_mut().unwrap();
    design.path = Some("/pics/design.psd".into());
    if !dirty {
        design.saved_revision = design.revision;
    }
    for _ in 0..depth {
        app.run("layer.smartObjects.editContents", json!({})).unwrap();
    }
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Edited in contents"})).unwrap();
    let written = Written::default();
    let w = written.clone();
    app.services.export = Some(Box::new(move |doc: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings| {
        w.borrow_mut().push(doc.clone());
        Ok((b"out".to_vec(), Vec::new()))
    }));
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| Ok(())));
    (app, written)
}

/// Whether the smart object of `doc`, or one inside it, holds the layer added in its contents.
fn holds_the_edit(doc: &photocraft_doc::Document) -> bool {
    doc.walk().iter().any(|(_, _, l)| {
        l.name == "Edited in contents" || contents_of(doc, l.id).is_ok_and(|(name, bytes)| holds_the_edit(&decode_source(&name, &bytes).unwrap()))
    })
}

#[test]
fn saving_everything_writes_the_design_with_its_edited_contents() {
    for command in [EXIT, "file.closeAll"] {
        for depth in [1, 2] {
            for dirty in [true, false] {
                let case = format!("{command}, {depth} deep, design unsaved: {dirty}");
                let (app, written) = editing_contents(depth, dirty);
                let mut h = prompt_for(app, command, craft::host::target::Os::Windows);
                // Every answer is Save; the question comes back for each document.
                for _ in 0..=depth {
                    assert!(question_open(&h), "{case}: asks about every document");
                    answer(&mut h, "save", false);
                }
                assert!(!h.state().file_dialog_open(), "{case}: the contents have a smart object to go to");
                assert!(h.state().discard.is_none(), "{case}");
                let written = written.borrow();
                assert_eq!(written.len(), 1, "{case}: the design is written once");
                assert!(holds_the_edit(&written[0]), "{case}: the file misses the edit made in the contents");
            }
        }
    }
}

#[test]
fn one_save_for_all_writes_the_design_with_its_edited_contents() {
    let (app, written) = editing_contents(1, true);
    let mut h = prompt_for(app, EXIT, craft::host::target::Os::Windows);
    answer(&mut h, "save", true);
    h.run_steps(3);
    assert!(h.state().allow_close, "nothing is left to ask about");
    assert!(written.borrow().last().is_some_and(holds_the_edit));
}

/// Don't Save on the contents leaves the design as it is, and it is still asked about.
#[test]
fn contents_not_saved_leave_the_design_to_its_own_answer() {
    let (app, written) = editing_contents(1, true);
    let design = doc_id(&app, 0);
    let mut h = prompt_for(app, "file.closeAll", craft::host::target::Os::Windows);
    answer(&mut h, "dontSave", false);
    assert!(asks_about(&h, design));
    answer(&mut h, "save", false);
    assert!(h.state().session.documents().is_empty());
    assert!(written.borrow().last().is_some_and(|doc| !holds_the_edit(doc)));
}

/// Close Others never asks about the contents document it keeps.
#[test]
fn close_others_on_the_contents_asks_only_about_the_design() {
    let (app, _) = editing_contents(1, true);
    let (design, contents) = (doc_id(&app, 0), doc_id(&app, 1));
    let mut h = prompt_for_params(app, "file.closeOthers", &json!({"document": 1}), craft::host::target::Os::Windows);
    assert!(asks_about(&h, design));
    answer(&mut h, "dontSave", false);
    assert!(h.state().discard.is_none());
    assert_eq!(h.state().session.documents().iter().map(|d| d.doc.id).collect::<Vec<_>>(), [contents]);
}
