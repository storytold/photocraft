//! Bulleted and numbered paragraph lists through `type.setStyle` (#6725): a list item's marker is
//! drawn before its text, is not part of the text, and Enter in a list item continues the list.

use photocraft_doc::text::{ListStyle, Numbering};
use photocraft_doc::{LayerContent, TextLayer};
use photocraft_engine::Session;
use serde_json::{Value, json};

fn fixture() -> (Session, u64) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 240, "background": "white"})).unwrap();
    let id = s.execute("type.create", json!({"text": "One\nTwo", "x": 20, "y": 80, "size": 24, "font": "Inter"})).unwrap()["layer"].as_u64().unwrap();
    (s, id)
}

fn text(s: &Session, id: u64) -> TextLayer {
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!("not type") };
    t.clone()
}

/// The laid-out width of each line of the layer.
fn widths(s: &mut Session, id: u64) -> Vec<f64> {
    let info = s.execute("type.info", json!({"layer": id})).unwrap();
    info["lines"].as_array().unwrap().iter().map(|l| l["x1"].as_f64().unwrap() - l["x0"].as_f64().unwrap()).collect()
}

#[test]
fn a_list_item_draws_its_marker_without_changing_the_text() {
    let (mut s, id) = fixture();
    let plain = widths(&mut s, id);
    // The second paragraph only.
    s.execute("type.setStyle", json!({"layer": id, "range": [4, 7], "list": {"numbering": "lowerRoman", "suffix": ")", "start": 3}})).unwrap();
    let t = text(&s, id);
    assert_eq!(t.text, "One\nTwo", "the marker is not text");
    let paras = t.paragraph_runs();
    assert_eq!(paras[0].style.list, None);
    assert_eq!(paras[1].style.list, Some(ListStyle { start: 3, ..ListStyle::numbered(Numbering::LowerRoman, ")") }));
    let listed = widths(&mut s, id);
    assert_eq!(listed[0], plain[0], "the first paragraph is no list item");
    assert!(listed[1] > plain[1], "the marker widens its line: {listed:?} {plain:?}");
    // No list again: the line is as it was.
    s.execute("type.setStyle", json!({"layer": id, "list": "none"})).unwrap();
    assert!(text(&s, id).paragraph_runs().iter().all(|p| p.style.list.is_none()));
    assert_eq!(widths(&mut s, id), plain);
}

#[test]
fn enter_in_a_list_item_continues_the_list() {
    let (mut s, id) = fixture();
    s.execute("type.setStyle", json!({"layer": id, "list": "bullet"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 7, "end": 7, "text": "\nThree"}})).unwrap();
    let t = text(&s, id);
    assert_eq!(t.text, "One\nTwo\nThree");
    // One paragraph run may cover several paragraphs: each paragraph takes the run it starts in.
    let runs = t.paragraph_runs();
    let style_at = |at: usize| {
        let mut end = 0;
        runs.iter().find(|r| {
            end += r.len;
            at < end
        })
    };
    for at in [0, 4, 8] {
        assert_eq!(style_at(at).and_then(|r| r.style.list.clone()), Some(ListStyle::default()), "paragraph at {at}");
    }
}

#[test]
fn an_unknown_list_is_refused_and_changes_nothing() {
    let (mut s, id) = fixture();
    let before = text(&s, id).paragraphs;
    for list in [
        json!("checkbox"),
        json!({"numbering": "greek"}),
        json!({"bullet": ""}),
        json!({"bullet": "*", "numbering": "decimal"}),
        json!(7),
        // Line and paragraph separators would put the marker on a line of its own.
        json!({"bullet": "*\u{2028}"}),
        json!({"numbering": "decimal", "suffix": ".\u{2029}"}),
        // A control character would be shaped as a glyph of its own.
        json!({"bullet": "\t"}),
        json!({"numbering": "decimal", "suffix": "\u{1b}"}),
        // A misspelt key or one that does not go with the marker is no list change.
        json!({"numbering": "decimal", "suffx": ")"}),
        json!({"bullet": "*", "suffix": ")"}),
        json!({"bullet": "*", "tier": 1, "colour": 1}),
        json!({"bullet": 7}),
        json!({"numbering": "decimal", "suffix": null}),
    ] {
        let refused: Value = json!({"layer": id, "list": list});
        assert!(s.execute("type.setStyle", refused.clone()).is_err(), "{refused}");
        assert_eq!(text(&s, id).paragraphs, before, "{refused}");
    }
}

#[test]
fn a_non_text_marker_is_not_reported_as_a_line_break() {
    let (mut s, id) = fixture();
    for list in [json!({"bullet": 7}), json!({"numbering": "decimal", "suffix": 3})] {
        let err = s.execute("type.setStyle", json!({"layer": id, "list": list})).unwrap_err().to_string();
        assert!(err.contains("must be text") && !err.contains("line"), "{err}");
    }
}

#[test]
fn a_paragraph_style_takes_the_set_style_list_form() {
    let (mut s, id) = fixture();
    let list = json!({"numbering": "lowerAlpha", "suffix": ")", "start": 3});
    s.execute("type.paragraphStyle.new", json!({"attrs": {"list": list}, "fromSelection": false, "apply": true, "layer": id})).unwrap();
    let want = Some(ListStyle { start: 3, ..ListStyle::numbered(Numbering::LowerAlpha, ")") });
    assert!(text(&s, id).paragraph_runs().iter().all(|p| p.style.list == want), "{:?}", text(&s, id).paragraph_runs());
    // An invalid list in the same form is refused, not read as the default bullet.
    let bad = json!({"attrs": {"list": {"numbering": "greek"}, "size": 30}, "fromSelection": false});
    assert!(s.execute("type.paragraphStyle.new", bad).is_err());
}

#[test]
fn a_paragraph_style_refuses_a_model_form_marker_of_more_than_one_line() {
    let (mut s, id) = fixture();
    let before = text(&s, id).paragraphs;
    for list in [
        // A misspelt or empty list object is no model form: it is not read as the default bullet.
        json!({"bulet": "*"}),
        json!({}),
        json!({"marker": {"Bullet": {"marker": "*\t"}}}),
        json!({"marker": {"Bullet": {"marker": "*\n"}}}),
        json!({"marker": {"Bullet": {"marker": ""}}}),
        json!({"marker": {"Numbered": {"numbering": "Decimal", "suffix": ".\u{2029}"}}}),
    ] {
        let refused = json!({"attrs": {"list": list}, "fromSelection": false, "apply": true, "layer": id});
        assert!(s.execute("type.paragraphStyle.new", refused.clone()).is_err(), "{refused}");
        assert_eq!(text(&s, id).paragraphs, before, "{refused}");
    }
    // A one-line marker in the same form is taken.
    let list = json!({"marker": {"Bullet": {"marker": "*"}}, "tier": 1});
    s.execute("type.paragraphStyle.new", json!({"attrs": {"list": list}, "fromSelection": false, "apply": true, "layer": id})).unwrap();
    let want = Some(ListStyle { tier: 1, ..ListStyle::bullet("*") });
    assert!(text(&s, id).paragraph_runs().iter().all(|p| p.style.list == want), "{:?}", text(&s, id).paragraph_runs());
}

/// Deleting all of the last paragraph's text keeps it a list item, so the next typed text is one.
#[test]
fn emptying_the_last_list_item_keeps_its_list() {
    let (mut s, id) = fixture();
    s.execute("type.setStyle", json!({"layer": id, "range": [4, 7], "list": "bullet"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 4, "end": 7, "text": ""}})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 4, "end": 4, "text": "Y"}})).unwrap();
    let t = text(&s, id);
    assert_eq!(t.text, "One\nY");
    let last = t.paragraph_runs().into_iter().last().unwrap();
    assert_eq!(last.style.list, Some(ListStyle::default()), "the emptied item is still a bullet");
}

/// A list set on the whole layer reaches the empty paragraph after a trailing line break, so the layer reads as one
/// list and the same button ends it again (#26175). A range that ends before that paragraph leaves it alone.
#[test]
fn a_whole_layer_list_reaches_the_empty_last_paragraph() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 240, "background": "white"})).unwrap();
    let id = s.execute("type.create", json!({"text": "One\nTwo\n", "x": 20, "y": 80, "size": 24, "font": "Inter"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.setStyle", json!({"layer": id, "list": "bullet"})).unwrap();
    let runs = text(&s, id).paragraph_runs();
    assert_eq!(runs.last().map(|r| r.len), Some(0), "the empty last paragraph has its own run: {runs:?}");
    assert!(runs.iter().all(|r| r.style.list == Some(ListStyle::default())), "{runs:?}");

    s.execute("type.setStyle", json!({"layer": id, "range": [4, 7], "list": "numbered"})).unwrap();
    let runs = text(&s, id).paragraph_runs();
    assert_eq!(runs.last().and_then(|r| r.style.list.clone()), Some(ListStyle::default()), "{runs:?}");

    s.execute("type.setStyle", json!({"layer": id, "list": "none"})).unwrap();
    assert!(text(&s, id).paragraph_runs().iter().all(|r| r.style.list.is_none()));
}

/// #31542: the kinsoku and mojikumi keys are stored per paragraph and reported, change no line, and the result says so.
#[test]
fn kinsoku_and_mojikumi_are_kept_per_paragraph_without_a_layout_change() {
    let (mut s, id) = fixture();
    let plain = widths(&mut s, id);
    let out = s.execute("type.setStyle", json!({"layer": id, "range": [4, 7], "kinsoku": "jisWeak", "mojikumi": "set2"})).unwrap();
    assert!(out["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().unwrap().contains("kinsoku"))), "{out}");
    let info = s.execute("type.info", json!({"layer": id})).unwrap();
    let sets = |i: usize| [&info["paragraphs"][i]["style"]["kinsoku"], &info["paragraphs"][i]["style"]["mojikumi"]];
    assert_eq!(sets(0), ["None", "None"]);
    assert_eq!(sets(1), ["JisWeak", "Set2"]);
    assert_eq!(widths(&mut s, id), plain);
    // A name that is no entry is refused and changes nothing.
    assert!(s.execute("type.setStyle", json!({"layer": id, "kinsoku": "strict"})).is_err());
    assert_eq!(s.execute("type.info", json!({"layer": id})).unwrap()["paragraphs"], info["paragraphs"]);
    // The names type.info reports are taken back.
    s.execute("type.setStyle", json!({"layer": id, "range": [0, 1], "kinsoku": sets(1)[0], "mojikumi": sets(1)[1]})).unwrap();
    let out = s.execute("type.info", json!({"layer": id})).unwrap();
    assert_eq!(out["paragraphs"][0]["style"]["kinsoku"], "JisWeak");
}

/// #31542: `type.edit` sets both keys on the paragraph of a replacement and says that the layout does not follow them.
#[test]
fn an_edit_sets_kinsoku_and_mojikumi_with_its_replacement_only() {
    let (mut s, id) = fixture();
    let warned = |out: &Value| out["warnings"].to_string().contains("kinsoku");
    let set = json!({"kinsoku": "jisMaximum", "mojikumi": "set3"});
    let out = s.execute("type.edit", json!({"layer": id, "paragraph": set})).unwrap();
    assert!(!warned(&out) && out["paragraphs"][0]["style"]["kinsoku"] == "None", "{out}");
    let out = s.execute("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 1, "text": "x"}, "paragraph": set})).unwrap();
    assert!(warned(&out), "{out}");
    let style = &out["paragraphs"][0]["style"];
    assert!(style["kinsoku"] == "JisMaximum" && style["mojikumi"] == "Set3", "{out}");
    let wrong = json!({"layer": id, "replace": {"start": 0, "end": 1, "text": "y"}, "paragraph": {"mojikumi": "set9"}});
    assert!(s.execute("type.edit", wrong).is_err());
}

/// #31542: the layout does not follow the sets, so a pick keeps the pixels the file came with, by a paragraph style too.
#[test]
fn a_kinsoku_pick_keeps_the_pixels_of_the_file() {
    let (mut s, id) = fixture();
    let style = s.execute("type.paragraphStyle.new", json!({"name": "JP", "attrs": {"kinsoku": "jisWeak"}, "apply": true, "layer": id})).unwrap();
    assert!(style["warnings"].to_string().contains("kinsoku"), "{style}");
    // Pixels no layout draws.
    let mark = photocraft_geom::Rect::new(300, 200, 305, 205);
    let from_file = |s: &mut Session| {
        s.edit("file pixels", |doc, _| {
            let LayerContent::Text(t) = &mut doc.layer_mut(photocraft_doc::LayerId(id)).unwrap().content else { panic!("not type") };
            t.cache_from_file = Some(true);
            t.cache.as_mut().unwrap().fill_rect(mark, &[1.0; 4]);
            Ok(())
        })
        .unwrap();
    };
    from_file(&mut s);
    let bounds = |t: &TextLayer| {
        let data = photocraft_text::psd::parse_tysh(t.psd_raw.as_deref().unwrap()).unwrap();
        ["bounds", "boundingBox"].map(|key| data.text.items.iter().find(|(k, _)| k.is(key)).map(|(_, v)| format!("{v:?}")))
    };
    let measured = bounds(&text(&s, id));
    // Applying another style with a set only changes the link too.
    s.execute("type.paragraphStyle.new", json!({"name": "JP 2", "attrs": {"kinsoku": "jisWeak"}, "apply": true, "layer": id})).unwrap();
    assert_eq!(text(&s, id).cache_from_file, Some(true));
    s.execute("type.paragraphStyle.apply", json!({"id": style["id"], "layer": id})).unwrap();
    s.execute("type.paragraphStyle.set", json!({"id": style["id"], "attrs": {"kinsoku": "jisMaximum"}})).unwrap();
    s.execute("type.setStyle", json!({"layer": id, "mojikumi": "set1"})).unwrap();
    let t = text(&s, id);
    let p = &t.paragraph_runs()[0].style;
    assert_eq!((format!("{:?} {:?}", p.kinsoku, p.mojikumi), t.cache_from_file), ("JisMaximum Set1".into(), Some(true)));
    let marked = |t: &TextLayer| t.cache.as_ref().unwrap().content_bounds().contains_rect(&mark);
    assert!(marked(&t), "the pixels stay");
    assert_eq!(bounds(&t), measured);
    // An edit the layout follows draws the text.
    s.execute("type.setStyle", json!({"layer": id, "align": "center"})).unwrap();
    let t = text(&s, id);
    assert!(t.cache_from_file == Some(false) && !marked(&t));
}

/// #31542: a character style has no paragraph attributes: `type.characterStyle.new` refuses a set as `.set` does, rather than
/// answer success for a value it does not store; a set in the model form of a paragraph style gets the layout note too.
#[test]
fn a_character_style_refuses_a_set_and_a_model_form_set_is_noted() {
    let (mut s, id) = fixture();
    let before = s.execute("type.characterStyle.list", json!({})).unwrap();
    for attrs in [json!({"kinsoku": "jisWeak"}), json!({"mojikumi": "set1"}), json!({"align": "center"})] {
        let err = s.execute("type.characterStyle.new", json!({"attrs": attrs, "fromSelection": false})).unwrap_err().to_string();
        assert!(err.contains("no paragraph attributes"), "{err}");
    }
    assert_eq!(s.execute("type.characterStyle.list", json!({})).unwrap(), before);
    let named = s.execute("type.paragraphStyle.new", json!({"name": "House", "attrs": {"kinsoku": {"Other": "House rules"}}, "layer": id})).unwrap();
    assert!(named["warnings"].to_string().contains("kinsoku"), "{named}");
    let none = s.execute("type.paragraphStyle.new", json!({"name": "Plain", "attrs": {"kinsoku": "none"}, "layer": id})).unwrap();
    assert!(none.get("warnings").is_none(), "{none}");
}

/// #31542: a pick through `type.edit` with an empty replacement keeps the pixels the file came with.
#[test]
fn an_edit_that_only_picks_a_set_keeps_the_pixels_of_the_file() {
    let (mut s, id) = fixture();
    let mark = photocraft_geom::Rect::new(300, 200, 305, 205);
    s.edit("file pixels", |doc, _| {
        let LayerContent::Text(t) = &mut doc.layer_mut(photocraft_doc::LayerId(id)).unwrap().content else { panic!("not type") };
        t.cache_from_file = Some(true);
        t.cache.as_mut().unwrap().fill_rect(mark, &[1.0; 4]);
        Ok(())
    })
    .unwrap();
    let pick = json!({"layer": id, "replace": {"start": 0, "end": 0, "text": ""}, "paragraph": {"kinsoku": "jisWeak"}});
    s.execute("type.edit", pick).unwrap();
    let t = text(&s, id);
    assert!(t.cache_from_file == Some(true) && t.cache.as_ref().unwrap().content_bounds().contains_rect(&mark));
    // A replacement with text, or a key the layout follows, draws the text.
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 1, "text": "x"}, "paragraph": {"kinsoku": "none"}})).unwrap();
    assert_eq!(text(&s, id).cache_from_file, Some(false));
}

/// Nor does a refused `type.characterStyle.set` first commit a floating selection.
#[test]
fn a_refused_character_style_set_leaves_a_floating_selection_floating() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 40, "background": "white"})).unwrap();
    let style = s.execute("type.characterStyle.new", json!({"fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 1, "dy": 0})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute("type.characterStyle.set", json!({"id": style, "attrs": {"kinsoku": "jisWeak"}})).unwrap_err().to_string();
    assert!(err.contains("no paragraph attributes"), "{err}");
    let state = s.active().unwrap();
    assert!(state.floating.is_some());
    assert_eq!(state.history.past_len(), steps);
}

/// #31542: a model-form set name that a PSD cannot read back (empty, or longer than its names may be) is refused by the style
/// commands, as a name that does fit is accepted.
#[test]
fn a_paragraph_style_refuses_a_set_name_a_psd_does_not_read_back() {
    let (mut s, id) = fixture();
    let longest = "n".repeat(photocraft_doc::text::MAX_SET_NAME);
    let styles = |s: &mut Session| s.execute("type.paragraphStyle.list", json!({})).unwrap();
    s.execute("type.paragraphStyle.new", json!({"name": "Fits", "attrs": {"kinsoku": {"Other": longest}, "mojikumi": {"Other": "m"}}, "layer": id})).unwrap();
    let before = styles(&mut s);
    for refused in [json!({"Other": ""}), json!({"Other": format!("{longest}x")}), json!({"Other": "None"})] {
        for key in ["kinsoku", "mojikumi"] {
            let attrs = json!({ key: refused });
            let new = s.execute("type.paragraphStyle.new", json!({"name": "Long", "attrs": attrs, "layer": id}));
            assert!(new.is_err(), "{key} {refused}");
            let set = s.execute("type.paragraphStyle.set", json!({"id": 1, "attrs": attrs}));
            assert!(set.is_err(), "{key} {refused}");
        }
    }
    // A name a PSD reads as a built-in set, for the list it belongs to.
    for (key, name) in [("kinsoku", "Soft"), ("kinsoku", "PhotoshopKinsokuHard"), ("mojikumi", "Photoshop6MojiKumiSet2")] {
        let attrs = json!({ key: {"Other": name} });
        assert!(s.execute("type.paragraphStyle.new", json!({"name": "Built-in", "attrs": attrs, "layer": id})).is_err(), "{key} {name}");
    }
    assert_eq!(styles(&mut s), before);
}
