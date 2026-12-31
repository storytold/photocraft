//! #30991: eligible flat plain PDFs saved by PhotoCraft reopen with their stored pixels and
//! colour mode, using a resolution derived from the image geometry and a locked `Background`
//! layer. PDF/X, page colour-space overrides, and other PDFs outside the flat template keep the
//! page-rendering import path.

use lopdf::{Document as PdfDocument, Object, Stream, dictionary};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{AlphaChannel, Artboard, Document, Fill, Group, Layer, LayerContent, Path, ShapeLayer, Size, Subpath};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

use crate::{ExportOptions, ImportOptions, PdfOptions, PdfX, PdfXStandard, export, import_with_options_and_interrupt};

/// Builds a flat single-layer raster document of `width` x `height` at `dpi` in `mode`, filled
/// with `pixel` (device channels + alpha 1.0) and a distinct top-left corner pixel `corner`.
fn flat_doc(width: u32, height: u32, dpi: f32, mode: ColorMode, pixel: &[f32], corner: &[f32]) -> Document {
    let fmt = PixelFormat::new(mode, SampleType::U8, true);
    let mut surface = Surface::new(fmt);
    let count = (width as usize) * (height as usize);
    let mut data: Vec<f32> = pixel.iter().copied().cycle().take(count * pixel.len()).collect();
    data[..corner.len()].copy_from_slice(corner);
    surface.write_region(Rect::from_xywh(0, 0, width, height), &data);
    let mut doc = Document::new("flat.pdf", Size::new(width, height), mode, SampleType::U8);
    doc.resolution_dpi = dpi;
    doc.layers = vec![Layer::new("Layer 0", LayerContent::Raster(surface))].into();
    doc
}

/// Checks that `doc` has a single locked `Background` layer (no artboard) with exact pixel values
/// at `(0, 0)` and `(1, 0)`.
fn assert_background_pixels(doc: &Document, want_corner: &[f32], want_rest: &[f32]) -> Result<(), String> {
    assert_eq!(doc.layers.len(), 1, "expected a single Background layer");
    let layer = &doc.layers[0];
    assert_eq!(layer.name, "Background");
    assert!(doc.is_background(layer.id), "layer must be structurally identified as Background");
    let surface = layer.surface().ok_or_else(|| "Background layer must be a raster surface".to_string())?;
    let corner = surface.read_region(Rect::from_xywh(0, 0, 1, 1));
    let rest = surface.read_region(Rect::from_xywh(1, 0, 1, 1));
    for (got, want) in corner.iter().zip(want_corner) {
        assert!((got - want).abs() <= 1.0 / 255.0 + 1e-6, "corner mismatch: got {corner:?}, want {want_corner:?}");
    }
    for (got, want) in rest.iter().zip(want_rest) {
        assert!((got - want).abs() <= 1.0 / 255.0 + 1e-6, "body mismatch: got {rest:?}, want {want_rest:?}");
    }
    Ok(())
}

/// Reopening a flat RGB, Grayscale or CMYK PDF saved by PhotoCraft preserves pixel size,
/// resolution, colour mode, embedded profile and exact pixels on a locked `Background` layer,
/// ignoring the 300 ppi import default.
#[test]
fn flat_rgb_grayscale_and_cmyk_pdfs_reopen_at_saved_size_resolution_and_mode() -> Result<(), String> {
    let cases = [
        (120, 80, 72.0_f32, ColorMode::Rgb, vec![0.2, 0.6, 0.8, 1.0], vec![0.9, 0.1, 0.3, 1.0], craft_cms::Builtin::DisplayP3),
        (10, 2, 350.0_f32, ColorMode::Rgb, vec![0.2, 0.6, 0.8, 1.0], vec![0.9, 0.1, 0.3, 1.0], craft_cms::Builtin::DisplayP3),
        (100, 50, 350.0_f32, ColorMode::Rgb, vec![0.2, 0.6, 0.8, 1.0], vec![0.9, 0.1, 0.3, 1.0], craft_cms::Builtin::DisplayP3),
        (2, 1, 501.0_f32, ColorMode::Grayscale, vec![0.4, 1.0], vec![0.8, 1.0], craft_cms::Builtin::SGray),
        (2, 10, 350.0_f32, ColorMode::Grayscale, vec![0.4, 1.0], vec![0.8, 1.0], craft_cms::Builtin::SGray),
        (10, 5, 112.5_f32, ColorMode::Grayscale, vec![0.4, 1.0], vec![0.8, 1.0], craft_cms::Builtin::SGray),
        (90, 60, 150.0_f32, ColorMode::Grayscale, vec![0.4, 1.0], vec![0.8, 1.0], craft_cms::Builtin::SGray),
        (64, 48, 200.0_f32, ColorMode::Cmyk, vec![0.1, 0.3, 0.5, 0.2, 1.0], vec![0.8, 0.0, 0.4, 0.1, 1.0], craft_cms::Builtin::CoatedCmyk),
    ];

    for (w, h, dpi, mode, body, corner, builtin) in cases {
        for embed_icc in [false, true] {
            let mut src = flat_doc(w, h, dpi, mode, &body, &corner);
            let profile = builtin.profile().to_bytes();
            if embed_icc {
                src.icc_profile = Some(profile.clone());
            }
            let saved = export(&src, "saved.pdf", &ExportOptions::default()).map_err(|e| format!("save PDF: {e}"))?;
            // Default ImportOptions asks for 300 ppi; our own flat PDF must ignore that and open
            // at its saved size and resolution.
            let opened = import_with_options_and_interrupt("saved.pdf", &saved.bytes, &ImportOptions::default(), &Interrupt::NONE)
                .map_err(|e| format!("reopen saved PDF: {e}"))?;
            let doc = &opened.document;
            assert_eq!(doc.size, Size::new(w, h), "{mode:?} embed_icc={embed_icc}");
            assert_eq!(doc.resolution_dpi, dpi, "{w}x{h} {mode:?} embed_icc={embed_icc}");
            assert_eq!(doc.mode, mode, "{mode:?} embed_icc={embed_icc}");
            assert_eq!(doc.depth, SampleType::U8);
            assert_background_pixels(doc, &corner, &body)?;
            if embed_icc {
                assert_eq!(doc.icc_profile.as_deref(), Some(profile.as_ref()), "{mode:?} keeps embedded ICC profile");
            } else {
                assert!(doc.icc_profile.is_none());
            }
        }
    }
    Ok(())
}

#[test]
fn flat_pdf_skips_the_dialog_but_explicit_answers_render_a_read_only_page() {
    use crate::pdf_import::{PdfOpenOptions, dialog_snapshot, opens_as_image};
    use std::sync::Arc;

    let doc = flat_doc(120, 80, 72.0, ColorMode::Grayscale, &[0.4, 1.0], &[0.8, 1.0]);
    let bytes = Arc::new(export(&doc, "saved.pdf", &ExportOptions::default()).unwrap().bytes);
    assert!(opens_as_image(&bytes, None, &Interrupt::NONE));
    assert!(dialog_snapshot(&bytes, &Interrupt::NONE).unwrap().is_none());
    let open = |opts| import_with_options_and_interrupt("dir/saved.pdf", &bytes, &opts, &Interrupt::NONE).unwrap();
    let direct = open(ImportOptions::default());
    assert_eq!(direct.document.name, "saved.pdf");
    assert!(direct.source_read_only, "reopening flat pixels must not permit overwriting the PDF");
    assert_eq!(direct.document.mode, doc.mode);
    assert_eq!(direct.document.size, doc.size);

    let chosen = open(ImportOptions { pdf: Some(PdfOpenOptions::default()), ..Default::default() });
    assert!(chosen.source_read_only);
    assert_eq!(chosen.document.mode, ColorMode::Rgb);
    assert!(chosen.document.size.width > doc.size.width);
    assert!(chosen.document.artboards().is_empty());

    let ranged = open(ImportOptions { pdf_pages: Some((1, 1)), ..Default::default() });
    assert!(ranged.source_read_only);
    assert_eq!(ranged.document.artboards().len(), 1);
    assert_eq!(ranged.document.size, chosen.document.size);
}

/// A PDF from another program (no PhotoCraft creator mark) still opens through the normal
/// rasterizer at the requested import DPI as a `Page 1` artboard.
#[test]
fn pdf_from_another_program_opens_through_normal_rasterizer() -> Result<(), String> {
    let mut pdf = PdfDocument::with_version("1.5");
    let pages_id = pdf.new_object_id();
    let content_id = pdf.add_object(Stream::new(dictionary! {}, b"0 0 1 rg 0 0 120 80 re f".to_vec()));
    let page_id = pdf.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => Object::Array(vec![Object::Real(0.0), Object::Real(0.0), Object::Real(120.0), Object::Real(80.0)]),
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    pdf.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => Object::Array(vec![Object::Reference(page_id)]),
            "Count" => 1,
        }),
    );
    let catalog = pdf.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    pdf.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).map_err(|e| format!("write third-party PDF: {e}"))?;

    let opened =
        import_with_options_and_interrupt("third_party.pdf", &bytes, &ImportOptions::default(), &Interrupt::NONE).map_err(|e| format!("open PDF: {e}"))?;
    let doc = &opened.document;
    // 120 x 80 pt rendered at default 300 ppi -> 500 x 333 px inside an artboard `Page 1`.
    assert_eq!(doc.size, Size::new(500, 333));
    assert!((doc.resolution_dpi - 300.0).abs() < 0.01);
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].name, "Page 1");
    assert!(matches!(&doc.layers[0].content, LayerContent::Group(g) if g.artboard.is_some()));
    Ok(())
}

#[test]
fn pdfx_with_output_intent_keeps_page_rendering() -> Result<(), String> {
    let src = flat_doc(120, 80, 72.0, ColorMode::Rgb, &[0.2, 0.6, 0.8, 1.0], &[0.9, 0.1, 0.3, 1.0]);
    let opts = ExportOptions {
        pdf: PdfOptions {
            x: Some(PdfX {
                standard: PdfXStandard::X4,
                profile: craft_cms::Builtin::CoatedCmyk.profile().to_bytes(),
                source: None,
                convert: true,
                intent: craft_cms::Intent::RelativeColorimetric,
                bpc: true,
                bleed_pt: 4.0,
            }),
        },
        ..Default::default()
    };
    let saved = export(&src, "print.pdf", &opts).map_err(|e| format!("save PDF/X: {e}"))?;
    let opened =
        import_with_options_and_interrupt("print.pdf", &saved.bytes, &ImportOptions::default(), &Interrupt::NONE).map_err(|e| format!("open PDF/X: {e}"))?;
    let doc = &opened.document;
    assert_eq!(doc.size, Size::new(500, 333));
    assert_eq!(doc.mode, ColorMode::Rgb);
    assert_eq!(doc.layers[0].name, "Page 1");
    assert!(matches!(&doc.layers[0].content, LayerContent::Group(g) if g.artboard.is_some()));
    Ok(())
}

#[test]
fn own_flat_pdf_with_page_colour_space_keeps_page_rendering() -> Result<(), String> {
    let src = flat_doc(120, 80, 72.0, ColorMode::Rgb, &[0.8, 0.2, 0.3, 1.0], &[0.8, 0.2, 0.3, 1.0]);
    let saved = export(&src, "default_rgb.pdf", &ExportOptions::default()).map_err(|e| format!("save PDF: {e}"))?;
    let mut pdf = PdfDocument::load_mem(&saved.bytes).map_err(|e| format!("load saved PDF: {e}"))?;
    let page_id = *pdf.get_pages().values().next().ok_or("saved PDF has no page")?;
    let profile = craft_cms::Builtin::DisplayP3.profile().to_bytes();
    let icc = pdf.add_object(Stream::new(dictionary! { "N" => 3 }, profile.to_vec()));
    let colour_spaces = pdf.add_object(dictionary! { "DefaultRGB" => vec![Object::Name(b"ICCBased".to_vec()), Object::Reference(icc)] });
    let page = pdf.get_object_mut(page_id).and_then(Object::as_dict_mut).map_err(|e| format!("page dict: {e}"))?;
    let resources = page.get_mut(b"Resources").and_then(Object::as_dict_mut).map_err(|e| format!("page resources: {e}"))?;
    resources.set("ColorSpace", colour_spaces);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).map_err(|e| format!("save PDF with DefaultRGB: {e}"))?;

    let opened = import_with_options_and_interrupt("default_rgb.pdf", &bytes, &ImportOptions::default(), &Interrupt::NONE)
        .map_err(|e| format!("open PDF with DefaultRGB: {e}"))?;
    let doc = &opened.document;
    let LayerContent::Group(group) = &doc.layers[0].content else {
        return Err("expected page rendering with a page colour-space override".into());
    };
    assert!(group.artboard.is_some());
    let surface = group.children[0].surface().ok_or("rendered page layer must be raster")?;
    let pixel = surface.read_region(Rect::from_xywh(10, 10, 1, 1));
    assert!(pixel[0] > 0.85, "expected DefaultRGB to affect the rendered colour, got {pixel:?}");
    Ok(())
}

/// Unmeasured PhotoCraft PDF cases (artboards, spot channels, live vector shapes) keep today's
/// rasterized artboard import path.
#[test]
fn artboard_spot_and_vector_pdfs_keep_existing_import_path() -> Result<(), String> {
    // 1. Single artboard document (72 ppi, 120x80) -> still opens at 300 ppi as an artboard.
    let mut ab_doc = Document::new("ab.pdf", Size::new(120, 80), ColorMode::Rgb, SampleType::U8);
    ab_doc.resolution_dpi = 72.0;
    let group = Group {
        children: vec![Layer::new("Bg", LayerContent::Raster(Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true))))],
        expanded: true,
        artboard: Some(Artboard::new(Rect::from_xywh(0, 0, 120, 80))),
        frame_stroke: None,
    };
    ab_doc.layers = vec![Layer::new("Artboard 1", LayerContent::Group(group))].into();
    let ab_saved = export(&ab_doc, "ab.pdf", &ExportOptions::default()).map_err(|e| format!("save artboard PDF: {e}"))?;
    let ab_opened = import_with_options_and_interrupt("ab.pdf", &ab_saved.bytes, &ImportOptions::default(), &Interrupt::NONE)
        .map_err(|e| format!("open artboard PDF: {e}"))?;
    assert_eq!(ab_opened.document.size, Size::new(500, 333));
    assert!(matches!(&ab_opened.document.layers[0].content, LayerContent::Group(g) if g.artboard.is_some()));

    // 2. Spot channel document -> still opens at 300 ppi as an artboard.
    let mut spot_doc = flat_doc(120, 80, 72.0, ColorMode::Rgb, &[1.0, 1.0, 1.0, 1.0], &[1.0, 1.0, 1.0, 1.0]);
    let mut spot_surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    spot_surface.write_region(Rect::from_xywh(0, 0, 120, 80), &vec![0.5; 120 * 80]);
    spot_doc.channels.push(AlphaChannel { spot: Some((Color::rgb(1.0, 0.0, 0.0), 1.0)), ..AlphaChannel::new("Spot 1", spot_surface) });
    let spot_saved = export(&spot_doc, "spot.pdf", &ExportOptions::default()).map_err(|e| format!("save spot PDF: {e}"))?;
    let spot_opened = import_with_options_and_interrupt("spot.pdf", &spot_saved.bytes, &ImportOptions::default(), &Interrupt::NONE)
        .map_err(|e| format!("open spot PDF: {e}"))?;
    assert_eq!(spot_opened.document.size, Size::new(500, 333));

    // 3. Live vector shape on top -> still opens at 300 ppi as an artboard.
    let mut vec_doc = flat_doc(120, 80, 72.0, ColorMode::Rgb, &[1.0, 1.0, 1.0, 1.0], &[1.0, 1.0, 1.0, 1.0]);
    let shape = ShapeLayer {
        path: Path::new(vec![Subpath::polygon(&[(10.0, 10.0), (50.0, 10.0), (50.0, 50.0)])]),
        fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))),
        ..Default::default()
    };
    vec_doc.layers.push(Layer::new("Shape", LayerContent::Shape(shape)));
    let vec_saved = export(&vec_doc, "vec.pdf", &ExportOptions::default()).map_err(|e| format!("save vector PDF: {e}"))?;
    let vec_opened = import_with_options_and_interrupt("vec.pdf", &vec_saved.bytes, &ImportOptions::default(), &Interrupt::NONE)
        .map_err(|e| format!("open vector PDF: {e}"))?;
    assert_eq!(vec_opened.document.size, Size::new(500, 333));
    Ok(())
}

/// Multi-page, truncated, oversized or otherwise malformed PDFs claiming `/Creator (PhotoCraft)`
/// never panic or OOM: they either fall back safely or return a clean error.
#[test]
fn hostile_or_multipage_pdfs_with_photocraft_creator_never_panic() -> Result<(), String> {
    // Multi-page PDF with /Creator (PhotoCraft) falls back to normal multi-page artboard import.
    let mut pdf = PdfDocument::with_version("1.5");
    let pages_id = pdf.new_object_id();
    let c1 = pdf.add_object(Stream::new(dictionary! {}, b"1 0 0 rg 0 0 60 40 re f".to_vec()));
    let c2 = pdf.add_object(Stream::new(dictionary! {}, b"0 1 0 rg 0 0 60 40 re f".to_vec()));
    let p1 = pdf.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => Object::Array(vec![0.into(), 0.into(), 60.into(), 40.into()]),
        "Contents" => c1, "Resources" => dictionary! {},
    });
    let p2 = pdf.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => Object::Array(vec![0.into(), 0.into(), 60.into(), 40.into()]),
        "Contents" => c2, "Resources" => dictionary! {},
    });
    pdf.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => Object::Array(vec![Object::Reference(p1), Object::Reference(p2)]), "Count" => 2,
        }),
    );
    let catalog = pdf.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    let info = pdf.add_object(dictionary! { "Creator" => Object::string_literal("PhotoCraft") });
    pdf.trailer.set("Root", catalog);
    pdf.trailer.set("Info", info);
    let mut multi_bytes = Vec::new();
    pdf.save_to(&mut multi_bytes).map_err(|e| format!("write multi-page PDF: {e}"))?;
    let multi = import_with_options_and_interrupt("multi.pdf", &multi_bytes, &ImportOptions { pdf_dpi: 72.0, ..Default::default() }, &Interrupt::NONE)
        .map_err(|e| format!("open multi-page PDF: {e}"))?;
    assert_eq!(multi.document.layers.len(), 2);

    // Oversized image dimensions with /Creator (PhotoCraft) must be refused cleanly, never OOM.
    let mut huge = PdfDocument::with_version("1.5");
    let pages_id = huge.new_object_id();
    let img_id = huge.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => 100_000_i64, "Height" => 100_000_i64,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        vec![0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    ));
    let content_id = huge.add_object(Stream::new(dictionary! {}, b"q 100 0 0 100 0 0 cm /Im0 Do Q\n".to_vec()));
    let page_id = huge.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => Object::Array(vec![0.into(), 0.into(), 100.into(), 100.into()]),
        "Contents" => content_id,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img_id } },
    });
    huge.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => Object::Array(vec![Object::Reference(page_id)]), "Count" => 1,
        }),
    );
    let catalog = huge.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    let info = huge.add_object(dictionary! { "Creator" => Object::string_literal("PhotoCraft") });
    huge.trailer.set("Root", catalog);
    huge.trailer.set("Info", info);
    let mut huge_bytes = Vec::new();
    huge.save_to(&mut huge_bytes).map_err(|e| format!("write oversized PDF: {e}"))?;
    let res = import_with_options_and_interrupt("huge.pdf", &huge_bytes, &ImportOptions::default(), &Interrupt::NONE);
    if let Ok(opened) = res {
        assert_ne!(opened.document.size, Size::new(100_000, 100_000), "oversized PhotoCraft-marked image must not bypass the memory budget");
        assert!(matches!(&opened.document.layers[0].content, LayerContent::Group(g) if g.artboard.is_some()));
    }

    // Truncated stream with /Creator (PhotoCraft) must not panic (falls back safely).
    let mut bad = PdfDocument::with_version("1.5");
    let pages_id = bad.new_object_id();
    let img_id = bad.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => 20_i64, "Height" => 20_i64,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        vec![0xFF, 0x00, 0xAB], // invalid zlib stream
    ));
    let content_id = bad.add_object(Stream::new(dictionary! {}, b"q 20 0 0 20 0 0 cm /Im0 Do Q\n".to_vec()));
    let page_id = bad.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => Object::Array(vec![0.into(), 0.into(), 20.into(), 20.into()]),
        "Contents" => content_id,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img_id } },
    });
    bad.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => Object::Array(vec![Object::Reference(page_id)]), "Count" => 1,
        }),
    );
    let catalog = bad.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    let info = bad.add_object(dictionary! { "Creator" => Object::string_literal("PhotoCraft") });
    bad.trailer.set("Root", catalog);
    bad.trailer.set("Info", info);
    let mut bad_bytes = Vec::new();
    bad.save_to(&mut bad_bytes).map_err(|e| format!("write corrupt stream PDF: {e}"))?;
    let _ = import_with_options_and_interrupt("bad.pdf", &bad_bytes, &ImportOptions::default(), &Interrupt::NONE);
    Ok(())
}

/// A flat PDF with notes still round-trips its size, resolution and mode cleanly, and its notes
/// remain readable.
#[test]
fn flat_pdf_with_notes_keeps_creator_mark_and_reopens_at_saved_size() -> Result<(), String> {
    let mut src = flat_doc(120, 80, 72.0, ColorMode::Rgb, &[0.5, 0.5, 0.5, 1.0], &[1.0, 0.0, 0.0, 1.0]);
    src.notes.push(photocraft_doc::Note { text: "check edge".into(), position: [20.0, 30.0], ..Default::default() });
    let saved = export(&src, "noted.pdf", &ExportOptions::default()).map_err(|e| format!("save noted PDF: {e}"))?;
    let opened = import_with_options_and_interrupt("noted.pdf", &saved.bytes, &ImportOptions::default(), &Interrupt::NONE)
        .map_err(|e| format!("open noted PDF: {e}"))?;
    assert_eq!(opened.document.size, Size::new(120, 80));
    assert!((opened.document.resolution_dpi - 72.0).abs() < 0.01);
    assert_eq!(opened.document.layers.len(), 1);
    assert!(opened.document.is_background(opened.document.layers[0].id));
    let (notes, _) = crate::pdf::read_notes(&saved.bytes).map_err(|e| format!("read notes back: {e}"))?;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].text, "check edge");
    Ok(())
}

/// Adding a visible annotation appearance (such as a stamp, form widget, or a note with `/AP`) to
/// a PhotoCraft-saved flat PDF makes it fall back to page rendering so the annotation appearance
/// is preserved instead of silently dropped.
#[test]
fn own_flat_pdf_with_visible_stamp_or_widget_annotation_falls_back_to_page_rendering() -> Result<(), String> {
    let src = flat_doc(120, 80, 72.0, ColorMode::Rgb, &[0.0, 0.0, 1.0, 1.0], &[0.0, 0.0, 1.0, 1.0]);
    let saved = export(&src, "annotated.pdf", &ExportOptions::default()).map_err(|e| format!("save PDF: {e}"))?;

    for subtype in ["Stamp", "Widget", "Text"] {
        let mut pdf = PdfDocument::load_mem(&saved.bytes).map_err(|e| format!("load saved PDF: {e}"))?;
        let page_id = *pdf.get_pages().values().next().ok_or("saved PDF has no page")?;
        let ap_stream = pdf.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => Object::Array(vec![0.into(), 0.into(), 120.into(), 80.into()]),
            },
            b"1 0 0 rg 0 0 120 80 re f\n".to_vec(),
        ));
        let annot_id = pdf.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => subtype,
            "Rect" => Object::Array(vec![0.into(), 0.into(), 120.into(), 80.into()]),
            "F" => 4,
            "AP" => dictionary! { "N" => Object::Reference(ap_stream) },
        });
        let page_dict = pdf.get_object_mut(page_id).and_then(Object::as_dict_mut).map_err(|e| format!("page dict: {e}"))?;
        page_dict.set("Annots", Object::Array(vec![Object::Reference(annot_id)]));
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).map_err(|e| format!("save {subtype} PDF: {e}"))?;

        let opened = import_with_options_and_interrupt("annotated.pdf", &bytes, &ImportOptions::default(), &Interrupt::NONE)
            .map_err(|e| format!("open {subtype}: {e}"))?;
        let doc = &opened.document;
        assert_eq!(doc.size, Size::new(500, 333), "{subtype} annotation must fall back to 300 ppi page rendering");
        assert!((doc.resolution_dpi - 300.0).abs() < 0.01, "{subtype}: got {} dpi", doc.resolution_dpi);
        let LayerContent::Group(group) = &doc.layers[0].content else {
            return Err(format!("{subtype}: expected Page 1 artboard group"));
        };
        assert!(group.artboard.is_some(), "{subtype}: expected artboard");
        let surface = group.children[0].surface().ok_or("rendered page layer must be raster")?;
        let px = surface.read_region(Rect::from_xywh(10, 10, 1, 1));
        assert!(px[0] > 0.9 && px[2] < 0.1, "{subtype}: visible red annotation appearance must be rendered, got {px:?}");
    }
    Ok(())
}

/// When a valid PhotoCraft-saved flat PDF exceeds the own-flat pixel-memory budget, import falls
/// back to page rendering (which respects `pdf_dpi` and `effective_dpi`) rather than failing with
/// `IoError::Unsupported`.
#[test]
fn over_budget_own_flat_pdf_falls_back_to_page_rendering() -> Result<(), String> {
    // 512x512 CMYK at 300 ppi: own-flat estimate (~4.75 MiB: 1 MiB decoded + 1.25 MiB surface +
    // 2.5 MiB band conversion buffer) exceeds a 2 MiB budget, while page rendering at 72 ppi fits.
    let src = flat_doc(512, 512, 300.0, ColorMode::Cmyk, &[0.1, 0.3, 0.5, 0.2, 1.0], &[0.8, 0.0, 0.4, 0.1, 1.0]);
    let saved = export(&src, "large_cmyk.pdf", &ExportOptions::default()).map_err(|e| format!("save CMYK PDF: {e}"))?;

    let opts = ImportOptions { pdf_dpi: 72.0, flat_max_pixel_bytes: 2 << 20, ..Default::default() };
    let opened = import_with_options_and_interrupt("large_cmyk.pdf", &saved.bytes, &opts, &Interrupt::NONE)
        .map_err(|e| format!("over-budget own-flat PDF should fall back to page rendering: {e}"))?;
    let doc = &opened.document;
    assert_eq!(doc.size, Size::new(123, 123));
    assert!((doc.resolution_dpi - 72.0).abs() < 0.01);
    assert_eq!(doc.layers[0].name, "Page 1");
    assert!(matches!(&doc.layers[0].content, LayerContent::Group(g) if g.artboard.is_some()));
    Ok(())
}

/// With `pdf_own_flat` off (a placed file, a smart object's contents) a PhotoCraft flat PDF renders at the import
/// resolution like any other page, whatever resolution it was saved at.
#[test]
fn own_flat_pdf_renders_at_import_resolution_when_not_opened() -> Result<(), String> {
    let src = flat_doc(120, 80, 72.0, ColorMode::Rgb, &[0.2, 0.6, 0.8, 1.0], &[0.9, 0.1, 0.3, 1.0]);
    let saved = export(&src, "saved.pdf", &ExportOptions::default()).map_err(|e| format!("save PDF: {e}"))?;
    let opts = ImportOptions { pdf_own_flat: false, ..Default::default() };
    let opened = import_with_options_and_interrupt("saved.pdf", &saved.bytes, &opts, &Interrupt::NONE).map_err(|e| format!("reopen saved PDF: {e}"))?;
    let doc = &opened.document;
    assert_eq!(doc.size, Size::new(500, 333));
    assert!((doc.resolution_dpi - 300.0).abs() < 0.01);
    assert_eq!(doc.layers[0].name, "Page 1");
    Ok(())
}

/// An image in an optional-content group may be hidden by the page's default state, which only page rendering
/// honours, so an `/OC` entry on `/Im0` keeps the page-rendering path.
#[test]
fn own_flat_pdf_with_optional_content_image_keeps_page_rendering() -> Result<(), String> {
    let src = flat_doc(120, 80, 72.0, ColorMode::Rgb, &[0.2, 0.6, 0.8, 1.0], &[0.9, 0.1, 0.3, 1.0]);
    let saved = export(&src, "oc.pdf", &ExportOptions::default()).map_err(|e| format!("save PDF: {e}"))?;
    let mut pdf = PdfDocument::load_mem(&saved.bytes).map_err(|e| format!("load saved PDF: {e}"))?;
    let group = pdf.add_object(dictionary! { "Type" => "OCG", "Name" => Object::string_literal("Hidden") });
    let page_id = *pdf.get_pages().values().next().ok_or("saved PDF has no page")?;
    let xobjects = pdf
        .get_object(page_id)
        .and_then(Object::as_dict)
        .and_then(|page| page.get(b"Resources"))
        .and_then(Object::as_dict)
        .and_then(|resources| resources.get(b"XObject"))
        .and_then(Object::as_dict)
        .map_err(|e| format!("page XObjects: {e}"))?;
    let image_id = xobjects.get(b"Im0").and_then(Object::as_reference).map_err(|e| format!("Im0: {e}"))?;
    let image = pdf.get_object_mut(image_id).and_then(Object::as_stream_mut).map_err(|e| format!("Im0 stream: {e}"))?;
    image.dict.set("OC", group);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).map_err(|e| format!("save PDF with /OC: {e}"))?;

    let opened =
        import_with_options_and_interrupt("oc.pdf", &bytes, &ImportOptions::default(), &Interrupt::NONE).map_err(|e| format!("open PDF with /OC: {e}"))?;
    let doc = &opened.document;
    assert_eq!(doc.layers[0].name, "Page 1", "an /OC image is rendered by the page, not imported as pixels");
    assert_eq!(doc.size, Size::new(500, 333));
    Ok(())
}
