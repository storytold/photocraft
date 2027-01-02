//! The drives of Preferences › Scratch Disks (#25980): the computer's drives as they were when the page first opened,
//! how they go together with the stored disks, and the table that shows them.
//!
//! A stored disk is a folder. The startup drive's is the system's temporary folder, every other drive's PhotoCraft's
//! own folder on it; any other folder is one the user chose, which the page lists below the table.
use std::sync::Arc;

use craft::behavior::{ColumnKey, ColumnWidth, DisplayOrder, EditEvent, ItemSource, Selection};
use craft::ui::contract::{Bind, CollectionEvent, ColumnKind, ColumnSpec, SelectMode, ShowCollection as _, ToggleColumn};
use craft::ui::list::{ListRow, ToggleCell, ToggleState};
use craft::ui::patterns::preferences::SettingsDraft;
use craft::ui::table::Table;
use serde_json::{Value, json};

use super::SCRATCH_DISKS;
#[cfg(not(target_arch = "wasm32"))]
use super::SYSTEM_TEMP;

const NUMBER: ColumnKey = ColumnKey::new("number");
const ACTIVE: ColumnKey = ColumnKey::new("active");
const DRIVE: ColumnKey = ColumnKey::new("drive");
const FREE: ColumnKey = ColumnKey::new("free");
const INFORMATION: ColumnKey = ColumnKey::new("information");

/// A drive of this computer as the page found it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Drive {
    /// `C:\`, or the mount point.
    pub(super) root: String,
    /// What ticking the drive stores.
    pub(super) stored: String,
    /// Other stored paths that name the drive.
    pub(super) aliases: Vec<String>,
    /// The Free Space cell.
    pub(super) free: String,
    pub(super) startup: bool,
}

impl Drive {
    fn is_named(&self, path: &str) -> bool {
        let path = path.trim();
        !path.is_empty() && std::iter::once(&self.stored).chain(&self.aliases).any(|name| std::path::Path::new(name) == std::path::Path::new(path))
    }
}

/// What the page read when it was first shown. It stays until Preferences opens again.
#[derive(Clone, Debug, Default)]
struct Opened {
    drives: Arc<[Drive]>,
    /// The Information cell says Startup: that drive was active.
    startup_active: bool,
    /// Stored paths on drives this computer doesn't have now. They are kept, not shown.
    missing: Arc<[String]>,
    /// Drives stored but off when the page opened stand after the active ones, until the list is edited.
    park_inactive: bool,
}

fn opened_id() -> egui::Id {
    egui::Id::unique("photocraft.prefs.scratch_drives")
}

pub(super) fn forget(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove_temp::<Opened>(opened_id()));
}

fn path_of(disk: &Value) -> &str {
    disk.get("path").and_then(Value::as_str).unwrap_or("")
}

fn is_on(disk: &Value) -> bool {
    disk.get("enabled").and_then(Value::as_bool).unwrap_or(false)
}

/// One place in the priority order: a stored disk, a drive, or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    /// Its entry in the stored list; `None` for a drive that isn't stored.
    pub(super) entry: Option<usize>,
    /// Its drive; `None` for a folder of the user's own.
    pub(super) drive: Option<usize>,
}

/// The page's disks in the order they are used.
pub(super) struct Places {
    pub(super) shown: Vec<Place>,
    drives: Arc<[Drive]>,
    startup_active: bool,
    /// Stored entries on missing drives.
    missing: Vec<usize>,
}

impl Places {
    /// The places of the stored `disks`, after reading the drives when the page is shown for the first time.
    pub(super) fn of(ui: &egui::Ui, disks: &[Value]) -> Self {
        let opened = ui.data(|data| data.get_temp::<Opened>(opened_id())).unwrap_or_else(|| {
            let stored: Vec<&str> = disks.iter().map(path_of).collect();
            let (drives, missing) = survey(&stored);
            let drives: Arc<[Drive]> = drives.into();
            let startup_active = drives.iter().any(|drive| drive.startup && disks.iter().any(|disk| is_on(disk) && drive.is_named(path_of(disk))));
            let missing = if drives.is_empty() { Vec::new() } else { missing };
            let opened = Opened { drives, startup_active, missing: missing.into(), park_inactive: true };
            ui.data_mut(|data| data.insert_temp(opened_id(), opened.clone()));
            opened
        });
        Self::arrange(&opened, disks)
    }

    fn arrange(opened: &Opened, disks: &[Value]) -> Self {
        // The entry that stands for each drive: one that is on before one that is off.
        let entries: Vec<Option<usize>> = opened
            .drives
            .iter()
            .map(|drive| {
                let named = || disks.iter().enumerate().filter(|(_, disk)| drive.is_named(path_of(disk)));
                named().find(|(_, disk)| is_on(disk)).or_else(|| named().next()).map(|(i, _)| i)
            })
            .collect();
        let (mut shown, mut missing) = (Vec::new(), Vec::new());
        for (i, disk) in disks.iter().enumerate() {
            let drive = entries.iter().position(|entry| *entry == Some(i));
            if drive.is_some() {
                if is_on(disk) || !opened.park_inactive {
                    shown.push(Place { entry: Some(i), drive });
                }
            } else if opened.missing.iter().any(|path| path == path_of(disk)) {
                missing.push(i);
            } else {
                // A folder of the user's own, which includes another entry for a drive the table already stands for.
                shown.push(Place { entry: Some(i), drive: None });
            }
        }
        for (drive, entry) in entries.iter().enumerate() {
            if !shown.iter().any(|place| place.drive == Some(drive)) {
                shown.push(Place { entry: *entry, drive: Some(drive) });
            }
        }
        Places { shown, drives: opened.drives.clone(), startup_active: opened.startup_active, missing }
    }

    pub(super) fn has_drives(&self) -> bool {
        !self.drives.is_empty()
    }

    /// The drive of the place at `at`; `None` for a folder row.
    fn drive_at(&self, at: usize) -> Option<&Drive> {
        self.drives.get(self.shown.get(at)?.drive?)
    }

    /// Keep the clicked entry and other visible entries that could still take spills after the click.
    /// An empty folder from Add disk cannot take spills, but its own checkbox can still be unticked.
    pub(super) fn entries_for_untick(&self, disks: &[Value], at: usize) -> Vec<Value> {
        let drive = self.drive_at(at);
        self.shown
            .iter()
            .enumerate()
            .filter_map(|(i, place)| Some((i, disks.get(place.entry?)?)))
            .filter(|(i, disk)| {
                let path = path_of(disk).trim();
                *i == at || (!path.is_empty() && !drive.is_some_and(|drive| drive.is_named(path)))
            })
            .map(|(_, disk)| disk.clone())
            .collect()
    }

    /// The place is ticked.
    fn active(&self, disks: &[Value], at: usize) -> bool {
        self.shown.get(at).and_then(|place| disks.get(place.entry?)).is_some_and(is_on)
    }

    /// After the drive at `at` was unticked in `disks` (the list `write` hands to its edit): the other entries that name
    /// the same drive go off with it, so the drive is off.
    pub(super) fn switch_off_rest(&self, disks: &mut [Value], at: usize) {
        let Some(drive) = self.drive_at(at) else { return };
        for (i, disk) in disks.iter_mut().enumerate() {
            if i != at
                && drive.is_named(path_of(disk))
                && let Some(disk) = disk.as_object_mut()
            {
                disk.insert("enabled".into(), json!(false));
            }
        }
    }

    /// Writes the order shown to `draft`, after `edit`: a drive that wasn't stored gets an entry that is off, and disks on
    /// missing drives go last, so none of them is tried before a drive that is there.
    pub(super) fn write(&self, ui: &egui::Ui, draft: &mut SettingsDraft, edit: impl FnOnce(&mut Vec<Value>)) {
        // The list as the draft holds it now: a path or a tick written earlier in this pass stays.
        let current: Vec<Value> = draft.get(SCRATCH_DISKS).unwrap_or_default();
        let mut disks: Vec<Value> = self
            .shown
            .iter()
            .filter_map(|place| match place.entry {
                Some(entry) => current.get(entry).cloned(),
                None => self.drives.get(place.drive?).map(|drive| json!({"enabled": false, "path": drive.stored})),
            })
            .collect();
        edit(&mut disks);
        disks.extend(self.missing.iter().filter_map(|entry| current.get(*entry).cloned()));
        draft.set(SCRATCH_DISKS, &disks);
        ui.data_mut(|data| {
            if let Some(mut opened) = data.get_temp::<Opened>(opened_id()) {
                opened.park_inactive = false;
                data.insert_temp(opened_id(), opened);
            }
        });
    }
}

/// What the user did in the table.
#[derive(Default)]
pub(super) struct TableEdit {
    /// The place whose row was picked.
    pub(super) picked: Option<usize>,
    /// The place whose Active? box was clicked, and the state it asks for.
    pub(super) ticked: Option<(usize, bool)>,
}

/// The table's rows: the places that are drives, each with its place.
struct Rows<'a> {
    rows: Vec<(usize, &'a Drive, bool)>,
}

impl DisplayOrder<usize> for Rows<'_> {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, at: usize) -> usize {
        self.rows.get(at).map_or(usize::MAX, |(place, ..)| *place)
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        self.rows.iter().position(|(place, ..)| place == key)
    }
}

impl ItemSource<usize> for Rows<'_> {
    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        *column == ACTIVE && self.rows.get(at).is_some_and(|(.., on)| *on)
    }
}

/// The table of drives: the place in the order, Active?, Drive, Free Space and Information.
pub(super) fn table(ui: &mut egui::Ui, places: &Places, disks: &[Value], picked: Option<usize>) -> TableEdit {
    let rows = Rows {
        rows: places.shown.iter().enumerate().filter_map(|(at, place)| Some((at, places.drives.get(place.drive?)?, places.active(disks, at)))).collect(),
    };
    let columns = vec![
        ColumnSpec::new(NUMBER, "", ColumnWidth::Controls(1.5)),
        ColumnSpec::new(ACTIVE, tl!("Active?"), ColumnWidth::Controls(3.0)).kind(ColumnKind::Toggle(ToggleColumn::default())),
        ColumnSpec::new(DRIVE, tl!("Drive"), ColumnWidth::fill(2.0)),
        ColumnSpec::new(FREE, tl!("Free Space"), ColumnWidth::fill(1.0)),
        ColumnSpec::new(INFORMATION, tl!("Information"), ColumnWidth::fill(1.0)),
    ];
    let before = picked.filter(|at| rows.index_of(at).is_some());
    let mut selection = before.map(Selection::single).unwrap_or_default();
    let shown = Table::<usize>::new(tl!("Scratch Disks"), columns)
        .select(SelectMode::Single)
        .plain_header_menu(true)
        .natural_height(true)
        .min_rows(4)
        .selection(Bind::bound(&mut selection))
        .show_items(ui, &rows, &mut |key, icx| {
            let Some((at, drive, on)) = rows.index_of(key).and_then(|at| rows.rows.get(at)) else { return ListRow::new("") };
            let name = format!("{} {}", tl!("Active?"), drive.root);
            let row = ListRow::new((at + 1).to_string())
                .cells(icx.cells())
                .toggle(ToggleCell::check(ACTIVE, ToggleState::of(*on), name))
                .cell(DRIVE, drive.root.clone())
                .cell(FREE, drive.free.clone());
            if drive.startup && places.startup_active { row.cell(INFORMATION, tl!("Startup")) } else { row }
        });
    let mut edit = TableEdit { picked: selection.items.first().copied().filter(|at| Some(*at) != before), ticked: None };
    for event in &shown.events {
        if let CollectionEvent::Toggle(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) = event {
            edit.ticked = Some((after.key, after.on));
        }
    }
    edit
}

/// The Free Space cell: gigabytes with two decimals and no space before the unit.
#[cfg(any(not(target_arch = "wasm32"), test))]
fn free_space(bytes: u64, decimal: char) -> String {
    let size = format!("{:.2}", bytes as f64 / f64::from(1 << 30)).replace('.', &decimal.to_string());
    crate::i18n::fmt(tl!("{size}GB"), &[("size", &size)])
}

/// The drives of this computer, and which `stored` paths are on drives it doesn't have. A browser has none.
#[cfg(not(any(test, target_arch = "wasm32")))]
fn survey(stored: &[&str]) -> (Vec<Drive>, Vec<String>) {
    let decimal = crate::i18n::decimal_separator().unwrap_or('.');
    let paths: Vec<std::path::PathBuf> = stored.iter().map(|path| path.trim().into()).collect();
    let found = photocraft_raster::drives::survey(&photocraft_engine::system_temp_dir(), &paths);
    let missing = stored.iter().zip(&paths).filter(|(_, path)| found.missing.contains(path)).map(|(stored, _)| (*stored).to_owned()).collect();
    (found.drives.iter().map(|drive| drive_row(drive, decimal)).collect(), missing)
}

#[cfg(all(target_arch = "wasm32", not(test)))]
fn survey(_stored: &[&str]) -> (Vec<Drive>, Vec<String>) {
    Default::default()
}

#[cfg(not(target_arch = "wasm32"))]
fn drive_row(drive: &photocraft_raster::drives::Drive, decimal: char) -> Drive {
    let root = drive.root.display().to_string();
    let folder = drive.root.join(photocraft_raster::drives::SCRATCH_FOLDER).display().to_string();
    let (stored, mut aliases) = if drive.uses_temp { (SYSTEM_TEMP.to_owned(), vec![folder]) } else { (folder, Vec::new()) };
    aliases.push(root.clone());
    if drive.startup {
        aliases.push(SYSTEM_TEMP.to_owned());
    }
    Drive { root, stored, aliases, free: free_space(drive.free, decimal), startup: drive.startup }
}

// Tests name their own drives, so that no test depends on the disks of the computer it runs on. Without any the page
// shows the stored folders alone.
#[cfg(test)]
thread_local! {
    static TEST_DRIVES: std::cell::RefCell<(Vec<Drive>, Vec<String>)> = const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
}

/// The computer has `drives`, each with the name the table shows for it, and `missing` names stored paths whose drives
/// are gone.
#[cfg(test)]
pub(super) fn set_test_drives(drives: &[(&str, photocraft_raster::drives::Drive)], missing: &[&str]) {
    let rows = drives.iter().map(|(name, drive)| Drive { root: (*name).to_owned(), ..drive_row(drive, ',') });
    TEST_DRIVES.set((rows.collect(), missing.iter().map(|path| (*path).to_owned()).collect()));
}

#[cfg(test)]
fn survey(_stored: &[&str]) -> (Vec<Drive>, Vec<String>) {
    TEST_DRIVES.with_borrow(Clone::clone)
}

#[test]
fn a_ticked_blank_folder_cannot_replace_the_last_scratch_disk() {
    for blank in ["", " \t"] {
        let disks = [json!({"enabled": true, "path": super::SYSTEM_TEMP}), json!({"enabled": true, "path": blank})];
        let places = Places::arrange(&Opened::default(), &disks);
        assert!(!super::scratch_disk_may_untick(&places.entries_for_untick(&disks, 0)));
        assert!(super::scratch_disk_may_untick(&places.entries_for_untick(&disks, 1)));
    }
}
