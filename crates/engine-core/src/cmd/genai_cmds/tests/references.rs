//! Reference pictures (#10940): what the `references` param accepts, how each picture is made
//! ready to send, and that a fill, Generate More and the disclosure carry them.

use photocraft_paint::tile::b64_encode;

use super::super::references::{fit, param, prepare};
use super::*;

/// A `w`×`h` picture of one colour, encoded as `format`.
fn picture(w: u32, h: u32, rgb: [u8; 3], format: Format) -> Vec<u8> {
    let px: Vec<u8> = (0..w * h).flat_map(|_| rgb).collect();
    let img = Image::from_u8(w, h, ChannelLayout::Rgb, px).unwrap();
    codecs::encode(&img, format, &Default::default()).unwrap()
}

/// `bytes` as a `references` entry.
fn entry(bytes: &[u8]) -> Value {
    json!({"data": b64_encode(bytes)})
}

/// A 100×100 session with a selection and `f` installed.
fn selected(f: Fake) -> (Session, Arc<Fake>) {
    let mut s = session(100, 100);
    s.execute("select.rect", json!({"x": 30, "y": 30, "width": 40, "height": 40})).unwrap();
    let f = install(&mut s, f);
    (s, f)
}

/// The message of a bad-params error, or a panic naming what came back.
fn refused<T: std::fmt::Debug>(r: Result<T>) -> String {
    match r {
        Err(EngineError::BadParams { msg, .. }) => msg,
        other => panic!("expected a bad-params error, got {other:?}"),
    }
}

#[test]
fn no_references_is_an_empty_list() {
    assert!(param(&json!({}), FILL).unwrap().is_empty());
    assert!(param(&json!({"references": null}), FILL).unwrap().is_empty());
    assert!(param(&json!({"references": []}), FILL).unwrap().is_empty());
}

#[test]
fn references_keep_their_order_and_bytes() {
    let (a, b) = (picture(4, 4, [255, 0, 0], Format::Png), picture(3, 5, [0, 255, 0], Format::Jpeg));
    let got = param(&json!({"references": [entry(&a), entry(&b)]}), FILL).unwrap();
    assert_eq!(got, [a, b]);
}

#[test]
fn bad_references_are_refused_with_the_reason() {
    let one = entry(&picture(2, 2, [1, 2, 3], Format::Png));
    let cases = [
        (json!({"references": "x"}), "must be a list"),
        (json!({"references": [{"layer": 1}]}), "reference picture 1 must be"),
        (json!({"references": [one.clone(), {"data": 5}]}), "reference picture 2 must be"),
        (json!({"references": [{"data": "%%%"}]}), "not valid base64"),
        (json!({"references": [{"data": ""}]}), "reference picture 1 is empty"),
        (json!({"references": vec![one; MAX_REFERENCES + 1]}), "at most 4 reference pictures"),
    ];
    for (p, want) in cases {
        let msg = match param(&p, FILL) {
            Err(EngineError::BadParams { msg, .. }) => msg,
            other => panic!("{p}: expected a refusal, got {other:?}"),
        };
        assert!(msg.contains(want), "{p}: {msg}");
    }
}

#[test]
fn an_oversized_reference_is_refused_before_and_after_decoding() {
    // Too long as text: refused without decoding it. The text is not valid base64, so only the
    // length check can be what refuses it.
    let long = "!".repeat((MAX_REFERENCE_BYTES / 3 + 2) * 4);
    let msg = refused(param(&json!({"references": [{"data": long}]}), FILL));
    assert!(msg.contains("larger than 10 MB"), "{msg}");
    // Exactly the limit is fine, one byte over is not.
    let mut at = picture(1, 1, [7, 7, 7], Format::Png);
    at.resize(MAX_REFERENCE_BYTES, 0);
    assert_eq!(param(&json!({"references": [entry(&at)]}), FILL).unwrap()[0].len(), MAX_REFERENCE_BYTES);
    let over = vec![7u8; MAX_REFERENCE_BYTES + 1];
    assert!(refused(param(&json!({"references": [entry(&over)]}), FILL)).contains("larger than 10 MB"));
}

#[test]
fn fit_scales_the_longest_side_down_and_never_up() {
    assert_eq!(fit(100, 50, 2048), (100, 50));
    assert_eq!(fit(4096, 2048, 2048), (2048, 1024));
    assert_eq!(fit(1000, 4000, 2048), (512, 2048));
    assert_eq!(fit(2048, 2048, 2048), (2048, 2048));
    assert_eq!(fit(9000, 1, 2048), (2048, 1));
    assert_eq!(fit(0, 0, 2048), (1, 1));
}

#[test]
fn a_reference_is_sent_as_a_png_of_its_pixels_only() {
    // A PNG carrying text (as a camera or editor might write a location into it), a JPEG and a
    // WebP: each comes back as PNG with the same pixels and no metadata.
    let px: Vec<u8> = (0..6 * 4).flat_map(|_| [200, 40, 10]).collect();
    let mut meta = codecs::Metadata::default();
    meta.text.push(("Comment".into(), "51.5072 N, 0.1276 W".into()));
    let tagged = codecs::encode(&Image::from_u8(6, 4, ChannelLayout::Rgb, px).unwrap().with_meta(meta), Format::Png, &Default::default()).unwrap();
    assert!(!codecs::decode(&tagged).unwrap().meta.text.is_empty(), "the fixture carries text");
    for bytes in [tagged, picture(6, 4, [200, 40, 10], Format::Jpeg), picture(6, 4, [200, 40, 10], Format::WebP)] {
        let out = prepare(&bytes, 1, 2048).unwrap();
        assert_eq!(codecs::detect(&out), Some(Format::Png));
        let img = codecs::decode(&out).unwrap();
        assert!(img.meta.text.is_empty() && img.meta.exif.is_none() && img.meta.xmp.is_none());
        assert_eq!(img.dimensions(), (6, 4));
        let rgba = img.convert(ChannelLayout::Rgba, CodecSample::U8);
        for p in rgba.data().as_chunks::<4>().0 {
            assert!(p[0].abs_diff(200) <= 3 && p[1].abs_diff(40) <= 3 && p[2].abs_diff(10) <= 3 && p[3] == 255, "{p:?}");
        }
    }
}

#[test]
fn a_large_reference_is_scaled_to_the_request_side() {
    let out = prepare(&picture(300, 120, [0, 0, 255], Format::Png), 1, 100).unwrap();
    assert_eq!(codecs::decode(&out).unwrap().dimensions(), (100, 40));
}

#[test]
fn a_reference_wider_than_the_decoder_allows_fails_and_names_the_picture() {
    // One pixel past the 8192-pixel side: the picture is a real PNG, so only the size refuses it.
    let wide = picture(8193, 1, [9, 9, 9], Format::Png);
    assert_eq!(codecs::detect(&wide), Some(Format::Png));
    let e = prepare(&wide, 2, 2048).unwrap_err().to_string();
    assert!(e.contains("reference picture 2"), "{e}");
    prepare(&picture(8192, 1, [9, 9, 9], Format::Png), 2, 2048).unwrap();
}

#[test]
fn an_unreadable_reference_names_the_picture() {
    let e = prepare(b"not a picture", 3, 2048).unwrap_err().to_string();
    assert!(e.contains("reference picture 3") && e.contains("PNG, JPEG or WebP"), "{e}");
    let gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
    assert!(prepare(gif, 1, 2048).unwrap_err().to_string().contains("reference picture 1"));
}

#[test]
fn a_fill_sends_its_references_after_the_rest_and_discloses_each() {
    let (mut s, f) = selected(fake([0, 0, 255]));
    let (a, b) = (picture(8, 8, [255, 0, 0], Format::Png), picture(5, 9, [0, 255, 0], Format::Jpeg));
    s.execute(FILL, json!({"prompt": "a boat", "variations": 1, "references": [entry(&a), entry(&b)]})).unwrap();
    let sent = f.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    let refs = &sent[0].references;
    assert_eq!(refs.len(), 2, "both pictures, in order");
    assert_eq!(codecs::decode(&refs[0]).unwrap().dimensions(), (8, 8));
    assert_eq!(codecs::decode(&refs[1]).unwrap().dimensions(), (5, 9));
    assert!(refs.iter().all(|r| codecs::detect(r) == Some(Format::Png)));
    drop(sent);
    let fills = s.genai_state.fills.len();
    assert_eq!(fills, 0, "the fill landed");
}

#[test]
fn the_disclosure_lists_each_reference() {
    let (mut s, _f) = selected(Fake { remote: true, ..fake([0, 0, 255]) });
    let a = picture(4, 4, [255, 0, 0], Format::Png);
    let r = s.execute(FILL, json!({"variations": 1, "references": [entry(&a), entry(&a)]}));
    assert!(r.is_err(), "a remote model waits for consent");
    let id = s.generative_fills()[0].id;
    let d = s.generative_fill_disclosure(id).unwrap();
    let inputs: Vec<_> = d.items.iter().map(|i| i.input).collect();
    assert_eq!(inputs, [SentInput::Source, SentInput::Mask, SentInput::Prompt, SentInput::Reference, SentInput::Reference]);
    assert_eq!(serde_json::to_value(SentInput::Reference).unwrap(), "reference");
}

#[test]
fn generate_more_sends_the_same_references_again() {
    let (mut s, f) = selected(fake([0, 0, 255]));
    let a = picture(8, 8, [255, 0, 0], Format::Png);
    s.execute(FILL, json!({"prompt": "a boat", "variations": 1, "references": [entry(&a)]})).unwrap();
    s.execute(MORE, json!({"count": 1})).unwrap();
    let sent = f.sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1], sent[0], "the same request, references included");
    assert_eq!(sent[1].references.len(), 1);
}

#[test]
fn retry_sends_the_same_references_again() {
    let offline = AiFailure::new(AiErrorKind::Network, "Could not reach the service: offline");
    let (mut s, failing) = selected(Fake { fail: Some(offline), ..fake([0, 0, 0]) });
    let (a, b) = (picture(8, 8, [255, 0, 0], Format::Png), picture(5, 9, [0, 255, 0], Format::Jpeg));
    assert!(s.execute(FILL, json!({"prompt": "a boat", "variations": 1, "references": [entry(&a), entry(&b)]})).is_err());
    let first = failing.sent.lock().unwrap()[0].references.clone();
    assert_eq!(first.len(), 2);
    let id = s.generative_fills()[0].id;
    // Retry plans again with the model chosen now, and takes no `references` of its own.
    let f = install(&mut s, fake([0, 255, 0]));
    s.execute(RETRY, json!({"fill": id})).unwrap();
    let sent = f.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].references, first, "the same pictures, in the same order");
}

#[test]
fn the_journal_keeps_how_many_references_not_the_pictures() {
    let (mut s, _f) = selected(fake([0, 0, 255]));
    let a = picture(8, 8, [255, 0, 0], Format::Png);
    s.execute(FILL, json!({"prompt": "a boat", "variations": 1, "references": [entry(&a), entry(&a)]})).unwrap();
    let (id, params) = s.journal.iter().rev().find(|(id, _)| id == FILL).expect("the fill is journaled");
    assert_eq!(id, FILL);
    assert!(params.get("references").is_none(), "{params}");
    assert_eq!(params["referenceCount"], 2);
    assert_eq!(params["prompt"], "a boat", "the rest is kept");
    // Other commands, and a fill with none, are left as they are.
    assert_eq!(super::super::references::journaled("edit.fill", json!({"references": [1]})), json!({"references": [1]}));
    assert_eq!(super::super::references::journaled(FILL, json!({"prompt": "x"})), json!({"prompt": "x"}));
}

#[test]
fn a_reference_that_is_not_a_picture_starts_no_fill() {
    let (mut s, f) = selected(fake([0, 0, 255]));
    let gif = b"GIF89a     ;";
    for (bytes, n) in [(&b"not a picture"[..], 1), (&gif[..], 2)] {
        let mut refs = vec![entry(&picture(2, 2, [1, 2, 3], Format::Png))];
        refs.truncate(n - 1);
        refs.push(entry(bytes));
        let msg = refused(s.execute(FILL, json!({"variations": 1, "references": refs})));
        assert!(msg.contains(&format!("reference picture {n} is not a PNG, JPEG or WebP")), "{msg}");
    }
    assert!(s.generative_fills().is_empty(), "no fill was left waiting to be retried");
    assert_eq!(f.plans.load(Ordering::SeqCst), 0, "nothing was planned");
    assert!(f.sent.lock().unwrap().is_empty());
}

#[test]
fn a_recorded_fill_that_had_references_is_refused_not_run_without_them() {
    let (mut s, f) = selected(fake([0, 0, 255]));
    let msg = refused(s.execute(FILL, json!({"prompt": "a boat", "variations": 1, "referenceCount": 2})));
    assert!(msg.contains("used 2 reference picture") && msg.contains("run Generative Fill again"), "{msg}");
    assert!(s.generative_fills().is_empty());
    assert_eq!(f.plans.load(Ordering::SeqCst), 0);
    // A recorded fill that had none still runs.
    s.execute(FILL, json!({"prompt": "a boat", "variations": 1, "referenceCount": 0})).unwrap();
    assert_eq!(f.sent.lock().unwrap().len(), 1);
}

#[test]
fn a_recorded_fill_with_references_is_refused_when_its_action_plays() {
    use crate::actions_cmds::ActionsExt;
    let (mut s, f) = selected(fake([0, 0, 255]));
    let a = picture(8, 8, [255, 0, 0], Format::Png);
    s.execute(FILL, json!({"prompt": "a boat", "variations": 1, "references": [entry(&a)]})).unwrap();
    // The step as an action records it: the fill's journal entry.
    let step = s.journal.iter().rev().find(|(id, _)| id == FILL).cloned().expect("the fill is journaled");
    s.actions_mut().list.push(crate::cmd::actions_cmds::Action::new("Fill", vec![step.into()])).unwrap();
    let played = s.execute("actions.play", json!({"action": "Fill"})).unwrap();
    assert!(played.get("failed").is_some(), "the fill step fails: {played}");
    assert_eq!(f.sent.lock().unwrap().len(), 1, "only the recorded fill was sent");
}

#[test]
fn a_bad_references_param_starts_no_fill() {
    let (mut s, f) = selected(fake([0, 0, 255]));
    let msg = refused(s.execute(FILL, json!({"references": "x"})));
    assert!(msg.contains("must be a list"), "{msg}");
    assert!(s.generative_fills().is_empty(), "no fill was started");
    assert_eq!(f.plans.load(Ordering::SeqCst), 0);
}

#[test]
fn save_fill_diagnostics_writes_each_reference_as_sent() {
    let (mut s, f) = selected(fake([0, 0, 255]));
    let (a, b) = (picture(8, 8, [255, 0, 0], Format::Png), picture(5, 9, [0, 255, 0], Format::Jpeg));
    s.execute(FILL, json!({"prompt": "a boat", "variations": 1, "references": [entry(&a), entry(&b)]})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let saved = s.execute(SAVE_DIAGNOSTICS, json!({"folder": dir.path().to_string_lossy()})).unwrap();
    let out = std::path::PathBuf::from(saved["folder"].as_str().unwrap());
    let sent = f.sent.lock().unwrap()[0].references.clone();
    assert_eq!(sent.len(), 2);
    for (k, png) in sent.iter().enumerate() {
        assert_eq!(&std::fs::read(out.join(format!("reference-{}.png", k + 1))).unwrap(), png, "reference {} exactly as sent", k + 1);
    }
    assert!(!out.join("reference-3.png").exists());
}
