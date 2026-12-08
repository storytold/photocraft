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

#[test]
fn style_history_accepts_full_and_partial_unchanged_geometry_payloads() {
    let styles = ["linear", "radial", "angle", "reflected", "diamond"];
    for from in styles {
        for to in styles {
            if from == to {
                continue;
            }
            for keys in [&["angle", "scale", "offset"][..], &["angle"][..], &["scale"][..], &["offset"][..]] {
                let mut s = gradient();
                s.execute(SET, json!({"style":from})).unwrap();
                let old = s.execute(GET, json!({})).unwrap();
                let mut params = json!({"style":to});
                for key in keys {
                    params[*key] = old[*key].clone();
                }
                roundtrip(&mut s, SET, params, "Change gradient fill style");
            }
        }
    }
}

#[test]
fn style_history_does_not_hide_actual_geometry_changes() {
    for from in ["linear", "radial", "angle", "reflected", "diamond"] {
        let to = if from == "linear" { "radial" } else { "linear" };
        for key in ["angle", "scale", "offset"] {
            let mut s = gradient();
            s.execute(SET, json!({"style":from})).unwrap();
            let old = s.execute(GET, json!({})).unwrap();
            let mut params = json!({"style":to,"angle":old["angle"],"scale":old["scale"],"offset":old["offset"]});
            params[key] = match key {
                "angle" => json!(old[key].as_f64().unwrap() + 7.0),
                "scale" => json!(old[key].as_f64().unwrap() * 0.5),
                _ => json!([old[key][0].as_f64().unwrap() + 10.0, old[key][1]]),
            };
            roundtrip(&mut s, SET, params, "Edit Gradient Fill");
        }
    }
}

fn classic_history_gradient(mode: &str, record: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":64,"height":40,"mode":mode,"background":"white"})).unwrap();
    s.execute(CREATE, json!({"from":[0,20],"to":[64,20],"dither":false,"stops":[[0,"#000000"],[1,"#ffffff"]]})).unwrap();
    s.execute(SET, json!({"method":"classic"})).unwrap();
    if record {
        // RGB conversion can retain a formerly Lab Classic/0 record, even though its stops are now RGB.
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("Prepare retained Classic record", |doc, _| {
            let layer = doc.layer_mut(id).unwrap();
            let LayerContent::Fill(fill) = &mut layer.content else { panic!("gradient fixture") };
            let mut view = source_view(fill);
            let Fill::Gradient { stops, interpolation, .. } = &mut view else { panic!("gradient fixture") };
            *interpolation = Some(Box::new(GradientInterpolation::new("classic", 0.0, stops.clone())));
            *fill = view;
            Ok(())
        })
        .unwrap();
    }
    s
}

#[test]
fn explicit_classic_zero_record_does_not_add_a_history_property_change() {
    for (params, label) in [
        (json!({"stops":[[0,"#336699"],[1,"#ffffff"]]}), "Change gradient stop color"),
        (json!({"transparency":[[0,35],[1,100]]}), "Change gradient stop opacity"),
    ] {
        let mut s = classic_history_gradient("rgb", true);
        roundtrip(&mut s, SET, params, label);
        let id = s.active().unwrap().active_layer.unwrap();
        assert!(matches!(&s.active().unwrap().doc.layer(id).unwrap().content, LayerContent::Fill(Fill::Gradient { interpolation: None, .. })));
    }
    for extra in [json!({"method":"perceptual"}), json!({"smoothness":50})] {
        let mut s = classic_history_gradient("rgb", true);
        let mut params = json!({"stops":[[0,"#336699"],[1,"#ffffff"]]});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        roundtrip(&mut s, SET, params, "Edit Gradient Fill");
    }
}

#[test]
fn grayscale_properties_payloads_count_actual_stop_changes_in_editor_colors() {
    for (params, label) in [
        (json!({"stops":[[0,[0.25,0.25,0.25,1]],[1,[1,1,1,1]]]}), "Change gradient stop color"),
        (json!({"stops":[[0,[0,0,0,1]],[1,[1,1,1,1]]],"transparency":[[0,35],[1,100]]}), "Change gradient stop opacity"),
        (json!({"stops":[[0,[0.25,0.25,0.25,1]],[1,[0.75,0.75,0.75,1]]]}), "Edit Gradient Fill"),
        (json!({"stops":[[0,[0.25,0.25,0.25,1]],[1,[1,1,1,1]]],"transparency":[[0,35],[1,100]]}), "Edit Gradient Fill"),
    ] {
        let mut s = classic_history_gradient("grayscale", false);
        let id = s.active().unwrap().active_layer.unwrap();
        assert!(matches!(&s.active().unwrap().doc.layer(id).unwrap().content,
            LayerContent::Fill(Fill::Gradient { stops, interpolation: None, .. }) if stops.iter().all(|(_, color)| color.mode == ColorMode::Grayscale)));
        roundtrip(&mut s, SET, params, label);
    }
}

#[test]
fn resending_sampled_opacity_preserves_the_stop_and_color_history_label() {
    let mut s = classic_history_gradient("rgb", false);
    s.execute(SET, json!({"transparency":[[0,0],[1,100]]})).unwrap();
    let sampled = s.execute(STOP, json!({"action":"add","kind":"opacity","location":0.007})).unwrap()["transparency"].clone();
    let params = json!({"stops":[[0,"#336699"],[1,"#ffffff"]],"transparency":sampled});
    roundtrip(&mut s, SET, params, "Change gradient stop color");
    assert_eq!(s.execute(GET, json!({})).unwrap()["transparency"], sampled);

    let mut edited = sampled;
    edited[1][1] = json!(5);
    let params = json!({"stops":[[0,"#663399"],[1,"#ffffff"]],"transparency":edited});
    roundtrip(&mut s, SET, params, "Edit Gradient Fill");
}
