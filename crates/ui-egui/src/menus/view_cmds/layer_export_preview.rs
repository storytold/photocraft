//! Read-only preview for the Layers to Files dialog. Never encode an image while editing a field.

use std::sync::{Arc, Mutex};

use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _, clicked};
use craft::ui::patterns::form_dialogs::Param;
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use photocraft_doc::Document;
use photocraft_engine::file_cmds::{LayerExportReport, preview_layer_exports};

use crate::i18n::fmt;

const PAGE_SIZE: usize = 3;

struct Preview {
    prefix: String,
    format: String,
    visible_only: bool,
    report: Result<LayerExportReport, String>,
    start: usize,
}

pub(super) fn row(doc: Arc<Document>) -> Param {
    // The modal owns a snapshot. Walk the layer tree only when a naming or visibility input changes.
    let cache = Mutex::new(None::<Preview>);
    Param::custom("layerExportPreview", Label::Empty, move |ui, fields, _| {
        let prefix = fields.text("prefix").unwrap_or_default();
        let format = fields.text("format").unwrap_or("png");
        let visible_only = fields.bool("visibleOnly").unwrap_or(true);
        let mut cache = cache.lock().unwrap_or_else(|err| err.into_inner());
        let changed = cache.as_ref().is_none_or(|p| p.prefix != prefix || p.format != format || p.visible_only != visible_only);
        if changed {
            *cache = Some(Preview {
                prefix: prefix.to_owned(),
                format: format.to_owned(),
                visible_only,
                report: preview_layer_exports(&doc, prefix, format, visible_only).map_err(|err| err.to_string()),
                start: 0,
            });
        }
        ui.vertical(|ui| {
            if let Some(preview) = cache.as_mut() {
                preview.show(ui, changed);
            }
        })
        .response
    })
    .full_width()
}

impl Preview {
    fn show(&mut self, ui: &mut egui::Ui, changed: bool) {
        let report = match &self.report {
            Ok(report) => report,
            Err(error) => {
                if changed {
                    announce(ui.ctx(), error.as_str(), Politeness::Polite);
                }
                ui.add(egui::Label::new(error.as_str()).wrap());
                return;
            }
        };
        let files = report.files.len();
        let skipped = report.skipped.len();
        let total = files + skipped;
        let summary = fmt(tl!("Files to export: {files}   Skipped: {skipped}"), &[("files", &files.to_string()), ("skipped", &skipped.to_string())]);
        ui.label(summary.as_str());
        let before = self.start;
        if total > PAGE_SIZE {
            ui.horizontal(|ui| {
                if clicked(&Button::new(tl!("Previous")).enabled(self.start > 0).show(ui)) {
                    self.start = self.start.saturating_sub(PAGE_SIZE);
                }
                if clicked(&Button::new(tl!("Next")).enabled(self.start + PAGE_SIZE < total).show(ui)) {
                    self.start += PAGE_SIZE;
                }
                ui.label(format!("{}–{} / {total}", self.start + 1, (self.start + PAGE_SIZE).min(total)));
            });
        }
        let mut lines = Vec::new();
        for index in self.start..(self.start + PAGE_SIZE).min(total) {
            let line = if let Some(name) = report.files.get(index) {
                name.clone()
            } else {
                let layer = &report.skipped[index - files];
                let reason = match layer.reason {
                    "hidden by visibleOnly" => tl!("hidden layer or group"),
                    "adjustment layer has no pixels of its own" => tl!("adjustment layer has no pixels of its own"),
                    other => other,
                };
                fmt(tl!("Skipped {name} — {reason}"), &[("reason", reason), ("name", &layer.name)])
            };
            ui.add(egui::Label::new(line.as_str()).wrap().selectable(true));
            lines.push(line);
        }
        if changed || before != self.start {
            announce(ui.ctx(), format!("{summary}\n{}", lines.join("\n")), Politeness::Polite);
        }
    }
}
