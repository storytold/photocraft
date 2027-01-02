//! The document timeline through PSD image resource 1075, and the import warnings for the layer
//! timeline data the document cannot hold yet (#4114).

use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value, VersionedDescriptor};
use craft_psd::metadata::{MetadataItem, parse_shmd, write_shmd};
use craft_psd::{Compression, ImageResource, PsdFile, TaggedBlock, Version, testgen};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, Timeline};
use photocraft_geom::{Rect, Size};
use photocraft_io::{ExportOptions, export, import};

const TIMELINE: u16 = 1075;

fn doc() -> Document {
    let mut d = Document::new("t", Size::new(40, 30), ColorMode::Rgb, SampleType::U8);
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut a = Layer::raster("A", fmt);
    a.surface_mut().unwrap().fill_rect(Rect::new(2, 2, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
    let mut b = Layer::raster("B", fmt);
    b.surface_mut().unwrap().fill_rect(Rect::new(10, 5, 30, 25), &[0.0, 0.0, 1.0, 1.0]);
    d.layers = vec![a, b].into();
    d
}

fn to_psd(doc: &Document) -> Vec<u8> {
    export(doc, "x.psd", &ExportOptions::default()).expect("export").bytes
}

fn obj() -> Descriptor {
    Descriptor { name: UnicodeString(vec![0]), ..Descriptor::new("null") }
}

fn time(n: i32, d: i32) -> Value {
    Value::Descriptor(obj().with("numerator", Value::Integer(n)).with("denominator", Value::Integer(d)))
}

/// Resource 1075 in the layout the reference application writes: 30 fps, 10 s, playhead at
/// 0.5 s, work area 0.1 s to 5 s, in 600ths of a second.
fn resource(has_motion: bool) -> Vec<u8> {
    resource_at(30.0, has_motion)
}

/// [`resource`] with the frame rate `fps`.
fn resource_at(fps: f64, has_motion: bool) -> Vec<u8> {
    resource_for(fps, 6000, has_motion)
}

/// [`resource`] with the frame rate `fps` and a duration of `ticks` 600ths of a second.
fn resource_for(fps: f64, ticks: i32, has_motion: bool) -> Vec<u8> {
    let d = obj()
        .with("Vrsn", Value::Integer(1))
        .with("frameStep", time(20, 600))
        .with("frameRate", Value::Double(fps))
        .with("time", time(300, 600))
        .with("duration", time(ticks, 600))
        .with("workInTime", time(60, 600))
        .with("workOutTime", time(3000, 600))
        .with("LCnt", Value::Integer(7))
        .with("globalTrackList", Value::List(Vec::new()))
        .with("hasMotion", Value::Boolean(has_motion));
    VersionedDescriptor::new(d).to_bytes()
}

/// A layer `tmln` item: a time range and an opacity track with two keys, a position track without.
fn tmln() -> Vec<u8> {
    let key = || Value::Descriptor(obj().with("time", time(0, 600)));
    let track = |id: &str, keys: Vec<Value>| {
        Value::Descriptor(
            obj()
                .with("trackID", Value::Enumerated { type_id: Id::new("stdTrackID"), value: Id::new(id) })
                .with("enab", Value::Boolean(true))
                .with("keyList", Value::List(keys)),
        )
    };
    let scope = obj().with("Strt", time(0, 600)).with("In  ", time(300, 600)).with("Out ", time(900, 600));
    let d = obj()
        .with("Vrsn", Value::Integer(1))
        .with("timeScope", Value::Descriptor(scope))
        .with("trackList", Value::List(vec![track("opacityTrack", vec![key(), key()]), track("sheetPositionTrack", Vec::new())]));
    let mut v = VersionedDescriptor::new(d).to_bytes();
    if v.len() % 2 == 1 {
        v.push(0);
    }
    v
}

/// `bytes` with resource 1075 replaced by `res`, and a `shmd` › `tmln` item on layer `layer`.
fn patch(bytes: &[u8], res: Option<Vec<u8>>, layer: Option<&str>) -> Vec<u8> {
    let mut f = PsdFile::from_bytes(bytes).unwrap();
    f.resources.retain(|r| r.id != TIMELINE);
    if let Some(res) = res {
        f.resources.push(ImageResource::new(TIMELINE, res));
    }
    if let Some(name) = layer {
        let rec = f.layers_mut().iter_mut().find(|r| r.name() == name).unwrap();
        rec.blocks.push(TaggedBlock::new(*b"shmd", write_shmd(&[MetadataItem::new(*b"tmln", tmln())])));
    }
    f.to_bytes().unwrap()
}

fn has_tmln(bytes: &[u8]) -> bool {
    let f = PsdFile::from_bytes(bytes).unwrap();
    f.layers().iter().filter_map(|r| r.block(b"shmd")).any(|b| parse_shmd(&b.data).unwrap().iter().any(|i| &i.key == b"tmln"))
}

#[test]
fn timeline_survives_a_psd_round_trip() {
    let mut d = doc();
    let mut t = Timeline::new(20, 10.0);
    (t.current, t.work_start, t.work_end) = (5, 2, 15);
    d.timeline = Some(t.clone());
    let bytes = to_psd(&d);
    assert!(PsdFile::from_bytes(&bytes).unwrap().resource(TIMELINE).is_some());
    let back = import("x.psd", &bytes).unwrap().document;
    assert_eq!(back.timeline, Some(t.clone()));

    // A frame rate that is no whole number of 600ths of a second per frame stays exact too.
    d.timeline = Some(Timeline { fps: 29.97, ..t.clone() });
    let back = import("x.psd", &to_psd(&d)).unwrap().document;
    assert_eq!(back.timeline, d.timeline);
}

/// A PSD layer record holds one image, so a video layer is written as the frame it shows, and the
/// export says so, for a PSD, a PSB and a layered TIFF alike.
#[test]
fn a_video_layer_is_written_as_one_frame_with_a_warning() {
    let mut plain = doc();
    plain.timeline = Some(Timeline::new(2, 10.0));
    let mut video = plain.clone();
    let frame = video.layers[0].surface().unwrap().clone();
    video.layers[0].video = Some(photocraft_doc::VideoData::new(vec![frame.clone(), frame], 10.0));
    let layered = ExportOptions { tiff_layers: true, ..ExportOptions::default() };
    for name in ["x.psd", "x.psb", "x.tif"] {
        let without = export(&plain, name, &layered).expect("export").warnings;
        let with = export(&video, name, &layered).expect("export").warnings;
        assert!(with.len() > without.len(), "{name}: {with:?}, without the video layer {without:?}");
    }
    // Multichannel and the other modes without a layer section are written by paths of their own, which leave out
    // what a smart object holds.
    let smart = |contents: &Document| {
        let bytes = std::sync::Arc::new(photocraft_format::save_to_bytes(contents, &Default::default()).unwrap());
        let source = photocraft_doc::SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes };
        let mut d = plain.clone();
        d.layers
            .push(Layer::new("smart", photocraft_doc::LayerContent::Smart(photocraft_doc::SmartObject::new(source, photocraft_geom::Affine::IDENTITY, None))));
        d
    };
    let warnings = |mut d: Document| {
        d.mode = ColorMode::Multichannel;
        export(&d, "x.psd", &layered).expect("export").warnings
    };
    for (without, with) in [(plain.clone(), video.clone()), (smart(&plain), smart(&video)), (smart(&smart(&plain)), smart(&smart(&video)))] {
        let (without, with) = (warnings(without), warnings(with));
        assert!(with.len() > without.len(), "without a layer section: {with:?}, without the video layer {without:?}");
    }
}

#[test]
fn reference_resource_with_motion_opens_as_a_timeline() {
    let bytes = patch(&to_psd(&doc()), Some(resource(true)), None);
    let back = import("x.psd", &bytes).unwrap().document;
    let t = back.timeline.clone().expect("timeline");
    // 30 fps: 10 s = 300 frames, 0.5 s = frame 15, 0.1 s = frame 3, 5 s = frame 150.
    assert_eq!((t.fps, t.duration, t.current, t.work_start, t.work_end), (30.0, 300, 15, 3, 150));
    // Unchanged: written back byte for byte.
    let out = to_psd(&back);
    assert_eq!(PsdFile::from_bytes(&out).unwrap().resource(TIMELINE).unwrap().data, resource(true));
}

#[test]
fn default_resource_without_motion_makes_no_timeline_and_is_kept() {
    let bytes = patch(&to_psd(&doc()), Some(resource(false)), None);
    let r = import("x.psd", &bytes).unwrap();
    assert_eq!(r.document.timeline, None);
    assert!(!r.warnings.iter().any(|w| w.contains("timeline")), "{:?}", r.warnings);
    let out = to_psd(&r.document);
    assert_eq!(PsdFile::from_bytes(&out).unwrap().resource(TIMELINE).unwrap().data, resource(false));
}

#[test]
fn layer_timeline_data_makes_a_timeline_and_warns_about_what_is_not_loaded() {
    let bytes = patch(&to_psd(&doc()), Some(resource(false)), Some("A"));
    let r = import("x.psd", &bytes).unwrap();
    assert!(r.document.timeline.is_some());
    let keyed: Vec<_> = r.warnings.iter().filter(|w| w.contains("keyframed")).collect();
    assert_eq!(keyed.len(), 1, "{:?}", r.warnings);
    assert!(keyed[0].contains("\"A\"") && keyed[0].contains("opacityTrack") && !keyed[0].contains("sheetPositionTrack"), "{keyed:?}");
    assert!(r.warnings.iter().any(|w| w.contains("time ranges of 1 layer")), "{:?}", r.warnings);
    // The layer's timeline data is kept while the timeline exists.
    assert!(has_tmln(&to_psd(&r.document)));
}

#[test]
fn deleted_timeline_does_not_come_back() {
    let bytes = patch(&to_psd(&doc()), Some(resource(true)), Some("B"));
    let mut d = import("x.psd", &bytes).unwrap().document;
    assert!(d.timeline.is_some());
    d.timeline = None;
    let out = to_psd(&d);
    assert!(!has_tmln(&out));
    assert_eq!(import("x.psd", &out).unwrap().document.timeline, None);
}

/// A layer may carry more than one `shmd` block: timeline data in a later block still makes the
/// timeline, and deleting the timeline removes it from every block, keeping the other items.
#[test]
fn timeline_data_in_a_second_shmd_block_is_found_and_removed() {
    let mut f = PsdFile::from_bytes(&patch(&to_psd(&doc()), Some(resource(false)), None)).unwrap();
    let rec = f.layers_mut().iter_mut().find(|r| r.name() == "A").unwrap();
    rec.blocks.push(TaggedBlock::new(*b"shmd", write_shmd(&[MetadataItem::new(*b"cust", vec![1, 2, 3, 4])])));
    rec.blocks.push(TaggedBlock::new(*b"shmd", write_shmd(&[MetadataItem::new(*b"tmln", tmln())])));
    let bytes = f.to_bytes().unwrap();
    let mut d = import("x.psd", &bytes).unwrap().document;
    assert!(d.timeline.is_some(), "the second shmd block's timeline data makes a timeline");
    d.timeline = None;
    let out = to_psd(&d);
    let items: Vec<[u8; 4]> = PsdFile::from_bytes(&out)
        .unwrap()
        .layers()
        .iter()
        .flat_map(|r| r.blocks.iter().filter(|b| &b.key == b"shmd").flat_map(|b| parse_shmd(&b.data).unwrap()).map(|i| i.key))
        .collect();
    assert!(!items.contains(b"tmln"), "{items:?}");
    assert!(items.contains(b"cust"), "the other shmd items are kept: {items:?}");
    assert_eq!(import("x.psd", &out).unwrap().document.timeline, None);
}

/// Every `tmln` item is inspected for the import warnings, not only the first one: a later item in
/// the same `shmd` block (layer A) or in a later block (layer B) still reports its keyframed
/// tracks and time range, and each layer's time range is counted once.
#[test]
fn every_layer_timeline_item_is_inspected_for_warnings() {
    let empty = {
        let mut v = VersionedDescriptor::new(obj().with("Vrsn", Value::Integer(1))).to_bytes();
        if v.len() % 2 == 1 {
            v.push(0);
        }
        v
    };
    let mut f = PsdFile::from_bytes(&patch(&to_psd(&doc()), Some(resource(false)), None)).unwrap();
    let a = f.layers_mut().iter_mut().find(|r| r.name() == "A").unwrap();
    let items = [MetadataItem::new(*b"tmln", empty.clone()), MetadataItem::new(*b"tmln", tmln()), MetadataItem::new(*b"tmln", tmln())];
    a.blocks.push(TaggedBlock::new(*b"shmd", write_shmd(&items)));
    let b = f.layers_mut().iter_mut().find(|r| r.name() == "B").unwrap();
    b.blocks.push(TaggedBlock::new(*b"shmd", write_shmd(&[MetadataItem::new(*b"tmln", empty)])));
    b.blocks.push(TaggedBlock::new(*b"shmd", write_shmd(&[MetadataItem::new(*b"tmln", tmln())])));
    let r = import("x.psd", &f.to_bytes().unwrap()).unwrap();
    assert!(r.document.timeline.is_some());
    for layer in ["\"A\"", "\"B\""] {
        let keyed: Vec<_> = r.warnings.iter().filter(|w| w.contains("keyframed") && w.contains(layer)).collect();
        assert_eq!(keyed.len(), 1, "{layer}: {:?}", r.warnings);
        assert!(keyed[0].contains("opacityTrack"), "{keyed:?}");
    }
    assert!(r.warnings.iter().any(|w| w.contains("time ranges of 2 layer")), "{:?}", r.warnings);
}

/// Only `8BIM` items are layer timeline data: an item of another signature that uses the `tmln`
/// key makes no timeline, and deleting a real timeline leaves it in place.
#[test]
fn timeline_items_of_another_signature_are_left_alone() {
    let foreign = MetadataItem { signature: *b"CSTM", ..MetadataItem::new(*b"tmln", tmln()) };
    let mut f = PsdFile::from_bytes(&patch(&to_psd(&doc()), Some(resource(false)), None)).unwrap();
    let a = f.layers_mut().iter_mut().find(|r| r.name() == "A").unwrap();
    a.blocks.push(TaggedBlock::new(*b"shmd", write_shmd(std::slice::from_ref(&foreign))));
    let bytes = f.to_bytes().unwrap();
    let r = import("x.psd", &bytes).unwrap();
    assert_eq!(r.document.timeline, None, "{:?}", r.warnings);

    // With real timeline data on layer B, deleting the timeline keeps A's foreign item.
    let mut d = import("x.psd", &patch(&bytes, Some(resource(false)), Some("B"))).unwrap().document;
    assert!(d.timeline.is_some());
    d.timeline = None;
    let out = PsdFile::from_bytes(&to_psd(&d)).unwrap();
    let items: Vec<MetadataItem> =
        out.layers().iter().flat_map(|r| r.blocks.iter().filter(|b| &b.key == b"shmd").flat_map(|b| parse_shmd(&b.data).unwrap())).collect();
    assert_eq!(items, vec![foreign]);
}

#[test]
fn edited_timeline_is_rewritten_keeping_other_fields() {
    let bytes = patch(&to_psd(&doc()), Some(resource(true)), None);
    let mut d = import("x.psd", &bytes).unwrap().document;
    if let Some(t) = &mut d.timeline {
        t.fps = 24.0;
        t.duration = 48;
        t.clamp();
    }
    let out = to_psd(&d);
    let data = PsdFile::from_bytes(&out).unwrap().resource(TIMELINE).unwrap().data.clone();
    assert_ne!(data, resource(true));
    let (vd, _) = VersionedDescriptor::parse_prefix(&data).unwrap();
    assert_eq!(vd.descriptor.get("LCnt"), Some(&Value::Integer(7)));
    assert_eq!(import("x.psd", &out).unwrap().document.timeline, d.timeline);
}

#[test]
fn fractional_frame_rates_keep_every_frame_index() {
    // Frame rates whose frame is no whole number of 600ths of a second, and some whose rounded
    // thousandths (1235 for 1.2345) would move the later frames.
    for fps in [1.2345, 0.0123, 23.976, 29.97, 59.94, 999.9, 2000.0, 5000.0] {
        let mut d = doc();
        let mut t = Timeline::new(10_000, fps);
        (t.current, t.work_start, t.work_end) = (9_999, 1_234, 9_876);
        d.timeline = Some(t.clone());
        let back = import("x.psd", &to_psd(&d)).unwrap().document;
        assert_eq!(back.timeline, Some(t), "{fps} fps");
    }
}

/// The longest supported timeline at a frame rate whose frame is no whole number of 600ths of a
/// second: the written duration reads back as exactly that many frames, not one above the limit.
#[test]
fn longest_timeline_at_a_fractional_frame_rate_survives_a_round_trip() {
    let mut d = doc();
    let t = Timeline::new(1_000_000, 29.9701);
    d.timeline = Some(t.clone());
    let back = import("x.psd", &to_psd(&d)).unwrap();
    assert_eq!(back.document.timeline, Some(t), "{:?}", back.warnings);
}

#[test]
fn layer_timeline_data_without_settings_is_kept_on_save() {
    // No resource 1075: the layer's data makes no timeline, and saving is no deletion.
    let bytes = patch(&to_psd(&doc()), None, Some("A"));
    let r = import("x.psd", &bytes).unwrap();
    assert_eq!(r.document.timeline, None);
    assert!(r.warnings.iter().any(|w| w.contains("no timeline settings")), "{:?}", r.warnings);
    assert!(has_tmln(&to_psd(&r.document)), "the layer keeps its timeline data");
}

#[test]
fn unusable_timeline_settings_are_kept_on_save() {
    // A frame rate of 0 makes no timeline; the resource and the layer data are written back as
    // they were, `hasMotion` still set.
    let bytes = patch(&to_psd(&doc()), Some(resource_at(0.0, true)), Some("B"));
    let r = import("x.psd", &bytes).unwrap();
    assert_eq!(r.document.timeline, None);
    assert!(r.warnings.iter().any(|w| w.contains("timeline settings were not imported")), "{:?}", r.warnings);
    let out = to_psd(&r.document);
    assert_eq!(PsdFile::from_bytes(&out).unwrap().resource(TIMELINE).unwrap().data, resource_at(0.0, true));
    assert!(has_tmln(&out), "the layer keeps its timeline data");
}

#[test]
fn layerless_documents_write_and_delete_their_timeline() {
    for mode in [craft_psd::ColorMode::Multichannel, craft_psd::ColorMode::Indexed] {
        let source = testgen::merged_only(Version::Psd, mode, 8, Compression::Rle, 9, 5).to_bytes().unwrap();
        let written_mode = |bytes: &[u8]| PsdFile::from_bytes(bytes).unwrap().header.color_mode;

        // A new timeline is written.
        let mut d = import("x.psd", &source).unwrap().document;
        let mut t = Timeline::new(20, 10.0);
        (t.current, t.work_start, t.work_end) = (5, 2, 15);
        d.timeline = Some(t.clone());
        let out = to_psd(&d);
        assert_eq!(written_mode(&out), mode, "written without layers");
        assert_eq!(import("x.psd", &out).unwrap().document.timeline, Some(t), "{mode:?}: new timeline");

        // An imported one is edited, then deleted.
        let mut d = import("x.psd", &patch(&source, Some(resource(true)), None)).unwrap().document;
        let mut t = d.timeline.clone().expect("imported timeline");
        t.current = 42;
        d.timeline = Some(t.clone());
        let out = to_psd(&d);
        assert_eq!(written_mode(&out), mode, "written without layers");
        assert_eq!(import("x.psd", &out).unwrap().document.timeline, Some(t), "{mode:?}: edited timeline");
        d.timeline = None;
        assert_eq!(import("x.psd", &to_psd(&d)).unwrap().document.timeline, None, "{mode:?}: deleted timeline");
    }
}

#[test]
fn durations_above_the_supported_length_are_not_imported_and_kept_on_save() {
    // 1000 fps for 2000 s is 2,000,000 frames: no timeline, a warning, and the resource is written
    // back as it was rather than shortened.
    let res = resource_for(1000.0, 1_200_000, true);
    let r = import("x.psd", &patch(&to_psd(&doc()), Some(res.clone()), None)).unwrap();
    assert_eq!(r.document.timeline, None);
    assert!(r.warnings.iter().any(|w| w.contains("timeline settings were not imported")), "{:?}", r.warnings);
    assert_eq!(PsdFile::from_bytes(&to_psd(&r.document)).unwrap().resource(TIMELINE).unwrap().data, res);

    // Half as long is within the limit and opens at its full length.
    let longest = import("x.psd", &patch(&to_psd(&doc()), Some(resource_for(1000.0, 600_000, true)), None)).unwrap().document.timeline;
    let shorter = import("x.psd", &patch(&to_psd(&doc()), Some(resource_for(1000.0, 300_000, true)), None)).unwrap().document.timeline;
    assert!(longest.expect("timeline").duration > shorter.expect("timeline").duration);
}

#[test]
fn video_footage_is_reported_without_a_timeline() {
    let mut f = PsdFile::from_bytes(&to_psd(&doc())).unwrap();
    f.resources.retain(|r| r.id != TIMELINE);
    let rec = f.layers_mut().iter_mut().find(|r| r.name() == "A").unwrap();
    rec.blocks.push(TaggedBlock::new(*b"PxSc", vec![0, 0, 0, 0]));
    let r = import("x.psd", &f.to_bytes().unwrap()).unwrap();
    assert_eq!(r.document.timeline, None);
    assert!(r.warnings.iter().any(|w| w.contains("\"A\"") && w.contains("video footage")), "{:?}", r.warnings);
}
