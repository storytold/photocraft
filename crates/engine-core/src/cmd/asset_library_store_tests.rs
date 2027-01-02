//! #31322: libraries of colours, styles and graphics are files, so they survive a restart and two programs can use them.

use serde_json::{Value, json};

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;

use super::{graphic_document, item_layer_style};
use crate::Session;
use crate::preset_store::{LIBRARIES_DIR, MemBackend, Opened, PresetBackend, PresetStoreExt, library_file_limit, open};

/// Attaches a store and returns what a shell has to say about it: the warnings and, after them, the problems with libraries,
/// which the shell gets apart from the warnings.
fn attach(s: &mut Session, mut opened: Opened) -> Vec<String> {
    let problems = std::mem::take(&mut opened.library_problems);
    let mut warnings = s.attach_preset_store(opened);
    warnings.extend(problems);
    warnings
}

/// A program started with these files, and what it had to say about them.
fn start(files: &MemBackend) -> (Session, Vec<String>) {
    let mut s = crate::session();
    let warnings = attach(&mut s, open(Box::new(files.clone())));
    (s, warnings)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A picture with a red 20 x 10 px layer that has a stroke, `Box`, and the type layer `Hello` above it.
fn picture(s: &mut Session) {
    run(s, "file.new", json!({"width": 80, "height": 60}));
    run(s, "layer.new.layer", json!({"name": "Box"}));
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(30, 20, 50, 30), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    run(s, "type.create", json!({"text": "Hello", "x": 5, "y": 40, "size": 20}));
}

fn layer(s: &Session, name: &str) -> u64 {
    let doc = &s.active().unwrap().doc;
    doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap_or_else(|| panic!("no layer {name}")).2.id.0
}

fn create(s: &mut Session, name: &str) -> String {
    run(s, "library.create", json!({"name": name}))["library"].as_str().unwrap().to_string()
}

fn add(s: &mut Session, library: &str, params: Value) -> String {
    let mut p = params;
    p["library"] = json!(library);
    run(s, "library.add", p)["item"].as_str().unwrap().to_string()
}

fn items(s: &mut Session, library: &str) -> Vec<Value> {
    run(s, "library.get", json!({"library": library}))["items"].as_array().unwrap().clone()
}

/// `field` of every library or item.
fn each(list: &[Value], field: &str) -> Vec<String> {
    list.iter().map(|v| v[field].as_str().unwrap().to_string()).collect()
}

fn libraries(s: &mut Session) -> Vec<String> {
    each(run(s, "library.list", json!({}))["libraries"].as_array().unwrap(), "name")
}

#[test]
fn every_kind_of_item_is_there_after_a_restart() {
    let files = MemBackend::default();
    let (mut s, _) = start(&files);
    picture(&mut s);
    let (pixels, text) = (layer(&s, "Box"), layer(&s, "Hello"));
    run(&mut s, "layer.layerStyle.stroke", json!({"layer": pixels, "size": 3}));
    run(&mut s, "tools.setColors", json!({"foreground": [1.0, 128.0 / 255.0, 0.0, 1.0]}));
    s.edit("Redefine Basic Paragraph", |doc, _| {
        doc.text_styles.basic.char_attrs.insert("tracking".into(), json!(40.0));
        Ok(())
    })
    .unwrap();
    let library = create(&mut s, "Mine");
    let before = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len(), s.active().unwrap().is_dirty());
    add(&mut s, &library, json!({"type": "color"}));
    add(&mut s, &library, json!({"type": "characterStyle", "layer": text}));
    add(&mut s, &library, json!({"type": "layerStyle", "layer": pixels}));
    let graphic = add(&mut s, &library, json!({"type": "graphic", "layer": text}));
    let boxed = add(&mut s, &library, json!({"type": "graphic", "layers": [pixels, text], "name": "Both"}));
    let st = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&st.doc, &before.0) && (st.history.past_len(), st.is_dirty()) == (before.1, before.2), "the document is left alone");

    let (mut s, warnings) = start(&files);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(libraries(&mut s), ["Mine"]);
    let found = items(&mut s, "Mine");
    assert_eq!(each(&found, "type"), ["color", "characterStyle", "layerStyle", "graphic", "graphic"]);
    let font = found[1]["attrs"]["font_family"].as_str().unwrap();
    assert_eq!(each(&found, "name"), ["#FF8000", if font.is_empty() { "Character Style" } else { font }, "Box", "Hello", "Both"]);
    assert_eq!((&found[0]["hex"], &found[1]["attrs"]["size_pt"], &found[2]["effects"]), (&json!("#ff8000"), &json!(20.0), &json!(["stroke"])));

    let doc = graphic_document(&s, &library, &graphic).unwrap();
    assert!(matches!(&doc.layers[0].content, LayerContent::Text(t) if t.text == "Hello"), "still type");
    assert!(doc.size.width < 80 && doc.size.height < 60, "cropped to the text: {:?}", doc.size);
    assert_eq!(doc.text_styles.basic, before.0.text_styles.basic);
    let both = graphic_document(&s, &library, &boxed).unwrap();
    assert_eq!(both.layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Box", "Hello"]);
    assert_eq!((json!(both.size.width), json!(both.size.height)), (found[4]["width"].clone(), found[4]["height"].clone()));
}

/// Dropping a piece that is being moved would be a History step, but the graphic has it where it shows.
#[test]
fn a_floating_selection_stays_afloat() {
    let (mut s, _) = start(&MemBackend::default());
    picture(&mut s);
    let pixels = layer(&s, "Box");
    let library = create(&mut s, "Mine");
    let still = add(&mut s, &library, json!({"type": "graphic", "layer": pixels}));
    run(&mut s, "layer.select", json!({"layer": pixels}));
    run(&mut s, "select.rect", json!({"x": 30, "y": 20, "width": 10, "height": 10}));
    run(&mut s, "select.float", json!({"dx": -20, "dy": 0}));
    let steps = s.active().unwrap().history.past_len();
    let moved = add(&mut s, &library, json!({"type": "graphic", "layer": pixels}));
    let [still, moved] = [still, moved].map(|item| graphic_document(&s, &library, &item).unwrap().size);
    assert!(moved.width > still.width && moved.height == still.height, "{still:?} {moved:?}");
    let st = s.active().unwrap();
    assert!(st.floating.is_some() && st.history.past_len() == steps);
}

/// Names and content do not tell items apart, so each can be changed alone.
#[test]
fn equal_items_stay_apart() {
    let (mut s, _) = start(&MemBackend::default());
    let library = create(&mut s, "Mine");
    let [a, b] = [(); 2].map(|()| add(&mut s, &library, json!({"type": "color", "color": "#336699"})));
    let copy = run(&mut s, "library.duplicateItem", json!({"library": library, "item": a}))["item"].as_str().unwrap().to_string();
    assert_eq!(each(&items(&mut s, &library), "name"), ["#336699"; 3]);
    run(&mut s, "library.renameItem", json!({"library": library, "item": copy, "name": "Sea"}));
    run(&mut s, "library.removeItem", json!({"library": library, "item": a}));
    let left = items(&mut s, &library);
    let mut left: Vec<_> = each(&left, "id").into_iter().zip(each(&left, "name")).collect();
    left.sort_by_key(|(_, name)| name.clone());
    assert_eq!(left, [(b, "#336699".to_string()), (copy, "Sea".to_string())]);
    // Two libraries of one name: the name alone picks neither.
    let other = create(&mut s, "Mine");
    assert!(s.execute("library.delete", json!({"library": "Mine"})).is_err());
    run(&mut s, "library.delete", json!({"library": other}));
    assert_eq!(items(&mut s, "Mine").len(), 2);
}

/// The ids become file names.
#[test]
fn an_id_that_is_a_path_is_refused() {
    let files = MemBackend::default();
    let (mut s, _) = start(&files);
    let library = create(&mut s, "Mine");
    let item = add(&mut s, &library, json!({"type": "color"}));
    let before = files.list().unwrap();
    for id in ["", "..", "../index", &format!("{item}.json"), "0123456789ABCDEF"] {
        assert!(s.execute("library.removeItem", json!({"library": library, "item": id})).is_err(), "{id:?}");
        assert!(s.execute("library.delete", json!({"library": id})).is_err(), "{id:?}");
        assert!(s.libraries().unwrap().delete(id).is_err(), "{id:?}");
    }
    assert_eq!(files.list().unwrap(), before);
}

#[test]
fn two_running_programs_keep_each_others_changes() {
    let files = MemBackend::default();
    let ((mut a, _), (mut b, _)) = (start(&files), start(&files));
    let library = create(&mut a, "Ours");
    add(&mut a, &library, json!({"type": "color", "color": "#111111"}));
    add(&mut b, &library, json!({"type": "color", "color": "#222222"}));
    run(&mut b, "library.rename", json!({"library": library, "name": "Both"}));
    add(&mut a, &library, json!({"type": "color", "color": "#333333"}));
    for s in [&mut a, &mut b] {
        assert_eq!(libraries(s), ["Both"]);
        let mut names = each(&items(s, &library), "name");
        names.sort();
        assert_eq!(names, ["#111111", "#222222", "#333333"]);
    }
    run(&mut b, "library.delete", json!({"library": library}));
    assert!(a.execute("library.add", json!({"library": library, "type": "color"})).is_err());
    assert!(libraries(&mut a).is_empty() && files.list().unwrap().is_empty(), "nothing is left behind");
}

/// Files where another program deletes every library just before this one writes an item, after `left` more items.
struct DeletedMeanwhile {
    files: MemBackend,
    left: std::sync::Mutex<u32>,
}

impl PresetBackend for DeletedMeanwhile {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        self.files.list()
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        self.files.read(name, max)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let mut left = self.left.lock().unwrap();
        if name.ends_with(".json") && name.matches('.').count() == 2 {
            if *left == 0 {
                self.list()?.into_iter().filter(|(name, _)| library_file_limit(name).is_some()).try_for_each(|(name, _)| self.remove(&name))?;
            }
            *left = left.saturating_sub(1);
        }
        self.files.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        self.files.remove(name)
    }
}

#[test]
fn an_item_written_into_a_library_that_is_being_deleted_goes_with_it() {
    for id in ["library.add", "library.renameItem", "library.duplicateItem"] {
        let files = MemBackend::default();
        let mut s = crate::session();
        s.attach_preset_store(open(Box::new(DeletedMeanwhile { files: files.clone(), left: 1.into() })));
        picture(&mut s);
        let text = layer(&s, "Hello");
        let library = create(&mut s, "Mine");
        let item = add(&mut s, &library, json!({"type": "graphic", "layer": text}));
        let params = match id {
            "library.add" => json!({"library": library, "type": "graphic", "layer": text}),
            "library.renameItem" => json!({"library": library, "item": item, "name": "New"}),
            _ => json!({"library": library, "item": item}),
        };
        assert!(s.execute(id, params).is_err(), "{id}");
        assert!(files.list().unwrap().iter().all(|(name, _)| library_file_limit(name).is_none()), "{id}: {:?}", files.list());
    }
}

#[test]
fn a_library_that_is_deleted_while_it_moves_into_the_store_leaves_nothing_there() {
    let files = MemBackend::default();
    let mut s = crate::session();
    let library = create(&mut s, "Mine");
    add(&mut s, &library, json!({"type": "color"}));
    // Nothing is left waiting for the next try: the first one has no warning either.
    let warnings = attach(&mut s, open(Box::new(DeletedMeanwhile { files: files.clone(), left: 0.into() })));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(libraries(&mut s).is_empty());
    assert!(files.list().unwrap().iter().all(|(name, _)| library_file_limit(name).is_none()), "{:?}", files.list());
}

/// Files on a disk with a trouble that comes and goes.
#[derive(Clone, Default)]
struct Troubled {
    files: MemBackend,
    trouble: std::sync::Arc<std::sync::Mutex<Trouble>>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Trouble {
    #[default]
    None,
    /// No room for documents, and none can be removed.
    Full,
    /// No room for anything.
    NoRoom,
    /// Documents can be removed, but nothing else.
    RecordsStay,
    /// Nothing can be written or removed.
    Stuck,
    /// Library files cannot be read any more once an item is written.
    AfterItem,
    Unreadable,
}

impl Troubled {
    fn set(&self, trouble: Trouble) {
        *self.trouble.lock().unwrap() = trouble;
    }

    fn is(&self, trouble: Trouble) -> bool {
        *self.trouble.lock().unwrap() == trouble
    }
}

impl PresetBackend for Troubled {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        self.files.list()
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        if self.is(Trouble::Unreadable) && name.matches('.').count() == 1 {
            Err(format!("{name}: Too many open files (os error 24)"))
        } else {
            self.files.read(name, max)
        }
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if self.is(Trouble::NoRoom) || self.is(Trouble::Stuck) || (self.is(Trouble::Full) && name.ends_with(".pcraft")) {
            return Err("the disk is full".into());
        }
        if self.is(Trouble::AfterItem) && name.matches('.').count() == 2 {
            self.set(Trouble::Unreadable);
        }
        self.files.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        let stays = if name.ends_with(".pcraft") { Trouble::Full } else { Trouble::RecordsStay };
        if self.is(Trouble::Stuck) || self.is(stays) {
            return Err("the disk does not answer".into());
        }
        self.files.remove(name)
    }
}

/// Only a library that is gone takes the item along.
#[test]
fn an_item_stays_when_its_library_cannot_be_read_for_a_moment() {
    let disk = Troubled::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(disk.clone())));
    let library = create(&mut s, "Mine");
    let item = add(&mut s, &library, json!({"type": "color"}));
    disk.set(Trouble::AfterItem);
    // The new name is written, so the command says so.
    run(&mut s, "library.renameItem", json!({"library": library, "item": item, "name": "Sea"}));
    assert!(disk.is(Trouble::Unreadable));
    disk.set(Trouble::None);
    assert_eq!(each(&items(&mut s, &library), "name"), ["Sea"]);
}

/// The disk was full when the store was loaded: what waits is named and stays in use, and is saved as soon as there is room.
#[test]
fn libraries_that_could_not_move_into_the_store_try_again() {
    let mut s = crate::session();
    picture(&mut s);
    let text = layer(&s, "Hello");
    let [kept, deleted, elsewhere] = ["Kept", "Deleted", "Deleted elsewhere"].map(|name| create(&mut s, name));
    let item = add(&mut s, &kept, json!({"type": "graphic", "layer": text}));
    for library in [&deleted, &elsewhere] {
        add(&mut s, library, json!({"type": "graphic", "layer": text}));
    }
    // What needs no document is not held up by those that do.
    let color = add(&mut s, &kept, json!({"type": "color"}));
    let disk = Troubled::default();
    disk.set(Trouble::Full);
    assert_eq!(attach(&mut s, open(Box::new(disk.clone()))).len(), 1);
    let on_disk = |id: &str| disk.list().unwrap().iter().any(|(name, _)| name.contains(id));
    assert_eq!((on_disk(&color), on_disk(&item)), (true, false));
    let got = run(&mut s, "library.get", json!({"library": kept}));
    assert_eq!((got["items"].as_array().unwrap().len(), got["problems"].as_array().unwrap().len()), (2, 1));
    assert_eq!(graphic_document(&s, &kept, &item).unwrap().layers.len(), 1);
    // A failed removal costs nothing, though the document is in memory alone.
    disk.set(Trouble::Stuck);
    assert!(s.execute("library.removeItem", json!({"library": kept, "item": item})).is_err());
    disk.set(Trouble::Full);
    assert_eq!(graphic_document(&s, &kept, &item).unwrap().layers.len(), 1);
    run(&mut s, "library.renameItem", json!({"library": kept, "item": item, "name": "New name"}));
    run(&mut s, "library.delete", json!({"library": deleted}));
    let (mut other, _) = start(&disk.files);
    run(&mut other, "library.delete", json!({"library": elsewhere}));
    // Whether the library is still there cannot be told: nothing is written for it.
    disk.set(Trouble::Unreadable);
    s.execute("library.list", json!({})).unwrap();
    assert!(disk.list().unwrap().iter().all(|(name, _)| !name.contains(&elsewhere)));

    disk.set(Trouble::None);
    assert!(run(&mut s, "library.get", json!({"library": kept}))["problems"].as_array().unwrap().is_empty());
    let (mut s, warnings) = start(&disk.files);
    assert_eq!((libraries(&mut s), warnings.len()), (vec!["Kept".to_string()], 0));
    let found = items(&mut s, &kept);
    assert_eq!(each(&found, "id"), [item.clone(), color]);
    assert_eq!(found[0]["name"], "New name");
    assert_eq!(graphic_document(&s, &kept, &item).unwrap().layers.len(), 1);
    assert!(disk.list().unwrap().iter().all(|(name, _)| name.contains(&kept)), "nothing of the deleted ones is left");
}

#[test]
fn a_damaged_or_missing_file_is_reported_and_costs_nothing_else() {
    let files = MemBackend::default();
    let (mut s, _) = start(&files);
    picture(&mut s);
    let [good, damaged, missing] = ["Good", "Damaged", "Missing"].map(|name| create(&mut s, name));
    let text = layer(&s, "Hello");
    for library in [&good, &damaged, &missing] {
        add(&mut s, library, json!({"type": "color", "color": "#445566"}));
    }
    let [bare, empty, broken, newer] = [(); 4].map(|()| add(&mut s, &good, json!({"type": "graphic", "layer": text})));
    let path = |name: String| format!("{LIBRARIES_DIR}/{name}");
    files.write(&path(format!("{damaged}.json")), b"{\"format\":").unwrap();
    files.remove(&path(format!("{missing}.json"))).unwrap();
    files.remove(&path(format!("{good}.{bare}.pcraft"))).unwrap();
    files.write(&path(format!("{good}.{empty}.pcraft")), b"").unwrap();
    files.write(&path(format!("{good}.{broken}.json")), b"not json").unwrap();
    let newer = path(format!("{good}.{newer}.json"));
    let text = String::from_utf8(files.read(&newer, u64::MAX).unwrap()).unwrap();
    files.write(&newer, text.replace("\"graphic\"", "\"hologram\"").as_bytes()).unwrap();
    let before = files.list().unwrap();

    let (mut s, warnings) = start(&files);
    for library in [&damaged, &missing] {
        assert_eq!(warnings.iter().filter(|w| w.contains(library.as_str())).count(), 1, "{warnings:?}");
    }
    assert_eq!(libraries(&mut s), ["Good"]);
    let got = run(&mut s, "library.get", json!({"library": good}));
    assert_eq!(each(got["items"].as_array().unwrap(), "name"), ["#445566"]);
    assert_eq!(got["problems"].as_array().unwrap().len(), 4, "{got}");
    for item in [&bare, &empty] {
        assert!(s.execute("library.duplicateItem", json!({"library": good, "item": item})).is_err(), "a copy would be as empty");
    }
    assert_eq!(files.list().unwrap(), before, "the files are left for a program that can read them");
}

/// The shell shows them apart: a damaged library is no brush preset warning.
#[test]
fn a_damaged_library_is_not_among_the_warnings_attaching_returns() {
    let files = MemBackend::default();
    let (mut s, _) = start(&files);
    let library = create(&mut s, "Damaged");
    files.write(&format!("{LIBRARIES_DIR}/{library}.json"), b"{\"format\":").unwrap();
    let mut opened = open(Box::new(files.clone()));
    assert!(opened.library_problems.iter().any(|problem| problem.contains(library.as_str())), "{:?}", opened.library_problems);
    let problems = std::mem::take(&mut opened.library_problems);
    let warnings = crate::session().attach_preset_store(opened);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(problems.len(), 1, "{problems:?}");
}

#[test]
fn a_removed_item_is_gone_though_the_disk_keeps_its_files_for_a_while() {
    let disk = Troubled::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(disk.clone())));
    picture(&mut s);
    let text = layer(&s, "Hello");
    let library = create(&mut s, "Mine");
    for trouble in [Trouble::Full, Trouble::RecordsStay, Trouble::NoRoom] {
        let item = add(&mut s, &library, json!({"type": "graphic", "layer": text}));
        let params = json!({"library": library, "item": item});
        disk.set(Trouble::Stuck);
        assert!(s.execute("library.removeItem", params.clone()).is_err());
        assert!(graphic_document(&s, &library, &item).is_ok(), "it is whole while nothing can be changed");
        disk.set(trouble);
        run(&mut s, "library.removeItem", params);
        let got = run(&mut s, "library.get", json!({"library": library}));
        assert_eq!((got["items"].as_array().unwrap().len(), got["problems"].as_array().unwrap().len()), (0, 0));
        assert!(graphic_document(&s, &library, &item).is_err());
        disk.set(Trouble::None);
        items(&mut s, &library);
        assert!(disk.list().unwrap().iter().all(|(name, _)| !name.contains(&item)), "its files went when the library was read");
    }
}

/// The disk failed between the two files of an item. What is left is named, and can be removed.
#[test]
fn an_item_that_was_removed_in_part_can_be_removed_again() {
    let files = MemBackend::default();
    let (mut s, _) = start(&files);
    picture(&mut s);
    let text = layer(&s, "Hello");
    let library = create(&mut s, "Mine");
    let item = add(&mut s, &library, json!({"type": "graphic", "layer": text}));
    files.remove(&format!("{LIBRARIES_DIR}/{library}.{item}.json")).unwrap();
    let problems = run(&mut s, "library.get", json!({"library": library}))["problems"].clone();
    assert!(problems.as_array().unwrap().len() == 1 && problems[0].as_str().unwrap().contains(&item), "{problems}");
    run(&mut s, "library.removeItem", json!({"library": library, "item": item}));
    assert_eq!(files.list().unwrap().iter().filter(|(name, _)| name.contains(&item)).count(), 0);
}

/// Files where the documents are listed empty because this run did not read them (the web app's store, when the read of it ran
/// out of time): they are still stored, and what is removed here is removed there.
struct Unloaded {
    files: MemBackend,
    removed: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl PresetBackend for Unloaded {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        self.files.list()
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        self.files.read(name, max)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.files.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        self.removed.lock().unwrap().push(name.to_string());
        self.files.remove(name)
    }
    fn not_loaded(&self, name: &str) -> bool {
        name.ends_with(".pcraft")
    }
}

/// A document that was only not read is not a broken one: it says so, and removing the item would delete it from the store.
#[test]
fn an_item_whose_document_was_not_loaded_says_so_and_is_not_removed() {
    let files = MemBackend::default();
    let (mut s, _) = start(&files);
    picture(&mut s);
    let text = layer(&s, "Hello");
    let library = create(&mut s, "Mine");
    let item = add(&mut s, &library, json!({"type": "graphic", "layer": text}));
    let document = format!("{LIBRARIES_DIR}/{library}.{item}.pcraft");
    files.write(&document, b"").unwrap();
    let removed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(Unloaded { files: files.clone(), removed: removed.clone() })));
    let problems = run(&mut s, "library.get", json!({"library": library}))["problems"].clone();
    let problem = problems[0].as_str().unwrap();
    assert!(problems.as_array().unwrap().len() == 1 && problem.contains("could not be loaded this time") && !problem.contains("missing"), "{problems}");
    let error = s.execute("library.removeItem", json!({"library": library, "item": item})).unwrap_err().to_string();
    assert!(error.contains("not loaded"), "{error}");
    assert!(graphic_document(&s, &library, &item).unwrap_err().to_string().contains("could not be loaded this time"));
    assert!(removed.lock().unwrap().is_empty(), "nothing was removed: {:?}", removed.lock().unwrap());
    assert!(files.list().unwrap().iter().any(|(name, _)| *name == document));
}

/// The program ended between marking the library and removing its files.
#[test]
fn a_deletion_that_was_cut_short_is_finished_at_the_next_start() {
    let files = MemBackend::default();
    let (mut s, _) = start(&files);
    let library = create(&mut s, "Gone");
    add(&mut s, &library, json!({"type": "color"}));
    let name = format!("{LIBRARIES_DIR}/{library}.json");
    let mut record: Value = serde_json::from_slice(&files.read(&name, u64::MAX).unwrap()).unwrap();
    record["deleted"] = json!(true);
    files.write(&name, record.to_string().as_bytes()).unwrap();
    assert!(libraries(&mut s).is_empty());
    let (_, warnings) = start(&files);
    assert!(warnings.is_empty() && files.list().unwrap().is_empty(), "{warnings:?}");
}

/// A newer version may keep more in a file than this one knows.
#[test]
fn a_rename_keeps_what_a_newer_version_wrote() {
    let files = MemBackend::default();
    let (mut s, _) = start(&files);
    let library = create(&mut s, "Mine");
    let item = add(&mut s, &library, json!({"type": "color"}));
    for name in [format!("{LIBRARIES_DIR}/{library}.json"), format!("{LIBRARIES_DIR}/{library}.{item}.json")] {
        let mut record: Value = serde_json::from_slice(&files.read(&name, u64::MAX).unwrap()).unwrap();
        record["description"] = json!("for the poster");
        if name.contains(&item) {
            record["asset"]["note"] = json!("dark");
        }
        files.write(&name, record.to_string().as_bytes()).unwrap();
    }
    run(&mut s, "library.rename", json!({"library": library, "name": "Poster"}));
    run(&mut s, "library.renameItem", json!({"library": library, "item": item, "name": "Sky"}));
    run(&mut s, "library.setColor", json!({"library": library, "item": item, "color": "#102030"}));
    assert_eq!((each(&items(&mut s, &library), "hex"), each(&items(&mut s, &library), "name")), (vec!["#102030".into()], vec!["Sky".into()]));
    let record = files.read(&format!("{LIBRARIES_DIR}/{library}.{item}.json"), u64::MAX).unwrap();
    assert!(String::from_utf8(record).unwrap().contains("dark"));
    for (name, _) in files.list().unwrap() {
        let text = String::from_utf8(files.read(&name, u64::MAX).unwrap()).unwrap();
        assert!(text.contains("for the poster") && (text.contains("Poster") || text.contains("Sky")), "{text}");
    }
}

/// The app loads its store in the background, and a headless session has none.
#[test]
fn libraries_made_without_a_store_say_so_and_move_into_it() {
    let mut s = crate::session();
    picture(&mut s);
    let made = run(&mut s, "library.create", json!({"name": "Early"}));
    assert_eq!(made["stored"], json!(false));
    let library = made["library"].as_str().unwrap().to_string();
    let text = layer(&s, "Hello");
    let item = add(&mut s, &library, json!({"type": "graphic", "layer": text}));
    let files = MemBackend::default();
    assert!(attach(&mut s, open(Box::new(files.clone()))).is_empty());
    assert_eq!(run(&mut s, "library.list", json!({}))["stored"], json!(true));
    let (s, _) = start(&files);
    assert_eq!(graphic_document(&s, &library, &item).unwrap().layers.len(), 1);
}

#[test]
fn a_layer_style_brings_the_pattern_it_paints_with() {
    let files = MemBackend::default();
    let (mut s, _) = start(&files);
    picture(&mut s);
    let pixels = layer(&s, "Box");
    run(&mut s, "layer.layerStyle.patternOverlay", json!({"layer": pixels}));
    let used = s.active().unwrap().doc.patterns.clone();
    let library = create(&mut s, "Mine");
    let item = add(&mut s, &library, json!({"type": "layerStyle", "layer": pixels}));
    let (s, _) = start(&files);
    let (style, patterns) = item_layer_style(&s, &library, &item).unwrap();
    assert_eq!((style.effects.len(), patterns.len()), (1, 1));
    assert!(used.iter().any(|p| p.surface == patterns[0].surface), "the same tile");

    // On a layer of another document the pattern comes along.
    let mut s = s;
    run(&mut s, "file.new", json!({"width": 40, "height": 40}));
    run(&mut s, "layer.new.layer", json!({"name": "Plain"}));
    let plain = layer(&s, "Plain");
    run(&mut s, "library.applyItem", json!({"library": library, "item": item}));
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layer(photocraft_doc::LayerId(plain)).unwrap().effects.items.len(), 1);
    assert!(doc.patterns.iter().any(|p| p.surface == patterns[0].surface));

    files.remove(&format!("{LIBRARIES_DIR}/{library}.{item}.pcraft")).unwrap();
    assert!(s.execute("library.applyItem", json!({"library": library, "item": item})).is_err(), "not without its pattern");
}

/// While type is edited, the color goes to the selected characters.
#[test]
fn a_color_on_some_characters_keeps_its_inks() {
    let (mut s, _) = start(&MemBackend::default());
    run(&mut s, "file.new", json!({"width": 80, "height": 60, "mode": "cmyk"}));
    run(&mut s, "type.create", json!({"text": "Hello", "x": 5, "y": 40, "size": 20}));
    let text = layer(&s, "Hello");
    let library = create(&mut s, "Mine");
    let inks = json!({"model": "cmyk", "values": [100, 0, 50, 0]});
    let item = add(&mut s, &library, json!({"type": "color", "color": inks}));
    let params = json!({"library": library, "item": item, "layers": [text]});
    let before = s.active().unwrap().history.past_len();
    for range in [json!([1, 1]), json!([0, 2]), json!([0, 2])] {
        let mut params = params.clone();
        params["range"] = range;
        run(&mut s, "library.applyItem", params);
    }
    let state = s.active().unwrap();
    assert_eq!(state.history.past_len(), before + 1, "no characters, or none left to change, make no state");
    let Some(LayerContent::Text(type_layer)) = state.doc.layer(photocraft_doc::LayerId(text)).map(|l| &l.content) else { panic!("type") };
    let runs = type_layer.char_runs();
    assert_eq!((runs.len(), runs[0].len, runs[0].style.color.c), (2, 2, [1.0, 0.0, 0.5, 0.0]));
    for wrong in [json!({"range": [0, 2]}), json!({"layers": [text], "range": [0]}), json!({"layers": [text], "range": "all"})] {
        let mut params = json!({"library": library, "item": item});
        params.as_object_mut().unwrap().extend(wrong.as_object().unwrap().clone());
        assert!(s.execute("library.applyItem", params).is_err());
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_folder_on_disk_keeps_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.attach_preset_store(crate::preset_store::open_dir(dir.path()));
    let library = create(&mut s, "Mine");
    add(&mut s, &library, json!({"type": "color"}));
    let mut again = crate::session();
    let warnings = attach(&mut again, crate::preset_store::open_dir(dir.path()));
    let found = (libraries(&mut again), items(&mut again, "Mine").len());
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(found, (vec!["Mine".to_string()], 1));
}

/// Brushes that are not loaded would be written over at the next change.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_libraries_folder_that_cannot_be_read_costs_no_brushes() {
    let dir = tempfile::tempdir().unwrap();
    let start = || {
        let mut s = crate::session();
        let warnings = attach(&mut s, crate::preset_store::open_dir(dir.path()));
        (s, warnings)
    };
    let (mut s, _) = start();
    let presets = std::sync::Arc::make_mut(&mut *s.tools.presets);
    let mut mine = presets[0].clone();
    (mine.name, mine.group, mine.builtin) = ("Mine".into(), "Ink".into(), false);
    presets.push(mine);
    s.brush_presets_changed();
    s.sync_preset_store();
    std::fs::write(dir.path().join(LIBRARIES_DIR), b"a file").unwrap();
    let (mut s, warnings) = start();
    assert!(s.tools.presets.iter().any(|preset| preset.name == "Mine"));
    assert!(warnings.len() == 1 && warnings[0].starts_with("Libraries: "), "{warnings:?}");
    assert!(s.execute("library.list", json!({})).is_err());
}

/// A graphic made of the active layer looks as the layer does in the picture. The layer's first pixel is at `at` there.
fn check_graphic(s: &mut Session, at: (i32, i32)) {
    let library = create(s, "Mine");
    let item = add(s, &library, json!({"type": "graphic"}));
    let doc = &s.active().unwrap().doc;
    let graphic = graphic_document(s, &library, &item).unwrap();
    let [shown, kept] = [&**doc, &graphic].map(|doc| photocraft_compose::render(doc, doc.bounds()));
    // Where the layer is in the graphic, whatever that was cropped to.
    let covered = |x: i32, y: i32| kept.get(x, y)[3] > 0.0;
    let bounds = graphic.bounds();
    let left = (0..bounds.x1).find(|x| (0..bounds.y1).any(|y| covered(*x, y))).unwrap();
    let top = (0..bounds.y1).find(|y| (0..bounds.x1).any(|x| covered(x, *y))).unwrap();
    for (x, y) in [(0, 0), (2, 3), (7, 1), (17, 6)] {
        assert_eq!(kept.get(left + x, top + y), shown.get(at.0 + x, at.1 + y), "{x} {y}");
    }
}

/// Paint that is laid out over the canvas would be stretched or moved by a smaller one.
#[test]
fn a_graphic_keeps_the_colors_of_paint_that_goes_by_the_canvas() {
    let picture = || {
        let (mut s, _) = start(&MemBackend::default());
        run(&mut s, "file.new", json!({"width": 100, "height": 20, "background": "transparent"}));
        s
    };
    // A part of a gradient over the canvas.
    let mut s = picture();
    run(&mut s, "select.rect", json!({"x": 40, "y": 5, "width": 20, "height": 10}));
    run(&mut s, "layer.newFillLayer.gradient", json!({"angle": 0, "align": false, "stops": [[0, "#000000"], [1, "#ffffff"]]}));
    check_graphic(&mut s, (40, 5));
    // One that is aligned with its layer, which is as large as the canvas, and only there from the middle on.
    let mut s = picture();
    run(&mut s, "layer.newFillLayer.gradient", json!({"angle": 0, "stops": [[0, "#000000"], [1, "#ffffff"]]}));
    s.edit("see through", |doc, active| {
        let LayerContent::Fill(photocraft_doc::Fill::Gradient { opacity_stops, .. }) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!() };
        *opacity_stops = vec![(0.0, 0.0), (0.5, 0.0), (0.51, 1.0), (1.0, 1.0)];
        Ok(())
    })
    .unwrap();
    let from = (0..100).find(|x| photocraft_compose::render(&s.active().unwrap().doc, Rect::new(0, 0, 100, 20)).get(*x, 0)[3] > 0.0).unwrap();
    check_graphic(&mut s, (from, 0));
    // An effect with a pattern that starts at the corner of the canvas.
    let mut s = picture();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(13, 7, 43, 17), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    run(&mut s, "layer.layerStyle.patternOverlay", json!({"link": false}));
    check_graphic(&mut s, (13, 7));
    // A group with a mask that shows everything and holds no pixels lays its effects out over the canvas.
    let mut s = picture();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(13, 7, 43, 17), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    run(&mut s, "layer.groupLayers", json!({"name": "Group"}));
    run(&mut s, "layer.layerMask.revealAll", json!({}));
    run(&mut s, "layer.layerStyle.gradientOverlay", json!({"from": "#000000", "to": "#ffffff", "angle": 0}));
    check_graphic(&mut s, (13, 7));
}

/// A graphic of hidden layers alone shows them. Beside a layer that shows they are kept hidden, or they could cover it.
#[test]
fn hidden_layers_are_in_a_graphic() {
    let (mut s, _) = start(&MemBackend::default());
    picture(&mut s);
    let both = [layer(&s, "Box"), layer(&s, "Hello")];
    let library = create(&mut s, "Mine");
    let size = |s: &mut Session, layers: &[u64]| {
        let item = add(s, &library, json!({"type": "graphic", "layers": layers}));
        graphic_document(s, &library, &item).unwrap().size
    };
    let sizes = [size(&mut s, &both), size(&mut s, &both[..1])];
    for layer in both {
        run(&mut s, "layer.setProps", json!({"layer": layer, "visible": false}));
    }
    assert_eq!([size(&mut s, &both), size(&mut s, &both[..1])], sizes);

    run(&mut s, "layer.setProps", json!({"layer": both[1], "visible": true}));
    let item = add(&mut s, &library, json!({"type": "graphic", "layers": both}));
    let graphic = graphic_document(&s, &library, &item).unwrap();
    assert_eq!(graphic.layers.iter().map(|l| (l.name.as_str(), l.visible)).collect::<Vec<_>>(), [("Box", false), ("Hello", true)]);
    assert!(graphic.size == size(&mut s, &both[1..]) && graphic.size != sizes[0], "it is cropped to what shows");

    // A layer at 0 % does not show.
    run(&mut s, "layer.setProps", json!({"layer": both[1], "opacity": 0.0}));
    let item = add(&mut s, &library, json!({"type": "graphic", "layers": both}));
    assert!(graphic_document(&s, &library, &item).unwrap().layers.iter().all(|l| l.visible));
}

/// A Color Overlay the layer has already takes the color, and is blended as before.
#[test]
fn a_color_overlay_keeps_its_blending() {
    use photocraft_doc::effects::FxCommon;
    use photocraft_doc::{BlendMode, Color, Effect};
    let (mut s, _) = start(&MemBackend::default());
    picture(&mut s);
    let id = photocraft_doc::LayerId(layer(&s, "Box"));
    let blending = FxCommon::new(BlendMode::Multiply, 0.4);
    s.edit("overlay", |doc, _| {
        let hidden = FxCommon { enabled: false, ..blending.clone() };
        doc.layer_mut(id).unwrap().effects.items = vec![Effect::ColorOverlay { common: hidden, color: Color::rgb(0.0, 0.0, 1.0) }];
        Ok(())
    })
    .unwrap();
    let library = create(&mut s, "Mine");
    let item = add(&mut s, &library, json!({"type": "color", "color": "#ff0000"}));
    let before = s.active().unwrap().history.past_len();
    for _ in 0..2 {
        run(&mut s, "library.applyItem", json!({"library": library, "item": item, "layers": [id.0], "colorOverlay": true}));
    }
    let state = s.active().unwrap();
    assert_eq!(state.doc.layer(id).unwrap().effects.items, [Effect::ColorOverlay { common: blending, color: Color::rgb(1.0, 0.0, 0.0) }]);
    assert_eq!(state.history.past_len(), before + 1, "the second time nothing is left to change");
}

/// Locked type is passed over by a color and by a character style, and a style needs some that is not.
#[test]
fn locked_type_does_not_keep_the_other_type_from_changing() {
    let (mut s, _) = start(&MemBackend::default());
    picture(&mut s);
    run(&mut s, "type.create", json!({"text": "Small", "x": 5, "y": 55, "size": 8}));
    let [locked, free] = [layer(&s, "Hello"), layer(&s, "Small")];
    let library = create(&mut s, "Mine");
    let item = add(&mut s, &library, json!({"type": "characterStyle", "layer": locked}));
    run(&mut s, "layer.setProps", json!({"layer": locked, "locks": {"all": true}}));
    let size = |s: &Session| {
        let LayerContent::Text(text) = &s.active().unwrap().doc.layer(photocraft_doc::LayerId(free)).unwrap().content else { panic!("type") };
        text.char_runs()[0].style.size_pt
    };
    let small = size(&s);
    assert!(s.execute("library.applyItem", json!({"library": library, "item": item, "layers": [locked]})).is_err());
    run(&mut s, "library.applyItem", json!({"library": library, "item": item, "layers": [locked, free]}));
    assert!(size(&s) > small);
}
