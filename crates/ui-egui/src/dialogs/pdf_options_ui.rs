//! Save as PDF: what File › Save As and Save a Copy ask before they write a PDF picked in the
//! save dialog. The standard and the PDF version it brings are on top, the sections General,
//! Compression, Output, Security and Summary beside a list below. The answer is a plain PDF, or PDF/X-1a:2001,
//! PDF/X-3:2002 or PDF/X-4:2008 for a printer, with the output condition (a CMYK profile), the
//! colour conversion and the bleed already inside the document. The document is never changed.
//!
//! The framework's own PDF dialog (`HostedPdfExport`) is not used: it offers marks, passwords,
//! downsampling and image codecs that this writer doesn't have, and it can't leave them out.
//!
//! The save waits in `PhotocraftApp::parked_save` while the dialog is open. [`take`] (a
//! `dialogs::TAKERS` entry) writes it on Save PDF and drops it on Cancel. The last answer is kept
//! between sessions, but never the passwords and limits of the Security section (#31009), which
//! are never recorded either. A save that names its path in a script never asks.

use std::borrow::Cow;
use std::sync::Arc;

use craft::behavior::{DisplayOrder, ItemSource};
use craft::cms::{ColorSpace, Profile, ProfileClass};
use craft::theme::variant::Tone;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Politeness, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::{Shade, Text};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::list::ListRow;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::{FormDialog, SectionList};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use craft::ui::runtime::windows::WindowHost;
use craft::ui::sections::{HeaderStrength, Section as Group};
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, TextField};
use egui::Ui;
use photocraft_color::ColorMode;
use photocraft_doc::Document;
use photocraft_engine::color_cmds::{ColorExt as _, embedded_profile};
use photocraft_engine::file_cmds::{PdfColor, PdfParams, PdfRequest, same_profile};
use photocraft_io::{PdfChanges, PdfEncryption, PdfLimits, PdfPassword, PdfPrinting, PdfSecurity, PdfSecurityProblem};
use photocraft_io::{PdfXStandard, millimetres_to_points, pdf_page_size, pdf_saves, pdf_x_takes_output, pdf_x_takes_source, pdf_x_trim_box};
use serde_json::{Value, json};

use super::format_prompts::{self, ParkedFormat, ParkedSave};
use crate::PhotocraftApp;

/// The most bleed the dialog and `pdfBleedMm` take, in millimetres.
const MAX_BLEED_MM: f64 = 50.0;
/// The dialog's opening size, shared by every section.
const OPEN_SIZE: egui::Vec2 = egui::Vec2::new(700.0, 560.0);
/// The last answer, kept between sessions.
const LAST_ANSWER: SaveKey = SaveKey::new("photocraft.file.pdf");

/// The kept answer: standard id or `"none"`, output profile as a save names it, bleed in
/// millimetres, and whether colour is converted.
type Remembered = (String, String, f64, bool);

/// A CMYK profile the output condition can be: its name in the list, how a save names it
/// (`pdfOutputProfile`: `document`, `working-cmyk` or the file's path) and the profile.
#[derive(Clone)]
pub struct Candidate {
    pub label: String,
    pub spec: String,
    pub profile: Arc<Profile>,
}

impl Candidate {
    /// Whether `standard` can embed this profile: PDF/X-1a and PDF/X-3 are PDF 1.3, which knows
    /// ICC version 2 only; PDF/X-4 takes version 4 too.
    pub fn fits(&self, standard: PdfXStandard) -> bool {
        standard.takes_icc_version(self.profile.version.0)
    }
}

/// The sections of the dialog, in the order of its list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Section {
    #[default]
    General,
    Compression,
    Output,
    Security,
    Summary,
}

impl Section {
    pub const ALL: [Section; 5] = [Section::General, Section::Compression, Section::Output, Section::Security, Section::Summary];

    fn title(self) -> &'static str {
        match self {
            Section::General => tl!("General"),
            Section::Compression => tl!("Compression"),
            Section::Output => tl!("Output"),
            Section::Security => tl!("Security"),
            Section::Summary => tl!("Summary"),
        }
    }

    /// The section's name in the `section` field of the control API.
    fn id(self) -> &'static str {
        match self {
            Section::General => "general",
            Section::Compression => "compression",
            Section::Output => "output",
            Section::Security => "security",
            Section::Summary => "summary",
        }
    }
}

/// The section list's rows.
struct Sections;

impl DisplayOrder<Section> for Sections {
    fn len(&self) -> usize {
        Section::ALL.len()
    }

    fn key(&self, at: usize) -> Section {
        Section::ALL.get(at).copied().unwrap_or_default()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Section::ALL.get(at).map(|section| Cow::Borrowed(section.title()))
    }
}

impl ItemSource<Section> for Sections {}

/// What the dialog edits.
#[derive(Clone, Debug, Default, PartialEq)]
struct Work {
    /// A PDF/X standard, or `None` for a plain PDF.
    standard: Option<PdfXStandard>,
    /// PDF/X-3 and PDF/X-4: keep the colour in the document's profile rather than convert it.
    keep_colour: bool,
    /// The output condition, an index into the candidates.
    profile: usize,
    /// The bleed inside the document, in millimetres.
    bleed_mm: f64,
    /// The Security section: never remembered.
    security: SecurityWork,
}

/// What the Security section edits: the two passwords, each typed twice, and the limits. Its
/// `Debug` never shows a password.
#[derive(Clone, Default, PartialEq)]
struct SecurityWork {
    /// Require a password to open the file.
    open_on: bool,
    open: String,
    open_retype: String,
    /// Limit printing, changes and copying with a permissions password.
    permissions_on: bool,
    permissions: String,
    permissions_retype: String,
    limits: PdfLimits,
    encryption: PdfEncryption,
}

impl std::fmt::Debug for SecurityWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecurityWork")
            .field("open_on", &self.open_on)
            .field("permissions_on", &self.permissions_on)
            .field("limits", &self.limits)
            .field("encryption", &self.encryption)
            .finish_non_exhaustive()
    }
}

impl SecurityWork {
    fn any(&self) -> bool {
        self.open_on || self.permissions_on
    }

    /// The security as chosen; `None` with neither password on. The Re-type fields are checked
    /// separately ([`Self::retype_mismatch`]).
    fn security(&self) -> Option<PdfSecurity> {
        if !self.any() {
            return None;
        }
        // 128-bit RC4 always encrypts the metadata: the box is greyed there.
        let limits = PdfLimits { plain_metadata: self.limits.plain_metadata && self.encryption.can_leave_metadata_plain(), ..self.limits };
        Some(PdfSecurity {
            open: self.open_on.then(|| PdfPassword::new(self.open.as_str())),
            permissions: self.permissions_on.then(|| (PdfPassword::new(self.permissions.as_str()), limits)),
            encryption: self.encryption,
        })
    }

    /// Whether a password that is on was re-typed differently.
    fn retype_mismatch(&self) -> bool {
        (self.open_on && self.open != self.open_retype) || (self.permissions_on && self.permissions != self.permissions_retype)
    }

    /// Empties each Re-type field that doesn't repeat its password.
    fn clear_mismatched_retypes(&mut self) {
        if self.open_on && self.open != self.open_retype {
            self.open_retype.clear();
        }
        if self.permissions_on && self.permissions != self.permissions_retype {
            self.permissions_retype.clear();
        }
    }
}

/// What of the document a PDF/X approval rests on: the page the trim is cut from, how the colour is
/// read, and the spot channels left out.
#[derive(Clone, Debug, PartialEq)]
struct Approved {
    page_pt: (f64, f64),
    mode: ColorMode,
    /// The profile the document carries.
    profile: Option<Arc<Profile>>,
    spots: Vec<String>,
}

impl Approved {
    fn of(doc: &Document) -> Self {
        Approved {
            page_pt: pdf_page_size(doc),
            mode: doc.mode,
            profile: embedded_profile(doc),
            spots: doc.channels.iter().filter(|ch| ch.spot.is_some()).map(|ch| ch.name.clone()).collect(),
        }
    }
}

/// What the dialog knows of the document and the computer; it doesn't change while it is open.
struct Facts {
    approved: Approved,
    candidates: Vec<Candidate>,
    /// What the document's colour is read in (its own profile, or the working space of an untagged
    /// one, as the canvas shows it), and its mode.
    source: Arc<Profile>,
    /// Whether `source` can describe the document's colour in the file.
    source_fits: bool,
    mode: ColorMode,
    /// The Color Settings the save converts with.
    color: PdfColor,
    /// The document carries a profile of its own (rather than reading as the working space).
    embedded: bool,
    /// Whether a plain PDF, and a PDF/X, can hold a document of this mode.
    saves: (bool, bool),
    /// The names of the spot channels, which PDF/X has no plate for.
    spots: Vec<String>,
    /// The save was asked to keep the spot plates (`"pdfSpotPlates": true`).
    needs_plates: bool,
    /// Save As's ICC Profile box was unticked: the file may not embed the document's profile (#26063).
    without_profile: bool,
    /// The page in points, which the bleed has to leave a trim in.
    page_pt: (f64, f64),
    /// The artboards' sizes in millimetres: a plain PDF has a page for each.
    artboards_mm: Vec<(f64, f64)>,
    /// The save's file is the document's own file: a protected PDF can't replace it.
    replaces_own_file: bool,
}

impl Facts {
    /// The page in millimetres.
    fn page_mm(&self) -> (f64, f64) {
        let mm = |pt: f64| pt * 25.4 / 72.0;
        (mm(self.page_pt.0), mm(self.page_pt.1))
    }

    /// Whether the colour is converted to the output condition.
    fn converts(work: &Work) -> bool {
        !work.keep_colour || work.standard.is_none_or(|s| !s.keeps_icc_colour())
    }

    /// Whether the document's numbers go into the file unchanged: CMYK already in the chosen
    /// output condition (the same profile data, not just the same name), or gray as the black ink
    /// unless the colour is kept in a gray profile the document carries.
    fn keeps_numbers(&self, work: &Work) -> bool {
        match self.mode {
            ColorMode::Grayscale => Self::converts(work) || !self.embedded,
            ColorMode::Cmyk => self.candidates.get(work.profile).is_some_and(|c| same_profile(&c.profile, &self.source)),
            _ => false,
        }
    }

    /// What stops the save as chosen, if anything.
    fn problem(&self, work: &Work) -> Option<String> {
        let (plain, pdf_x) = self.saves;
        if !(if work.standard.is_some() { pdf_x } else { plain }) {
            return Some(tl!("A PDF can't hold this document's color mode. Convert the document with Image > Mode and save again.").to_string());
        }
        if let Some(problem) = security_problem(work) {
            return Some(problem);
        }
        // A protected file over the document's own file would leave the document pointing at a file it can't read back.
        if self.replaces_own_file && work.standard.is_none() && work.security.security().is_some() {
            return Some(
                tl!("A password-protected PDF can't replace the document's own file. Turn off the passwords in Security, or cancel and choose another name.")
                    .to_string(),
            );
        }
        let standard = work.standard?;
        if self.needs_plates {
            let template = tl!("This save was asked to keep the spot plates, and {standard} has none. Choose None to keep them.");
            return Some(crate::i18n::fmt(template, &[("standard", standard.name())]));
        }
        // As the file writes it: the trim box is rounded there.
        if pdf_x_trim_box(self.page_pt, millimetres_to_points(work.bleed_mm)).is_none() {
            let (w, h) = self.page_mm();
            return Some(crate::i18n::fmt(
                tl!("A {bleed} mm bleed leaves no trim on this {width} × {height} mm page."),
                &[("bleed", &format!("{:.2}", work.bleed_mm)), ("width", &format!("{w:.1}")), ("height", &format!("{h:.1}"))],
            ));
        }
        let Some(condition) = self.candidates.get(work.profile) else {
            return Some(tl!("No CMYK profile is installed. Install the printer's profile on this computer and save again.").to_string());
        };
        if !condition.fits(standard) {
            let template = if standard == PdfXStandard::X4 {
                tl!("{standard} needs an ICC version 2 or 4 profile. Choose the printer's profile as the destination.")
            } else {
                tl!("{standard} needs an ICC version 2 profile. Choose the printer's profile as the destination, or save PDF/X-4.")
            };
            return Some(crate::i18n::fmt(template, &[("standard", standard.name())]));
        }
        if !self.keeps_numbers(work) && !self.source_fits {
            return Some(crate::i18n::fmt(
                tl!("The document's profile ({profile}) can't describe its colors. Choose another with Edit > Assign Profile and save again."),
                &[("profile", &self.source.description)],
            ));
        }
        if !Self::converts(work) && !self.keeps_numbers(work) && !standard.takes_icc_version(self.source.version.0) {
            return Some(crate::i18n::fmt(
                tl!("The document's profile ({profile}) is ICC version {version}, which {standard} can't embed. Convert the colors, or save PDF/X-4."),
                &[("profile", &self.source.description), ("version", &self.source.version.0.to_string()), ("standard", standard.name())],
            ));
        }
        // Save As's ICC Profile box is off, and this choice tags the colour with the document's profile (#26063).
        if self.without_profile && !Self::converts(work) && !self.keeps_numbers(work) {
            return Some(crate::i18n::fmt(
                tl!(
                    "ICC Profile is off for this save, and a {standard} file that keeps the document's color embeds its profile. Convert the color to the destination, or save with ICC Profile on."
                ),
                &[("standard", standard.name())],
            ));
        }
        None
    }

    /// The answer as a save's params take it; `None` while something stops it.
    fn answer(&self, work: &Work) -> Option<Answer> {
        if self.problem(work).is_some() {
            return None;
        }
        let chosen = self.candidates.get(work.profile);
        let spec = chosen.map(|c| c.spec.clone());
        let convert = Self::converts(work);
        let params = match work.standard {
            None => PdfParams { security: work.security.security(), ..PdfParams::PLAIN },
            Some(_) => PdfParams { standard: work.standard, profile: spec.clone(), bleed_mm: work.bleed_mm.clamp(0.0, MAX_BLEED_MM), convert, security: None },
        };
        let id = work.standard.map_or("none", PdfXStandard::id).to_owned();
        Some(Answer {
            params,
            output: chosen.map(|c| c.profile.clone()),
            color: self.color.clone(),
            approved: self.approved.clone(),
            remembered: (id, spec.unwrap_or_default(), work.bleed_mm, !work.keep_colour),
        })
    }
}

/// What Save PDF answers with: the choices of the save, and what the next dialog opens on.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    params: PdfParams,
    /// The output profile as the dialog showed it.
    output: Option<Arc<Profile>>,
    color: PdfColor,
    approved: Approved,
    remembered: Remembered,
}

/// The Save as PDF dialog.
pub struct PdfOptionsDialog {
    work: Work,
    section: Section,
    facts: Facts,
    /// Save PDF found a Re-type field that doesn't repeat its password: the field was emptied.
    retype_refused: bool,
}

impl PdfOptionsDialog {
    /// Save PDF with a Re-type field that doesn't repeat its password: the field is emptied, the
    /// dialog stays open with everything else kept, and says so.
    fn refuse_retype(&mut self) {
        self.work.security.clear_mismatched_retypes();
        self.retype_refused = true;
    }

    fn set_standard(&mut self, id: &str) -> Option<()> {
        self.work.standard = match id {
            "none" => None,
            id => Some(PdfXStandard::from_id(id)?),
        };
        Some(())
    }
}

impl StackDialog for PdfOptionsDialog {
    type Result = Answer;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.pdfOptions")
    }

    fn show(&mut self, ui: &mut Ui, _stack: &DialogStack) -> Option<DialogResult<Answer>> {
        let PdfOptionsDialog { work, section, facts, retype_refused } = self;
        let problem = facts.problem(work);
        // A wrong Re-type is found when Save PDF is pressed: the press then leaves the dialog open.
        let retype_check = problem.is_none() && work.security.retype_mismatch();
        if *retype_refused && !work.security.retype_mismatch() {
            *retype_refused = false;
        }
        // Injected input neither changes the choices nor presses Save PDF: the save has the
        // authority of the person who picked the file, not the automation client's.
        let injected = WindowHost::of(ui.ctx()).injected_pass();
        let mut form = FormDialog::new(label(tl!("Save as PDF")), Bind::bound(work))
            .ok_label(label(tl!("Save PDF")))
            .ok_enabled(problem.is_none())
            .collection_body(true)
            .accept_stays_open(retype_check)
            .shaped(|dialog| dialog.resizable(true).overlay(|overlay| overlay.size(OPEN_SIZE)));
        if let Some(problem) = &problem {
            form = form.ok_reason(label(problem));
        }
        let shown = form.show(ui, |ui, _, work| {
            let chosen = injected.then(|| work.clone());
            FieldGroup::new(label(tl!("Standard"))).show(ui, |ui, _| {
                let standards: Vec<Entry<Option<PdfXStandard>>> = std::iter::once(Entry::new(None, label(tl!("None"))))
                    .chain(PdfXStandard::ALL.iter().map(|s| Entry::new(Some(*s), label(s.name()))))
                    .collect();
                pick(ui, "standard", tl!("Standard"), &mut work.standard, &standards);
                value(ui, "compatibility", tl!("Compatibility"), compatibility(work));
            });
            let at = *section;
            let picked = SectionList::new(label(tl!("Sections")), &Sections, at).body_label(label(at.title())).show(
                ui,
                |key| ListRow::new(label(key.title())),
                |ui| {
                    Text::new(label(at.title())).role(TypeRole::Title).show(ui);
                    match at {
                        Section::General => general(ui, work),
                        Section::Compression => compression(ui),
                        Section::Output => output(ui, facts, work),
                        Section::Security => security(ui, work, *retype_refused),
                        Section::Summary => summary(ui, facts, work),
                    }
                },
            );
            if let Some(next) = picked {
                *section = next;
            }
            if let Some(chosen) = chosen {
                *work = chosen;
            }
            // What stops the save, whatever section shows.
            let problem = facts.problem(work);
            if let Some(problem) = &problem {
                Notice::new(Tone::Warn, label(problem)).layout(NoticeLayout::Inline).announce(Politeness::Polite).show(ui);
            } else if *retype_refused {
                Notice::new(Tone::Warn, label(retype_refused_text())).layout(NoticeLayout::Inline).announce(Politeness::Polite).show(ui);
            } else if work.standard.is_some() && !facts.spots.is_empty() {
                let text = crate::i18n::fmt(
                    tl!("PDF/X leaves out the spot channels ({names}). A plain PDF keeps them as spot plates."),
                    &[("names", &facts.spots.join(", "))],
                );
                Notice::new(Tone::Warn, label(&text)).layout(NoticeLayout::Inline).announce(Politeness::Polite).show(ui);
            }
            // With this pass's edits: a standard picked in the pass of Save PDF may not fit the
            // chosen profile. An accepted answer closes the dialog, so it is held back here. So is a
            // Re-type made wrong in this pass: the next pass's press finds it.
            problem.is_none() && !injected && (retype_check || !work.security.retype_mismatch())
        });
        if retype_check && shown.picked == Some(0) && shown.closed.is_none() {
            // A Re-type corrected in the same pass as the press has nothing to refuse: the press saves.
            if self.work.security.retype_mismatch() {
                self.refuse_retype();
                return None;
            }
            return self.facts.answer(&self.work).map(DialogResult::Ok);
        }
        match (shown.accepted, shown.closed) {
            // However the form accepted (Save PDF, Enter in a field), a Re-type that doesn't repeat its password keeps
            // the dialog open.
            (Some(work), _) if work.security.retype_mismatch() => {
                self.refuse_retype();
                None
            }
            (Some(work), _) => facts.answer(&work).map(DialogResult::Ok),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Answer> {
        if self.facts.problem(&self.work).is_none() && self.work.security.retype_mismatch() {
            self.refuse_retype();
            return None;
        }
        self.facts.answer(&self.work)
    }

    /// The choices under the names a save takes them by, `section`, the profiles on offer and what
    /// stops the save. Of the passwords only whether they are on and typed: never their text.
    fn json_fields(&self) -> Option<Value> {
        let profiles: Vec<&str> = self.facts.candidates.iter().map(|c| c.spec.as_str()).collect();
        let sec = &self.work.security;
        Some(json!({
            "pdfSecurityOpen": sec.open_on,
            "pdfOpenPasswordSet": !sec.open.is_empty(),
            "pdfSecurityPermissions": sec.permissions_on,
            "pdfPermissionsPasswordSet": !sec.permissions.is_empty(),
            "pdfPrinting": sec.limits.printing.id(),
            "pdfChanges": sec.limits.changes.id(),
            "pdfCopy": sec.limits.copy,
            "pdfScreenReaders": sec.limits.screen_readers || sec.limits.copy,
            "pdfPlainMetadata": sec.limits.plain_metadata && sec.encryption.can_leave_metadata_plain(),
            "pdfEncryption": sec.encryption.id(),
            "retypeMismatch": sec.retype_mismatch(),
            "retypeRefused": self.retype_refused,
            "compatibility": compatibility(&self.work),
            "section": self.section.id(),
            "pdfStandard": self.work.standard.map_or("none", PdfXStandard::id),
            "pdfOutputProfile": profiles.get(self.work.profile),
            "pdfBleedMm": self.work.bleed_mm,
            "pdfConvert": Facts::converts(&self.work),
            "profiles": profiles,
            "problem": self.facts.problem(&self.work),
        }))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let rejects = || format!("field `{field}` can't be {value}");
        let sec = &mut self.work.security;
        // The password fields never echo what they were given.
        let text = |value: &Value| value.as_str().map(str::to_owned).ok_or_else(|| format!("field `{field}` must be a string"));
        let flag = |value: &Value| value.as_bool().ok_or_else(|| format!("field `{field}` must be true or false"));
        // Nor do the security choices: a password may have been typed into the wrong field.
        let unlisted = || format!("field `{field}` takes only the ids it lists");
        match field {
            "pdfSecurityOpen" => sec.open_on = flag(&value)?,
            "pdfOpenPassword" => sec.open = text(&value)?,
            "pdfOpenPasswordRetype" => sec.open_retype = text(&value)?,
            "pdfSecurityPermissions" => sec.permissions_on = flag(&value)?,
            "pdfPermissionsPassword" => sec.permissions = text(&value)?,
            "pdfPermissionsPasswordRetype" => sec.permissions_retype = text(&value)?,
            "pdfPrinting" => sec.limits.printing = value.as_str().and_then(PdfPrinting::from_id).ok_or_else(unlisted)?,
            "pdfChanges" => sec.limits.changes = value.as_str().and_then(PdfChanges::from_id).ok_or_else(unlisted)?,
            "pdfCopy" => sec.limits.copy = flag(&value)?,
            "pdfScreenReaders" => {
                let on = flag(&value)?;
                if sec.limits.copy {
                    return Err("field `pdfScreenReaders` can't be set while `pdfCopy` is on: copying allows what a screen reader reads".into());
                }
                sec.limits.screen_readers = on;
            }
            "pdfPlainMetadata" => sec.limits.plain_metadata = flag(&value)?,
            "pdfEncryption" => sec.encryption = value.as_str().and_then(PdfEncryption::from_id).ok_or_else(unlisted)?,
            "section" => {
                let id = value.as_str().ok_or_else(rejects)?;
                self.section = Section::ALL.into_iter().find(|s| s.id() == id).ok_or_else(rejects)?;
            }
            "pdfStandard" => value.as_str().and_then(|id| self.set_standard(id)).ok_or_else(rejects)?,
            "pdfOutputProfile" => {
                let spec = value.as_str().ok_or_else(rejects)?;
                self.work.profile = self.facts.candidates.iter().position(|c| c.spec == spec).ok_or_else(rejects)?;
            }
            "pdfBleedMm" => self.work.bleed_mm = value.as_f64().filter(|mm| (0.0..=MAX_BLEED_MM).contains(mm)).ok_or_else(rejects)?,
            "pdfConvert" => {
                let convert = value.as_bool().ok_or_else(rejects)?;
                if !convert && self.work.standard.is_none_or(|s| !s.keeps_icc_colour()) {
                    return Err("field `pdfConvert` can only be off for PDF/X-3 and PDF/X-4".to_owned());
                }
                self.work.keep_colour = !convert;
            }
            _ => return Err(format!("the Save as PDF dialog has no field `{field}`")),
        }
        ctx.request_repaint();
        Ok(())
    }
}

fn label(text: &str) -> Label {
    Label::from(text.to_owned())
}

/// A titled group of rows.
fn group(ui: &mut Ui, id: &'static str, title: &str, mut rows: impl FnMut(&mut Ui)) {
    let title = label(title);
    Group::fixed(title.clone()).strength(HeaderStrength::Caption).id_salt(id).show(ui, |ui, _| {
        FieldGroup::new(title.clone()).joined(true).show(ui, |ui, _| rows(ui));
    });
}

/// A list of choices in a field.
fn pick<T: Clone + PartialEq + Send + Sync + 'static>(ui: &mut Ui, id: &'static str, name: &str, chosen: &mut T, entries: &[Entry<T>]) {
    Field::new(label(name)).id_salt(id).show(ui, |ui, _| {
        let shown = Select::new(label(name), Bind::given(chosen.clone()), entries).show(ui);
        if let Some(next) = shown.value().cloned() {
            *chosen = next;
        }
    });
}

/// A value that follows from other choices.
fn value(ui: &mut Ui, id: &'static str, name: &str, text: &str) {
    Field::new(label(name)).id_salt(id).show(ui, |ui, _| {
        Text::new(label(text)).show(ui);
    });
}

/// A muted note under the rows.
fn note(ui: &mut Ui, text: &str) {
    Text::new(label(text)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
}

/// The PDF version the file declares: a plain PDF encrypted with 256-bit AES declares PDF 1.7.
fn compatibility(work: &Work) -> &'static str {
    match work.standard {
        None if work.security.any() => work.security.encryption.declared_version(),
        None => "PDF 1.4",
        Some(PdfXStandard::X1a2001 | PdfXStandard::X3_2002) => "PDF 1.3",
        Some(PdfXStandard::X4) => "PDF 1.6",
    }
}

fn general(ui: &mut Ui, work: &Work) {
    group(ui, "description", tl!("Description"), |ui| {
        note(
            ui,
            match work.standard {
                None => tl!("A plain PDF for viewing and for printers that don't ask for PDF/X. The image keeps its color and its embedded profile."),
                Some(PdfXStandard::X1a2001) => {
                    tl!("For print: all color is CMYK or gray, converted to the printer's output condition. Needs an ICC version 2 profile.")
                }
                Some(PdfXStandard::X3_2002) => {
                    tl!("For print: like PDF/X-1a, but color may also keep its own profile for the printer to convert. Needs ICC version 2 profiles.")
                }
                Some(PdfXStandard::X4) => {
                    tl!("For print: color is converted to the output condition or keeps its own profile. Takes ICC version 2 and 4 profiles.")
                }
            },
        );
    });
    group(ui, "contents", tl!("Contents"), |ui| {
        note(
            ui,
            if work.standard.is_some() {
                tl!("The image is saved flattened, without layers, type or transparency. Keep the document as .pcraft or .psd to edit it later.")
            } else {
                tl!(
                    "Layers aren't kept. Simple type and shapes on top can stay vector; the rest is flattened. Keep the document as .pcraft or .psd to edit it later."
                )
            },
        );
    });
}

fn compression(ui: &mut Ui) {
    group(ui, "images", tl!("Images"), |ui| {
        value(ui, "resolution", tl!("Resolution"), tl!("As in the document"));
        value(ui, "codec", tl!("Compression"), tl!("ZIP (lossless)"));
        value(ui, "depth", tl!("Bit Depth"), tl!("8 bits per channel"));
    });
}

/// The name of the chosen output condition, or a dash without one.
fn destination(facts: &Facts, work: &Work) -> String {
    work.standard.and(facts.candidates.get(work.profile)).map_or_else(|| "–".to_owned(), |c| c.profile.description.clone())
}

/// What happens to the colour, in words.
fn conversion(work: &Work) -> &'static str {
    if work.standard.is_some() && Facts::converts(work) { tl!("Convert to destination") } else { tl!("Keep the document's color") }
}

fn output(ui: &mut Ui, facts: &Facts, work: &mut Work) {
    let Some(standard) = work.standard else {
        note(ui, tl!("A plain PDF keeps the document's color. Choose a PDF/X standard to set the printer's output condition and the bleed."));
        return;
    };
    group(ui, "color", tl!("Color"), |ui| {
        if standard.keeps_icc_colour() {
            let choices = [Entry::new(false, label(tl!("Convert to destination"))), Entry::new(true, label(tl!("Keep the document's color")))];
            pick(ui, "conversion", tl!("Color Conversion"), &mut work.keep_colour, &choices);
        } else {
            value(ui, "conversion", tl!("Color Conversion"), conversion(work));
        }
        let profiles: Vec<Entry<usize>> = facts
            .candidates
            .iter()
            .enumerate()
            .map(|(at, c)| Entry::new(at, if c.fits(standard) { label(&c.label) } else { label(&format!("{} (ICC v{})", c.label, c.profile.version.0)) }))
            .collect();
        pick(ui, "destination", tl!("Destination"), &mut work.profile, &profiles);
        if facts.problem(work).is_none() {
            note(
                ui,
                if facts.keeps_numbers(work) {
                    tl!("The ink values of the document are kept.")
                } else if Facts::converts(work) {
                    tl!("The colors are converted to this profile in the PDF. The document is not changed.")
                } else {
                    tl!("The colors keep the document's profile, embedded in the PDF. The printer converts them.")
                },
            );
        }
    });
    group(ui, "bleed", tl!("Bleed"), |ui| {
        let name = label(tl!("Bleed"));
        Field::new(name.clone()).id_salt("bleed").show(ui, |ui, _| {
            let shown = NumberField::new(name.clone(), Bind::given(Some(work.bleed_mm))).unit_kind(UnitKind::Millimetres).range(0.0..=MAX_BLEED_MM).show(ui);
            if let Some(typed) = shown.edit.value().copied().flatten() {
                work.bleed_mm = typed;
            }
        });
        note(ui, tl!("The bleed the document already contains on every side. The trim is the page without it."));
    });
}

fn summary(ui: &mut Ui, facts: &Facts, work: &Work) {
    let (w, h) = facts.page_mm();
    let size = |w: f64, h: f64| format!("{w:.1} × {h:.1} mm");
    let standard = work.standard.map_or_else(|| tl!("None"), |s| s.name());
    group(ui, "settings", tl!("Settings"), |ui| {
        value(ui, "standard", tl!("Standard"), standard);
        value(ui, "compatibility", tl!("Compatibility"), compatibility(work));
        value(ui, "conversion", tl!("Color Conversion"), conversion(work));
        value(ui, "destination", tl!("Destination"), &destination(facts, work));
        // A PDF/X is one page, the whole canvas; a plain PDF has a page for each artboard.
        let mut pages: Vec<String> = if work.standard.is_none() { facts.artboards_mm.iter().map(|(w, h)| size(*w, *h)).collect() } else { Vec::new() };
        pages.dedup();
        let page = if pages.is_empty() { size(w, h) } else { pages.join(", ") };
        value(ui, "page", tl!("Page"), &page);
        if work.standard.is_some() {
            value(ui, "trim", tl!("Trim"), &size((w - 2.0 * work.bleed_mm).max(0.0), (h - 2.0 * work.bleed_mm).max(0.0)));
        }
        value(ui, "security", tl!("Security"), security_summary(work));
        if work.standard.is_none() && work.security.any() {
            value(ui, "encryption", tl!("Encryption"), method(work.security.encryption));
        }
    });
}

/// The Security section in one phrase.
fn security_summary(work: &Work) -> &'static str {
    match (work.standard.is_none() && work.security.open_on, work.standard.is_none() && work.security.permissions_on) {
        (false, false) => tl!("None"),
        (true, false) => tl!("Password to open"),
        (false, true) => tl!("Permissions password"),
        (true, true) => tl!("Password to open and permissions password"),
    }
}

/// The encryption method in words, weak RC4 named as weak.
fn method(encryption: PdfEncryption) -> &'static str {
    match encryption {
        PdfEncryption::Aes256 => tl!("256-bit AES (PDF 1.7)"),
        PdfEncryption::Rc4_128 => tl!("128-bit RC4 (PDF 1.4): weak, easy to break"),
    }
}

/// The message after Save PDF found a Re-type field that doesn't repeat its password.
fn retype_refused_text() -> &'static str {
    tl!("The re-typed password doesn't match. Type it again in the emptied Re-type field.")
}

/// What stops the save in the Security section: an empty password, or two equal ones.
fn security_problem(work: &Work) -> Option<String> {
    if !work.security.any() {
        return None;
    }
    if work.standard.is_some() {
        return Some(tl!("PDF/X files can't be encrypted. Turn off the passwords in Security, or choose None as the standard.").to_string());
    }
    let problem = work.security.security()?.problem()?;
    Some(
        match problem {
            PdfSecurityProblem::NoPassword => return None,
            PdfSecurityProblem::EmptyOpenPassword => tl!("Type a password to open the file, or turn it off in Security."),
            PdfSecurityProblem::EmptyPermissionsPassword => tl!("Type a permissions password, or turn it off in Security."),
            PdfSecurityProblem::SamePasswords => tl!("The password to open the file and the permissions password must be different."),
            PdfSecurityProblem::PlainMetadataNeedsAes => tl!("Plain-text metadata needs 256-bit AES encryption."),
            PdfSecurityProblem::PasswordTooLong => tl!("A password can have at most 127 bytes. Use a shorter one."),
            PdfSecurityProblem::Rc4DropsCharacters => {
                tl!("128-bit RC4 can't keep every character of the password. Choose 256-bit AES, or a password of up to 32 Latin letters, digits and signs.")
            }
        }
        .to_string(),
    )
}

/// One password with its Re-type field, both masked.
/// `retype_name` names the Re-type field after its password, so the two Re-type fields differ.
fn password_rows(ui: &mut Ui, id: &'static str, (name, retype_name): (&str, &str), enabled: bool, password: &mut String, retype: &mut String, refused: bool) {
    let field = label(name);
    Field::new(field.clone()).id_salt(id).enabled(enabled).show(ui, |ui, _| {
        TextField::new(field.clone(), Bind::bound(password)).masked().enabled(enabled).id_salt((id, "password")).show(ui);
    });
    let again = label(retype_name);
    let mut row = Field::new(again.clone()).id_salt((id, "retype")).enabled(enabled);
    if refused && enabled && retype.is_empty() && !password.is_empty() {
        row = row.help(craft::ui::form::Help::Status(Tone::Bad, label(tl!("The passwords didn't match. Type the password again."))));
    }
    row.show(ui, |ui, _| {
        TextField::new(again.clone(), Bind::bound(retype)).masked().enabled(enabled).id_salt((id, "retype-text")).show(ui);
    });
}

fn check(ui: &mut Ui, id: &'static str, text: &str, enabled: bool, on: &mut bool) {
    Checkbox::new(Bind::bound(on)).label(label(text)).enabled(enabled).id_salt(id).show(ui);
}

fn security(ui: &mut Ui, work: &mut Work, refused: bool) {
    let plain = work.standard.is_none();
    if !plain {
        note(ui, tl!("PDF/X files can't be encrypted. Choose None as the standard to protect the file with a password."));
    }
    let sec = &mut work.security;
    group(ui, "encryption", tl!("Encryption"), |ui| {
        let levels = [
            Entry::new(PdfEncryption::Aes256, label(method(PdfEncryption::Aes256))),
            Entry::new(PdfEncryption::Rc4_128, label(method(PdfEncryption::Rc4_128))),
        ];
        pick_enabled(ui, "encryption-level", tl!("Encryption Method"), plain && sec.any(), &mut sec.encryption, &levels);
        note(
            ui,
            match sec.encryption {
                PdfEncryption::Aes256 => tl!("The file declares PDF 1.7 and opens in current PDF readers."),
                PdfEncryption::Rc4_128 => tl!("RC4 is broken: the limits and the password can be removed easily. Choose it only for readers without AES."),
            },
        );
    });
    group(ui, "document-open", tl!("Opening the File"), |ui| {
        check(ui, "open-on", tl!("Ask for a password before the file opens"), plain || sec.open_on, &mut sec.open_on);
        let on = plain && sec.open_on;
        password_rows(ui, "open-password", (tl!("Password to Open"), tl!("Re-type Password to Open")), on, &mut sec.open, &mut sec.open_retype, refused);
    });
    group(ui, "permissions", tl!("Permissions"), |ui| {
        check(
            ui,
            "permissions-on",
            tl!("Limit printing, changes and copying unless a password is given"),
            plain || sec.permissions_on,
            &mut sec.permissions_on,
        );
        let on = plain && sec.permissions_on;
        password_rows(
            ui,
            "permissions-password",
            (tl!("Password for Limits"), tl!("Re-type Password for Limits")),
            on,
            &mut sec.permissions,
            &mut sec.permissions_retype,
            refused,
        );
        note(ui, tl!("Readers ask for this password before they allow what the limits below forbid."));
        let printing = [
            Entry::new(PdfPrinting::None, label(tl!("None"))),
            Entry::new(PdfPrinting::LowResolution, label(tl!("Low resolution, 150 dpi"))),
            Entry::new(PdfPrinting::HighResolution, label(tl!("High resolution"))),
        ];
        pick_enabled(ui, "printing", tl!("Printing"), on, &mut sec.limits.printing, &printing);
        let changes = [
            Entry::new(PdfChanges::None, label(tl!("None"))),
            Entry::new(PdfChanges::Pages, label(tl!("Adding, removing and turning pages"))),
            Entry::new(PdfChanges::FormFields, label(tl!("Form filling and signatures"))),
            Entry::new(PdfChanges::Comments, label(tl!("Comments, form filling and signatures"))),
            Entry::new(PdfChanges::AnyExceptExtracting, label(tl!("Every change except taking pages out"))),
        ];
        pick_enabled(ui, "changes", tl!("Changes"), on, &mut sec.limits.changes, &changes);
        check(ui, "copy", tl!("Allow copying the content"), on, &mut sec.limits.copy);
        // Copying allows what a screen reader reads, so the box shows on and greyed while copying is on.
        let mut screen_readers = sec.limits.screen_readers || sec.limits.copy;
        check(ui, "screen-readers", tl!("Allow screen readers to read the text"), on && !sec.limits.copy, &mut screen_readers);
        if !sec.limits.copy {
            sec.limits.screen_readers = screen_readers;
        }
        let metadata = on && sec.encryption.can_leave_metadata_plain();
        let mut plain_metadata = sec.limits.plain_metadata && sec.encryption.can_leave_metadata_plain();
        check(ui, "plain-metadata", tl!("Leave the metadata unencrypted"), metadata, &mut plain_metadata);
        if metadata {
            sec.limits.plain_metadata = plain_metadata;
        }
    });
    note(ui, tl!("Passwords are not remembered for the next save, and a recorded action saves the PDF without them."));
}

/// [`pick`] that can be greyed.
fn pick_enabled<T: Clone + PartialEq + Send + Sync + 'static>(ui: &mut Ui, id: &'static str, name: &str, enabled: bool, chosen: &mut T, entries: &[Entry<T>]) {
    Field::new(label(name)).id_salt(id).enabled(enabled).show(ui, |ui, _| {
        let shown = Select::new(label(name), Bind::given(chosen.clone()), entries).enabled(enabled).show(ui);
        if let Some(next) = shown.value().cloned() {
            *chosen = next;
        }
    });
}

/// `true` when the exporter writes a PDF to `path`.
pub fn is_pdf_path(path: &str) -> bool {
    photocraft_io::extension(path) == "pdf"
}

/// The PDF answer in command `cmd`'s params (`None`: none given).
pub fn choice_param(params: &Value, cmd: &str) -> Result<Option<PdfParams>, String> {
    photocraft_engine::file_cmds::pdf_params(params, cmd).map_err(|e| e.to_string())
}

/// The output conditions on offer: the document's own CMYK profile, the working CMYK space, then
/// every installed CMYK output profile, each once (by its data: two files can share a name and
/// differ in colour, and then both are listed, told apart by their file names).
fn candidates(app: &PhotocraftApp, doc: &Document) -> Vec<Candidate> {
    let mut list: Vec<Candidate> = Vec::new();
    let mut push = |name: String, spec: String, profile: Arc<Profile>| {
        // The writer takes a printer's profile only.
        if !pdf_x_takes_output(&profile) || list.iter().any(|c| same_profile(&c.profile, &profile)) {
            return;
        }
        let label = if list.iter().any(|c| c.label == name) {
            let file = std::path::Path::new(&spec).file_name().map_or(spec.clone(), |f| f.to_string_lossy().into_owned());
            format!("{name} ({file})")
        } else {
            name
        };
        list.push(Candidate { label, spec, profile });
    };
    if doc.mode == ColorMode::Cmyk {
        let own = photocraft_engine::color_cmds::document_profile(doc);
        push(crate::i18n::fmt(tl!("Document: {profile}"), &[("profile", &own.description)]), "document".into(), own);
    }
    let working = app.session.color().working(ColorMode::Cmyk);
    push(crate::i18n::fmt(tl!("Working CMYK: {profile}"), &[("profile", &working.description)]), "working-cmyk".into(), working);
    for installed in photocraft_engine::installed_profiles::installed() {
        if installed.color_space != ColorSpace::Cmyk || installed.class != ProfileClass::Output {
            continue;
        }
        if let Ok(profile) = photocraft_engine::color_cmds::resolve_profile(&installed.path, None, Some(ColorMode::Cmyk)) {
            push(installed.description, installed.path, profile);
        }
    }
    list
}

/// What a waiting PDF save keeps besides what every format's does.
#[derive(Default)]
pub struct Parked {
    /// Save a Copy: the document as it was when asked, which is what the copy holds even if a job
    /// changes the document while the dialog is open.
    pub copy_of: Option<Arc<Document>>,
    /// The spot plate choice the caller gave.
    pub spot_plates: Option<bool>,
    /// Save As's ICC Profile box was unticked (#26063): the dialog refuses a PDF/X that would embed the profile.
    pub without_profile: bool,
}

/// The size in millimetres of the page a plain PDF gets for each artboard with an area.
fn artboard_pages(doc: &Document) -> Vec<(f64, f64)> {
    let mm = |px: u32| f64::from(px) * 25.4 / f64::from(doc.resolution_dpi.max(1.0));
    doc.artboards().iter().map(|(_, _, a)| (mm(a.rect.width()), mm(a.rect.height()))).filter(|(w, h)| *w > 0.0 && *h > 0.0).collect()
}

/// The dialog for a save of `doc`, on the last answer.
fn dialog(app: &PhotocraftApp, doc: &Document, waiting: &Parked) -> PdfOptionsDialog {
    let spot_plates = waiting.spot_plates;
    // A Multichannel PDF is its spot plates: there is nothing to write without them.
    let plain = pdf_saves(doc, false) && !(doc.mode == ColorMode::Multichannel && spot_plates == Some(false));
    let source = app.session.color().document_profile(doc);
    let facts = Facts {
        approved: Approved::of(doc),
        candidates: candidates(app, doc),
        source_fits: pdf_x_takes_source(&source),
        source,
        mode: doc.mode,
        color: PdfColor::of(app.session.color(), doc),
        embedded: embedded_profile(doc).is_some(),
        saves: (plain, pdf_saves(doc, true)),
        spots: doc.channels.iter().filter(|ch| ch.spot.is_some()).map(|ch| ch.name.clone()).collect(),
        needs_plates: spot_plates == Some(true),
        without_profile: waiting.without_profile,
        page_pt: pdf_page_size(doc),
        artboards_mm: artboard_pages(doc),
        replaces_own_file: false,
    };
    // The document's own condition when every standard takes it, else the first that fits.
    let mut work = Work { profile: facts.candidates.iter().position(|c| c.fits(PdfXStandard::X1a2001)).unwrap_or(0), ..Work::default() };
    if let Some((standard, spec, bleed_mm, convert)) = saved_value::<Option<Remembered>>(app.ctx(), &LAST_ANSWER) {
        work.standard = PdfXStandard::from_id(&standard);
        work.bleed_mm = bleed_mm.clamp(0.0, MAX_BLEED_MM);
        work.keep_colour = !convert;
        if let Some(at) = facts.candidates.iter().position(|c| c.spec == spec) {
            work.profile = at;
        }
    }
    PdfOptionsDialog { work, section: Section::default(), facts, retype_refused: false }
}

/// Parks the active document's save to `path` behind the dialog; the id of the dialog. Refuses
/// while another save waits.
pub fn park(app: &mut PhotocraftApp, path: String, record: &'static str, waiting: Parked) -> Result<DialogId, String> {
    let doc = app.active_doc_id()?;
    let copy = waiting.copy_of.is_some() || app.saves_copy(&path, None)?;
    let mut dialog = match &waiting.copy_of {
        Some(copy) => dialog(app, copy, &waiting),
        None => dialog(app, &app.session.active().ok_or("no document")?.doc, &waiting),
    };
    // Found now, so the dialog blocks Save PDF while the passwords are on; the write checks again.
    dialog.facts.replaces_own_file = app
        .session
        .documents()
        .iter()
        .find(|d| d.doc.id == doc)
        .and_then(|d| d.path.as_deref())
        .is_some_and(|own| photocraft_engine::file_cmds::same_file(&path, own));
    format_prompts::park(
        app,
        ParkedSave { doc, path, copy, record, picked: record != "file.save", format: ParkedFormat::Pdf(Box::new(waiting)), embed_profile: None },
        dialog,
    )
}

/// Whether `id` is the open Save as PDF dialog.
pub(crate) fn is_open_as(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get::<PdfOptionsDialog>().is_some_and(|dialog| dialog.id() == id)
}

/// Takes the dialog's answer for the parked save (a `dialogs::TAKERS` entry): writes it on Save
/// PDF, drops it on Cancel.
pub fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(result) = app.framework.dialogs.take::<PdfOptionsDialog>() else { return };
    let Some(save) = app.parked_save.take() else { return };
    match result {
        DialogResult::Ok(answer) if matches!(save.format, ParkedFormat::Pdf(_)) => finish(app, ctx, save, answer),
        _ => format_prompts::canceled(app),
    }
    crate::dialogs::save_all::note_current_save(app);
}

/// Save PDF: writes the parked save with the answer and journals it.
fn finish(app: &mut PhotocraftApp, ctx: &egui::Context, save: ParkedSave, answer: Answer) {
    let Answer { params, output, color, approved, remembered } = answer;
    // First, so a save that fails leaves the choices to the next dialog (never the passwords).
    set_saved_value(ctx, &LAST_ANSWER, Some(remembered));
    let mut settings = save.settings(app);
    settings.pdf_security = params.security.clone();
    let mut step = save.step();
    // The recorded step holds no password: it saves the PDF without protection.
    params.record(&mut step);
    // A protected PDF is written as a copy: PhotoCraft can't open it again, so it never becomes the document's file,
    // whose later Save would drop the password and whose Revert would fail on it.
    let protected = params.security.is_some();
    let copy = save.copy_now(app) || protected;
    let ParkedSave { doc: id, path, record, format, embed_profile, .. } = save;
    let Parked { copy_of, spot_plates, .. } = match format {
        ParkedFormat::Pdf(waiting) => *waiting,
        _ => Parked::default(),
    };
    // PDF/X has no spot plates to choose; the dialog refuses it when they were asked for.
    let spot_plates = spot_plates.filter(|_| params.standard.is_none());
    if let Some(plates) = spot_plates {
        settings.pdf_spot_plates = plates;
        step["pdfSpotPlates"] = plates.into();
    }
    // A protected file over the document's own file would leave the document pointing at a file it can't read back.
    let own_file = app.session.documents().iter().find(|d| d.doc.id == id).and_then(|d| d.path.clone());
    if protected && own_file.as_deref().is_some_and(|own| photocraft_engine::file_cmds::same_file(&path, own)) {
        let error = tl!("A password-protected PDF can't replace the document's own file. Choose another name.").to_string();
        if copy_of.is_none() {
            crate::dialogs::save_all::failed(app, id, &error);
        }
        return failed(app, &error);
    }
    // The document may have been closed meanwhile; the write below reports that.
    let doc = copy_of.clone().or_else(|| app.session.documents().iter().find(|d| d.doc.id == id).map(|d| d.doc.clone()));
    if let (Some(doc), Some(output)) = (doc, output) {
        // An edit while the dialog was open can give the file another trim or colour than approved.
        let options = if params.standard.is_some() && Approved::of(&doc) != approved {
            Err(tl!("The document's size, color profile or spot channels changed while the PDF options were open. Save again to check them.").to_string())
        } else {
            let request = PdfRequest::resolve_shown(app.session.color(), &params, output, color);
            request.and_then(|request| request.map(|r| r.options_for(&doc)).transpose()).map_err(|e| e.to_string())
        };
        match options {
            Ok(Some(options)) => {
                settings.pdf = options;
                // The dialog refuses this choice; an edit while it was open can still change what the file embeds.
                if let Err(error) = crate::services::check_pdf_x_profile(embed_profile, &settings, doc.mode) {
                    if copy_of.is_none() {
                        crate::dialogs::save_all::failed(app, id, &error);
                    }
                    return failed(app, &error);
                }
            }
            Ok(None) => {}
            Err(error) => {
                if copy_of.is_none() {
                    crate::dialogs::save_all::failed(app, id, &error);
                }
                return failed(app, &error);
            }
        }
    }
    if let Some(doc) = copy_of {
        let written = app.with_document(id, |app| {
            // A save still writing this file could land after the copy and replace it.
            if let Some(message) = crate::jobs_ui::save_running_to(app, &path, None, false) {
                return Err(message);
            }
            app.record_copy_overwrite(id, &path, &mut step);
            crate::view_cmds::write_copy_with(app, &doc, &path, &settings)
        });
        match written {
            Ok(_) => {
                photocraft_engine::actions_cmds::note_automation_step(&mut app.session, record, &step);
                app.session.journal.push((record.into(), step));
            }
            Err(error) => return failed(app, &error),
        }
        return;
    }
    // Decided again: a save meanwhile can have given the document a layered file, which a flat PDF
    // doesn't replace.
    let copy = copy || app.with_document(id, |app| app.saves_copy(&path, None)).unwrap_or(copy);
    app.write_answered_save(ctx, id, path, &settings, copy, (record, step));
    if protected && !app.ui.status_error {
        app.ui.status =
            tl!("A password-protected PDF is written as a copy: PhotoCraft can't open it again, so the document is not marked as saved.").to_string();
    }
}

fn failed(app: &mut PhotocraftApp, error: &str) {
    app.ui.status = crate::i18n::fmt(tl!("Save failed: {error}"), &[("error", error)]);
    app.ui.status_error = true;
}
