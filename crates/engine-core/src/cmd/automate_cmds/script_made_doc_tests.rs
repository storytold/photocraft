//! A document a script makes does not run the New Document bindings (#26532).

use serde_json::{Value, json};

/// A session whose New Document event rotates the new document.
fn session_rotating_new_documents() -> crate::Session {
    let mut s = crate::session();
    bind(&mut s, "newDocument");
    s
}

fn bind(s: &mut crate::Session, event: &str) {
    s.execute("file.scripts.scriptEventsManager", json!({"add": {"event": event, "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
}

fn size(s: &crate::Session) -> (u32, u32) {
    let d = s.active().unwrap().doc.size;
    (d.width, d.height)
}

#[test]
fn a_script_made_document_runs_no_new_document_binding() {
    let steps = json!([["file.new", {"width": 40, "height": 10}]]);
    let dir = std::env::temp_dir().join(format!("photocraft-script-made-doc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("new.json");
    std::fs::write(&file, steps.to_string()).unwrap();
    let nested = json!([["file.scripts.browse", {"steps": steps}]]);
    let forms: [Value; 4] = [json!({"path": file.to_str().unwrap()}), json!({"script": steps.to_string()}), json!({"steps": steps}), json!({"steps": nested})];
    for form in forms {
        let mut s = session_rotating_new_documents();
        let r = s.execute("file.scripts.browse", form.clone()).unwrap();
        assert_eq!(r["ok"], true, "{form}: {r}");
        assert_eq!(size(&s), (40, 10), "{form}");
        assert!(s.file_menu.event_log.is_empty(), "{form}");
        // The user's own New still runs it, also after a script.
        s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
        assert_eq!(size(&s), (10, 40), "{form}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_script_that_closes_a_document_still_runs_the_close_binding() {
    let mut s = crate::session();
    for width in [40, 20] {
        s.execute("file.new", json!({"width": width, "height": 10})).unwrap();
    }
    bind(&mut s, "closeDocument");
    s.execute("file.scripts.browse", json!({"steps": [["file.close", {}]]})).unwrap();
    assert_eq!(size(&s), (10, 40));
}
