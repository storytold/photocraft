use super::*;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    s
}

fn text_layer(s: &Session, id: u64) -> TextLayer {
    match &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("{}", other.kind_name()),
    }
}

#[test]
fn named_face_metadata_replaces_old_postscript_identity() {
    let mut style = CharStyle { font_family: "Inter".into(), postscript_name: Some("Inter-Regular".into()), ..Default::default() };
    apply_char_props(&mut style, &json!({"fontStyle": "SemiBold"}));
    assert_eq!(style.weight, 600);
    assert_eq!(style.postscript_name.as_deref(), Some("Inter-SemiBold"));
    apply_char_props(&mut style, &json!({"weight": 400}));
    // #3556: a style change re-resolves to the installed face instead of leaving it nameless.
    assert_eq!(style.postscript_name.as_deref(), Some("Inter-Regular"));
    assert!(style.font_style.is_empty());
    apply_char_props(&mut style, &json!({"fontStyle": "unknown-style"}));
    assert_eq!(style.postscript_name.as_deref(), Some("Inter-Regular"));
    apply_char_props(&mut style, &json!({"fontStyle": "Regular", "postscriptName": "ExplicitFace"}));
    assert_eq!(style.postscript_name.as_deref(), Some("ExplicitFace"));
}

#[test]
fn a_family_choice_discards_stale_labels_and_preserves_compatible_styles() {
    let mut style = CharStyle { font_family: "Old Family".into(), font_style: "Outline".into(), weight: 400, italic: false, ..Default::default() };
    apply_char_props(&mut style, &json!({"weight": 400, "italic": false}));
    assert_eq!(style.font_style, "Outline");
    assert!(style.postscript_name.is_none());

    apply_char_props(&mut style, &json!({"font": "Inter"}));
    assert_eq!(style.font_family, "Inter");
    assert!(style.font_style.is_empty());
    assert_eq!(style.postscript_name.as_deref(), Some("Inter-Regular"));

    apply_char_props(&mut style, &json!({"family": "Inter", "fontStyle": "SemiBold"}));
    assert_eq!(style.font_style, "SemiBold");
    assert_eq!(style.postscript_name.as_deref(), Some("Inter-SemiBold"));

    apply_char_props(&mut style, &json!({"family": "Inter"}));
    assert_eq!(style.font_style, "SemiBold", "the new family's chosen face has the same label");
    assert_eq!(style.postscript_name.as_deref(), Some("Inter-SemiBold"));

    apply_char_props(&mut style, &json!({"fontStyle": "Bold Italic"}));
    apply_char_props(&mut style, &json!({"font": "Uninstalled Font for Family Change"}));
    assert_eq!((style.weight, style.italic), (700, true));
    assert_eq!(style.font_style, "Bold Italic", "keep the requested weight and slant label without an exact face");
    assert!(style.postscript_name.is_none());
}

#[test]
fn the_default_family_face_keeps_its_subfamily_without_a_postscript_name() {
    let mut style = CharStyle { font_family: "New Family".into(), font_style: "Old Outline".into(), weight: 400, ..Default::default() };
    let face = photocraft_text::fonts::FaceInfo {
        family: "New Family".into(),
        style: "Regular".into(),
        postscript_name: None,
        weight: 400.0,
        italic: false,
        axes: Vec::new(),
        variation_prefix: None,
        font_axes: Vec::new(),
        instances: Vec::new(),
        instance_postscript_names: Vec::new(),
    };

    keep_family_face(&mut style, Some(face));

    assert_eq!(style.font_style, "Regular");
    assert!(style.postscript_name.is_none());
}

/// #3556: a font named by family stores the installed face's PostScript name, so PSD export
/// names a real font instead of inventing "<Family>-Regular" that Photoshop calls missing.
#[test]
fn a_family_font_gets_the_installed_postscript_name() {
    let mut style = CharStyle { font_family: "Inter".into(), ..Default::default() };
    apply_char_props(&mut style, &json!({"font": "Inter"}));
    assert_eq!(style.font_family, "Inter");
    assert_eq!(style.postscript_name.as_deref(), Some("Inter-Regular"), "resolved from the font database");
    // A weight picks that face's name.
    apply_char_props(&mut style, &json!({"font": "Inter", "weight": 600}));
    assert_eq!(style.postscript_name.as_deref(), Some("Inter-SemiBold"));
    // A weight no face has (a variable font's axis, or between two faces) names no face, so
    // layout still matches the requested weight instead of a nearby face's.
    apply_char_props(&mut style, &json!({"weight": 650}));
    assert!(style.postscript_name.is_none(), "{:?}", style.postscript_name);
    // A family PhotoCraft does not have keeps no name; the export falls back as before.
    let mut absent = CharStyle { font_family: "No Such Family 123".into(), ..Default::default() };
    apply_char_props(&mut absent, &json!({"font": "No Such Family 123"}));
    assert!(absent.postscript_name.is_none());
}

/// Picking a style or weight resets the weight axis to it; other axes keep their values (#2985).
#[test]
fn a_style_or_weight_resets_the_weight_axis() {
    let mut style = CharStyle::default();
    apply_char_props(&mut style, &json!({"variations": {"wght": 650, "wdth": 80}}));
    apply_char_props(&mut style, &json!({"fontStyle": "Bold"}));
    let axes = |s: &CharStyle| s.variations.iter().map(|v| (v.axis.clone(), v.value)).collect::<Vec<_>>();
    assert_eq!(axes(&style), [("wdth".to_string(), 80.0)]);
    apply_char_props(&mut style, &json!({"variations": {"wght": 650}}));
    apply_char_props(&mut style, &json!({"weight": 300}));
    assert_eq!(axes(&style), [("wdth".to_string(), 80.0)]);
    apply_char_props(&mut style, &json!({"fontStyle": "Light", "variations": {"wght": 350}}));
    assert_eq!(axes(&style), [("wdth".to_string(), 80.0), ("wght".to_string(), 350.0)], "same-call values apply after the style");
}

#[test]
fn absurd_type_size_and_tracking_are_rejected_as_bad_params() {
    let mut s = session();
    assert!(matches!(
        s.execute("type.create", json!({"text": "abc", "size": 1e30})),
        Err(EngineError::BadParams { cmd, .. }) if cmd == "type.create"
    ));

    let id = s.execute("type.create", json!({"text": "abc", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let before = text_layer(&s, id);
    for params in [json!({"layer": id, "tracking": 1e30}), json!({"layer": id, "runs": [{"start": 0, "end": 3, "tracking": 1e30}]})] {
        assert!(matches!(
            s.execute("type.edit", params),
            Err(EngineError::BadParams { cmd, .. }) if cmd == "type.edit"
        ));
        assert_eq!(text_layer(&s, id).runs, before.runs);
    }
    assert!(matches!(
        s.execute("type.setStyle", json!({"layer": id, "tracking": 1e30})),
        Err(EngineError::BadParams { cmd, .. }) if cmd == "type.setStyle"
    ));
    assert_eq!(text_layer(&s, id).runs, before.runs);
}

#[test]
fn set_style_accepts_hundredth_of_a_point_sizes() {
    let mut s = session();
    let id = s.execute("type.create", json!({"text": "abc", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    for size in [json!(0.01), json!(0.01_f32)] {
        s.execute("type.setStyle", json!({"layer": id, "size": size})).unwrap();
        assert_eq!(text_layer(&s, id).char_runs()[0].style.size_pt, 0.01);
    }
    let before = s.active().unwrap().history.entries().len();
    assert!(matches!(
        s.execute("type.setStyle", json!({"layer": id, "size": 0.009})),
        Err(EngineError::BadParams { cmd, .. }) if cmd == "type.setStyle"
    ));
    assert_eq!(s.active().unwrap().history.entries().len(), before);
}

/// A font that arrives after the layer was drawn (served fonts on the web) re-renders it with
/// no history step, and a clean document stays clean.
#[test]
fn refreshing_type_layers_takes_no_history_step() {
    let mut s = session();
    let id = LayerId(s.execute("type.create", json!({"text": "Hello", "size": 24})).unwrap()["layer"].as_u64().unwrap());
    let doc_id = s.active().unwrap().doc.id;
    // Stale pixels, and a document saved in this state.
    {
        let st = s.active_mut().unwrap();
        let Some(Layer { content: LayerContent::Text(t), .. }) = Arc::make_mut(st.doc_mut()).layer_mut(id) else { panic!("not a type layer") };
        t.cache = None;
        st.saved_revision = st.revision;
    }
    let rev = s.active().unwrap().revision;
    let layers = [(doc_id, id), (doc_id, LayerId(u64::MAX)), (photocraft_doc::DocId(u64::MAX), id)];
    let layers: Vec<_> = layers.iter().map(|&(doc, layer)| crate::TypeLayerRef { doc, layer, first_snapshot: false }).collect();
    assert!(s.refresh_type_layers(&layers).is_empty());
    assert!(text_layer(&s, id.0).cache.is_some());
    let st = s.active().unwrap();
    assert!(st.revision > rev);
    assert_eq!(st.saved_revision, st.revision, "still clean");
    // The only history step is still the creation.
    assert!(s.undo());
    assert!(s.active().unwrap().doc.layer(id).is_none());
}

/// The first History snapshot is the document as opened, taken before a served font arrived:
/// the refresh re-renders its type layers too, so returning to it keeps the real font (#6087).
#[test]
fn refreshing_type_layers_refreshes_the_first_snapshot() {
    use crate::TypeLayerRef;
    let mut s = session();
    let id = LayerId(s.execute("type.create", json!({"text": "Hello", "size": 24})).unwrap()["layer"].as_u64().unwrap());
    let mut stale = (*s.active().unwrap().doc).clone();
    let Some(Layer { content: LayerContent::Text(t), .. }) = stale.layer_mut(id) else { panic!("not a type layer") };
    t.cache = None;
    let snap_cache = |s: &Session| match &s.active().unwrap().snapshots()[0].doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.cache.is_some(),
        other => panic!("{}", other.kind_name()),
    };
    let open = |doc, layer| TypeLayerRef { doc, layer, first_snapshot: false };
    let first = |doc, layer| TypeLayerRef { doc, layer, first_snapshot: true };
    // Opened with the fallback font: the first snapshot is the open document itself.
    s.add_document(stale.clone(), None);
    let doc_id = s.active().unwrap().doc.id;
    assert!(!snap_cache(&s));
    assert!(s.refresh_type_layers(&[open(doc_id, id)]).is_empty());
    assert!(text_layer(&s, id.0).cache.is_some());
    assert!(snap_cache(&s), "the first snapshot is refreshed with the document");
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&st.snapshots()[0].doc, &st.doc), "and still shares it");
    // Edited since it opened: the snapshot is refreshed on its own, the edit stays.
    s.add_document(stale.clone(), None);
    let doc_id = s.active().unwrap().doc.id;
    s.execute("layer.new.layer", json!({})).unwrap();
    let layers = s.active().unwrap().doc.layers.len();
    assert!(s.refresh_type_layers(&[open(doc_id, id), first(doc_id, id), first(doc_id, LayerId(9999))]).is_empty());
    assert!(snap_cache(&s));
    assert!(text_layer(&s, id.0).cache.is_some());
    let st = s.active().unwrap();
    assert_eq!(st.doc.layers.len(), layers);
    assert_eq!(st.snapshots()[0].doc.layers.len(), layers - 1, "the snapshot keeps the document as opened");
    // Each version is refreshed only for the layers picked in it: one picked in the open
    // document (e.g. a PSD layer edited since, while the snapshot keeps the file's pixels)
    // leaves the snapshot alone, and the other way round.
    s.add_document(stale.clone(), None);
    let doc_id = s.active().unwrap().doc.id;
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.refresh_type_layers(&[open(doc_id, id)]).is_empty());
    assert!(text_layer(&s, id.0).cache.is_some());
    assert!(!snap_cache(&s), "the snapshot was not picked");
    s.add_document(stale.clone(), None);
    let doc_id = s.active().unwrap().doc.id;
    s.execute("layer.new.layer", json!({})).unwrap();
    let rev = s.active().unwrap().revision;
    assert!(s.refresh_type_layers(&[first(doc_id, id)]).is_empty());
    assert!(snap_cache(&s));
    assert!(text_layer(&s, id.0).cache.is_none(), "the open layer was not picked");
    assert_eq!(s.active().unwrap().revision, rev, "and the open document did not change");
    // The layer is gone from the open document: the snapshot still gets the real font.
    s.add_document(stale, None);
    let doc_id = s.active().unwrap().doc.id;
    s.execute("layer.delete", json!({"layer": id.0})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).is_none());
    assert!(s.refresh_type_layers(&[first(doc_id, id)]).is_empty());
    assert!(snap_cache(&s), "a layer deleted since it opened is refreshed in the snapshot");
}

/// A layer picked in the first snapshot while the document had moved on is refreshed in the open
/// document too when, by the time of the refresh (a busy document's retry), Undo has taken it back
/// to the snapshot: the two share one document, which must not keep the fallback font.
#[test]
fn a_layer_picked_in_the_first_snapshot_refreshes_the_open_document_it_is_again() {
    let mut s = session();
    let id = LayerId(s.execute("type.create", json!({"text": "Hello", "size": 24})).unwrap()["layer"].as_u64().unwrap());
    let mut stale = (*s.active().unwrap().doc).clone();
    let Some(Layer { content: LayerContent::Text(t), .. }) = stale.layer_mut(id) else { panic!("not a type layer") };
    t.cache = None;
    s.add_document(stale, None);
    let doc_id = s.active().unwrap().doc.id;
    // Picked while the layer was deleted from the open document: only in the snapshot.
    s.execute("layer.delete", json!({"layer": id.0})).unwrap();
    let picked = [crate::TypeLayerRef { doc: doc_id, layer: id, first_snapshot: true }];
    assert!(s.undo());
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&st.snapshots()[0].doc, &st.doc), "Undo is back at the snapshot itself");
    let rev = st.revision;
    assert!(s.refresh_type_layers(&picked).is_empty());
    assert!(text_layer(&s, id.0).cache.is_some(), "the open document has the real font");
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&st.snapshots()[0].doc, &st.doc), "and still shares it with the snapshot");
    assert!(st.revision > rev);
}

#[test]
fn create_renders_and_is_undoable() {
    let mut s = session();
    let r = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hello", "size": 24, "color": "#ff0000"})).unwrap();
    let id = r["layer"].as_u64().unwrap();
    assert_eq!(r["boundsLTRB"], r["bounds"]);
    let b = r["bounds"].as_array().unwrap();
    assert!(b[0].as_i64().unwrap() >= 9 && b[3].as_i64().unwrap() <= 56, "{b:?}");
    let t = text_layer(&s, id);
    assert_eq!(t.text, "Hello");
    assert_eq!(t.runs[0].style.size_pt, 24.0);
    assert!(t.cache.is_some() && t.psd_raw.is_some());
    let l = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
    assert_eq!(l.name, "Hello");
    // Red pixels exist.
    let c = t.cache.as_ref().unwrap();
    let r = c.content_bounds();
    assert!(c.read_region(r).as_chunks::<4>().0.iter().any(|p| p[3] > 0.9 && p[0] > 0.9 && p[1] < 0.1));
    // The TySh we generated parses back to the same model.
    let back = photocraft_text::psd::text_layer_from_tysh(t.psd_raw.as_ref().unwrap(), 72.0).unwrap();
    assert_eq!(back.text, "Hello");
    let strip = |mut r: Vec<TextRun>| {
        for x in &mut r {
            x.style.postscript_name = None;
        }
        r
    };
    assert_eq!(strip(back.char_runs()), strip(t.char_runs()));
    assert_eq!(back.char_runs()[0].style.postscript_name.as_deref(), Some("Inter-Regular"));
    assert!(s.undo());
    assert!(s.active().unwrap().doc.layer(LayerId(id)).is_none());
}

fn layer_name_of(s: &Session, id: u64) -> String {
    s.active().unwrap().doc.layer(LayerId(id)).unwrap().name.clone()
}

#[test]
fn auto_name_follows_the_text() {
    // The Type tool's flow (#483): a placeholder, selected, then replaced by typing.
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Lorem Ipsum", "coalesce": "k"})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(layer_name_of(&s, id), "Lorem Ipsum");
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 11, "text": "H"}, "coalesce": "k"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 1, "end": 1, "text": "eading\nsecond line"}, "coalesce": "k"})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Heading second line", "every line, a space at the break (#32910)");
    // Emptied, the name is the default one and keeps following.
    s.execute("type.edit", json!({"layer": id, "text": ""})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Type Layer");
    s.execute("type.edit", json!({"layer": id, "text": "Title"})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Title");
    assert!(s.undo());
    assert_eq!(layer_name_of(&s, id), "Type Layer");
}

/// #9023: a duplicated type layer ("Title copy") is named after its new text once that is
/// edited, as the original would be; a renamed copy keeps its name.
#[test]
fn a_duplicated_type_layer_follows_its_new_text() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Title"})).unwrap()["layer"].as_u64().unwrap();
    let mut copies = Vec::new();
    for expected in ["Title copy", "Title copy 2"] {
        s.execute("layer.select", json!({"layer": id})).unwrap();
        s.execute("layer.duplicate", json!({})).unwrap();
        let copy = s.active().unwrap().active_layer.unwrap().0;
        assert_ne!(copy, id);
        assert_eq!(layer_name_of(&s, copy), expected);
        copies.push(copy);
    }
    s.execute("type.edit", json!({"layer": copies[0], "text": "Subtitle"})).unwrap();
    assert_eq!(layer_name_of(&s, copies[0]), "Subtitle", "the copy follows its new text");
    s.execute("type.edit", json!({"layer": copies[1], "text": "Caption"})).unwrap();
    assert_eq!(layer_name_of(&s, copies[1]), "Caption");
    assert_eq!(layer_name_of(&s, id), "Title", "the original keeps its own");
    // A layer whose text ends in " copy": its duplicate is "Draft copy 2", not "Draft copy copy".
    let draft = s.execute("type.create", json!({"x": 0, "y": 80, "text": "Draft copy"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": draft})).unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    let draft_copy = s.active().unwrap().active_layer.unwrap().0;
    assert_eq!(layer_name_of(&s, draft_copy), "Draft copy 2");
    s.execute("type.edit", json!({"layer": draft_copy, "text": "Final"})).unwrap();
    assert_eq!(layer_name_of(&s, draft_copy), "Final");
    // Names that only look like copies, or a copy renamed by hand, are kept.
    for name in ["Title copy two", "Title copy 2b", "Title copyedit", "Title  copy", "My Title copy", "Title copy -1", "Title copy ", "Tit"] {
        s.execute("type.edit", json!({"layer": id, "name": name})).unwrap();
        s.execute("type.edit", json!({"layer": id, "text": "Title"})).unwrap();
        assert_eq!(layer_name_of(&s, id), name, "{name}");
    }
}

/// #9023: a copy-shaped name given in the Layers panel (`layer.setProps`) or by `type.create`'s
/// `name` is the user's, so editing the text keeps it.
#[test]
fn a_copy_shaped_name_given_in_the_layers_panel_or_at_creation_is_kept() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Title"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": id, "name": "Title copy 2"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "text": "Other"})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Title copy 2", "renamed in the Layers panel");
    let named = s.execute("type.create", json!({"x": 0, "y": 80, "text": "Head", "name": "Head copy"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.edit", json!({"layer": named, "text": "Body"})).unwrap();
    assert_eq!(layer_name_of(&s, named), "Head copy", "named at creation");
}

/// #9023: a copy-shaped name typed for a duplicate into a new document is the user's too.
#[test]
fn a_copy_shaped_name_given_when_duplicating_into_a_new_document_is_kept() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Title"})).unwrap()["layer"].as_u64().unwrap();
    let copy = s.execute("layer.duplicate", json!({"layer": id, "document": "new", "name": "Title copy 2"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.edit", json!({"layer": copy, "text": "Other"})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Title copy 2");
}

/// #9023: only a change of its text renames a copy. Size, style and layout edits keep "Title
/// copy" (they used to rename it "Title"); editing its text still renames it after the text.
#[test]
fn a_duplicated_type_layer_keeps_its_name_until_its_text_changes() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Title"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": id})).unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    let copy = s.active().unwrap().active_layer.unwrap().0;
    assert_eq!(layer_name_of(&s, copy), "Title copy");
    s.execute("type.increaseSize", json!({"layer": copy})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Title copy", "Change Type Size");
    s.execute("type.edit", json!({"layer": copy, "color": "#ff0000", "tracking": 50})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Title copy", "a style-only type.edit");
    s.execute("type.edit", json!({"layer": copy, "kerning": "optical"})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Title copy", "kerning");
    s.execute("type.edit", json!({"layer": copy, "text": "Title"})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Title copy", "the same text again");
    s.execute("type.convertToParagraphText", json!({"layer": copy})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Title copy", "Convert to Paragraph Text");
    s.execute("type.convertToPointText", json!({"layer": copy})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Title copy", "Convert to Point Text");
    s.execute("type.edit", json!({"layer": copy, "text": "Subtitle"})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Subtitle", "a text change still renames it");
    // A layer named exactly after its text behaves as before.
    s.execute("type.increaseSize", json!({"layer": id})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Title");
    s.execute("type.edit", json!({"layer": id, "text": "Heading"})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Heading");
}

/// #9023 review: a copy-shaped name the user typed ("Title copy 2" on a layer whose text is
/// "Title") is kept when the text changes, however it was typed; one Duplicate Layer made, also
/// through its dialog's offered name, still follows the text, and so does one restored by undo.
#[test]
fn a_typed_copy_shaped_name_is_kept() {
    let mut s = session();
    let typed = |s: &mut Session, how: &str, id: u64, name: &str| match how {
        "rename" => s.execute("layer.renameLayer", json!({"layer": id, "name": name})).map(|_| id),
        "type.edit" => s.execute("type.edit", json!({"layer": id, "name": name})).map(|_| id),
        _ => {
            s.execute("layer.select", json!({"layer": id})).unwrap();
            s.execute("layer.duplicate", json!({"name": name})).map(|v| v["layer"].as_u64().unwrap())
        }
    };
    for how in ["rename", "type.edit", "dialog"] {
        // The dialog offers "Title copy" itself (checked below).
        for name in ["Title copy", "Title copy 2", "Title copy 17"].into_iter().filter(|n| how != "dialog" || *n != "Title copy") {
            let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Title"})).unwrap()["layer"].as_u64().unwrap();
            let named = typed(&mut s, how, id, name).unwrap();
            assert_eq!(layer_name_of(&s, named), name, "{how} {name}");
            s.execute("type.edit", json!({"layer": named, "text": "Subtitle"})).unwrap();
            assert_eq!(layer_name_of(&s, named), name, "{how}: a typed {name:?} is kept");
            s.execute("layer.delete", json!({"layer": named})).unwrap();
        }
    }
    // The dialog's own offer ("Title copy") is Duplicate Layer's name, not a typed one.
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Title"})).unwrap()["layer"].as_u64().unwrap();
    let copy = typed(&mut s, "dialog", id, "Title copy").unwrap();
    s.execute("type.edit", json!({"layer": copy, "text": "Caption"})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Caption");
    // Undoing a rename brings back the generated name, which follows the text again.
    let copy = typed(&mut s, "dialog", id, "Title copy").unwrap();
    s.execute("layer.renameLayer", json!({"layer": copy, "name": "Title copy 9"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Title copy");
    s.execute("type.edit", json!({"layer": copy, "text": "Footer"})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Footer");
}

#[test]
fn size_keys_step_each_run_and_respect_layer_scale() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Hello world", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.setStyle", json!({"layer": id, "range": [6, 11], "size": 20})).unwrap();
    s.execute("type.increaseSize", json!({})).unwrap();
    let sizes = |s: &Session| text_layer(s, id).char_runs().iter().map(|r| r.style.size_pt).collect::<Vec<_>>();
    assert_eq!(sizes(&s), vec![13.0, 21.0], "every run grows by 1 pt");
    s.execute("type.decreaseSizeMore", json!({"range": [0, 5]})).unwrap();
    assert_eq!(sizes(&s)[0], 8.0, "only the range, by 5 pt");
    for _ in 0..7 {
        s.execute("type.decreaseSize", json!({"range": [0, 5]})).unwrap();
    }
    assert_eq!(sizes(&s)[0], SIZE_KEY_MIN_PT, "the keys stop at their smallest size");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(sizes(&s)[0], 2.0, "one undo step per press");

    let scaled = s.execute("type.create", json!({"x": 0, "y": 80, "text": "Big", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.edit", json!({"layer": scaled, "transform": [2.0, 0.0, 0.0, 2.0, 0.0, 80.0]})).unwrap();
    s.execute("type.increaseSize", json!({"layer": scaled})).unwrap();
    assert_eq!(text_layer(&s, scaled).char_runs()[0].style.size_pt, 12.5, "a 200% layer shows 24 pt and steps to 25 pt");
}

#[test]
fn size_keys_need_a_type_layer() {
    let mut s = session();
    assert!(s.execute("type.increaseSize", json!({})).is_err());
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Hi", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.increaseSize", json!({"by": "big"})).unwrap();
    s.execute("type.increaseSize", json!({"by": -3})).unwrap();
    s.execute("type.decreaseSize", json!({"by": 1e30, "range": [9, 0]})).unwrap();
    assert_eq!(text_layer(&s, id).char_runs()[0].style.size_pt, TYPE_SIZE_MIN_PT as f32, "bad steps fall back or clamp, never panic");
    assert_eq!(crate::commands::find("type.increaseSize").and_then(|c| c.shortcut), Some("Cmd+Shift+."));
    assert_eq!(crate::commands::find("type.decreaseSize").and_then(|c| c.shortcut), Some("Cmd+Shift+,"));
}

#[test]
fn a_type_size_down_to_001_pt_is_accepted_and_below_it_refused() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Tiny", "size": 0.01})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(text_layer(&s, id).char_runs()[0].style.size_pt, 0.01, "a new type layer takes the 0.01 pt minimum");
    s.execute("type.setStyle", json!({"layer": id, "size": 0.05})).unwrap();
    assert_eq!(text_layer(&s, id).char_runs()[0].style.size_pt, 0.05, "type.setStyle keeps a hundredth of a point");
    s.execute("type.setStyle", json!({"layer": id, "size": f64::from(0.01f32)})).unwrap();
    assert_eq!(text_layer(&s, id).char_runs()[0].style.size_pt, 0.01, "a 0.01 that arrives widened from f32 is the minimum, not below it");
    let e = s.execute("type.setStyle", json!({"layer": id, "size": 0.009})).unwrap_err();
    assert!(e.to_string().contains("size must be between 0.01 and 1296 pt"), "{e}: just below the minimum stays a parameter error");
}

#[test]
fn auto_name_skips_leading_blank_lines() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "\n  \nHello\nworld"})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(layer_name_of(&s, id), "Hello world", "the blank lines add nothing");
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 0, "text": "\n"}})).unwrap();
    s.execute("type.edit", json!({"layer": id, "text": "\n\nGoodbye"})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Goodbye");
}

/// #12047: the name comes from every line of the text, with a space where a line breaks (#32910), and is
/// cut at 63 characters, counted as characters so a multi-byte line is not cut in half.
#[test]
fn a_layer_name_takes_every_line_and_cuts_at_63_characters() {
    assert_eq!(layer_name("Hello\nB CA"), "Hello B CA");
    assert_eq!(layer_name("  Hello  \n\n B CA  "), "Hello B CA", "spaces are trimmed, a blank line adds nothing");
    assert_eq!(layer_name("\n\n"), "Type Layer");
    // 80 characters of two-byte text: the cut is after the 63rd character, not the 63rd byte.
    let text = format!("{}\n{}", "é".repeat(40), "ü".repeat(40));
    let name = layer_name(&text);
    assert_eq!(name.chars().count(), 63, "63 characters, not 63 bytes ({} bytes)", name.len());
    assert_eq!(name, format!("{} {}", "é".repeat(40), "ü".repeat(22)));
    assert_eq!(layer_name("a".repeat(200).as_str()), "a".repeat(63));
}

/// #12047, #32910: a layer named by an earlier rule (first non-empty line, cut at 40 characters, or all
/// lines without a separator) came from its text too, so it keeps following the text after the rule changed.
#[test]
fn a_name_the_previous_rule_gave_still_follows_the_text() {
    let mut s = session();
    let multi = s.execute("type.create", json!({"x": 0, "y": 0, "text": "Hello\nworld"})).unwrap()["layer"].as_u64().unwrap();
    let long_text = "x".repeat(50);
    let long = s.execute("type.create", json!({"x": 0, "y": 40, "text": long_text})).unwrap()["layer"].as_u64().unwrap();
    let joined = s.execute("type.create", json!({"x": 0, "y": 60, "text": "Hello\nworld"})).unwrap()["layer"].as_u64().unwrap();
    // As a document saved before the rule changed has them.
    s.execute("layer.renameLayer", json!({"layer": joined, "name": "Helloworld"})).unwrap();
    s.execute("layer.renameLayer", json!({"layer": multi, "name": "Hello"})).unwrap();
    s.execute("layer.renameLayer", json!({"layer": long, "name": "x".repeat(40)})).unwrap();
    // A reopened document has no record of typed names: only the names decide.
    if let Some(d) = s.active_mut() {
        d.typed_names.clear();
    }
    for id in [multi, long, joined] {
        let l = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
        assert!(is_auto_named(l, None), "layer {id}: {} was its text's name", l.name);
    }
    s.execute("type.edit", json!({"layer": multi, "text": "Bye"})).unwrap();
    assert_eq!(layer_name_of(&s, multi), "Bye");
    s.execute("type.edit", json!({"layer": long, "text": "Short"})).unwrap();
    assert_eq!(layer_name_of(&s, long), "Short");
    s.execute("type.edit", json!({"layer": joined, "text": "One\ntwo"})).unwrap();
    assert_eq!(layer_name_of(&s, joined), "One two");
    // A name that is no rule's is still the user's.
    let mine = s.execute("type.create", json!({"x": 0, "y": 80, "text": "Hello\nworld"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.renameLayer", json!({"layer": mine, "name": "Hell"})).unwrap();
    assert!(!is_auto_named(s.active().unwrap().doc.layer(LayerId(mine)).unwrap(), None));
}

/// #12047: a saved Duplicate Layer copy of a layer an earlier rule named ("Hello copy",
/// "Helloworld copy 2" for the text "Hello\nworld") came from its text too, so it follows the text
/// like the layer itself; a copy name the user typed stays theirs.
#[test]
fn a_saved_copy_of_a_previous_rule_name_still_follows_the_text() {
    let mut s = session();
    let mut copies = Vec::new();
    for (y, name) in [(0, "Hello copy"), (40, "Helloworld copy 2")] {
        let id = s.execute("type.create", json!({"x": 0, "y": y, "text": "Hello\nworld"})).unwrap()["layer"].as_u64().unwrap();
        // As a document saved before the rule changed has them.
        s.execute("layer.renameLayer", json!({"layer": id, "name": name})).unwrap();
        let l = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
        assert!(is_auto_named(l, None), "{name} was named from its text");
        assert!(!is_auto_named(l, Some(name)), "{name} typed by the user stays theirs");
        copies.push(id);
    }
    // A reopened document has no record of typed names: only the names decide.
    if let Some(d) = s.active_mut() {
        d.typed_names.clear();
    }
    s.execute("type.edit", json!({"layer": copies[0], "text": "Bye"})).unwrap();
    assert_eq!(layer_name_of(&s, copies[0]), "Bye");
    s.execute("type.edit", json!({"layer": copies[1], "text": "Bye"})).unwrap();
    assert_eq!(layer_name_of(&s, copies[1]), "Bye");
    // A copy of some other root is the user's.
    let other = s.execute("type.create", json!({"x": 0, "y": 80, "text": "Hello\nworld"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.renameLayer", json!({"layer": other, "name": "Hell copy"})).unwrap();
    assert!(!is_auto_named(s.active().unwrap().doc.layer(LayerId(other)).unwrap(), None));
}
/// #12047: `is_auto_named` still recognises the names the new rule gives, including a
/// Duplicate Layer copy of one, so those layers keep following their text; a name the user gave
/// is theirs. The Type tool's generic "Layer N" name is not an automatic one: it stands while the
/// text is edited, and the commit's `type.edit` with `name` is what renames the layer.
#[test]
fn the_new_auto_names_and_their_copies_are_recognised() {
    let auto_named = |s: &Session, id: u64, typed: Option<&str>| is_auto_named(s.active().unwrap().doc.layer(LayerId(id)).unwrap(), typed);
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Hello\nB CA"})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(layer_name_of(&s, id), "Hello B CA");
    assert!(auto_named(&s, id, None), "the name came from all its lines");
    s.execute("layer.select", json!({"layer": id})).unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    let copy = s.active().unwrap().active_layer.unwrap().0;
    assert_eq!(layer_name_of(&s, copy), "Hello B CA copy");
    assert!(auto_named(&s, copy, None), "so is its Duplicate Layer copy");
    assert!(auto_named(&s, copy, Some("Hello B CA")), "and the copy of a layer the user named");
    s.execute("type.edit", json!({"layer": copy, "text": "Goodbye"})).unwrap();
    assert_eq!(layer_name_of(&s, copy), "Goodbye", "the copy follows its new text");
    s.execute("layer.select", json!({"layer": id})).unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    let second = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.renameLayer", json!({"layer": second, "name": "My Brand"})).unwrap();
    assert!(!auto_named(&s, second, Some("My Brand")), "a name the user typed is kept");
    s.execute("type.edit", json!({"layer": second, "text": "Fine"})).unwrap();
    assert_eq!(layer_name_of(&s, second), "My Brand");
    // The Type tool's flow (`provisionalName`, pointer.rs): "Layer N" while the text is edited, the
    // text's name from the commit.
    let tool = s.execute("type.create", json!({"x": 0, "y": 80, "text": "Lorem Ipsum", "name": "Layer 3", "provisionalName": true, "coalesce": "k"})).unwrap()
        ["layer"]
        .as_u64()
        .unwrap();
    assert!(!auto_named(&s, tool, Some("Layer 3")), "the generic name is not one its text gave it");
    s.execute("type.edit", json!({"layer": tool, "replace": {"start": 0, "end": 11, "text": "Hi\nthere"}, "coalesce": "k"})).unwrap();
    assert_eq!(layer_name_of(&s, tool), "Layer 3", "it keeps \"Layer N\" while the text is edited");
    s.execute("type.edit", json!({"layer": tool, "name": layer_name("Hi\nthere"), "coalesce": "k"})).unwrap();
    assert_eq!(layer_name_of(&s, tool), "Hi there", "the commit names it after all its lines");
    assert!(auto_named(&s, tool, typed_name(&s, LayerId(tool)).as_deref()), "and from then on it follows its text");
    s.execute("type.edit", json!({"layer": tool, "text": "Later", "coalesce": "k"})).unwrap();
    assert_eq!(layer_name_of(&s, tool), "Later");
}

#[test]
fn custom_name_survives_text_edits() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Hello", "name": "Logo"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.edit", json!({"layer": id, "text": "Goodbye"})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Logo");
    // Renamed after creation: kept too.
    let id = s.execute("type.create", json!({"x": 0, "y": 80, "text": "Hello"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.renameLayer", json!({"layer": id, "name": "Caption"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "text": "Goodbye"})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Caption");
    // A name given with the edit wins over the text.
    s.execute("type.edit", json!({"layer": id, "text": "Again", "name": "Footer"})).unwrap();
    assert_eq!(layer_name_of(&s, id), "Footer");
}

#[test]
fn paragraph_box_edit_damage_stays_within_old_and_new_ink() {
    let mut s = session();
    let id =
        s.execute("type.create", json!({"x": 10, "y": 20, "text": "A paragraph with several words", "size": 20, "box": [10, 20, 120, 70]})).unwrap()["layer"]
            .as_u64()
            .unwrap();
    let before = text_layer(&s, id).cache.unwrap().content_bounds();
    s.execute("type.edit", json!({"layer": id, "box": [10, 20, 65, 70]})).unwrap();
    let after = text_layer(&s, id).cache.unwrap().content_bounds();
    let ink = before.union(&after);
    let damage = s.active().unwrap().last_damage.unwrap();
    assert!(!damage.is_empty());
    assert_eq!(damage.intersect(&ink), damage);
}

#[test]
fn edit_with_name_is_one_undo_step_for_text_name_and_bounds() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Before", "size": 20, "name": "Original"})).unwrap()["layer"].as_u64().unwrap();
    let layer = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
    let before_bounds = text_layer(&s, id).cache.unwrap().content_bounds();
    assert_eq!(layer.name, "Original");
    let steps = s.active().unwrap().history.entries().len();

    s.execute("type.edit", json!({"layer": id, "text": "A much longer edited title that wraps", "box": [10, 10, 50, 60], "name": "Renamed"})).unwrap();

    let edited = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
    let edited_bounds = text_layer(&s, id).cache.unwrap().content_bounds();
    assert_eq!(edited.name, "Renamed");
    assert_eq!(text_layer(&s, id).text, "A much longer edited title that wraps");
    assert_ne!(edited_bounds, before_bounds);
    assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);

    assert!(s.undo());
    let restored = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
    assert_eq!(restored.name, "Original");
    assert_eq!(text_layer(&s, id).text, "Before");
    assert_eq!(text_layer(&s, id).cache.unwrap().content_bounds(), before_bounds);
}

#[test]
fn edit_replace_keeps_styles() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Hello world"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.setStyle", json!({"layer": id, "range": [6, 11], "fauxBold": true, "color": [0, 0, 1]})).unwrap();
    let t = text_layer(&s, id);
    assert_eq!(t.runs.len(), 2);
    assert_eq!(t.runs[0].len, 6);
    assert!(t.runs[1].style.faux_bold);
    // Insert inside the bold word: inherits bold.
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 8, "end": 8, "text": "XX"}})).unwrap();
    let t = text_layer(&s, id);
    assert_eq!(t.text, "Hello woXXrld");
    assert_eq!(t.runs[1].len, 7);
    // Delete across the style boundary.
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 3, "end": 8, "text": ""}})).unwrap();
    let t = text_layer(&s, id);
    assert_eq!(t.text, "HelXXrld");
    assert_eq!(t.runs.iter().map(|r| r.len).collect::<Vec<_>>(), vec![3, 5]);
    // Whole-text replace with a multi-byte string.
    let info = s.execute("type.edit", json!({"layer": id, "text": "Größe ✓\nzwei"})).unwrap();
    assert_eq!(info["lines"].as_array().unwrap().len(), 2);
    let t = text_layer(&s, id);
    assert_eq!(t.runs.iter().map(|r| r.len).sum::<usize>(), t.text.len());
}

#[test]
fn all_locked_type_edit_rejects_text_replacement_without_history() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 20, "y": 20, "text": "a", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": id, "locked": true})).unwrap();
    let history = s.active().unwrap().history.past_len();

    let result = s.execute("type.edit", json!({"layer": id, "text": "b"}));
    assert!(matches!(&result, Err(EngineError::Other(message)) if message.contains("locked")), "{result:?}");
    assert_eq!(text_layer(&s, id).text, "a");
    assert_eq!(s.active().unwrap().history.past_len(), history);

    s.execute("layer.setProps", json!({"layer": id, "locked": false})).unwrap();
    let history = s.active().unwrap().history.past_len();
    s.execute("type.edit", json!({"layer": id, "text": "b"})).unwrap();
    assert_eq!(text_layer(&s, id).text, "b");
    assert_eq!(s.active().unwrap().history.past_len(), history + 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(text_layer(&s, id).text, "a");
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

#[test]
fn all_locked_type_layer_rejects_formatting_without_history() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 20, "y": 20, "text": "a", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let other = s.execute("type.create", json!({"x": 20, "y": 60, "text": "b", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": id, "locked": true})).unwrap();
    let before = text_layer(&s, id);
    let history = s.active().unwrap().history.past_len();

    for (cmd, p) in [
        ("type.setStyle", json!({"layer": id, "size": 40, "fauxBold": true})),
        ("type.setStyle", json!({"layers": [other, id], "size": 40})),
        ("type.warpText", json!({"layer": id, "style": "arc"})),
        ("type.antiAlias.none", json!({"layer": id})),
        ("type.orientation.vertical", json!({"layer": id})),
        ("type.openType.swash", json!({"layer": id})),
    ] {
        let result = s.execute(cmd, p);
        assert!(matches!(&result, Err(EngineError::Other(message)) if message.contains("locked")), "{cmd}: {result:?}");
    }
    assert_eq!(text_layer(&s, id), before);
    assert_eq!(text_layer(&s, other).size_pt, 12.0);
    assert_eq!(s.active().unwrap().history.past_len(), history);

    s.execute("layer.setProps", json!({"layer": id, "locked": false})).unwrap();
    s.execute("type.setStyle", json!({"layer": id, "size": 40})).unwrap();
    assert_eq!(text_layer(&s, id).size_pt, 40.0);
}

#[test]
fn trailing_empty_paragraph_styles_without_changing_previous_lines() {
    let mut s = session();
    let id = s.execute("type.create", json!({"text":"a\nb\n","x":20,"y":20,"size":12,"font":"Inter","align":"left"})).unwrap()["layer"].as_u64().unwrap();
    let before = s.execute("type.info", json!({"layer":id})).unwrap();
    let previous_line = before["lines"][1].clone();

    let styled = s.execute("type.setStyle", json!({"layer":id,"range":[4,4],"align":"right"})).unwrap();
    assert_eq!(styled["paragraphs"].as_array().unwrap().len(), 2);
    assert_eq!(styled["paragraphs"][0]["start"], 0);
    assert_eq!(styled["paragraphs"][0]["end"], 4);
    assert_eq!(styled["paragraphs"][0]["style"]["align"], "Left");
    assert_eq!(styled["paragraphs"][1]["start"], 4);
    assert_eq!(styled["paragraphs"][1]["end"], 4);
    assert_eq!(styled["paragraphs"][1]["style"]["align"], "Right");
    assert_eq!(styled["lines"][1], previous_line, "the preceding paragraph must not move");
    let raw = text_layer(&s, id).psd_raw.clone().unwrap();
    let round_trip = photocraft_text::psd::text_layer_from_tysh(&raw, 72.0).unwrap();
    assert_eq!(round_trip.paragraph_runs().last().unwrap().style.align, TextAlign::Right);

    // Typing directly into the previously empty final paragraph retains its style.
    let edited = s.execute("type.edit", json!({"layer":id,"replace":{"start":4,"end":4,"text":"c"}})).unwrap();
    assert_eq!(edited["text"], "a\nb\nc");
    assert_eq!(edited["paragraphs"][0]["end"], 4);
    assert_eq!(edited["paragraphs"][0]["style"]["align"], "Left");
    assert_eq!(edited["paragraphs"][1]["start"], 4);
    assert_eq!(edited["paragraphs"][1]["end"], 5);
    assert_eq!(edited["paragraphs"][1]["style"]["align"], "Right");
    assert_eq!(edited["lines"][1], previous_line, "typing in the final paragraph does not move b");
}

#[test]
fn set_style_paragraph_and_box() {
    let mut s = session();
    let id =
        s.execute("type.create", json!({"box": [10, 10, 80, 80], "text": "one two three four five six seven", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let info = s.execute("type.setStyle", json!({"layer": id, "align": "center", "leading": 20})).unwrap();
    let lines = info["lines"].as_array().unwrap();
    assert!(lines.len() >= 3);
    let b0 = lines[0]["baseline"].as_f64().unwrap();
    let b1 = lines[1]["baseline"].as_f64().unwrap();
    assert!((b1 - b0 - 20.0).abs() < 1e-3, "explicit leading {b0} {b1}");
    assert_eq!(info["paragraphs"][0]["style"]["align"], "Center");
    let t = text_layer(&s, id);
    assert!(matches!(t.shape, TextShape::Box { width, .. } if width == 80.0));
    // Pixels stay inside the box horizontally.
    let r = t.cache.as_ref().unwrap().content_bounds();
    assert!(r.x0 >= 9 && r.x1 <= 91, "{r:?}");
    // Convert to point text and move.
    s.execute("type.edit", json!({"layer": id, "point": [5, 30]})).unwrap();
    s.execute("type.edit", json!({"layer": id, "move": [10, 0]})).unwrap();
    let t = text_layer(&s, id);
    assert_eq!(t.shape, TextShape::Point);
    assert_eq!(t.transform.m[4], 15.0);
}

#[test]
fn rasterize_and_fonts() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 5, "y": 30, "text": "Raster"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.rasterize", json!({"layer": id})).unwrap();
    let l = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
    assert!(matches!(l.content, LayerContent::Raster(_)));
    assert!(l.surface().unwrap().content_bounds().width() > 10);
    assert!(s.execute("type.edit", json!({"layer": id, "text": "x"})).is_err());
    let fonts = s.execute("type.fonts", json!({})).unwrap();
    assert!(fonts["families"].as_array().unwrap().iter().any(|f| f == "Inter"));
    let faces = s.execute("type.fonts", json!({"family": "Inter"})).unwrap();
    assert!(!faces["faces"].as_array().unwrap().is_empty());
}

/// #124: a type edit damages only the layer's old and new pixels (the canvas recomposites
/// that, not the document), and a drag's coalesced steps are one history step.
#[test]
fn type_edits_damage_only_the_layer_and_coalesce() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 3000, "height": 2000})).unwrap();
    let id = s.execute("type.create", json!({"x": 100, "y": 100, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let steps = s.active().unwrap().history.entries().len();
    for k in 0..5 {
        s.execute("type.setStyle", json!({"layer": id, "size": 30 + k * 10, "coalesce": "drag"})).unwrap();
        let d = s.active().unwrap().last_damage.expect("damage rect");
        let r = text_layer(&s, id).cache.unwrap().content_bounds();
        assert!(d.intersect(&r) == r && d.width() <= 512 && d.height() <= 512, "{d:?} {r:?}");
    }
    assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
    assert!(s.undo());
    assert_eq!(text_layer(&s, id).runs[0].style.size_pt, 20.0);
}

#[test]
fn edit_rejects_a_reversed_runs_range() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Hello world", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let before = text_layer(&s, id).char_runs();
    let steps = s.active().unwrap().history.entries().len();
    for runs in [
        json!([{"start": 5, "end": 2, "fauxBold": true}]),
        json!([{"start": 0, "end": 3, "fauxBold": true}, {"start": 8, "end": 7}]),
        json!([{"end": 0, "start": 1}]),
    ] {
        let e = s.execute("type.edit", json!({"layer": id, "runs": runs})).unwrap_err();
        assert!(matches!(e, EngineError::BadParams { .. }) && e.to_string().contains("is before `start`"), "{e}");
    }
    // Nothing changed and nothing was recorded, not even the valid run before the bad one.
    assert_eq!(text_layer(&s, id).char_runs(), before);
    assert_eq!(s.active().unwrap().history.entries().len(), steps);
    // The same range the right way round still styles it.
    s.execute("type.edit", json!({"layer": id, "runs": [{"start": 2, "end": 5, "fauxBold": true}]})).unwrap();
    let runs = text_layer(&s, id).char_runs();
    assert_eq!(runs.iter().map(|r| (r.len, r.style.faux_bold)).collect::<Vec<_>>(), [(2, false), (3, true), (6, false)]);
}

#[test]
fn style_range_reversed_is_a_no_op() {
    let mut t = TextLayer::default();
    replace_text(&mut t, 0, 0, "Hello world");
    let before = t.char_runs();
    style_range(&mut t, 5, 2, &|s| s.size_pt = 40.0);
    assert_eq!(t.char_runs(), before);
    assert_eq!(t.runs.iter().map(|r| r.len).sum::<usize>(), t.text.len());
}

#[test]
fn style_range_on_empty_text() {
    let mut t = TextLayer::default();
    style_range(&mut t, 0, 0, &|s| s.size_pt = 40.0);
    assert_eq!(t.runs[0].style.size_pt, 40.0);
    replace_text(&mut t, 0, 0, "abc");
    assert_eq!(t.runs.len(), 1);
    assert_eq!(t.runs[0].len, 3);
    assert_eq!(t.runs[0].style.size_pt, 40.0);
}

/// Replacing a selected smaller second line (by typing or pasting) keeps its size, not the
/// first line's, whose line break precedes the selection.
#[test]
fn replacing_a_selection_keeps_its_first_characters_style() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 5, "y": 50, "text": "BIG\nsmall", "size": 40})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.edit", json!({"layer": id, "runs": [{"start": 4, "end": 9, "size": 12}]})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 4, "end": 9, "text": "AIR"}})).unwrap();
    let sizes = |s: &Session| text_layer(s, id).char_runs().iter().map(|r| (r.len, r.style.size_pt)).collect::<Vec<_>>();
    assert_eq!(text_layer(&s, id).text, "BIG\nAIR");
    assert_eq!(sizes(&s), [(4, 40.0), (3, 12.0)]);
    // A mixed selection takes its first character's style.
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 2, "end": 6, "text": "xy"}})).unwrap();
    assert_eq!(sizes(&s), [(4, 40.0), (1, 12.0)]);
    // Inserting at a caret still follows the character before it.
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 4, "end": 4, "text": "!"}})).unwrap();
    assert_eq!(sizes(&s), [(5, 40.0), (1, 12.0)]);
}

/// A misspelt `baseline` is an error and keeps superscript, instead of resetting it to Normal.
#[test]
fn unknown_baseline_is_rejected_and_keeps_the_style() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 5, "y": 50, "text": "x2", "size": 30})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.setStyle", json!({"layer": id, "range": [1, 2], "baseline": "superscript"})).unwrap();
    let before = text_layer(&s, id).runs;
    for b in [json!("superscipt"), json!("Superscript"), json!(1)] {
        assert!(matches!(s.execute("type.setStyle", json!({"layer": id, "baseline": b})), Err(EngineError::BadParams { .. })), "{b}");
        assert!(s.execute("type.edit", json!({"layer": id, "baseline": b})).is_err(), "{b}");
        assert!(s.execute("type.create", json!({"x": 0, "y": 10, "text": "a", "baseline": b})).is_err(), "{b}");
    }
    assert_eq!(text_layer(&s, id).runs, before);
    s.execute("type.setStyle", json!({"layer": id, "baseline": "normal"})).unwrap();
    assert!(text_layer(&s, id).char_runs().iter().all(|r| r.style.baseline == FontBaseline::Normal));
}

fn kerning_of(s: &Session, id: u64) -> Vec<(Kerning, f32)> {
    let t = text_layer(s, id);
    let mut out = Vec::new();
    let mut at = 0;
    for r in t.char_runs() {
        out.extend(std::iter::repeat_n((r.style.kerning, r.style.kern), t.text[at..at + r.len].chars().count()));
        at += r.len;
    }
    out
}

/// #8489: `type.edit {"text"}` changes only what differs, so the rest keeps its styles: an
/// added character takes the style beside it, and a change inside one run stays in it.
#[test]
fn edit_text_keeps_the_styles_of_unchanged_text() {
    // (characters, colour) per run.
    fn runs(s: &Session, id: u64) -> Vec<(usize, [u8; 4])> {
        let t = text_layer(s, id);
        let mut at = 0;
        t.char_runs()
            .into_iter()
            .map(|r| {
                let n = t.text[at..at + r.len].chars().count();
                at += r.len;
                (n, r.style.color.to_rgba8())
            })
            .collect()
    }
    let (dark, purple) = ([0x1b, 0x1f, 0x4b, 255], [0x5a, 0x3d, 0xf0, 255]);
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 20, "y": 50, "text": "Craft Suite in Workshop", "size": 40, "color": "#1b1f4b"})).unwrap()["layer"]
        .as_u64()
        .unwrap();
    s.execute("type.setStyle", json!({"layer": id, "range": [15, 23], "color": "#5a3df0"})).unwrap();
    assert_eq!(runs(&s, id), [(15, dark), (8, purple)]);
    s.execute("type.edit", json!({"layer": id, "text": "Craft Suite in Workshop!"})).unwrap();
    assert_eq!(runs(&s, id), [(15, dark), (9, purple)], "the added character joins the last run");
    s.execute("type.edit", json!({"layer": id, "text": "Craft Suite in Worksh\u{f6}p!"})).unwrap();
    assert_eq!(runs(&s, id), [(15, dark), (9, purple)], "a change inside a run stays in it");
    s.execute("type.edit", json!({"layer": id, "text": "Kraft Suite in Worksh\u{f6}p!"})).unwrap();
    assert_eq!(runs(&s, id), [(15, dark), (9, purple)]);
    // Replacing everything leaves one style, as before.
    s.execute("type.edit", json!({"layer": id, "text": "Hello"})).unwrap();
    assert_eq!(text_layer(&s, id).text, "Hello");
    assert_eq!(runs(&s, id).iter().map(|r| r.0).sum::<usize>(), 5);
    s.execute("type.edit", json!({"layer": id, "text": ""})).unwrap();
    assert_eq!(text_layer(&s, id).text, "");

    // Text inserted at the start of a paragraph joins that paragraph, which keeps its style.
    let id = s
        .execute(
            "type.create",
            json!({"x": 20, "y": 50, "text": "a
b", "size": 20}),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    s.execute("type.setStyle", json!({"layer": id, "range": [2, 3], "align": "right"})).unwrap();
    s.execute(
        "type.edit",
        json!({"layer": id, "text": "a
Xb"}),
    )
    .unwrap();
    let paragraphs: Vec<(usize, photocraft_doc::text::TextAlign)> = text_layer(&s, id).paragraph_runs().into_iter().map(|r| (r.len, r.style.align)).collect();
    assert_eq!(paragraphs.first().map(|p| p.0), Some(2), "{paragraphs:?}");
    assert_eq!(paragraphs.get(1).copied(), Some((2, photocraft_doc::text::TextAlign::Right)), "{paragraphs:?}");
}

/// #206: `type.edit {"kerning"}` over a range takes a number (manual, 1/1000 em) or a mode.
#[test]
fn edit_sets_kerning_over_a_range() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 5, "y": 50, "text": "AVAT", "size": 30})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.edit", json!({"layer": id, "range": [0, 1], "kerning": 100})).unwrap();
    s.execute("type.edit", json!({"layer": id, "range": [2, 4], "kerning": "optical"})).unwrap();
    assert_eq!(kerning_of(&s, id), vec![(Kerning::Off, 100.0), (Kerning::Metrics, 0.0), (Kerning::Optical, 0.0), (Kerning::Optical, 0.0)]);
    s.execute("type.edit", json!({"layer": id, "kerning": "metrics"})).unwrap();
    assert!(kerning_of(&s, id).iter().all(|k| *k == (Kerning::Metrics, 0.0)));
    // Runs and setStyle take the same values; type.info reports them.
    s.execute("type.edit", json!({"layer": id, "runs": [{"start": 1, "end": 2, "kerning": -50}]})).unwrap();
    s.execute("type.setStyle", json!({"layer": id, "range": [3, 4], "kerning": "off"})).unwrap();
    assert_eq!(kerning_of(&s, id)[1], (Kerning::Off, -50.0));
    assert_eq!(kerning_of(&s, id)[3], (Kerning::Off, 0.0));
    let info = s.execute("type.info", json!({"layer": id})).unwrap();
    assert_eq!(info["runs"][1]["style"]["kern"], json!(-50.0));
}

/// Bad kerning params are errors, never panics, and leave the layer alone.
#[test]
fn kerning_params_fail_gracefully() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 5, "y": 50, "text": "AV\nT", "size": 30})).unwrap()["layer"].as_u64().unwrap();
    let before = text_layer(&s, id);
    for p in [
        json!({"kerning": "tight"}),
        json!({"kerning": 1e9}),
        json!({"kerning": -5000}),
        json!({"kerning": true}),
        json!({"kerning": [1]}),
        json!({"runs": [{"start": 0, "end": 1, "kerning": "x"}]}),
        json!({"kernPair": 3}),
        json!({"kernPair": {"by": 20}}),
        json!({"kernPair": {"at": 1}}),
        json!({"kernPair": {"at": 1, "by": "20"}}),
        json!({"kernPair": {"at": 1, "by": 1e12}}),
        json!({"kernPair": {"at": 0, "by": 20}}),
        json!({"kernPair": {"at": 4, "by": 20}}),
        json!({"kernPair": {"at": 99, "by": 20}}),
        json!({"kernPair": {"at": 2, "by": 20}}),
        json!({"kernPair": {"at": 3, "by": 20}}),
        json!({"kernPair": {"at": -1, "by": 20}}),
    ] {
        let mut p = p;
        p["layer"] = json!(id);
        assert!(s.execute("type.edit", p.clone()).is_err(), "{p}");
    }
    assert!(s.execute("type.setStyle", json!({"layer": id, "kerning": "tight"})).is_err());
    assert_eq!(text_layer(&s, id).runs, before.runs);
    // type.create rejects the same values and creates no layer (#994).
    let layers = s.active().unwrap().doc.layer_count();
    for k in [json!("tight"), json!(1e9), json!(-5000), json!(true), json!([1])] {
        let p = json!({"x": 0, "y": 10, "text": "AV", "kerning": k});
        assert!(s.execute("type.create", p.clone()).is_err(), "{p}");
    }
    assert_eq!(s.active().unwrap().doc.layer_count(), layers);
    let id = s.execute("type.create", json!({"x": 0, "y": 10, "text": "AV", "kerning": "optical"})).unwrap()["layer"].as_u64().unwrap();
    assert!(kerning_of(&s, id).iter().all(|k| *k == (Kerning::Optical, 0.0)));
    let id = s.execute("type.create", json!({"x": 0, "y": 10, "text": "AV", "kerning": -50})).unwrap()["layer"].as_u64().unwrap();
    assert!(kerning_of(&s, id).iter().all(|k| *k == (Kerning::Off, -50.0)));
}

/// Cost of one Alt+←/→ press (`kernPair`: two measuring layouts + the edit's re-render) on
/// a headline and on a 2000-character paragraph. Release timings for the dev log:
/// `cargo test --release -p photocraft-engine kern_pair_cost -- --ignored --nocapture`.
#[test]
#[ignore]
fn kern_pair_cost() {
    let para = "The quick brown fox jumps over the lazy dog. ".repeat(45);
    for (name, text, size, bx, kerning) in [
        ("headline", "AVATAR Wave", 72, false, "metrics"),
        ("paragraph", para.as_str(), 12, true, "metrics"),
        ("optical paragraph", para.as_str(), 12, true, "optical"),
    ] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 2000, "height": 1500})).unwrap();
        let mut p = json!({"x": 20, "y": 100, "text": text, "size": size, "font": "Inter", "kerning": kerning});
        if bx {
            p["box"] = json!([20, 20, 900, 1400]);
        }
        let id = s.execute("type.create", p).unwrap()["layer"].as_u64().unwrap();
        let n = 20;
        let t0 = std::time::Instant::now();
        for i in 0..n {
            s.execute("type.edit", json!({"layer": id, "kernPair": {"at": 1 + i % 3, "by": 20}})).unwrap();
        }
        let per = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(n);
        let t1 = std::time::Instant::now();
        for i in 0..n {
            s.execute("type.setStyle", json!({"layer": id, "range": [1 + i % 3, 2 + i % 3], "tracking": i})).unwrap();
        }
        let base = t1.elapsed().as_secs_f64() * 1000.0 / f64::from(n);
        eprintln!("{name} ({} chars): kernPair {per:.2} ms/press; a plain style edit {base:.2} ms", text.chars().count());
    }
}

/// Photoshop's Alt+←/→: the pair before the caret becomes manual, starting from the kerning
/// it shows (the font's pair kerning for "AV"), ±20 per press, one history step each.
#[test]
fn kern_pair_steps_from_the_shown_kerning() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 5, "y": 50, "text": "AVA", "size": 40, "font": "Inter"})).unwrap()["layer"].as_u64().unwrap();
    let metric = {
        let t = text_layer(&s, id);
        photocraft_text::shared().lock().unwrap().pair_kerning(&t, 72.0, 0).unwrap()
    };
    assert!(metric < -10.0, "Inter kerns AV: {metric}");
    let steps = s.active().unwrap().history.entries().len();
    s.execute("type.edit", json!({"layer": id, "kernPair": {"at": 1, "by": 20}})).unwrap();
    let k0 = kerning_of(&s, id)[0];
    assert_eq!(k0, (Kerning::Off, metric.round() + 20.0));
    s.execute("type.edit", json!({"layer": id, "kernPair": {"at": 1, "by": 100}})).unwrap();
    assert_eq!(kerning_of(&s, id)[0].1, metric.round() + 120.0);
    s.execute("type.edit", json!({"layer": id, "kernPair": {"at": 1, "by": -20}})).unwrap();
    assert_eq!(kerning_of(&s, id)[0].1, metric.round() + 100.0);
    // Other characters are untouched; each press is its own undoable step.
    assert_eq!(&kerning_of(&s, id)[1..], &[(Kerning::Metrics, 0.0), (Kerning::Metrics, 0.0)]);
    assert_eq!(s.active().unwrap().history.entries().len(), steps + 3);
    assert!(s.undo());
    assert_eq!(kerning_of(&s, id)[0].1, metric.round() + 120.0);
    assert!(s.undo() && s.undo());
    assert_eq!(kerning_of(&s, id)[0], (Kerning::Metrics, 0.0));
}
#[test]
fn create_vertical_type_is_atomic_and_invalid_orientation_is_rejected() {
    for boxed in [false, true] {
        let mut s = session();
        let before = s.active().unwrap().history.entries().len();
        for orientation in [json!("diagonal"), json!(null), json!(true)] {
            assert!(s.execute("type.create", json!({"text": "test", "orientation": orientation})).is_err());
            assert_eq!(s.active().unwrap().history.entries().len(), before);
        }
        let mut p = json!({"text": "test", "orientation": "vertical", "x": 20, "y": 20});
        if boxed {
            p["box"] = json!([20, 20, 80, 60]);
        }
        let id = s.execute("type.create", p).unwrap()["layer"].as_u64().unwrap();
        let t = text_layer(&s, id);
        assert_eq!(t.orientation, Orientation::Vertical);
        assert_eq!(matches!(t.shape, TextShape::Box { .. }), boxed);
        s.execute("edit.undo", json!({})).unwrap();
        assert!(s.active().unwrap().doc.layer(LayerId(id)).is_none());
    }
}

#[test]
fn missing_font_emits_warning_in_create_set_style_and_edit() {
    let mut s = session();
    let r = s.execute("type.create", json!({"x": 10, "y": 20, "text": "Hello", "font": "NoSuchFamily123"})).unwrap();
    assert_eq!(r["warnings"], json!(["font 'NoSuchFamily123' is not installed; text may render using a fallback face"]));
    let id = r["layer"].as_u64().unwrap();
    let styled = s.execute("type.setStyle", json!({"layer": id, "font": "StillNoSuchFamily456"})).unwrap();
    assert_eq!(styled["warnings"], json!(["font 'StillNoSuchFamily456' is not installed; text may render using a fallback face"]));
    let edited = s.execute("type.edit", json!({"layer": id, "runs": [{"start": 0, "end": 2, "font": "AnotherMissingFont789"}]})).unwrap();
    assert_eq!(
        edited["warnings"],
        json!([
            "font 'AnotherMissingFont789' is not installed; text may render using a fallback face",
            "font 'StillNoSuchFamily456' is not installed; text may render using a fallback face"
        ])
    );
}

/// `leadingBy`, `baselineShiftBy` and `trackingBy` step every character from its own value
/// (auto leading from its laid-out value), clamp to Photoshop's ranges, and reject hostile
/// steps without changing anything.
#[test]
fn relative_steps_move_each_character_from_its_own_value() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Hello\nworld", "size": 10})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.setStyle", json!({"layer": id, "range": [8, 11], "leading": 30, "tracking": 50})).unwrap();
    s.execute("type.setStyle", json!({"layer": id, "range": [6, 11], "autoLeading": 150})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    s.execute("type.setStyle", json!({"layer": id, "range": [0, 11], "leadingBy": 2, "baselineShiftBy": -2, "trackingBy": 20})).unwrap();
    assert_eq!(s.active().unwrap().history.entries().len(), steps + 1, "one history step");
    let t = text_layer(&s, id);
    let at = |c: usize| {
        let byte = byte_at(&t.text, c);
        let mut off = 0;
        t.char_runs()
            .into_iter()
            .find(|r| {
                off += r.len;
                off > byte
            })
            .unwrap()
            .style
    };
    // Auto leading 120% × 10 pt (first paragraph), 150% × 10 pt (second), and a set 30 pt.
    assert_eq!(at(0).leading_pt, Some(14.0));
    assert_eq!(at(6).leading_pt, Some(17.0));
    assert_eq!(at(9).leading_pt, Some(32.0));
    assert_eq!((at(0).baseline_shift_pt, at(9).baseline_shift_pt), (-2.0, -2.0));
    assert_eq!((at(0).tracking, at(9).tracking), (20.0, 70.0));
    // Clamped to the ranges.
    s.execute("type.setStyle", json!({"layer": id, "leadingBy": -5000, "baselineShiftBy": 10000, "trackingBy": -11000})).unwrap();
    let t = text_layer(&s, id);
    assert!(
        t.char_runs().iter().all(|r| r.style.leading_pt == Some(LEADING_MIN_PT)
            && r.style.baseline_shift_pt == BASELINE_SHIFT_MAX_PT
            && r.style.tracking == TRACKING_MIN as f32)
    );
    // A collapsed range in non-empty text changes no character.
    let before = text_layer(&s, id).char_runs();
    s.execute("type.setStyle", json!({"layer": id, "range": [3, 3], "trackingBy": 100})).unwrap();
    assert_eq!(text_layer(&s, id).char_runs(), before);
    // Hostile steps are refused.
    let steps = s.active().unwrap().history.entries().len();
    for bad_step in [json!({"leadingBy": "up"}), json!({"trackingBy": 1e30}), json!({"baselineShiftBy": null}), json!({"leadingBy": [1]})] {
        let mut p = bad_step.clone();
        p["layer"] = json!(id);
        assert!(matches!(s.execute("type.setStyle", p), Err(EngineError::BadParams { .. })), "{bad_step}");
    }
    assert_eq!(s.active().unwrap().history.entries().len(), steps);
    // Empty text: the step sets the style the next typed characters get.
    let empty = s.execute("type.create", json!({"x": 0, "y": 80, "text": "", "size": 10})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.setStyle", json!({"layer": empty, "range": [0, 0], "leadingBy": -2})).unwrap();
    assert_eq!(text_layer(&s, empty).char_runs()[0].style.leading_pt, Some(10.0));
}

/// The `(width, height)` of a layer that is paragraph text in a box.
fn box_size(t: &TextLayer) -> (f32, f32) {
    match t.shape {
        TextShape::Box { width, height, .. } => (width, height),
        ref s => panic!("not a box: {s:?}"),
    }
}

/// A huge `box` once became an infinite `f32` size; it stays finite now.
#[test]
fn a_huge_box_keeps_a_finite_size() {
    let mut s = session();
    let id = s.execute("type.create", json!({"text": "Hello", "size": 24})).unwrap()["layer"].as_u64().unwrap();
    // Ok or a clean error are both fine; a panic is not. On success the box must have been applied.
    let result = s.execute("type.edit", json!({"layer": id, "box": [0, 0, 1e300, 1e300]}));
    if result.is_ok() {
        assert!(matches!(text_layer(&s, id).shape, TextShape::Box { .. }), "a successful box edit makes a box");
    }
    if let TextShape::Box { .. } = text_layer(&s, id).shape {
        let (w, h) = box_size(&text_layer(&s, id));
        assert!(w.is_finite() && h.is_finite() && w >= 1.0 && h >= 1.0, "{w} x {h}");
    }
}

/// `apply_box` keeps the stored size between 1 px and `f32::MAX`, and non-finite input becomes the minimum.
#[test]
fn apply_box_clamps_sizes_to_a_finite_minimum_and_maximum() {
    let mut s = session();
    let id = s.execute("type.create", json!({"text": "Hello", "size": 24})).unwrap()["layer"].as_u64().unwrap();
    let mut t = text_layer(&s, id);
    apply_box(&mut t, [f64::NAN, f64::INFINITY, f64::NAN, f64::NEG_INFINITY]);
    assert_eq!(box_size(&t), (1.0, 1.0), "non-finite counts as 0, then the 1 px minimum");
    assert_eq!((t.transform.m[4], t.transform.m[5]), (0.0, 0.0));
    apply_box(&mut t, [5.0, 6.0, 1e300, f64::MAX]);
    assert_eq!(box_size(&t), (f32::MAX, f32::MAX));
    assert_eq!((t.transform.m[4], t.transform.m[5]), (5.0, 6.0));
    apply_box(&mut t, [0.0, 0.0, -20.0, 0.25]);
    assert_eq!(box_size(&t), (1.0, 1.0));
}

/// #6685: the `digits` key takes the Arabic-script digit styles; the layer text keeps the digits as typed.
#[test]
fn digits_take_the_arabic_script_styles_and_keep_the_typed_text() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 5, "y": 50, "text": "Room 42, 7", "size": 30, "digits": "persian"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.setStyle", json!({"layer": id, "range": [5, 7], "digits": "arabicIndic"})).unwrap();
    let t = text_layer(&s, id);
    assert_eq!(t.text, "Room 42, 7", "the typed digits stay");
    let mut drawn = Vec::new();
    let mut at = 0;
    for r in t.char_runs() {
        drawn.extend(std::iter::repeat_n(r.style.digits, t.text[at..at + r.len].chars().count()));
        at += r.len;
    }
    let (p, a) = (Digits::Persian, Digits::ArabicIndic);
    assert_eq!(drawn, [p, p, p, p, p, a, a, p, p, p], "the range takes Arabic-Indic, the rest keeps Persian");
    for bad in ["arabic", "ArabicIndic", "farsi"] {
        assert!(s.execute("type.setStyle", json!({"layer": id, "digits": bad})).is_err(), "{bad}");
    }
}

/// Decrease at the smallest size and Increase at the largest change nothing, so they add no history step (#26176);
/// nor do the keys at their own limits (a shown 1 pt, a refused 5 pt step).
#[test]
fn size_keys_at_the_limits_add_no_history_step() {
    let mut s = session();
    for (size, key) in [
        (TYPE_SIZE_MIN_PT, "type.decreaseSize"),
        (TYPE_SIZE_MIN_PT, "type.decreaseSizeMore"),
        (TYPE_SIZE_MAX_PT, "type.increaseSize"),
        (TYPE_SIZE_MAX_PT, "type.increaseSizeMore"),
        // The keys stop at a shown 1 pt, and a 5 pt step that would pass a limit keeps the size.
        (1.0, "type.decreaseSize"),
        (3.0, "type.decreaseSizeMore"),
        (TYPE_SIZE_MAX_PT - 2.0, "type.increaseSizeMore"),
    ] {
        let id = s.execute("type.create", json!({"x": 0, "y": 40, "text": "Tiny", "size": size})).unwrap()["layer"].as_u64().unwrap();
        let before = s.active().unwrap().history.entries().len();
        s.execute(key, json!({"layer": id})).unwrap();
        assert_eq!(s.active().unwrap().history.entries().len(), before, "{key} at {size}");
        assert_eq!(text_layer(&s, id).char_runs()[0].style.size_pt, size as f32);
    }
}

/// Synthesizes a two-axis variable font (`wght` 100–900, `wdth` 75–100) from the bundled Inter
/// Regular face for PSD round-trip testing without shipping extra font binaries.
fn psd_test_font(family: &str, variable: bool) -> Vec<u8> {
    let source = photocraft_text::fonts::INTER_REGULAR.as_slice();
    let fixed = |v: f32| ((v * 65536.0).round() as i32).to_be_bytes();
    let prefix = family.replace(' ', "");
    let face_ps = format!("{prefix}-{}", if variable { "Regular" } else { "Static" });
    let black_ps = format!("{prefix}-Black");
    let names = [
        (1u16, family),
        (2, if variable { "Regular" } else { "Static" }),
        (6, face_ps.as_str()),
        (16, family),
        (256, "Weight"),
        (257, "Width"),
        (258, "Light Condensed"),
        (259, "Bold"),
        (260, black_ps.as_str()),
        (261, "Heavy"),
    ];
    let mut name = Vec::new();
    let mut strings = Vec::new();
    for v in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        name.extend(v.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            name.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    name.extend(strings);

    let mut fvar = Vec::new();
    for n in [1u16, 0, 16, 2, 2, 20, 3, 14] {
        fvar.extend(n.to_be_bytes());
    }
    for (tag, min, default, max, name_id) in [(b"wght", 100.0, 400.0, 900.0, 256u16), (b"wdth", 75.0, 100.0, 100.0, 257)] {
        fvar.extend(tag);
        for v in [min, default, max] {
            fvar.extend(fixed(v));
        }
        fvar.extend([0, 0]);
        fvar.extend(name_id.to_be_bytes());
    }
    for (subfamily, coords, ps) in [(258u16, [300.0, 75.0], 0xFFFFu16), (259, [700.0, 100.0], 0xFFFF), (261, [900.0, 100.0], 260)] {
        fvar.extend(subfamily.to_be_bytes());
        fvar.extend([0, 0]);
        for v in coords {
            fvar.extend(fixed(v));
        }
        fvar.extend(ps.to_be_bytes());
    }

    let count = u16::from_be_bytes(source[4..6].try_into().unwrap()) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
        .map(|i| {
            let r = 12 + i * 16;
            let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
            (source[r..r + 4].try_into().unwrap(), source[at..at + len].to_vec())
        })
        .filter(|(tag, _)| tag != b"name")
        .collect();
    tables.push((*b"name", name));
    if variable {
        tables.push((*b"fvar", fvar));
    }
    tables.sort_by_key(|(tag, _)| *tag);

    let mut out = source[0..4].to_vec();
    for n in [tables.len() as u16, 0, 0, 0] {
        out.extend(n.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// #6085: variable-font styles (`fontStyle`) and axis slider edits (`variations`) update the run's
/// PostScript identity instead of leaving `<Family>-Regular`, so saving and reopening a PSD keeps
/// the selected weight/width instead of reverting to Regular.
#[test]
fn variable_font_styles_and_axes_survive_psd_roundtrip() {
    {
        let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if !eng.fonts.has_family("VarPSD Test") {
            eng.fonts.register_font_data(psd_test_font("VarPSD Test", true));
        }
    }
    let mut s = session();
    let id = s.execute("type.create", json!({"text": "Variable", "font": "VarPSD Test", "size": 24})).unwrap()["layer"].as_u64().unwrap();
    let psd_ps = |s: &Session| {
        let t = text_layer(s, id);
        let reopened = photocraft_text::psd::text_layer_from_tysh(t.psd_raw.as_ref().unwrap(), 72.0).unwrap();
        reopened.char_runs()[0].style.postscript_name.clone()
    };
    assert_eq!(psd_ps(&s).as_deref(), Some("VarPSDTest-Regular"));

    // Picking a multi-axis `fvar` named instance applies its non-`wght` axes and exports its TN #5902 PS name
    // to PSD while leaving in-memory `postscript_name` unset so automatic optical size stays active (#27104).
    s.execute("type.setStyle", json!({"layer": id, "fontStyle": "Light Condensed"})).unwrap();
    let run = &text_layer(&s, id).char_runs()[0].style;
    assert_eq!(run.weight, 300);
    assert_eq!(run.postscript_name, None);
    assert_eq!(run.variations, vec![FontVariation { axis: "wdth".into(), value: 75.0 }]);
    assert_eq!(psd_ps(&s).as_deref(), Some("VarPSDTest-LightCondensed"));

    // Picking an instance with an explicit `postScriptNameID` ("Heavy" at wght 900 -> Black) uses
    // the font's real weight and exports its explicit PostScript name, resetting `wdth` to default.
    s.execute("type.setStyle", json!({"layer": id, "fontStyle": "Heavy"})).unwrap();
    let run = &text_layer(&s, id).char_runs()[0].style;
    assert_eq!(run.weight, 900);
    assert_eq!(run.postscript_name, None);
    assert!(run.variations.is_empty(), "{:?}", run.variations);
    assert_eq!(psd_ps(&s).as_deref(), Some("VarPSDTest-Black"));

    // Resetting to Regular, then dragging the Weight axis slider (`variations`), must NOT leave
    // `VarPSDTest-Regular` in the PSD `FontSet`.
    s.execute("type.setStyle", json!({"layer": id, "fontStyle": "Regular"})).unwrap();
    assert_eq!(psd_ps(&s).as_deref(), Some("VarPSDTest-Regular"));

    s.execute("type.setStyle", json!({"layer": id, "variations": {"wght": 700}})).unwrap();
    let run = &text_layer(&s, id).char_runs()[0].style;
    assert_eq!((run.weight, run.font_style.as_str()), (700, "Bold"));
    assert_eq!(psd_ps(&s).as_deref(), Some("VarPSDTest-Bold"));

    // Neither weight is a named instance. Reopen complete PSD bytes so the importer and its
    // installed-font resolution both have a chance to replace the edited coordinates.
    let reopened = |s: &Session| {
        let bytes = photocraft_io::export(&s.active().unwrap().doc, "axes.psd", &Default::default()).unwrap().bytes;
        let doc = photocraft_io::import("axes.psd", &bytes).unwrap().document;
        let t = doc
            .layers
            .iter()
            .find_map(|l| match &l.content {
                LayerContent::Text(t) => Some(t),
                _ => None,
            })
            .unwrap();
        t.char_runs()[0].style.clone()
    };
    s.execute("type.setStyle", json!({"layer": id, "variations": {"wght": 650}})).unwrap();
    let off_step = reopened(&s);
    assert_eq!(off_step.weight, 650);
    assert_eq!(off_step.postscript_name.as_deref(), Some("VarPSDTest_650wght"));
    assert_eq!(off_step.font_family, "VarPSD Test");

    // Picking a named instance after a slider `wght` edit must clear the stale `wght` override
    // so both live state and PSD round-trip keep the picked instance's weight (not 650).
    s.execute("type.setStyle", json!({"layer": id, "fontStyle": "Heavy"})).unwrap();
    let picked_heavy = reopened(&s);
    assert_eq!(picked_heavy.weight, 900);
    assert!(picked_heavy.variations.is_empty(), "{:?}", picked_heavy.variations);
    assert_eq!(picked_heavy.postscript_name.as_deref(), Some("VarPSDTest-Black"));

    s.execute("type.setStyle", json!({"layer": id, "variations": {"wght": 650}})).unwrap();
    s.execute("type.setStyle", json!({"layer": id, "font": "VarPSDTest-LightCondensed"})).unwrap();
    let picked_ps = reopened(&s);
    assert_eq!(picked_ps.weight, 300);
    assert_eq!(picked_ps.variations, vec![FontVariation { axis: "wdth".into(), value: 75.0 }]);
    assert_eq!(picked_ps.postscript_name.as_deref(), Some("VarPSDTest-LightCondensed"));

    // Editing `wght` from a named instance preserves its other axes (`wdth=75`).
    s.execute("type.setStyle", json!({"layer": id, "variations": {"wght": 500}})).unwrap();
    let condensed = reopened(&s);
    assert_eq!(condensed.weight, 500);
    assert_eq!(condensed.postscript_name.as_deref(), Some("VarPSDTest_500wght_75wdth"));
    assert!(condensed.variations.iter().any(|v| v.axis == "wdth" && v.value == 75.0));

    // A PSD can supply only the instance name, without any explicit variations.
    let mut imported =
        CharStyle { font_family: "VarPSD Test".into(), weight: 300, postscript_name: Some("VarPSDTest-LightCondensed".into()), ..Default::default() };
    apply_char_props(&mut imported, &json!({"variations": {"wght": 500}}));
    assert_eq!(imported.postscript_name, condensed.postscript_name);
    assert!(imported.variations.iter().any(|v| v.axis == "wdth" && v.value == 75.0));

    // When a command supplies both a coordinate-encoded `postscriptName` and updated `variations`,
    // `merge_variations` updates `s.variations` while leaving `s.postscript_name` as requested;
    // PSD export + reopen must preserve the updated axis rather than reverting to `75wdth`.
    s.execute("type.setStyle", json!({"layer": id, "postscriptName": "VarPSDTest_500wght_75wdth", "variations": {"wdth": 88.0}})).unwrap();
    let merged = reopened(&s);
    assert_eq!(merged.weight, 500);
    assert!(merged.variations.iter().any(|v| v.axis == "wdth" && (v.value - 88.0).abs() < 1e-4), "{:?}", merged.variations);
}

/// Synthesizes a width-only variable font (`wdth` 75–100, no `wght` axis) at a fixed `OS/2` weight.
fn width_only_test_font(family: &str, subfamily: &str, ps_suffix: &str, weight_class: u16) -> Vec<u8> {
    let source = photocraft_text::fonts::INTER_REGULAR.as_slice();
    let fixed = |v: f32| ((v * 65536.0).round() as i32).to_be_bytes();
    let prefix = family.replace(' ', "");
    let face_ps = format!("{prefix}-{ps_suffix}");
    let cond_sub = format!("{subfamily} Condensed");
    let names = [(1u16, family), (2, subfamily), (6, face_ps.as_str()), (16, family), (256, "Width"), (257, cond_sub.as_str())];
    let mut name = Vec::new();
    let mut strings = Vec::new();
    for v in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        name.extend(v.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            name.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    name.extend(strings);

    let mut fvar = Vec::new();
    for n in [1u16, 0, 16, 2, 1, 20, 1, 10] {
        fvar.extend(n.to_be_bytes());
    }
    fvar.extend(b"wdth");
    for v in [75.0, 100.0, 100.0] {
        fvar.extend(fixed(v));
    }
    fvar.extend([0, 0]);
    fvar.extend(256u16.to_be_bytes());
    fvar.extend(257u16.to_be_bytes());
    fvar.extend([0, 0]);
    fvar.extend(fixed(75.0));
    fvar.extend(0xFFFFu16.to_be_bytes());

    let count = u16::from_be_bytes(source[4..6].try_into().unwrap()) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
        .map(|i| {
            let r = 12 + i * 16;
            let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
            let tag: [u8; 4] = source[r..r + 4].try_into().unwrap();
            let mut data = source[at..at + len].to_vec();
            if &tag == b"OS/2" && data.len() >= 6 {
                data[4..6].copy_from_slice(&weight_class.to_be_bytes());
            }
            (tag, data)
        })
        .filter(|(tag, _)| tag != b"name")
        .collect();
    tables.push((*b"name", name));
    tables.push((*b"fvar", fvar));
    tables.sort_by_key(|(tag, _)| *tag);

    let mut out = source[0..4].to_vec();
    for n in [tables.len() as u16, 0, 0, 0] {
        out.extend(n.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

#[test]
fn variable_faces_without_wght_axis_compare_face_weight() {
    let reg_only = "Width Only Reg Test";
    let pair = "Width Pair Test";
    {
        let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if !text.fonts.has_family(reg_only) {
            text.fonts.register_font_data(width_only_test_font(reg_only, "Regular", "Regular", 400));
        }
        if !text.fonts.has_family(pair) {
            text.fonts.register_font_data(width_only_test_font(pair, "Regular", "Regular", 400));
            text.fonts.register_font_data(width_only_test_font(pair, "Bold", "Bold", 700));
        }
    }

    // Only a Regular (400) width-variable face is installed: Bold (700) must stay unnamed rather
    // than adopting `WidthOnlyRegTest-Regular` (or its Condensed named instance) and losing Bold.
    let mut bold_missing = CharStyle::default();
    apply_char_props(&mut bold_missing, &json!({"font": reg_only, "weight": 700}));
    assert_eq!(bold_missing.weight, 700);
    assert_eq!(bold_missing.postscript_name, None);

    let mut bold_condensed = CharStyle { variations: vec![FontVariation { axis: "wdth".into(), value: 75.0 }], ..Default::default() };
    apply_char_props(&mut bold_condensed, &json!({"font": reg_only, "weight": 700}));
    assert_eq!(bold_condensed.postscript_name, None);

    let mut reg = CharStyle::default();
    apply_char_props(&mut reg, &json!({"font": reg_only, "weight": 400}));
    assert_eq!(reg.postscript_name.as_deref(), Some("WidthOnlyRegTest-Regular"));

    // When both Regular (400) and Bold (700) width-variable faces exist, Bold selects the Bold face.
    let mut bold_pair = CharStyle::default();
    apply_char_props(&mut bold_pair, &json!({"font": pair, "weight": 700}));
    assert_eq!(bold_pair.postscript_name.as_deref(), Some("WidthPairTest-Bold"));

    // An unsupported `wght` variation edit on a width-only Bold face must keep weight 700 and its identity.
    apply_char_props(&mut bold_pair, &json!({"variations": {"wght": 650}}));
    assert_eq!(bold_pair.weight, 700);
    assert_eq!(bold_pair.postscript_name.as_deref(), Some("WidthPairTest-Bold"));
}

#[test]
fn clearing_weight_variation_restores_face_baseline_while_width_edit_materializes_weight() {
    let family = "Clear Axis Test";
    {
        let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if !text.fonts.has_family(family) {
            text.fonts.register_font_data(psd_test_font(family, true));
        }
    }
    let mut style = CharStyle::default();
    apply_char_props(&mut style, &json!({"font": family}));
    apply_char_props(&mut style, &json!({"variations": {"wght": 650}}));
    assert_eq!(style.weight, 650);
    assert!(style.variations.iter().any(|v| v.axis == "wght" && v.value == 650.0));

    // Setting `wght: null` must clear the override and restore the face's baseline weight (400).
    apply_char_props(&mut style, &json!({"variations": {"wght": null}}));
    assert_eq!(style.weight, 400);
    assert!(style.variations.iter().all(|v| v.axis != "wght"), "{:?}", style.variations);
    assert_eq!(style.postscript_name.as_deref(), Some("ClearAxisTest-Regular"));

    // A width-only edit after a CSS weight change still materializes the non-default `wght`.
    apply_char_props(&mut style, &json!({"weight": 700}));
    apply_char_props(&mut style, &json!({"variations": {"wdth": 80}}));
    assert_eq!(style.weight, 700);
    assert!(style.variations.iter().any(|v| v.axis == "wght" && v.value == 700.0), "{:?}", style.variations);
    assert!(style.variations.iter().any(|v| v.axis == "wdth" && v.value == 80.0), "{:?}", style.variations);
}

#[test]
fn picking_named_instance_clears_stale_wght_and_opsz_overrides() {
    let family = "Opsz Instance Test";
    let source = photocraft_text::fonts::INTER_REGULAR.as_slice();
    let fixed = |v: f32| ((v * 65536.0).round() as i32).to_be_bytes();
    let names = [
        (1u16, family),
        (2, "Regular"),
        (6, "OpszInstanceTest-Regular"),
        (16, family),
        (256, "Weight"),
        (257, "Optical Size"),
        (258, "Bold"),
        (259, "Display"),
    ];
    let mut name = Vec::new();
    let mut strings = Vec::new();
    for v in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        name.extend(v.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            name.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    name.extend(strings);
    let mut fvar = Vec::new();
    for n in [1u16, 0, 16, 2, 2, 20, 2, 14] {
        fvar.extend(n.to_be_bytes());
    }
    for (tag, min, default, max, name_id) in [(b"wght", 100.0, 400.0, 900.0, 256u16), (b"opsz", 8.0, 14.0, 144.0, 257)] {
        fvar.extend(tag);
        for v in [min, default, max] {
            fvar.extend(fixed(v));
        }
        fvar.extend([0, 0]);
        fvar.extend(name_id.to_be_bytes());
    }
    for (subfamily, coords) in [(258u16, [700.0, 14.0]), (259, [400.0, 72.0])] {
        fvar.extend(subfamily.to_be_bytes());
        fvar.extend([0, 0]);
        for v in coords {
            fvar.extend(fixed(v));
        }
        fvar.extend(0xFFFFu16.to_be_bytes());
    }
    let count = u16::from_be_bytes(source[4..6].try_into().unwrap()) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
        .map(|i| {
            let r = 12 + i * 16;
            let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
            (source[r..r + 4].try_into().unwrap(), source[at..at + len].to_vec())
        })
        .filter(|(tag, _)| tag != b"name")
        .collect();
    tables.push((*b"name", name));
    tables.push((*b"fvar", fvar));
    tables.sort_by_key(|(tag, _)| *tag);
    let mut out = source[0..4].to_vec();
    for n in [tables.len() as u16, 0, 0, 0] {
        out.extend(n.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    {
        let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if !text.fonts.has_family(family) {
            text.fonts.register_font_data(out);
        }
    }

    let mut style = CharStyle::default();
    apply_char_props(&mut style, &json!({"font": family}));
    apply_char_props(&mut style, &json!({"variations": {"wght": 650, "opsz": 48}}));
    // Picking "Bold" (wght=700, default opsz=14) clears both stale wght=650 and stale opsz=48
    // while keeping postscript_name unset for automatic optical size. Exporting without explicit
    // `opsz` uses a coordinate name (`_700wght`) rather than `OpszInstanceTest-Bold` so reopening
    // does not materialize `opsz=14` and disable automatic optical sizing.
    apply_char_props(&mut style, &json!({"fontStyle": "Bold"}));
    assert_eq!(style.weight, 700);
    assert!(style.variations.is_empty(), "{:?}", style.variations);
    assert_eq!(style.postscript_name, None);
    let export_ps = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.export_postscript(&style);
    assert_eq!(export_ps.as_deref(), Some("OpszInstanceTest_700wght"));

    // At default weight with no explicit `opsz` override (e.g. 72 pt automatic optical sizing),
    // export falls back to the base face (`OpszInstanceTest-Regular`) instead of a named instance
    // whose explicit `opsz` would lock optical size on reopen.
    let auto_regular = CharStyle { font_family: family.into(), size_pt: 72.0, weight: 400, ..Default::default() };
    let export_regular = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.export_postscript(&auto_regular);
    assert_eq!(export_regular.as_deref(), Some("OpszInstanceTest-Regular"));

    // Picking "Display" (wght=400, opsz=72 != default 14) stores opsz=72 and clears stale wght;
    // with explicit `opsz=72`, export matches the named instance `OpszInstanceTest-Display`.
    apply_char_props(&mut style, &json!({"variations": {"wght": 650}}));
    apply_char_props(&mut style, &json!({"font": "OpszInstanceTest-Display"}));
    assert_eq!(style.weight, 400);
    assert_eq!(style.variations, vec![FontVariation { axis: "opsz".into(), value: 72.0 }]);
    let mut unnamed_display = style.clone();
    unnamed_display.postscript_name = None;
    let export_display = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.export_postscript(&unnamed_display);
    assert_eq!(export_display.as_deref(), Some("OpszInstanceTest-Display"));
}

/// Major 1 + Arch Minor: in a family with an upright weight-only variable face followed by an
/// upright weight+width variable face, editing `variations.wght` after selecting the second face's
/// `Light Condensed` instance must keep ownership on the width-capable second face, and exporting
/// an unnamed run with a custom `wdth` must not lock onto the weight-only first face.
#[test]
fn multi_variable_face_family_retains_width_capable_owner_on_weight_edit_and_export() {
    let family = "TwoVarFacesTest";
    {
        let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if !eng.fonts.has_family(family) {
            let build = |prefix: &str, with_wdth: bool| -> Vec<u8> {
                let source = photocraft_text::fonts::INTER_REGULAR.as_slice();
                let fixed = |v: f32| ((v * 65536.0).round() as i32).to_be_bytes();
                let face_ps = format!("{prefix}-Regular");
                let names = [
                    (1u16, family),
                    (2, "Regular"),
                    (6, face_ps.as_str()),
                    (16, family),
                    (25, prefix),
                    (256, "Weight"),
                    (257, "Width"),
                    (258, "Bold"),
                    (259, "Light Condensed"),
                ];
                let mut name = Vec::new();
                let mut strings = Vec::new();
                for v in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
                    name.extend(v.to_be_bytes());
                }
                for (id, value) in names {
                    let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
                    for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
                        name.extend(n.to_be_bytes());
                    }
                    strings.extend(encoded);
                }
                name.extend(strings);

                let axis_count: u16 = if with_wdth { 2 } else { 1 };
                let inst_count: u16 = if with_wdth { 2 } else { 1 };
                let inst_size: u16 = 4 + axis_count * 4;
                let mut fvar = Vec::new();
                for n in [1u16, 0, 16, 2, axis_count, 20, inst_count, inst_size] {
                    fvar.extend(n.to_be_bytes());
                }
                fvar.extend(b"wght");
                for v in [100.0f32, 400.0, 900.0] {
                    fvar.extend(fixed(v));
                }
                fvar.extend([0, 0]);
                fvar.extend(256u16.to_be_bytes());
                if with_wdth {
                    fvar.extend(b"wdth");
                    for v in [75.0f32, 100.0, 125.0] {
                        fvar.extend(fixed(v));
                    }
                    fvar.extend([0, 0]);
                    fvar.extend(257u16.to_be_bytes());
                    for (subfamily, coords) in [(258u16, [700.0f32, 100.0]), (259, [300.0, 75.0])] {
                        fvar.extend(subfamily.to_be_bytes());
                        fvar.extend([0, 0]);
                        for v in coords {
                            fvar.extend(fixed(v));
                        }
                    }
                } else {
                    fvar.extend(258u16.to_be_bytes());
                    fvar.extend([0, 0]);
                    fvar.extend(fixed(700.0));
                }

                let count = u16::from_be_bytes(source[4..6].try_into().unwrap()) as usize;
                let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
                    .map(|i| {
                        let r = 12 + i * 16;
                        let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
                        let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
                        (source[r..r + 4].try_into().unwrap(), source[at..at + len].to_vec())
                    })
                    .filter(|(tag, _)| tag != b"name" && tag != b"fvar")
                    .collect();
                tables.push((*b"name", name));
                tables.push((*b"fvar", fvar));
                tables.sort_by_key(|(tag, _)| *tag);
                let mut out = source[0..4].to_vec();
                for n in [tables.len() as u16, 0, 0, 0] {
                    out.extend(n.to_be_bytes());
                }
                let mut at = 12 + 16 * tables.len();
                for (tag, data) in &tables {
                    out.extend(tag);
                    out.extend(0u32.to_be_bytes());
                    out.extend((at as u32).to_be_bytes());
                    out.extend((data.len() as u32).to_be_bytes());
                    at += data.len().next_multiple_of(4);
                }
                for (_, data) in &tables {
                    out.extend(data);
                    out.resize(out.len().next_multiple_of(4), 0);
                }
                out
            };
            eng.fonts.register_font_data(build("TwoVarWght", false));
            eng.fonts.register_font_data(build("TwoVarFlex", true));
        }
    }

    // Major 1: pick second face's Light Condensed (`postscript_name: None`, `font_style: "Light Condensed"`),
    // then move `wght` slider to 650 — must stay on `TwoVarFlex` and preserve `wdth=75`.
    let mut style = CharStyle::default();
    apply_char_props(&mut style, &json!({"font": family}));
    apply_char_props(&mut style, &json!({"fontStyle": "Light Condensed"}));
    assert_eq!(style.postscript_name, None);
    assert_eq!(style.variations, vec![FontVariation { axis: "wdth".into(), value: 75.0 }]);
    apply_char_props(&mut style, &json!({"variations": {"wght": 650}}));
    assert_eq!(style.weight, 650);
    assert!(style.variations.contains(&FontVariation { axis: "wdth".into(), value: 75.0 }), "{:?}", style.variations);
    assert!(
        style.postscript_name.as_deref().is_some_and(|ps| ps.starts_with("TwoVarFlex")),
        "expected width-capable second face, got {:?}",
        style.postscript_name
    );

    // Arch Minor: unnamed run at weight=700 with custom `wdth=80` must export on `TwoVarFlex`,
    // never locking onto `TwoVarWght-Bold` which has no width axis.
    let unnamed_narrow =
        CharStyle { font_family: family.into(), weight: 700, variations: vec![FontVariation { axis: "wdth".into(), value: 80.0 }], ..Default::default() };
    let exported = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.export_postscript(&unnamed_narrow);
    assert_eq!(exported.as_deref(), Some("TwoVarFlex_700wght_80wdth"));
}

#[test]
fn exact_static_face_does_not_load_variable_sibling_instance_axes() {
    let family = "Static Sibling Test";
    let static_bold = {
        let mut bytes = psd_test_font(family, false);
        // Replace Static PS/subfamily with "Mixed-Bold" / "Bold" and weight 700.
        let source = photocraft_text::fonts::INTER_REGULAR.as_slice();
        let names = [(1u16, family), (2, "Bold"), (6, "Mixed-Bold"), (16, family)];
        let mut name = Vec::new();
        let mut strings = Vec::new();
        for v in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
            name.extend(v.to_be_bytes());
        }
        for (id, value) in names {
            let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
                name.extend(n.to_be_bytes());
            }
            strings.extend(encoded);
        }
        name.extend(strings);
        let count = u16::from_be_bytes(source[4..6].try_into().unwrap()) as usize;
        let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
            .map(|i| {
                let r = 12 + i * 16;
                let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
                let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
                let tag: [u8; 4] = source[r..r + 4].try_into().unwrap();
                let mut data = source[at..at + len].to_vec();
                if &tag == b"OS/2" && data.len() >= 6 {
                    data[4..6].copy_from_slice(&700u16.to_be_bytes());
                }
                (tag, data)
            })
            .filter(|(tag, _)| tag != b"name")
            .collect();
        tables.push((*b"name", name));
        tables.sort_by_key(|(tag, _)| *tag);
        bytes.clear();
        bytes.extend(&source[0..4]);
        for n in [tables.len() as u16, 0, 0, 0] {
            bytes.extend(n.to_be_bytes());
        }
        let mut at = 12 + 16 * tables.len();
        for (tag, data) in &tables {
            bytes.extend(tag);
            bytes.extend(0u32.to_be_bytes());
            bytes.extend((at as u32).to_be_bytes());
            bytes.extend((data.len() as u32).to_be_bytes());
            at += data.len().next_multiple_of(4);
        }
        for (_, data) in &tables {
            bytes.extend(data);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
        }
        bytes
    };
    // Variable sibling in the same family whose derived "Bold" instance has wdth=75 (not default 100).
    let var_sibling = width_only_test_font(family, "Bold", "Alternate", 700);
    {
        let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if !text.fonts.has_family(family) {
            text.fonts.register_font_data(static_bold);
            text.fonts.register_font_data(var_sibling);
        }
    }
    let mut style = CharStyle::default();
    apply_char_props(&mut style, &json!({"font": "Mixed-Bold"}));
    assert_eq!(style.font_family, family);
    assert_eq!(style.postscript_name.as_deref(), Some("Mixed-Bold"));
    assert!(style.variations.is_empty(), "exact static face must not copy variable sibling axes: {:?}", style.variations);
}

#[test]
fn axis_edits_stay_on_the_owning_variable_face_beside_a_static_face() {
    let family = "Mixed Axis Test";
    {
        let mut text = photocraft_text::shared().lock().unwrap();
        if !text.fonts.has_family(family) {
            text.fonts.register_font_data(psd_test_font(family, false));
            text.fonts.register_font_data(psd_test_font(family, true));
        }
        assert_eq!(text.fonts.faces(family).len(), 2);
    }
    let mut style = CharStyle { font_family: family.into(), ..Default::default() };
    apply_char_props(&mut style, &json!({"fontStyle": "Light Condensed"}));
    apply_char_props(&mut style, &json!({"variations": {"wght": 400, "wdth": 80}}));
    let mut text = photocraft_text::shared().lock().unwrap();
    let ps = style.postscript_name.as_deref().unwrap();
    let instance = text.fonts.instance_by_postscript(family, ps).expect("edited coordinates identify the variable face");
    let faces = text.fonts.faces(family);
    assert_eq!(faces[instance.face_index].postscript_name.as_deref(), Some("MixedAxisTest-Regular"));
    assert!(instance.axes.contains(&("wdth".into(), 80.0)));
}
