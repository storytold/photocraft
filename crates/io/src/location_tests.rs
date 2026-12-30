//! What [`super::without_location`] takes out of each kind of metadata, and what it keeps.

use craft_tiff::tags::{COPYRIGHT, DATE_TIME_ORIGINAL, EXIF_IFD, GPS_LATITUDE, GPS_LATITUDE_REF, MAKE};
use craft_tiff::{IfdBuilder, TiffWriter, Value};
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Size;

use super::*;
use crate::{ExportOptions, export, import};

/// A latitude whose bytes are easy to look for in what is left.
const LATITUDE: [(u32, u32); 3] = [(45, 1), (26, 1), (312_345, 100_000)];
const DATE: &str = "2024:05:01 10:30:00";

fn gps_directory() -> IfdBuilder {
    IfdBuilder::new().with(GPS_LATITUDE_REF, Value::Ascii("N".into())).with(GPS_LATITUDE, Value::Rational(LATITUDE.to_vec()))
}

/// Camera, date and GPS directories, with a second main directory after them.
fn photo_exif(order: ByteOrder) -> Vec<u8> {
    let mut main = IfdBuilder::new().with(MAKE, Value::Ascii("TestMake".into())).with(COPYRIGHT, Value::Ascii("Example".into()));
    main.set_child(EXIF_IFD, IfdBuilder::new().with(DATE_TIME_ORIGINAL, Value::Ascii(DATE.into())));
    main.set_child(GPS_IFD, gps_directory());
    // A tag past the GPS pointer, so taking the pointer out moves an entry.
    main.set(0x9c9b, Value::Byte(b"T\0i\0t\0l\0e\0".to_vec()));
    let second = IfdBuilder::new().with(MAKE, Value::Ascii("Thumbnail".into()));
    TiffWriter::new(order, false).write(&[main, second]).unwrap()
}

fn holds(bytes: &[u8], order: ByteOrder, value: u32) -> bool {
    let mut wanted = Vec::new();
    order.put_u32(&mut wanted, value);
    bytes.windows(4).any(|w| w == wanted)
}

fn packet(description: &str) -> String {
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?><x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">{description}</rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>"
    )
}

fn without_places(xmp: &str) -> Option<String> {
    xmp_without_places(&Arc::from(xmp)).unwrap().map(|x| x.to_string())
}

#[test]
fn exif_loses_only_its_gps_directory() {
    for order in [ByteOrder::Little, ByteOrder::Big] {
        for header in [&b""[..], b"Exif\0\0"] {
            let exif = Arc::new([header, &photo_exif(order)].concat());
            assert!(holds(&exif, order, LATITUDE[2].0));
            let out = exif_without_gps(&exif).unwrap().unwrap();
            assert!(out.starts_with(header));
            assert_eq!(out.len(), exif.len(), "nothing moves, so every offset stays right");
            assert!(!holds(&out, order, LATITUDE[2].0), "the coordinates are not left behind");
            let tiff = Tiff::parse(strip_exif_header(&out)).unwrap();
            assert_eq!(tiff.ifds.len(), 2);
            assert_eq!(tiff.ifds[0].string(MAKE).as_deref(), Some("TestMake"));
            assert_eq!(tiff.ifds[0].exif.as_ref().unwrap().string(DATE_TIME_ORIGINAL).as_deref(), Some(DATE));
            assert_eq!(tiff.ifds[0].bytes(0x9c9b), Some(&b"T\0i\0t\0l\0e\0"[..]));
            assert!(!names_gps(&tiff));
        }
    }
}

#[test]
fn exif_without_gps_stays_the_same_block() {
    let exif = Arc::new(TiffWriter::new(ByteOrder::Little, false).write(&[IfdBuilder::new().with(MAKE, Value::Ascii("TestMake".into()))]).unwrap());
    assert!(Arc::ptr_eq(&exif_without_gps(&exif).unwrap().unwrap(), &exif));
}

#[test]
fn exif_with_nothing_but_gps_goes() {
    let mut main = IfdBuilder::new();
    main.set_child(GPS_IFD, gps_directory());
    let exif = Arc::new(TiffWriter::new(ByteOrder::Little, false).write(&[main]).unwrap());
    assert_eq!(exif_without_gps(&exif), Ok(None));
}

/// A main directory with nothing left can't be written, so the block is refused, and its loss reported, when another
/// directory says more.
#[test]
fn exif_whose_first_directory_only_names_gps_is_not_dropped_silently() {
    let mut main = IfdBuilder::new();
    main.set_child(GPS_IFD, gps_directory());
    let second = IfdBuilder::new().with(MAKE, Value::Ascii("TestMake".into()));
    let exif = Arc::new(TiffWriter::new(ByteOrder::Little, false).write(&[main, second]).unwrap());
    assert_eq!(exif_without_gps(&exif), Err(Unreadable));
}

/// Cut short anywhere, a block either loses its GPS directory or is refused; it never keeps it.
#[test]
fn damaged_exif_never_keeps_a_location() {
    let whole = photo_exif(ByteOrder::Little);
    for len in 0..whole.len() {
        if let Ok(Some(out)) = exif_without_gps(&Arc::new(whole[..len].to_vec())) {
            assert!(!names_gps(&Tiff::parse(&out).unwrap()), "cut at {len}");
        }
    }
    assert_eq!(exif_without_gps(&Arc::new(b"not a TIFF".to_vec())), Err(Unreadable));
}

#[test]
fn xmp_loses_gps_and_places_in_every_form() {
    let out = without_places(&packet(
        "<rdf:Description rdf:about=\"\" xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" xmlns:p=\"http://ns.adobe.com/photoshop/1.0/\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" exif:GPSLatitude=\"45,26.05N\" p:City=\"Venezia\" p:Credit=\"Agency\">\
         <exif:GPSLongitude>12,20.32E</exif:GPSLongitude><exif:DateTimeOriginal>2024-05-01T10:30:00</exif:DateTimeOriginal>\
         <Iptc4xmpExt:LocationShown xmlns:Iptc4xmpExt=\"http://iptc.org/std/Iptc4xmpExt/2008-02-29/\"><rdf:Bag><rdf:li rdf:parseType=\"Resource\">\
         <Iptc4xmpExt:City>Murano</Iptc4xmpExt:City></rdf:li></rdf:Bag></Iptc4xmpExt:LocationShown>\
         <dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">Bridge &amp; boats</rdf:li></rdf:Alt></dc:description></rdf:Description>",
    ))
    .unwrap();
    for gone in ["GPS", "45,26", "12,20", "Venezia", "Murano"] {
        assert!(!out.contains(gone), "{gone} is still in {out}");
    }
    for kept in ["Agency", "2024-05-01T10:30:00", "Bridge &amp; boats", "<?xpacket begin="] {
        assert!(out.contains(kept), "{kept} is missing from {out}");
    }
}

/// A prefix is only a name: the namespace it is bound to decides.
#[test]
fn xmp_places_are_told_by_namespace() {
    let renamed = packet("<rdf:Description xmlns:e=\"http://ns.adobe.com/exif/1.0/\" e:GPSLatitude=\"45,26.05N\" e:ISOSpeedRatings=\"200\"/>");
    let out = without_places(&renamed).unwrap();
    assert!(!out.contains("GPS") && out.contains("200"), "{out}");
    let drone = packet("<rdf:Description xmlns:drone=\"http://example.com/drone/1.0/\" drone:GpsLatitude=\"+45.43\" drone:FlightYawDegree=\"+90\"/>");
    let out = without_places(&drone).unwrap();
    assert!(!out.contains("45.43") && out.contains("+90"), "a drone's own GPS fields go too: {out}");
    let foreign = packet("<rdf:Description xmlns:photoshop=\"http://example.com/other/\" photoshop:City=\"not a place\"/>");
    assert_eq!(without_places(&foreign).as_deref(), Some(foreign.as_str()));
}

#[test]
fn iptc_loses_its_place_fields() {
    let field = |number: u8, value: &[u8]| [&[0x1c, 2, number, 0, value.len() as u8], value].concat();
    let long = [&[0x1c, 2, 90, 0x80, 2, 0, 7][..], b"Venezia"].concat();
    let kept = [field(25, b"boats"), field(120, b"Bridge")].concat();
    let iptc = [field(25, b"boats"), field(90, b"Venezia"), long, field(101, b"Italia"), field(120, b"Bridge")].concat();
    assert_eq!(iptc_without_places(&iptc).as_deref(), Ok(&kept[..]));
    assert_eq!(iptc_without_places(&[&iptc[..], &[0, 0]].concat()).as_deref(), Ok(&kept[..]), "padding");
    assert_eq!(iptc_without_places(&[&iptc[..], &[0x1c, 2, 90, 0, 40]].concat()), Err(Unreadable), "a field that runs past the end");
}

/// The document keeps its location; the saved copy has none in any format that holds metadata.
#[test]
fn an_exported_copy_has_no_location_and_the_document_keeps_it() {
    let mut doc = Document::with_background("photo", Size::new(8, 6), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.4, 0.6, 1.0));
    doc.metadata.exif = Some(Arc::new(photo_exif(ByteOrder::Little)));
    doc.metadata.xmp = Some(packet("<rdf:Description xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" exif:GPSLatitude=\"45,26.05N\"/>").into());
    doc.metadata.text = vec![("exif:GPSInfo".into(), "1234".into()), ("Comment".into(), "kept".into())];
    for (file, tiff_layers) in [("a.jpg", false), ("a.png", false), ("a.webp", false), ("a.tif", false), ("a.tif", true), ("a.psd", false), ("a.pcraft", false)]
    {
        let copy = |remove_location| {
            let saved = export(&doc, file, &ExportOptions { tiff_layers, remove_location, ..Default::default() }).unwrap();
            (saved.warnings, import(file, &saved.bytes).unwrap().document.metadata)
        };
        let (warned, plain) = copy(false);
        assert!(names_gps(&Tiff::parse(strip_exif_header(plain.exif.as_ref().unwrap())).unwrap()), "{file}: the location stays unless asked");
        let (still_warned, clean) = copy(true);
        assert_eq!(still_warned, warned, "{file}: nothing to add");
        let exif = Tiff::parse(strip_exif_header(clean.exif.as_ref().unwrap())).unwrap();
        assert!(!names_gps(&exif), "{file}");
        assert_eq!(exif.ifds[0].string(MAKE).as_deref(), Some("TestMake"), "{file}");
        assert_eq!(exif.ifds[0].exif.as_ref().unwrap().string(DATE_TIME_ORIGINAL).as_deref(), Some(DATE), "{file}");
        assert!(clean.xmp.is_none_or(|x| !x.contains("GPS")), "{file}");
        assert!(clean.text.iter().all(|(key, _)| !key.contains("GPS")), "{file}");
    }
    assert!(doc.metadata.exif.as_ref().is_some_and(|e| names_gps(&Tiff::parse(e).unwrap())));
}

#[test]
fn metadata_that_cannot_be_checked_is_left_out_with_a_warning() {
    let mut doc = Document::with_background("photo", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.4, 0.6, 1.0));
    doc.metadata.exif = Some(Arc::new(b"II*\0\xff\xff\xff\xff".to_vec()));
    doc.metadata.xmp = Some("<x:xmpmeta".into());
    doc.metadata.psd_resources.push((IPTC_RESOURCE, String::new(), Arc::new(vec![0x1c, 2, 90, 0, 40])));
    doc.metadata.text.push(("Raw profile type exif".into(), "hex".into()));
    let (copy, warnings) = without_location(&doc, false);
    assert_eq!((copy.metadata.exif, copy.metadata.xmp), (None, None));
    assert!(copy.metadata.psd_resources.is_empty() && copy.metadata.text.is_empty());
    assert_eq!(warnings.len(), 4, "{warnings:?}");
}

/// An entry the reader has to skip could be the GPS pointer.
#[test]
fn exif_with_an_unreadable_entry_is_refused() {
    let mut exif = photo_exif(ByteOrder::Little);
    let main = usize::try_from(Tiff::parse(&exif).unwrap().ifds[0].offset).unwrap();
    let entry = gps_entry(&exif, ByteOrder::Little, main).unwrap();
    exif[entry + 4..entry + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(exif_without_gps(&Arc::new(exif)), Err(Unreadable));
}

/// A layer can hold a packet of its own, also inside a group.
#[test]
fn layers_lose_the_places_in_their_own_xmp() {
    let mut doc = Document::with_background("photo", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.4, 0.6, 1.0));
    let mut inner = doc.layers[0].duplicate();
    inner.xmp =
        Some(packet("<rdf:Description xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" exif:GPSLatitude=\"45,26.05N\" exif:ISOSpeedRatings=\"200\"/>").into());
    doc.layers.push(Layer::group("group", vec![inner]));
    let (copy, warnings) = without_location(&doc, true);
    let xmp = copy.layers[1].children().unwrap()[0].xmp.as_deref().unwrap();
    assert!(!xmp.contains("GPS") && xmp.contains("200"), "{xmp}");
    assert_eq!(warnings, Vec::<String>::new());
}

/// A PSD can hold a second EXIF block, which is kept as it was read.
#[test]
fn a_psd_copy_loses_the_gps_of_its_second_exif_block() {
    let mut doc = Document::with_background("photo", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.4, 0.6, 1.0));
    doc.metadata.psd_resources.push((EXIF_RESOURCE_3, String::new(), Arc::new(photo_exif(ByteOrder::Big))));
    let block = |remove_location| {
        let saved = export(&doc, "a.psd", &ExportOptions { remove_location, ..Default::default() }).unwrap();
        let resources = import("a.psd", &saved.bytes).unwrap().document.metadata.psd_resources;
        let (.., exif) = resources.into_iter().find(|(id, ..)| *id == EXIF_RESOURCE_3).unwrap();
        exif
    };
    assert!(holds(&block(false), ByteOrder::Big, LATITUDE[2].0));
    let clean = block(true);
    assert!(!holds(&clean, ByteOrder::Big, LATITUDE[2].0));
    assert_eq!(Tiff::parse(&clean).unwrap().ifds[0].string(MAKE).as_deref(), Some("TestMake"));
}

/// A packet under another key, with place names and no GPS position, is still a packet.
#[test]
fn a_layer_block_with_place_names_alone_is_left_out() {
    use craft_psd::metadata::{MetadataItem, write_shmd};
    let mut doc = Document::with_background("photo", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.4, 0.6, 1.0));
    let city = packet("<rdf:Description xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\" photoshop:City=\"Lyon\"/>");
    let utf16 = city.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<_>>();
    for data in [city.into_bytes(), utf16] {
        doc.layers[0].psd_blocks = vec![(*LAYER_METADATA, Arc::new(write_shmd(&[MetadataItem::new(*b"othr", data)])))];
        let (copy, warnings) = without_location(&doc, true);
        assert!(copy.layers[0].psd_blocks.is_empty());
        assert_eq!(warnings, ["layer XMP metadata left out: its location could not be removed"]);
    }
}

/// The layer block that holds a packet the reader could not take out goes whole; one without a packet stays.
#[test]
fn a_layer_packet_that_cannot_be_read_is_left_out_with_a_warning() {
    use craft_psd::metadata::{MetadataItem, write_shmd};
    let mut doc = Document::with_background("photo", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.4, 0.6, 1.0));
    let blocks = [
        write_shmd(&[MetadataItem::new(*b"cust", b"damaged exif:GPSLatitude=45,26N".to_vec())]),
        write_shmd(&[MetadataItem::new(*b"cust", "exif:GPSLatitude=45,26N".encode_utf16().flat_map(u16::to_be_bytes).collect())]),
        b"damaged".to_vec(),
        write_shmd(&[MetadataItem::new(*b"mlst", vec![0; 8])]),
    ];
    doc.layers[0].psd_blocks = blocks.iter().map(|block| (*LAYER_METADATA, Arc::new(block.clone()))).collect();
    let (copy, warnings) = without_location(&doc, true);
    assert_eq!(copy.layers[0].psd_blocks, [(*LAYER_METADATA, Arc::new(blocks[3].clone()))]);
    assert_eq!(warnings, ["layer XMP metadata left out: its location could not be removed"]);
}
