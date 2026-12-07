//! #19544: authored gradient fixtures and descriptive PhotoCraft History labels.
use super::*;

fn gradient() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":64,"height":40,"background":"white"})).unwrap();
    s.execute(CREATE, json!({"from":[6,12],"to":[50,28],"dither":false,"stops":[[0,"#224466"],[1,"#99b377"]]})).unwrap();
    s
}

fn roundtrip(s: &mut Session, command: &str, params: Value, label: &str) {
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    s.execute(command, params).unwrap();
    let after = s.active().unwrap().doc.clone();
    assert_ne!(before, after, "fixture makes an actual document edit");
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some(label));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc, before, "undo restores every stored gradient property");
    assert_eq!(s.active().unwrap().history.redo_label(), Some(label));
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc, after, "redo restores every stored gradient property");
}

#[test]
fn radial_and_both_reversal_directions_have_distinct_history_and_exact_restore() {
    let mut s = gradient();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Gradient Fill Layer"));
    roundtrip(&mut s, SET, json!({"style":"radial"}), "Change gradient fill style");
    roundtrip(&mut s, SET, json!({"reverse":true}), "Enable gradient fill reversal");
    roundtrip(&mut s, SET, json!({"reverse":false}), "Disable gradient fill reversal");
}

#[test]
fn all_style_only_transitions_have_style_history_and_exact_restore() {
    let styles = ["linear", "radial", "angle", "reflected", "diamond"];
    for from in styles {
        for to in styles {
            if from == to {
                continue;
            }
            let mut s = gradient();
            s.execute(SET, json!({"style":from})).unwrap();
            roundtrip(&mut s, SET, json!({"style":to}), "Change gradient fill style");
            // A style change with another actual property change still needs the generic label.
            roundtrip(&mut s, SET, json!({"style":from,"reverse":true}), "Edit Gradient Fill");
        }
    }
}

#[test]
fn stop_commands_name_color_and_opacity_with_exact_restore() {
    let mut s = gradient();
    roundtrip(&mut s, STOP, json!({"action":"color","index":0,"color":"#41a078"}), "Change gradient stop color");
    roundtrip(&mut s, STOP, json!({"kind":"opacity","action":"opacity","index":0,"opacity":35}), "Change gradient stop opacity");
}

#[test]
fn full_properties_stop_payload_ignores_unchanged_fields_and_implicit_defaults() {
    let mut s = gradient();
    roundtrip(&mut s, SET, json!({"stops":[[0,"#41a078"],[1,"#99b377"]],"transparency":[[0,100],[1,100]],"midpoints":[0.5]}), "Change gradient stop color");
    roundtrip(&mut s, SET, json!({"stops":[[0,"#41a078"],[1,"#99b377"]],"transparency":[[0,35],[1,100]],"midpoints":[0.5]}), "Change gradient stop opacity");
    roundtrip(
        &mut s,
        SET,
        json!({"reverse":true,"style":"linear","dither":false,"stops":[[0,"#41a078"],[1,"#99b377"]],"transparency":[[0,35],[1,100]],"midpoints":[0.5]}),
        "Enable gradient fill reversal",
    );
}

#[test]
fn named_preset_selection_uses_its_canonical_fill_history_path() {
    let mut s = gradient();
    let result = s
        .execute("gradient.presets.new", json!({"name":"Authored History Gradient","stops":[[0,"#853f5e"],[1,"#2d9eb1"]],"transparency":[[0,25],[1,90]]}))
        .unwrap();
    roundtrip(&mut s, "gradient.presets.select", json!({"preset":result["name"],"group":result["group"]}), "Apply gradient fill preset");
}

#[test]
fn multi_property_method_and_geometry_edits_keep_generic_history() {
    for params in [
        json!({"style":"radial","reverse":true}),
        json!({"method":"perceptual"}),
        json!({"midpoints":[0.3]}),
        json!({"from":[10,5],"to":[54,33]}),
        json!({"stops":[[0,"#853f5e"],[1,"#2d9eb1"]]}),
        json!({"stops":[[0,"#41a078"],[1,"#99b377"]],"transparency":[[0,35],[1,100]]}),
        json!({"transparency":[[0,35],[1,80]]}),
    ] {
        let mut s = gradient();
        roundtrip(&mut s, SET, params, "Edit Gradient Fill");
    }
    for params in [json!({"action":"move","index":0,"location":0.1}), json!({"action":"midpoint","index":0,"location":0.3})] {
        let mut s = gradient();
        roundtrip(&mut s, STOP, params, "Edit Gradient Fill");
    }
}

#[test]
fn kept_source_gradient_color_edit_keeps_method_and_complete_undo_state() {
    let mut s = gradient();
    s.execute(SET, json!({"method":"perceptual","smoothness":65})).unwrap();
    roundtrip(&mut s, STOP, json!({"action":"color","index":0,"color":"#41a078"}), "Change gradient stop color");
    let value = s.execute(GET, json!({})).unwrap();
    assert_eq!(value["method"], "perceptual");
    assert_eq!(value["smoothness"], 65.0);
}

#[test]
fn read_only_selection_and_unchanged_options_add_no_document_history() {
    let mut s = gradient();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    s.execute(GET, json!({})).unwrap();
    s.execute(SET, json!({"reverse":false,"style":"linear","dither":false})).unwrap();
    s.execute("gradient.presets.select", json!({"stops":[[0,"#853f5e"],[1,"#2d9eb1"]],"applyToLayer":false})).unwrap();
    assert_eq!(s.active().unwrap().doc, before);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}
