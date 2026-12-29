//! #28285: Load Default Type Styles and saved styles whose names the document already has.

use photocraft_doc::text::{ParagraphRun, ParagraphStyle};
use photocraft_doc::text_styles::{BASIC_PARAGRAPH, CharacterStyleDef, NO_CHARACTER_STYLE, ParagraphStyleDef};
use photocraft_doc::{LayerContent, LayerId, TextLayer, TextStyles};
use serde_json::{Value, json};

use crate::Session;

const LOAD: &str = "type.loadDefaultTypeStyles";

fn char_def(id: u32, name: &str, size: f32) -> CharacterStyleDef {
    CharacterStyleDef { id, name: name.into(), attrs: json!({"size_pt": size}).as_object().unwrap().clone(), ..Default::default() }
}

fn para_def(id: u32, name: &str, indent: f32) -> ParagraphStyleDef {
    let para_attrs = json!({"start_indent_pt": indent}).as_object().unwrap().clone();
    ParagraphStyleDef { id, name: name.into(), para_attrs, ..Default::default() }
}

/// The saved set has "Big", "New", "Head" and "Fresh"; the document has "Big" and "Head", which the text of the
/// returned layer uses. A second type layer, as read from a file, uses no style.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let imported = LayerId(s.execute("type.create", json!({"text": "Def", "x": 10, "y": 90})).unwrap()["layer"].as_u64().unwrap());
    let layer = LayerId(s.execute("type.create", json!({"text": "Abc", "x": 10, "y": 60})).unwrap()["layer"].as_u64().unwrap());
    s.default_type_styles = Some(TextStyles {
        // The two implicit names never count.
        character: vec![char_def(1, "Big", 48.0), char_def(2, "New", 30.0), char_def(3, NO_CHARACTER_STYLE, 9.0)],
        paragraph: vec![para_def(1, "Head", 30.0), para_def(2, "Fresh", 5.0), para_def(3, BASIC_PARAGRAPH, 9.0)],
        ..Default::default()
    });
    s.edit("styles", |doc, _| {
        doc.text_styles.character = vec![char_def(5, "Big", 20.0), char_def(6, NO_CHARACTER_STYLE, 7.0)];
        doc.text_styles.paragraph = vec![para_def(8, "Head", 10.0), para_def(9, BASIC_PARAGRAPH, 7.0)];
        let LayerContent::Text(t) = &mut doc.layer_mut(imported).unwrap().content else { panic!("type") };
        // The file's paragraph run covers the closing paragraph mark too.
        t.paragraphs = vec![ParagraphRun { len: t.text.len() + 1, style: ParagraphStyle::default() }];
        t.cache_from_file = Some(true);
        let LayerContent::Text(t) = &mut doc.layer_mut(layer).unwrap().content else { panic!("type") };
        for run in &mut t.runs {
            (run.style.style_sheet, run.style.size_pt) = (Some(5), 20.0);
        }
        for run in &mut t.paragraphs {
            (run.style.style_sheet, run.style.start_indent_pt) = (Some(8), 10.0);
        }
        Ok(())
    })
    .unwrap();
    (s, layer)
}

/// The size and the indent the text shows.
fn look(s: &Session, layer: LayerId) -> (f32, f32) {
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(layer).unwrap().content else { panic!("type") };
    (t.char_runs()[0].style.size_pt, t.paragraph_runs()[0].style.start_indent_pt)
}

/// The pixels the text shows.
fn cache(s: &Session, layer: LayerId) -> Option<photocraft_raster::Surface> {
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(layer).unwrap().content else { panic!("type") };
    t.cache.clone()
}

/// The type layer that uses none of the styles.
fn imported(s: &Session) -> TextLayer {
    let doc = &s.active().unwrap().doc;
    let texts = doc.walk().into_iter().filter_map(|(_, _, l)| if let LayerContent::Text(t) = &l.content { Some(t) } else { None });
    texts.into_iter().find(|t| t.text == "Def").unwrap().clone()
}

fn has(s: &Session, name: &str) -> bool {
    let styles = &s.active().unwrap().doc.text_styles;
    styles.character.iter().any(|d| d.name == name) || styles.paragraph.iter().any(|d| d.name == name)
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn each_kind_follows_its_own_answer() {
    // paragraph, character; then the look, the history states added, and whether "Fresh" and "New" came in.
    for (paragraph, character, expected, states, fresh, new) in [
        ("replace", "replace", (48.0, 30.0), 2, true, true),
        ("cancel", "replace", (48.0, 10.0), 1, false, true),
        ("replace", "cancel", (20.0, 30.0), 1, true, false),
        ("skip", "skip", (20.0, 10.0), 0, true, true),
    ] {
        let what = format!("{paragraph}, {character}");
        let (mut s, layer) = session();
        let (before, unrelated, drawn) = (past(&s), imported(&s), cache(&s, layer));
        // A caller's coalesce key does not join the two states.
        let r = s.execute(LOAD, json!({"paragraph": paragraph, "character": character, "coalesce": "k"})).unwrap();
        assert_eq!(look(&s, layer), expected, "{what}: {r}");
        assert_eq!((past(&s) - before, has(&s, "Fresh"), has(&s, "New")), (states, fresh, new), "{what}: {r}");
        assert!(imported(&s) == unrelated, "{what}: text that uses none of the styles keeps its pixels and runs");
        // The implicit names are not asked about, so they are not reported as kept either.
        assert!(!r["skipped"].to_string().contains(NO_CHARACTER_STYLE) && !r["skipped"].to_string().contains(BASIC_PARAGRAPH), "{what}: {r}");
        assert!(cache(&s, layer).is_some(), "{what}: the text has pixels");
        assert_eq!(cache(&s, layer) != drawn, states > 0, "{what}: the text is drawn again when its style changed");
        let labels: Vec<&str> = [(paragraph, "Modify named Paragraph Style"), (character, "Modify named Character Style")]
            .into_iter()
            .filter_map(|(answer, label)| (answer == "replace").then_some(label))
            .collect();
        let entries = s.active().unwrap().history.entries();
        assert_eq!(entries[entries.len() - states..], labels[..], "{what}: {entries:?}");
        for _ in 0..states {
            assert!(s.undo());
        }
        assert_eq!(look(&s, layer), (20.0, 10.0), "{what}: Undo brings the old attributes back");
    }
}

#[test]
fn a_missing_answer_refuses_the_whole_load() {
    let (mut s, _) = session();
    let doc = s.active().unwrap().doc.clone();
    for p in [json!({}), json!({"paragraph": "replace"}), json!({"paragraph": "replace", "character": "keep"})] {
        let refused = s.execute(LOAD, p.clone());
        assert!(refused.is_err(), "{p}: {refused:?}");
        assert_eq!(s.active().unwrap().doc, doc, "{p}");
    }
    // The implicit names don't count as new either when the document does not store them.
    s.edit("lists", |doc, _| {
        doc.text_styles.character.retain(|d| d.name != NO_CHARACTER_STYLE);
        doc.text_styles.paragraph.retain(|d| d.name != BASIC_PARAGRAPH);
        Ok(())
    })
    .unwrap();
    let error = s.execute(LOAD, Value::Null).unwrap_err().to_string();
    for kind in ["paragraph", "character"] {
        assert!(error.contains(&format!("{kind} styles to load: 1 whose names the document already has, 1 new")), "{error}");
    }
}

/// Cancel loads nothing of its kind also on a document that has none of the saved names, where a recorded step meets
/// no clash; Skip and Replace have nothing to answer there.
#[test]
fn cancel_holds_where_no_name_clashes() {
    let (mut s, _) = session();
    s.edit("lists", |doc, _| {
        doc.text_styles.character.retain(|d| d.name != "Big");
        Ok(())
    })
    .unwrap();
    let before = past(&s);
    let reply = s.execute(LOAD, json!({"paragraph": "skip", "character": "cancel"})).unwrap();
    assert!(!has(&s, "Big") && !has(&s, "New"), "{reply}");
    assert!(has(&s, "Fresh"), "{reply}");
    assert_eq!(past(&s), before, "{reply}");
    let reply = s.execute(LOAD, json!({"paragraph": "skip", "character": "replace"})).unwrap();
    assert!(has(&s, "Big") && has(&s, "New"), "{reply}");
}

/// A step recorded before the answers existed, or read from an ATN file, carries none: played in an action it keeps
/// the document's styles and adds the new ones, as it did, while the same call outside an action is refused.
#[test]
fn an_action_step_without_answers_skips() {
    let (mut s, layer) = session();
    let (doc, looks) = (s.active().unwrap().doc.clone(), look(&s, layer));
    assert!(s.execute(LOAD, json!({})).is_err());
    s.recording.playing = 1;
    assert!(!crate::type_extra_cmds::default_styles_load_replaces(&s, &json!({})));
    let reply = s.execute(LOAD, json!({})).unwrap();
    s.recording.playing = 0;
    assert_eq!(reply["loaded"], true, "{reply}");
    assert_eq!(reply["replaced"], json!({"character": [], "paragraph": []}), "{reply}");
    let styles = &s.active().unwrap().doc.text_styles;
    assert!(styles.character.iter().any(|d| d.name == "New") && styles.paragraph.iter().any(|d| d.name == "Fresh"));
    assert_eq!(look(&s, layer), looks);
    assert_eq!(styles.character[0], doc.text_styles.character[0]);
}

/// Text the saved size makes too large to draw must not turn invisible: the whole load is refused.
#[test]
fn a_replace_that_cannot_be_drawn_changes_nothing() {
    let (mut s, _) = session();
    s.default_type_styles.as_mut().unwrap().character[0] = char_def(1, "Big", 1e8);
    let (doc, states) = (s.active().unwrap().doc.clone(), past(&s));
    let answers = json!({"paragraph": "replace", "character": "replace"});
    assert!(!crate::type_extra_cmds::default_styles_load_replaces(&s, &answers), "an open type mask must not end for it");
    let error = s.execute(LOAD, answers).unwrap_err().to_string();
    assert!(error.contains("too large to draw") && error.contains("Abc"), "{error}");
    assert_eq!((&s.active().unwrap().doc, past(&s)), (&doc, states));
}

/// A Replace does not change the text of a type layer under Lock All, its own or a group's: the load is refused as a
/// whole. A locked layer that uses no replaced style does not stop it, and nor does Skip.
#[test]
fn a_replace_does_not_change_a_locked_layer() {
    let lock_own = |s: &mut Session, layer: LayerId| {
        s.edit("lock", |doc, _| {
            doc.layer_mut(layer).unwrap().locks.all = true;
            Ok(())
        })
        .unwrap();
    };
    let lock_group = |s: &mut Session, _: LayerId| {
        s.execute("layer.groupLayers", json!({})).unwrap();
        let group = s.active().unwrap().active_layer.unwrap();
        assert!(s.active().unwrap().doc.layer(group).unwrap().is_group(), "fixture: the new group is the target");
        s.edit("lock", |doc, _| {
            doc.layer_mut(group).unwrap().locks.all = true;
            Ok(())
        })
        .unwrap();
    };
    for (how, lock) in [("its own lock", &lock_own as &dyn Fn(&mut Session, LayerId)), ("its group's lock", &lock_group)] {
        for answers in [json!({"paragraph": "replace", "character": "skip"}), json!({"paragraph": "skip", "character": "replace"})] {
            let (mut s, layer) = session();
            lock(&mut s, layer);
            let (doc, states) = (s.active().unwrap().doc.clone(), past(&s));
            assert!(!crate::type_extra_cmds::default_styles_load_replaces(&s, &answers), "{how}: an open type mask must not end for it");
            let error = s.execute(LOAD, answers.clone()).unwrap_err().to_string();
            assert!(error.contains("is locked"), "{how}, {answers}: {error}");
            assert_eq!((&s.active().unwrap().doc, past(&s)), (&doc, states), "{how}, {answers}: nothing changes");
        }
        // Skip changes no text, so it loads under the lock.
        let (mut s, layer) = session();
        lock(&mut s, layer);
        let looks = look(&s, layer);
        s.execute(LOAD, json!({"paragraph": "skip", "character": "skip"})).unwrap();
        assert!(has(&s, "Fresh") && has(&s, "New"), "{how}");
        assert_eq!(look(&s, layer), looks, "{how}");
    }
}

/// A locked layer the replaced styles leave as it is does not stop a Replace.
#[test]
fn a_locked_layer_that_uses_no_replaced_style_does_not_stop_a_replace() {
    let (mut s, layer) = session();
    let other = LayerId(s.execute("type.create", json!({"text": "Locked", "x": 10, "y": 30})).unwrap()["layer"].as_u64().unwrap());
    s.edit("lock", |doc, _| {
        doc.layer_mut(other).unwrap().locks.all = true;
        Ok(())
    })
    .unwrap();
    let text_of = |s: &Session| match &s.active().unwrap().doc.layer(other).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        _ => panic!("type"),
    };
    let kept = text_of(&s);
    s.execute(LOAD, json!({"paragraph": "replace", "character": "replace"})).unwrap();
    assert_eq!(look(&s, layer), (48.0, 30.0), "the unlocked text follows the Replace");
    assert!(text_of(&s) == kept, "the locked layer is as it was");
}

/// A pixel layer with a floating selection, the active layer.
fn float(s: &mut Session) {
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    // An empty layer's pixels cannot float (#27188); its mask can.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    assert!(s.active().unwrap().floating.is_some(), "fixture: the piece floats");
}

/// A load refused for a missing answer or for text too large to draw leaves a floating selection floating: no drop,
/// no history state.
#[test]
fn a_refused_load_leaves_a_floating_selection_floating() {
    for (answers, too_large) in [(json!({}), false), (json!({"paragraph": "skip"}), false), (json!({"paragraph": "skip", "character": "replace"}), true)] {
        let (mut s, _) = session();
        if too_large {
            s.default_type_styles.as_mut().unwrap().character[0] = char_def(1, "Big", 1e8);
        }
        float(&mut s);
        let (doc, states) = (s.active().unwrap().doc.clone(), past(&s));
        let refused = s.execute(LOAD, answers.clone());
        assert!(refused.is_err(), "{answers}: {refused:?}");
        let st = s.active().unwrap();
        assert!(st.floating.is_some(), "{answers}: the piece dropped");
        assert_eq!((&st.doc, past(&s)), (&doc, states), "{answers}");
    }
}

/// Cancel for both kinds loads nothing, so the piece stays and no history state is added.
#[test]
fn a_cancelled_load_leaves_a_floating_selection_floating() {
    let (mut s, _) = session();
    float(&mut s);
    let (doc, states) = (s.active().unwrap().doc.clone(), past(&s));
    let reply = s.execute(LOAD, json!({"paragraph": "cancel", "character": "cancel"})).unwrap();
    assert_eq!(reply["loaded"], false, "{reply}");
    assert!(s.active().unwrap().floating.is_some(), "the piece dropped");
    assert_eq!((&s.active().unwrap().doc, past(&s)), (&doc, states));
}

/// A load that can run still drops the piece, as every command does.
#[test]
fn a_load_that_runs_drops_the_floating_selection() {
    let (mut s, _) = session();
    float(&mut s);
    s.execute(LOAD, json!({"paragraph": "skip", "character": "skip"})).unwrap();
    assert!(s.active().unwrap().floating.is_none());
}

/// No free style id in the document, or in a state Undo can return to, refuses the load before it adds or replaces
/// anything, and the editor learns that no step is recorded.
#[test]
fn a_style_id_that_is_not_free_refuses_the_load_before_anything_changes() {
    for in_history_only in [false, true] {
        let (mut s, _) = session();
        let set_id = |s: &mut Session, id: u32| {
            s.edit("id", |doc, _| {
                doc.text_styles.paragraph[0].id = id;
                Ok(())
            })
            .unwrap();
        };
        set_id(&mut s, u32::MAX);
        if in_history_only {
            set_id(&mut s, 8);
        }
        let (doc, states) = (s.active().unwrap().doc.clone(), past(&s));
        let answers = json!({"paragraph": "replace", "character": "replace"});
        assert!(!crate::type_extra_cmds::default_styles_load_replaces(&s, &answers), "{in_history_only}: the open mask must not end");
        let error = s.execute(LOAD, answers).unwrap_err().to_string();
        assert!(error.contains("no free text style id"), "{in_history_only}: {error}");
        assert_eq!((&s.active().unwrap().doc, past(&s)), (&doc, states), "{in_history_only}");
    }
}
