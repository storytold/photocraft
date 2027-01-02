//! Installing over a pack that is already there: refused unless asked for, never losing files added by
//! hand, and never in the middle of another process's change to the library. A second [`LutLibrary`]
//! on the same folder stands for the other process: the library lock is held per open file, so it
//! excludes a second handle in one process as it does another process.

use std::cell::RefCell;
use std::rc::Rc;

use super::tests::leftovers;
use super::tests_more::make_zip;
use super::*;
use craft_cms::lutfile::{LutFile, write_cube};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("photocraft-lutrepl-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A valid LUT whose content is unlike that of any other `title`.
fn cube(title: &str) -> String {
    format!("TITLE \"{title}\"\n{}", write_cube(&LutFile::identity(3).unwrap()))
}

fn put(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn go(lib: &LutLibrary, src: &Path, pack: &str, replace: bool) -> Result<InstallReport, String> {
    lib.install(src, Some(pack), replace, &mut |_, _| true)
}

fn files(lib: &LutLibrary, pack: &str) -> Vec<String> {
    let packs = lib.list().unwrap();
    packs.into_iter().filter(|p| p.name == pack).flat_map(|p| p.luts).map(|l| l.file).collect()
}

#[test]
fn a_pack_of_an_installed_name_is_refused_by_default() {
    let base = temp("refuse");
    put(&base, "one/LUTs/a.cube", &cube("a"));
    put(&base, "two/LUTs/b.cube", &cube("b"));
    let mut lib = LutLibrary::new(base.join("lib"));
    let install = |lib: &LutLibrary, dir: &str| lib.install_with(&base.join(dir).join("LUTs"), &InstallOptions::default(), &mut |_, _| true);
    install(&lib, "one").unwrap();
    lib.set_favorite("LUTs/a.cube", true).unwrap();

    let e = install(&lib, "two").unwrap_err();
    assert!(e.contains("already installed"), "{e}");
    assert_eq!(files(&lib, "LUTs"), ["a.cube"]);
    lib.prune_state();
    assert_eq!(lib.favorites(), ["LUTs/a.cube"]);
}

#[test]
fn replacing_a_pack_keeps_the_files_its_install_did_not_write() {
    let base = temp("carry");
    let lib = LutLibrary::new(base.join("lib"));
    for name in ["dropped", "edited", "same"] {
        put(&base, &format!("v1/{name}.cube"), &cube(name));
    }
    go(&lib, &base.join("v1"), "p", false).unwrap();
    let pack = lib.root().join("p");
    put(&pack, "Mine/added.cube", &cube("added"));
    put(&pack, "notes.txt", "by hand");
    put(&pack, "edited.cube", &cube("edited by hand"));

    for name in ["edited", "same", "new"] {
        put(&base, &format!("v2/{name}.cube"), &cube(name));
    }
    let r = go(&lib, &base.join("v2"), "p", true).unwrap();
    assert_eq!(r.kept, ["Mine/added.cube", "edited 2.cube", "notes.txt"]);
    // The pack's own file that the new version no longer has goes; both versions of the edited one stay.
    assert_eq!(files(&lib, "p"), ["edited 2.cube", "edited.cube", "Mine/added.cube", "new.cube", "same.cube"]);
    assert_eq!(fs::read_to_string(pack.join("edited 2.cube")).unwrap(), cube("edited by hand"));
    assert_eq!(fs::read_to_string(pack.join("edited.cube")).unwrap(), cube("edited"));

    // The next replacement still knows them as files added by hand.
    let r = go(&lib, &base.join("v1"), "p", true).unwrap();
    assert_eq!(r.kept, ["Mine/added.cube", "edited 2.cube", "notes.txt"]);
    assert!(!pack.join("new.cube").exists());
}

#[cfg(unix)]
#[test]
fn a_pack_holding_a_link_is_not_replaced() {
    let base = temp("link");
    put(&base, "src/a.cube", &cube("a"));
    put(&base, "elsewhere.cube", &cube("elsewhere"));
    let lib = LutLibrary::new(base.join("lib"));
    go(&lib, &base.join("src"), "p", false).unwrap();
    let link = lib.root().join("p").join("link.cube");
    std::os::unix::fs::symlink(base.join("elsewhere.cube"), &link).unwrap();
    let e = go(&lib, &base.join("src"), "p", true).unwrap_err();
    assert!(e.contains("is a link"), "{e}");
    assert!(fs::symlink_metadata(&link).is_ok(), "the installed pack is as it was");
    assert_eq!(leftovers(&lib), [""; 0]);
}

/// `Luts` and `LUTs` are one folder on Windows and macOS. Taking them for two packs reported the
/// installed LUTs as duplicates of themselves, and publishing the rest then deleted them.
#[test]
fn a_name_that_differs_only_by_case_never_loses_the_installed_pack() {
    let base = temp("case");
    put(&base, "v1/a.cube", &cube("a"));
    put(&base, "v2/a.cube", &cube("a"));
    put(&base, "v2/b.cube", &cube("b"));
    let lib = LutLibrary::new(base.join("lib"));
    go(&lib, &base.join("v1"), "LUTs", false).unwrap();
    let one_folder = lib.root().join("Luts").exists();

    let second = go(&lib, &base.join("v2"), "Luts", false);
    assert_eq!(second.is_err(), one_folder, "{second:?}");
    assert_eq!(files(&lib, "LUTs"), ["a.cube"]);

    let r = go(&lib, &base.join("v2"), "Luts", true).unwrap();
    if one_folder {
        assert_eq!((r.pack.as_str(), r.duplicates.len()), ("LUTs", 0));
        assert_eq!(files(&lib, "LUTs"), ["a.cube", "b.cube"]);
        assert_eq!(lib.list().unwrap().len(), 1);
    } else {
        assert_eq!(files(&lib, "LUTs"), ["a.cube"]);
        assert_eq!(files(&lib, "Luts"), ["b.cube"]);
    }
}

/// RiddleMeThis3 (photocraft#1171): between the two renames of a replacement the pack's folder is
/// missing, which is also what an interrupted install looks like.
#[test]
fn a_second_handle_cannot_change_the_library_in_the_middle_of_a_replacement() {
    let base = temp("midway");
    put(&base, "v1/old.cube", &cube("old"));
    put(&base, "v2/new.cube", &cube("new"));
    put(&base, "other/other.cube", &cube("other"));
    let lib = LutLibrary::new(base.join("lib"));
    go(&lib, &base.join("v1"), "p", false).unwrap();
    go(&lib, &base.join("other"), "q", false).unwrap();

    let seen = Rc::new(RefCell::new(Vec::new()));
    let (log, root, src) = (seen.clone(), lib.root().to_path_buf(), base.join("other"));
    replace::BETWEEN_RENAMES.set(Some(Box::new(move || {
        let mut other = LutLibrary::open(&root);
        let mut log = log.borrow_mut();
        log.push(("the pack is away and stays away", !root.join("p").exists() && leftovers(&other).iter().any(|n| n.starts_with(".replaced-"))));
        // Staged, then cancelled once it waits for the lock.
        let opts = InstallOptions { pack: Some("p".into()), allow_duplicates: true, ..InstallOptions::default() };
        let mut waited = 0;
        let installed = other.install_with(&src, &opts, &mut |f, msg| {
            waited += u32::from(f >= 1.0 && msg == "p");
            waited < 2
        });
        log.push(("an install waits", waited == 2 && installed.is_err_and(|e| e == "cancelled")));
        log.push(("a removal is refused", other.remove_pack("q").is_err_and(|e| e.contains("being installed"))));
    })));
    let done = go(&lib, &base.join("v2"), "p", true);
    replace::BETWEEN_RENAMES.set(None);

    assert!(done.unwrap().replaced);
    assert_eq!(*seen.borrow(), [("the pack is away and stays away", true), ("an install waits", true), ("a removal is refused", true)]);
    assert_eq!(files(&lib, "p"), ["new.cube"]);
    assert_eq!(files(&lib, "q"), ["other.cube"]);
    assert_eq!(leftovers(&lib), [""; 0]);
    // The lock is free again.
    LutLibrary::new(lib.root()).remove_pack("q").unwrap();
}

/// What another process published while a pack was being staged counts when that pack is published.
#[test]
fn the_name_and_the_room_are_checked_again_before_publishing() {
    let base = temp("recheck");
    put(&base, "a/a.cube", &cube("a"));
    put(&base, "b/b.cube", &cube("b"));
    let each = cube("a").len() as u64;
    // Installs `a` as `pack` with room for `cap` bytes, while a second handle installs `b` as "p".
    let race = |name: &str, pack: &str, cap: u64| {
        let lib = LutLibrary::new(base.join(name));
        let mut other = Some(LutLibrary::new(lib.root()));
        let opts = InstallOptions { pack: Some(pack.into()), ..InstallOptions::default() };
        let result = lib.install_capped(&base.join("a"), &opts, cap, &mut |_, msg| {
            if msg == "a.cube"
                && let Some(other) = other.take()
            {
                go(&other, &base.join("b"), "p", false).unwrap();
            }
            true
        });
        assert_eq!(files(&lib, "p"), ["b.cube"], "the pack published first stays");
        assert_eq!(leftovers(&lib), [""; 0]);
        result
    };
    let e = race("same-name", "p", MAX_LIBRARY_BYTES).unwrap_err();
    assert!(e.contains("already installed"), "{e}");
    // Each fits alone, both do not. The other pack's own records take room as well.
    let e = race("no-room", "q", each + each / 2).unwrap_err();
    assert!(e.contains("would grow past"), "{e}");
    assert!(race("room", "q", each * 100).is_ok());
}

/// FredApps and RiddleMeThis3 (photocraft#1171): a damaged archive replaced the installed pack.
#[test]
fn a_damaged_zip_never_replaces_the_installed_pack() {
    let base = temp("damaged");
    put(&base, "v1/old.cube", &cube("old"));
    let (new, other) = (cube("new"), cube("other"));
    let central = |zip: &[u8]| zip.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
    // Offsets into the first entry's local header (which starts the archive), its data and its
    // central header. The second entry stays readable.
    let (crc, size, data) = ((14, 16), (22, 24), 30 + "new.cube".len());
    type Damage<'a> = &'a dyn Fn(&mut Vec<u8>, usize);
    let cases: [(&str, bool, Damage<'_>); 9] = [
        ("intact", true, &|_, _| {}),
        ("the checksum in both headers", false, &|z, c| {
            z[crc.0] ^= 1;
            z[c + crc.1] ^= 1;
        }),
        ("the checksum in one header", false, &|z, _| z[crc.0] ^= 1),
        ("a longer length in both headers", false, &|z, c| {
            z[size.0] += 1;
            z[c + size.1] += 1;
        }),
        ("a shorter length in both headers", false, &|z, c| {
            z[size.0] -= 1;
            z[c + size.1] -= 1;
        }),
        ("the length in one header", false, &|z, c| z[c + size.1] += 1),
        ("another name in the local header", false, &|z, _| z[30] = b'x'),
        ("a changed byte of data", false, &|z, _| z[data + 9] ^= 1),
        ("the end cut off", false, &|z, _| z.truncate(z.len() - 30)),
    ];
    for deflate in [false, true] {
        for (what, ok, damage) in &cases {
            let _ = fs::remove_dir_all(base.join("lib"));
            let lib = LutLibrary::new(base.join("lib"));
            go(&lib, &base.join("v1"), "p", false).unwrap();
            let mut zip = make_zip(&[("new.cube", new.as_bytes(), deflate), ("other.cube", other.as_bytes(), deflate)]);
            // The lengths are changed in their lowest byte, which must not carry.
            assert!((1..255).contains(&zip[size.0]));
            let at = central(&zip);
            damage(&mut zip, at);
            fs::write(base.join("v2.zip"), zip).unwrap();

            let done = go(&lib, &base.join("v2.zip"), "p", true);
            if *ok {
                assert!(done.unwrap().replaced, "{what}");
                assert_eq!(files(&lib, "p"), ["new.cube", "other.cube"], "{what}");
            } else {
                let e = done.expect_err(what);
                assert!(e.contains("damaged zip"), "{what}: {e}");
                assert_eq!(files(&lib, "p"), ["old.cube"], "{what}, deflated: {deflate}");
                assert_eq!(leftovers(&lib), [""; 0], "{what}");
            }
        }
    }
}

/// Every change to the library, tried while locking a file fails with the error `error` makes: each is
/// refused before it reads, unpacks or copies anything, and what is installed or left over stays.
fn nothing_changes_while_locking_fails(name: &str, error: fn() -> std::io::Error, reason: &str) {
    let base = temp(name);
    put(&base, "src/a.cube", &cube("a"));
    put(&base, "new/b.cube", &cube("b"));
    fs::write(base.join("new.zip"), make_zip(&[("b.cube", cube("b").as_bytes(), false)])).unwrap();
    let mut lib = LutLibrary::new(base.join("lib"));
    go(&lib, &base.join("src"), "p", false).unwrap();
    lib.install_with(&base.join("src"), &InstallOptions { pack: Some("q".into()), allow_duplicates: true, ..InstallOptions::default() }, &mut |_, _| true)
        .unwrap();
    lib.set_favorite("p/a.cube", true).unwrap();
    // One backup whose pack is gone, which recovery would put back, and one it would delete.
    let backups = [".replaced-1-1-p", ".replaced-1-1-q"];
    fs::create_dir(lib.root().join(backups[0])).unwrap();
    fs::rename(lib.root().join("q"), lib.root().join(backups[1])).unwrap();

    lock::LOCK_ERROR.set(Some(error));
    LutLibrary::open(lib.root());
    let mut steps = 0;
    let mut install = |lib: &LutLibrary, src: &str, pack: &str, replace| {
        lib.install(&base.join(src), Some(pack), replace, &mut |_, _| {
            steps += 1;
            true
        })
        .map(drop)
    };
    let refused = [
        install(&lib, "new", "new", false),
        install(&lib, "new", "p", true),
        install(&lib, "new.zip", "p", true),
        // A library that does not exist yet.
        install(&LutLibrary::new(base.join("first")), "new", "new", false),
        install(&LutLibrary::new(base.join("first-zip")), "new.zip", "new", false),
        lib.remove_pack("p"),
    ];
    let listed = files(&lib, "p");
    let mut left = leftovers(&lib);
    lock::LOCK_ERROR.set(None);

    for r in refused {
        let e = r.unwrap_err();
        assert!(e.contains(reason) && e.contains("Choose a library location"), "{e}");
    }
    assert_eq!(steps, 0, "nothing was read, unpacked or copied");
    assert_eq!(listed, ["a.cube"], "listing needs no lock");
    assert!(lib.is_favorite("p/a.cube"));
    left.sort();
    assert_eq!(left, backups);
    assert_eq!(lib.list().unwrap().len(), 1);
    // Once the library can be locked, the interrupted replacement is put back.
    assert_eq!(files(&LutLibrary::open(lib.root()), "q"), ["a.cube"]);
}

/// skylartaylor and FredApps (photocraft#1171): without file locks nothing keeps two writers apart,
/// so nothing may be written.
#[test]
fn a_library_that_cannot_be_locked_is_left_as_it_is() {
    nothing_changes_while_locking_fails("no-locks", || std::io::ErrorKind::Unsupported.into(), "does not support file locks");
}

#[test]
fn a_lock_that_fails_for_another_reason_changes_nothing_either() {
    nothing_changes_while_locking_fails("lock-fails", || std::io::Error::other("no locks available"), "no locks available");
}
