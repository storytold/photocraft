// #28617: what the Type tool's stored anti-aliasing method (`tool_options.type_aa`) is after a
// commit in a document whose colour mode has no type layers to keep. The reference application
// sets it to None once the text of an Indexed Color or Bitmap document has become painted,
// selected glyphs, and the next text in any document starts with it. Multichannel, a cancel with
// nothing typed and a refused commit leave it alone.

use super::{app, commit, open, text_layers};
use crate::state::Tool;
use crate::tools::type_tool::host::type_text;
use photocraft_doc::LayerId;
use serde_json::json;

#[test]
fn committing_in_indexed_color_or_bitmap_sets_the_method_to_none() {
    for mode in ["indexed", "bitmap"] {
        let mut app = app(mode);
        assert_eq!(app.ui.tool_options.type_aa, "sharp", "{mode}: the tool starts at Sharp");

        open(&mut app, (80.0, 120.0), (80.0, 120.0));
        type_text(&mut app, "Hi");
        assert!(app.ui.text_edit.is_some(), "{mode}: the session is open");
        assert_eq!(app.ui.tool_options.type_aa, "sharp", "{mode}: typing leaves the method alone");

        commit(&mut app);
        assert!(app.ui.text_edit.is_none(), "{mode}: the commit ends the session");
        assert_eq!(app.ui.tool_options.type_aa, "none", "{mode}: the commit sets the method to None");
        assert_eq!(text_layers(&app), 0, "{mode}: the text became glyphs, not a type layer");

        // The None stays in the tool: a new RGB document's text starts with it.
        app.run("file.new", json!({"width": 400, "height": 200, "background": "transparent"})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::Type;
        open(&mut app, (80.0, 120.0), (80.0, 120.0));
        type_text(&mut app, "Hi");
        assert_eq!(app.ui.tool_options.type_aa, "none", "{mode}: new RGB text starts with None");
        assert_eq!(text_layers(&app), 1, "{mode}: and it is an ordinary type layer");
    }
}

#[test]
fn a_multichannel_commit_leaves_the_method_alone() {
    let mut app = app("multichannel");
    open(&mut app, (80.0, 120.0), (80.0, 120.0));
    type_text(&mut app, "Hi");
    commit(&mut app);
    assert!(app.ui.text_edit.is_none(), "the commit ends the session");
    assert_eq!(app.ui.tool_options.type_aa, "sharp", "only Indexed Color and Bitmap change the method");
}

#[test]
fn opening_or_cancelling_before_anything_is_typed_leaves_the_method_alone() {
    for mode in ["indexed", "bitmap"] {
        let mut app = app(mode);
        assert_eq!(app.ui.tool_options.type_aa, "sharp", "{mode}: opening the document leaves the method alone");

        open(&mut app, (80.0, 120.0), (80.0, 120.0));
        assert!(app.ui.text_edit.is_some(), "{mode}: the session is open");
        super::super::cancel(&mut app);
        assert!(app.ui.text_edit.is_none(), "{mode}: the cancel ends the session");
        assert_eq!(app.ui.tool_options.type_aa, "sharp", "{mode}: cancelling leaves the method alone");
    }
}

#[test]
fn a_refused_commit_leaves_the_method_alone() {
    for (mode, switch_tool) in [("indexed", false), ("bitmap", false), ("indexed", true), ("bitmap", true)] {
        let mut app = app(mode);
        open(&mut app, (80.0, 120.0), (80.0, 120.0));
        type_text(&mut app, "Hi");
        let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
        // Take the document's other layer away: the commit's conversion would leave no layer at
        // all, which the engine refuses.
        let other = app.session.active().unwrap().doc.layers.iter().map(|l| l.id).find(|lid| *lid != id).unwrap();
        app.run("layer.delete", json!({"layer": other.0})).unwrap();

        commit(&mut app);
        assert!(app.ui.text_edit.is_some(), "{mode}: the refused commit keeps the editor open");
        assert_eq!(app.ui.tool_options.type_aa, "sharp", "{mode}: the refused commit leaves the method alone");

        // The session ending without the user's commit keeps the typed layer, still unconverted.
        if switch_tool {
            crate::tool_memory::select(&mut app, Tool::Move);
            commit(&mut app);
        } else {
            super::super::end_find_match(&mut app);
        }
        assert!(app.ui.text_edit.is_none(), "{mode}: the session ends");
        assert_eq!(text_layers(&app), 1, "{mode}: the typed layer is kept as a type layer");
        assert_eq!(app.ui.tool_options.type_aa, "sharp", "{mode}: and the method is still Sharp");
    }
}
