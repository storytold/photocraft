//! Keep the saved raster and inert text evidence. The public XCF specification
//! ("Layer properties", "Parasites") and parasite registry §5 identify the
//! container and its name, without specifying a portable text layout grammar.
//! <https://developer.gimp.org/core/standards/xcf/>
//! <https://developer.gimp.org/core/specifications/parasites/>

use craft_xcf::records::{self, Property, Scan, StopReason};
use photocraft_doc::Layer;
use photocraft_doc::import_conversion::{ConversionDisposition, ConversionEntry, ConversionReason, NativeTargetRef, SourceItemRef};
use photocraft_raster::Interrupt;

use super::{Report, Result, Warnings, bounded_text};
use crate::xcf::{IoError, map_error};

const PROP_PARASITES: u32 = 21;
const PROP_TEXT_LAYER_FLAGS: u32 = 26;

impl Report<'_> {
    pub(in crate::xcf) fn text(
        &mut self,
        index: usize,
        layer: &Layer,
        properties: &Scan<Property<'_>>,
        budget: &mut records::Budget,
        warnings: &mut Warnings,
        ctl: &Interrupt<'_>,
    ) -> Result<()> {
        let modified = properties.records.iter().any(|property| {
            property.kind == PROP_TEXT_LAYER_FLAGS && <[u8; 4]>::try_from(property.payload).is_ok_and(|bytes| u32::from_be_bytes(bytes) & 2 != 0)
        });
        let warning = if modified {
            "is a text layer with pixels modified independently. It opens as pixels without editable text"
        } else {
            "is a text layer and opens as pixels without editable text"
        };
        warnings.layer(&layer.name, warning);

        let mut source = SourceItemRef { kind: "layer".into(), ordinal: index as u32, name: bounded_text(&layer.name), ..Default::default() };
        let mut retained = false;
        let mut omitted = properties.stopped.map(|diagnostic| omission(diagnostic.reason));
        for property in properties.records.iter().filter(|property| property.kind == PROP_PARASITES) {
            let start = property.offset + (property.raw.len() - property.payload.len());
            let scan = records::parasites(property.payload, start, records::Limits::default(), budget, &|| !ctl.cancelled()).map_err(map_error)?;
            if let Some(stop) = scan.stopped {
                omitted = Some(omission(stop.reason));
            }
            // Duplicate records are historical evidence, never instructions.
            // Give each retained payload its own exact source offset.
            for record in scan.records.iter().filter(|record| record.name == b"gimp-text-layer") {
                ctl.check().map_err(|_| IoError::Cancelled)?;
                if record.payload.is_empty() {
                    omitted = Some(ConversionReason::InvalidOptionalData);
                    continue;
                }
                source.record_offset = Some((record.offset + (record.raw.len() - record.payload.len())) as u64);
                if let Some(attachment) = self.retain_record(&source, "xcf.text", "xcf_text_configuration", record.payload) {
                    retained = true;
                    self.text_entry(layer, source.clone(), ConversionReason::NativeLimitation, Some(attachment))?;
                } else {
                    omitted = Some(ConversionReason::RetentionLimit);
                }
            }
        }
        // At most one additional entry per layer even when a property has
        // thousands of duplicates after the report allowance is exhausted.
        if !retained || omitted.is_some() {
            if omitted.is_some() {
                warnings.layer(&layer.name, "has incomplete text source data in the conversion report");
            }
            source.record_offset = None;
            self.text_entry(layer, source, omitted.unwrap_or(ConversionReason::MissingMapping), None)?;
        }
        Ok(())
    }

    fn text_entry(&mut self, layer: &Layer, source: SourceItemRef, reason: ConversionReason, attachment: Option<u32>) -> Result<()> {
        let (disposition, description) = if attachment.is_some() {
            (ConversionDisposition::RetainedUnapplied, "Text opened as pixels. The original text data is available for inspection only.")
        } else {
            (ConversionDisposition::SkippedNonessential, "Text opened as pixels. Text data was missing or could not be retained.")
        };
        self.append(ConversionEntry {
            feature_code: "xcf.text".into(),
            source,
            targets: vec![NativeTargetRef { layer_id: Some(layer.id), label: bounded_text(&layer.name), ..Default::default() }],
            disposition,
            reason,
            source_description: "XCF text layer".into(),
            native_description: description.into(),
            attachments: attachment.into_iter().collect(),
        })
    }
}

fn omission(reason: StopReason) -> ConversionReason {
    match reason {
        StopReason::Malformed => ConversionReason::InvalidOptionalData,
        StopReason::Unsupported => ConversionReason::NativeLimitation,
        _ => ConversionReason::RetentionLimit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xcf::tests::{TestImage, TestLayer, W};
    use photocraft_doc::{LayerContent, import_conversion::ImportConversion};

    // Original in-memory records and RGBA samples generated with PhotoCraft's
    // specification-based test writer. The payloads are arbitrary opaque bytes.
    fn source(version: u32, packets: &[(&str, &[u8])]) -> Vec<u8> {
        let mut image = TestImage::rgb8(1, 1);
        image.version = version;
        let mut layer = TestLayer::rgba("Saved text", 1, 1, vec![73, 25, 191, 255]);
        let mut records = W { out: Vec::new(), wide: version >= 11 };
        for (name, payload) in packets {
            records.string(name);
            records.u32(1);
            records.u32(payload.len() as u32);
            records.out.extend_from_slice(payload);
        }
        layer.props.push((PROP_PARASITES, records.out));
        image.layers.push(layer);
        image.write()
    }

    #[test]
    fn duplicate_text_without_flags_keeps_each_original_payload_and_the_same_saved_pixels_after_reopen() {
        let first = b"original\0uninterpreted\xff";
        let last = b"second\0";
        for version in [3, 26] {
            let bytes = source(version, &[("gimp-text-layer", first), ("other", b"unrelated"), ("gimp-text-layer", last)]);
            let imported = crate::import("text.xcf", &bytes).unwrap();
            let doc = &imported.document;
            let layer = &doc.layers[0];
            let LayerContent::Raster(surface) = &layer.content else { panic!("expected saved pixels") };
            assert_eq!(surface.pixel(0, 0), [73. / 255., 25. / 255., 191. / 255., 1.]);
            assert!(imported.warnings.iter().any(|message| message.contains("without editable text")));
            let Some(ImportConversion::Report(report)) = doc.metadata.import_conversion.as_deref() else { panic!("missing source report") };
            assert_eq!(report.entries.len(), 2);
            assert_eq!(report.attachments.len(), 2);
            for (entry, expected) in report.entries.iter().zip([first.as_slice(), last.as_slice()]) {
                assert_eq!(entry.disposition, ConversionDisposition::RetainedUnapplied);
                assert_eq!(entry.reason, ConversionReason::NativeLimitation);
                assert_eq!(entry.targets[0].layer_id, Some(layer.id));
                let attachment = &report.attachments[entry.attachments[0] as usize];
                assert_eq!(attachment.owner, entry.source);
                assert_eq!(attachment.bytes.as_slice(), expected);
                let offset = entry.source.record_offset.unwrap() as usize;
                assert_eq!(&bytes[offset..offset + expected.len()], expected);
            }
            let native = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
            let reopened = photocraft_format::load_from_bytes(&native).unwrap();
            assert_eq!(reopened.layers, doc.layers);
            assert_eq!(reopened.metadata.import_conversion, doc.metadata.import_conversion);
        }
    }

    #[test]
    fn partial_retention_records_the_omission_without_losing_smaller_payloads() {
        let bytes = source(26, &[("gimp-text-layer", b"too long"), ("gimp-text-layer", b"fit")]);
        let xcf = craft_xcf::Xcf::parse_with(&bytes, &|| true).unwrap();
        let mut budget = records::Budget::default();
        let properties = xcf.layer_properties(0, records::Limits::default(), &mut budget, &|| true).unwrap();
        let mut report = Report::new(&bytes, 26);
        report.raw_remaining = 3;
        let mut warnings = Warnings::default();
        let layer = Layer::group("test target", Vec::new());
        report.text(0, &layer, &properties, &mut budget, &mut warnings, &Interrupt::NONE).unwrap();
        assert_eq!(report.report.attachments.len(), 1);
        assert_eq!(report.report.attachments[0].bytes.as_slice(), b"fit");
        assert!(report.report.entries.iter().any(|entry| entry.reason == ConversionReason::RetentionLimit && entry.attachments.is_empty()));
        assert!(warnings.finish().iter().any(|message| message.contains("incomplete")));
    }
}
