#![allow(clippy::unwrap_used)]

use super::*;

const OLD: &[u8] = b"<x><rdf:RDF><old>as another program left it</old></rdf:RDF></x>\n";
const NEW: &[u8] = b"<x><rdf:RDF><new>with the settings merged into it, and longer than before</new></rdf:RDF></x>\n";
const OTHER: &[u8] = b"<x><rdf:RDF><other>written by another program</other></rdf:RDF></x>\n";

/// A fresh folder holding `IMG.xmp` with [`OLD`], and a backup folder inside it.
fn folder(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("photocraft-xmp-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let sidecar = dir.join("IMG.xmp");
    fs::write(&sidecar, OLD).unwrap();
    let backups = dir.join("backups");
    create_private(&backups).unwrap();
    (dir, sidecar, backups)
}

/// The files in `dir` whose name ends in `suffix`.
fn files(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path());
    entries.filter(|path| path.to_string_lossy().ends_with(suffix)).collect()
}

/// Records a pending write on the sidecar as [`update`] would.
fn pending(sidecar: &Path, backups: &Path, original: &[u8], intended: &[u8]) -> Vec<u8> {
    let destination = Destination::new(sidecar, backups);
    let record = destination.pending(identity_at(sidecar).unwrap(), original, intended);
    fs::write(&destination.backup, &record).unwrap();
    record
}

/// Nothing is recovered or written, and the file and the record stay as they are.
fn assert_conflict(sidecar: &Path, backups: &Path, record: &[u8], name: &str) {
    let backup = Destination::new(sidecar, backups).backup;
    let current = fs::read(sidecar).unwrap();
    for _restart in 0..2 {
        assert!(recover(sidecar, backups).is_err(), "{name}");
    }
    assert!(update(sidecar, &current, NEW, backups).is_err(), "{name}");
    assert_eq!(fs::read(sidecar).unwrap(), current, "{name}");
    assert_eq!(fs::read(backup).unwrap(), record, "{name}");
}

#[test]
fn an_update_keeps_the_file_and_its_creation_time() {
    let (dir, sidecar, backups) = folder("identity");
    let file = identity_at(&sidecar).unwrap();
    let created = fs::metadata(&sidecar).unwrap().created().ok();
    for new in [NEW, OLD, NEW] {
        let old = fs::read(&sidecar).unwrap();
        update(&sidecar, &old, new, &backups).unwrap();
        assert_eq!(fs::read(&sidecar).unwrap(), new);
        assert_eq!(identity_at(&sidecar).unwrap(), file, "written into, not replaced");
    }
    assert_eq!(fs::metadata(&sidecar).unwrap().created().ok(), created);
    assert_eq!(files(&backups, "").len(), 1, "only the claim is left");
    assert_eq!(files(&dir, "").len(), 2, "one sidecar and the backup folder");
    fs::remove_dir_all(&dir).unwrap();
}

/// The write empties the file first, so what a cut-off one leaves is a start of the new bytes. A whole version is
/// settled as it is. An empty file, or a start that is not complete XML, gets the earlier version back, with the
/// unsaved one set aside. A start that is complete XML could be another program's edit: both versions are kept.
#[test]
fn every_cut_point_of_a_write_is_settled_or_restored_and_an_ambiguous_one_keeps_both_versions() {
    let (dir, sidecar, backups) = folder("cuts");
    let backup = Destination::new(&sidecar, &backups).backup;
    let created = fs::metadata(&sidecar).unwrap().created().ok();
    let file = identity_at(&sidecar).unwrap();
    let set_aside = |record: &[u8]| {
        let kept = files(&backups, ".kept");
        assert!(kept.iter().any(|path| fs::read(path).unwrap() == record));
        for path in kept {
            fs::remove_file(path).unwrap();
        }
    };
    // Written into, as the save does: the file stays the same one throughout.
    let put = |bytes: &[u8]| {
        let mut file = OpenOptions::new().write(true).open(&sidecar).unwrap();
        file.set_len(0).unwrap();
        file.write_all(bytes).unwrap();
    };
    for (old, new) in [(OLD, NEW), (NEW, OLD)] {
        let mut ambiguous = Vec::new();
        for written in 0..=new.len() {
            let current = &new[..written];
            put(old);
            let record = pending(&sidecar, &backups, old, new);
            put(current);
            if current == new {
                recover(&sidecar, &backups).unwrap();
                assert_eq!(fs::read(&sidecar).unwrap(), new);
                assert!(!backup.exists());
            } else if written == 0 || !complete_xml(current) {
                for _restart in 0..2 {
                    recover(&sidecar, &backups).unwrap();
                }
                assert_eq!(fs::read(&sidecar).unwrap(), old, "{written}: the earlier version is back");
                assert!(!backup.exists(), "{written}");
                set_aside(&record);
            } else {
                ambiguous.push(written);
                assert_conflict(&sidecar, &backups, &record, &written.to_string());
                fs::remove_file(&backup).unwrap();
            }
        }
        // The packet without its last line break is whole: nothing tells it from an edit.
        assert_eq!(ambiguous, [new.len() - 1]);
        // Cut off before the first byte changed: the unsaved version is set aside.
        put(old);
        let record = pending(&sidecar, &backups, old, new);
        recover(&sidecar, &backups).unwrap();
        assert_eq!(fs::read(&sidecar).unwrap(), old);
        assert!(!backup.exists());
        set_aside(&record);
    }
    assert_eq!(identity_at(&sidecar).unwrap(), file, "restored into the same file");
    assert_eq!(fs::metadata(&sidecar).unwrap().created().ok(), created);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_change_made_while_the_backup_was_stored_is_not_written_over() {
    let (dir, sidecar, backups) = folder("late-change");
    for fails in [false, true] {
        let result = update_at(&sidecar, OLD, NEW, &backups, |step, now| match step {
            Step::Compare if fails => Err(io::Error::other("injected")),
            Step::Compare => {
                assert_eq!(now.as_slice(), OLD, "the file is read again");
                *now = OTHER.to_vec();
                Ok(())
            }
            _ => panic!("{step:?}: nothing may be written after a change"),
        });
        assert_eq!(write_state(&result.unwrap_err()), WriteState::Untouched);
        assert_eq!(fs::read(&sidecar).unwrap(), OLD);
        assert!(files(&backups, ".xmpbak").is_empty(), "no record is left of a write that was not made");
    }
    update(&sidecar, OLD, NEW, &backups).unwrap();
    assert_eq!(fs::read(&sidecar).unwrap(), NEW);
    fs::remove_dir_all(&dir).unwrap();
}

/// A write that fails is undone before the lock is released: the file holds the earlier version, no backup is left
/// and the error says that nothing changed.
#[test]
fn a_failed_write_is_undone_while_the_lock_is_held() {
    for cut in [0, 1, 20, NEW.len() - 2] {
        let (dir, sidecar, backups) = folder(&format!("undone-{cut}"));
        let file = identity_at(&sidecar).unwrap();
        let result = update_at(&sidecar, OLD, NEW, &backups, |step, left| {
            if step != Step::Write {
                return Ok(());
            }
            left.extend_from_slice(&NEW[..cut]);
            // Still locked: no one else can write to it now.
            assert!(open_locked(&sidecar).is_err());
            Err(io::Error::other("injected"))
        });
        let error = result.unwrap_err();
        assert_eq!(write_state(&error), WriteState::Untouched, "{cut}");
        assert!(error.to_string().contains("injected") && error.to_string().contains("put back"), "{error}");
        assert_eq!(fs::read(&sidecar).unwrap(), OLD, "{cut}");
        assert_eq!(identity_at(&sidecar).unwrap(), file, "{cut}");
        assert_eq!(files(&backups, "").len(), 1, "{cut}: only the claim is left");
        recover(&sidecar, &backups).unwrap();
        update(&sidecar, OLD, NEW, &backups).unwrap();
        assert_eq!(fs::read(&sidecar).unwrap(), NEW, "{cut}");
        fs::remove_dir_all(&dir).unwrap();
    }
}

/// What the file holds after a failed write is put back only when the write alone can have left it. A valid edit by a
/// program that does not honour the lock, or a start of the new bytes that is a whole packet, stays as it is, now and
/// at every later start, with both versions kept.
#[test]
fn another_programs_valid_edit_is_never_undone() {
    for (tag, theirs) in [("edit", OTHER), ("whole-start", &NEW[..NEW.len() - 1])] {
        let (dir, sidecar, backups) = folder(&format!("theirs-{tag}"));
        let result = update_at(&sidecar, OLD, NEW, &backups, |step, left| {
            if step != Step::Write {
                return Ok(());
            }
            left.extend_from_slice(theirs);
            Err(io::Error::other("injected"))
        });
        let error = result.unwrap_err();
        assert_eq!(write_state(&error), WriteState::Unknown, "{tag}");
        assert!(error.to_string().contains("not put back"), "{error}");
        assert_eq!(fs::read(&sidecar).unwrap(), theirs, "{tag}");
        let backup = Destination::new(&sidecar, &backups).backup;
        let record = fs::read(&backup).unwrap();
        assert_conflict(&sidecar, &backups, &record, tag);
        assert_eq!(fs::read(&sidecar).unwrap(), theirs, "{tag}");
        let copy = |suffix| fs::read(&files(&backups, suffix)[0]).unwrap();
        assert_eq!((copy(".original.xmp"), copy(".unsaved.xmp")), (OLD.to_vec(), NEW.to_vec()), "{tag}");
        fs::remove_dir_all(&dir).unwrap();
    }
}

/// A packet of RDF on its own, followed by a comment that names its closing tag. Another program
/// removes the comment: the file is a complete, valid packet and also a start of what was written.
/// It is not written over.
#[test]
fn another_programs_shortening_is_not_undone() {
    let (dir, sidecar, backups) = folder("shortened");
    let packet = |value: u8| format!("<rdf:RDF><d v=\"{value}\"/></rdf:RDF>").into_bytes();
    let theirs = packet(2);
    let intended = [theirs.as_slice(), b"<!-- </rdf:RDF> -->"].concat();
    fs::write(&sidecar, packet(1)).unwrap();
    let record = pending(&sidecar, &backups, &packet(1), &intended);
    fs::write(&sidecar, &theirs).unwrap();
    assert_conflict(&sidecar, &backups, &record, "shortened");
    assert_eq!(fs::read(&sidecar).unwrap(), theirs);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_edit_that_looks_like_a_torn_write_is_not_undone() {
    let (dir, sidecar, backups) = folder("splice");
    let packet = |rating: u8, label: &str| format!("<x><rdf:RDF><d Rating=\"{rating}\" Label=\"{label}\"/></rdf:RDF></x>").into_bytes();
    let (original, intended, theirs) = (packet(1, "Red"), packet(2, "Tan"), packet(2, "Red"));
    fs::write(&sidecar, &original).unwrap();
    let record = pending(&sidecar, &backups, &original, &intended);
    fs::write(&sidecar, &theirs).unwrap();
    assert_conflict(&sidecar, &backups, &record, "a valid edit");
    let message = recover(&sidecar, &backups).unwrap_err().to_string();
    assert!(message.contains("move ") && !message.contains("delete"), "{message}");
    // Both versions can be opened as they are.
    let copy = |suffix| fs::read(&files(&backups, suffix)[0]).unwrap();
    assert_eq!((copy(".original.xmp"), copy(".unsaved.xmp")), (original, intended));
    // Mixes of blocks and lost blocks are not guessed at either.
    fs::remove_file(&Destination::new(&sidecar, &backups).backup).unwrap();
    for current in [[&NEW[..20], &OLD[20..]].concat(), vec![0; NEW.len()], [&NEW[..20], &[0; 8]].concat()] {
        fs::write(&sidecar, OLD).unwrap();
        let record = pending(&sidecar, &backups, OLD, NEW);
        fs::write(&sidecar, &current).unwrap();
        assert_conflict(&sidecar, &backups, &record, "mixed");
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn another_file_with_the_same_bytes_is_not_taken_for_the_one_written() {
    let (dir, sidecar, backups) = folder("replaced");
    for bytes in [OLD, NEW, &NEW[..20]] {
        fs::write(&sidecar, OLD).unwrap();
        let record = pending(&sidecar, &backups, OLD, NEW);
        let replacement = dir.join("replacement");
        fs::write(&replacement, bytes).unwrap();
        fs::rename(&replacement, &sidecar).unwrap();
        assert_conflict(&sidecar, &backups, &record, "replaced");
        fs::remove_file(&Destination::new(&sidecar, &backups).backup).unwrap();
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_record_is_acted_on_only_when_all_of_it_checks_out() {
    let (dir, sidecar, backups) = folder("integrity");
    let destination = Destination::new(&sidecar, &backups);
    let id = identity_at(&sidecar).unwrap();
    let whole = destination.pending(id, OLD, NEW);
    // One changed byte anywhere (lengths kept), a cut record, another sidecar's record.
    let flipped = (0..whole.len()).map(|at| {
        let mut record = whole.clone();
        record[at] ^= 1;
        record
    });
    let another = Destination::new(&dir.join("OTHER.xmp"), &backups);
    let others = [whole[..whole.len() - 1].to_vec(), another.pending(id, OLD, NEW), another.committed(), b"not a record".to_vec()];
    for record in flipped.chain(others) {
        for current in [&NEW[..20], OLD, NEW] {
            fs::write(&sidecar, current).unwrap();
            fs::write(&destination.backup, &record).unwrap();
            assert!(recover(&sidecar, &backups).is_err());
            assert_eq!(fs::read(&sidecar).unwrap(), current);
            assert_eq!(fs::read(&destination.backup).unwrap(), record);
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_verified_write_is_never_undone() {
    let (dir, sidecar, backups) = folder("committed");
    // Cut off between recording the outcome and removing the copy; edited again since.
    fs::write(&sidecar, &NEW[..20]).unwrap();
    let destination = Destination::new(&sidecar, &backups);
    fs::write(&destination.backup, destination.committed()).unwrap();
    recover(&sidecar, &backups).unwrap();
    assert!(!destination.backup.exists());
    assert_eq!(fs::read(&sidecar).unwrap(), &NEW[..20]);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_cannot_be_attributed_is_kept_and_blocks_writing() {
    let (dir, sidecar, backups) = folder("conflicts");
    let destination = Destination::new(&sidecar, &backups);
    let raw = dir.join("IMG.CR2").to_string_lossy().into_owned();
    let id = identity_at(&sidecar).unwrap();
    let mut cases = vec![("another program's change", id, OTHER)];
    for (at, name) in ["another volume", "another file number", "another creation time"].into_iter().enumerate() {
        let mut other = id;
        other[at] = other[at].wrapping_add(1);
        cases.push((name, other, &NEW[..20]));
    }
    for (name, id, current) in cases {
        let record = destination.pending(id, OLD, NEW);
        fs::write(&destination.backup, &record).unwrap();
        fs::write(&sidecar, current).unwrap();
        assert!(recover_raw(&raw, &backups).is_err(), "{name}");
        assert_conflict(&sidecar, &backups, &record, name);
    }
    // A sidecar gone meanwhile is not to be replaced by a new one, however its name was spelled.
    pending(&sidecar, &backups, OLD, NEW);
    fs::remove_file(&sidecar).unwrap();
    assert!(recover_raw(&raw, &backups).is_err());
    assert!(recover(&dir.join("IMG.XMP"), &backups).is_err());
    assert!(destination.backup.exists() && !sidecar.exists());
    // The user's way out.
    fs::rename(&destination.backup, dir.join("moved away")).unwrap();
    recover_raw(&raw, &backups).unwrap();
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_save_whose_outcome_or_cleanup_fails_is_not_reported_as_done() {
    for failing in [Step::Written, Step::Recorded] {
        let (dir, sidecar, backups) = folder(&format!("fault-{failing:?}"));
        let result = update_at(&sidecar, OLD, NEW, &backups, |step, _| if step == failing { Err(io::Error::other("injected")) } else { Ok(()) });
        let error = result.unwrap_err();
        assert!(error.to_string().contains("injected"), "{failing:?}");
        assert_eq!(write_state(&error), WriteState::Verified, "{failing:?}");
        assert_eq!(fs::read(&sidecar).unwrap(), NEW);
        assert_eq!(files(&backups, ".xmpbak").len(), 1, "{failing:?}");
        recover(&sidecar, &backups).unwrap();
        assert!(files(&backups, ".xmpbak").is_empty());
        assert_eq!(fs::read(&sidecar).unwrap(), NEW);
        fs::remove_dir_all(&dir).unwrap();
    }
    // A backup that is not the one this save made is left alone.
    let (dir, sidecar, backups) = folder("fault-owner");
    let backup = Destination::new(&sidecar, &backups).backup;
    let result = update_at(&sidecar, OLD, NEW, &backups, |step, _| match step {
        Step::Written => fs::write(&backup, b"not this save's"),
        _ => Ok(()),
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&backup).unwrap(), b"not this save's");
    fs::remove_dir_all(&dir).unwrap();
}

/// A lookup or read-back that fails after the write, or other bytes in the same file, leaves the write unverified: the
/// backup stays, and the next save settles it from what the file holds before anything else is written.
#[test]
fn a_write_that_cannot_be_checked_is_unknown_and_keeps_the_backup() {
    for (tag, failing, corrupt) in [("identify", Step::Identify, false), ("read", Step::ReadBack, false), ("mismatch", Step::ReadBack, true)] {
        let (dir, sidecar, backups) = folder(&format!("unverified-{tag}"));
        let result = update_at(&sidecar, OLD, NEW, &backups, |step, back| {
            if step != failing {
                Ok(())
            } else if corrupt {
                back.clear();
                Ok(())
            } else {
                Err(io::Error::other("injected"))
            }
        });
        assert_eq!(write_state(&result.unwrap_err()), WriteState::Unknown, "{tag}");
        assert_eq!(files(&backups, ".xmpbak").len(), 1, "{tag}: both versions are kept");
        // A retry that still expects the old bytes does not write over what is there.
        assert!(update(&sidecar, OLD, NEW, &backups).is_err(), "{tag}");
        assert_eq!(fs::read(&sidecar).unwrap(), NEW, "{tag}");
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn a_second_writer_waits_until_the_outcome_and_cleanup_are_done() {
    use std::sync::Barrier;
    for stop in [Step::Written, Step::Recorded] {
        let (dir, sidecar, backups) = folder(&format!("two-{stop:?}"));
        let barrier = Barrier::new(2);
        std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                update_at(&sidecar, OLD, NEW, &backups, |step, _| {
                    if step == stop {
                        barrier.wait();
                        barrier.wait();
                    }
                    Ok(())
                })
            });
            barrier.wait();
            let record = fs::read(&Destination::new(&sidecar, &backups).backup).unwrap();
            let second = update(&sidecar, NEW, OTHER, &backups).map_err(|e| e.kind());
            let recovered = recover(&sidecar, &backups).map_err(|e| e.kind());
            let after = fs::read(&Destination::new(&sidecar, &backups).backup).unwrap();
            barrier.wait();
            first.join().unwrap().unwrap();
            assert_eq!(second, Err(io::ErrorKind::WouldBlock));
            assert_eq!(recovered, Err(io::ErrorKind::WouldBlock));
            assert_eq!(after, record, "{stop:?}");
        });
        update(&sidecar, NEW, OTHER, &backups).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn a_backup_is_not_touched_while_its_claim_is_held_even_with_the_sidecar_gone() {
    let (dir, sidecar, backups) = folder("claim-gone");
    let destination = Destination::new(&sidecar, &backups);
    fs::write(&destination.backup, destination.committed()).unwrap();
    fs::remove_file(&sidecar).unwrap();
    let claim = destination.claim().unwrap();
    assert_eq!(recover(&sidecar, &backups).map_err(|e| e.kind()), Err(io::ErrorKind::WouldBlock));
    assert!(destination.backup.exists());
    drop(claim);
    recover(&sidecar, &backups).unwrap();
    assert!(!destination.backup.exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn nothing_is_written_without_a_backup_or_a_lock() {
    let (dir, sidecar, backups) = folder("nobackup");
    // Standing in for a full disk: the backup can't be stored.
    fs::remove_dir(&backups).unwrap();
    fs::write(&backups, b"a file where the folder should be").unwrap();
    assert!(update(&sidecar, OLD, NEW, &backups).is_err());
    assert_eq!(fs::read(&sidecar).unwrap(), OLD);
    assert!(locked(Err(TryLockError::Error(io::ErrorKind::Unsupported.into()))).is_err());
    assert!(locked(Err(TryLockError::WouldBlock)).is_err());
    fs::remove_dir_all(&dir).unwrap();
}

#[cfg(any(unix, windows))]
#[test]
fn a_linked_sidecar_is_not_written() {
    let (dir, sidecar, backups) = folder("links");
    let other = dir.join("other");
    fs::hard_link(&sidecar, &other).unwrap();
    assert!(update(&sidecar, OLD, NEW, &backups).is_err(), "hard link");
    // Making a symbolic link takes a privilege on Windows.
    #[cfg(unix)]
    {
        fs::remove_file(&sidecar).unwrap();
        std::os::unix::fs::symlink(&other, &sidecar).unwrap();
        assert!(update(&sidecar, OLD, NEW, &backups).is_err(), "symbolic link");
    }
    assert_eq!(fs::read(&other).unwrap(), OLD);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_refusal_before_writing_says_nothing_was_written() {
    let (dir, sidecar, backups) = folder("untouched");
    // The file holds the new bytes already, by another hand: that is no write of this one.
    fs::write(&sidecar, NEW).unwrap();
    assert_eq!(write_state(&update(&sidecar, OLD, NEW, &backups).unwrap_err()), WriteState::Untouched);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_changed_read_only_or_locked_file_is_not_written() {
    let (dir, sidecar, backups) = folder("refused");
    assert!(update(&sidecar, b"what was read earlier", NEW, &backups).is_err(), "changed since it was read");
    assert_eq!(fs::read(&sidecar).unwrap(), OLD);

    let writable = fs::metadata(&sidecar).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&sidecar, read_only).unwrap();
    let refused = update(&sidecar, OLD, NEW, &backups);
    fs::set_permissions(&sidecar, writable).unwrap();
    assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(fs::read(&sidecar).unwrap(), OLD);

    let held = open_locked(&sidecar).unwrap();
    assert!(update(&sidecar, OLD, NEW, &backups).is_err(), "locked");
    drop(held);
    assert_eq!(fs::read(&sidecar).unwrap(), OLD);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_sidecar_there_is_found_under_its_other_names() {
    let (dir, sidecar, _) = folder("names");
    let raw = dir.join("IMG.CR2").to_string_lossy().into_owned();
    let found = |raw: &str| find(raw).unwrap().map(|path| fs::read(path).unwrap());
    assert_eq!(found(&raw), Some(OLD.to_vec()));
    for name in ["IMG.XMP", "IMG.CR2.xmp"] {
        let other = dir.join(name);
        fs::rename(&sidecar, &other).unwrap();
        assert_eq!(found(&raw), Some(OLD.to_vec()), "{name}");
        fs::rename(&other, &sidecar).unwrap();
    }
    fs::remove_file(&sidecar).unwrap();
    assert_eq!(found(&raw), None);
    fs::remove_dir_all(&dir).unwrap();
}

/// `IMG.xmp` beside `IMG.NEF` and `IMG.DNG` is the NEF's: the DNG is not given it, and has only a sidecar under its
/// full name. Without such a raw file the DNG has `IMG.xmp`, as before.
#[test]
fn a_dng_is_not_given_the_sidecar_of_another_raw_of_its_name() {
    let (dir, sidecar, _) = folder("dng");
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let found = |raw: &str| find(&path(raw)).unwrap();
    assert_eq!(found("IMG.DNG"), Some(path("IMG.xmp")), "no other raw");
    fs::write(dir.join("IMG.JPG"), b"").unwrap();
    assert_eq!(found("IMG.dng"), Some(path("IMG.xmp")), "a JPEG has no sidecar");
    fs::write(dir.join("img.nef"), b"").unwrap();
    assert_eq!(found("IMG.DNG"), None);
    assert_eq!(found("IMG.dng"), None);
    assert_eq!(found("IMG.NEF"), Some(path("IMG.xmp")));
    fs::write(dir.join("IMG.dng.XMP"), OTHER).unwrap();
    assert_eq!(found("IMG.DNG"), Some(path("IMG.dng.XMP")));
    assert_eq!(fs::read(&sidecar).unwrap(), OLD);
    fs::remove_dir_all(&dir).unwrap();
}

/// What goes with a raw file is its own: never `IMG.xmp` while another raw file of that name is there.
#[test]
fn a_sidecar_shared_with_another_raw_of_the_name_is_not_its_own() {
    let (dir, _, _) = folder("owned");
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let own = |raw: &str| owned(&path(raw)).unwrap();
    fs::write(dir.join("IMG.NEF"), b"").unwrap();
    assert_eq!(own("IMG.NEF"), [path("IMG.xmp")]);
    fs::write(dir.join("IMG.JPG"), b"").unwrap();
    fs::write(dir.join("IMG.DNG"), b"").unwrap();
    assert_eq!(own("IMG.NEF"), [path("IMG.xmp")], "a JPEG and a DNG take no sidecar of that name");
    assert_eq!(own("IMG.DNG"), Vec::<String>::new(), "it is the NEF's");
    fs::write(dir.join("IMG.cr2"), b"").unwrap();
    assert_eq!(own("IMG.NEF"), Vec::<String>::new(), "shared");
    assert_eq!(own("IMG.CR2"), Vec::<String>::new(), "shared, in any letter case");
    fs::write(dir.join("IMG.NEF.xmp"), OTHER).unwrap();
    fs::write(dir.join("IMG_2.NEF.xmp"), OTHER).unwrap();
    assert_eq!(own("IMG.NEF"), [path("IMG.NEF.xmp")], "the one under its full name is its own");
    assert_eq!(own("IMG.CR2"), Vec::<String>::new());
    assert_eq!(owned(&dir.join("gone").join("IMG.NEF").to_string_lossy()).unwrap(), Vec::<String>::new());
    fs::remove_dir_all(&dir).unwrap();
}

/// A folder for the backups outside the photos' folder, so that it stays when that one is renamed.
fn apart(tag: &str) -> PathBuf {
    let backups = std::env::temp_dir().join(format!("photocraft-xmp-{tag}-backups-{}", std::process::id()));
    let _ = fs::remove_dir_all(&backups);
    create_private(&backups).unwrap();
    backups
}

/// The record names the sidecar and the file. At the start a sidecar that is not where it was is named and both
/// versions are kept. Where the file is opened next it is known as the one written to: a cut-off write is undone
/// there, by a recovery or by the next save, and another program's edit is kept.
#[test]
fn a_write_cut_off_before_its_folder_was_renamed_is_settled_where_the_file_is_now() {
    for (case, left) in [("cut", &NEW[..20]), ("empty", &[][..]), ("edited elsewhere", OTHER)] {
        let (dir, sidecar, _) = folder("renamed");
        let backups = apart("renamed");
        let record = pending(&sidecar, &backups, OLD, NEW);
        fs::write(&sidecar, left).unwrap();
        let renamed = dir.with_extension("later");
        let _ = fs::remove_dir_all(&renamed);
        fs::rename(&dir, &renamed).unwrap();
        let moved = renamed.join("IMG.xmp");
        for _restart in 0..2 {
            let unsettled = recover_all(&backups).unwrap();
            assert_eq!(unsettled.len(), 1, "{case}");
            assert_eq!(unsettled[0].sidecar.as_deref(), Some(&*std::path::absolute(&sidecar).unwrap().to_string_lossy()), "{case}");
            assert!(unsettled[0].error.to_string().contains("no longer where it was"), "{case}: {}", unsettled[0].error);
            assert_eq!(fs::read(&unsettled[0].backup).unwrap(), record, "{case}");
        }
        assert_eq!((files(&backups, ".original.xmp").len(), files(&backups, ".unsaved.xmp").len()), (1, 1), "{case}");
        assert_eq!(fs::read(&moved).unwrap(), left, "{case}: nothing is written at the start");
        match case {
            "cut" => recover(&moved, &backups).unwrap(),
            // A save there settles it first, and then finds the file changed under it.
            "empty" => assert!(update(&moved, left, NEW, &backups).is_err()),
            _ => {
                assert!(recover(&moved, &backups).is_err());
                assert!(update(&moved, left, NEW, &backups).is_err());
                assert_eq!(fs::read(&moved).unwrap(), left, "another program's edit is never undone");
                assert_eq!(fs::read(&files(&backups, ".xmpbak")[0]).unwrap(), record);
            }
        }
        if case != "edited elsewhere" {
            assert_eq!(fs::read(&moved).unwrap(), OLD, "{case}: the earlier version is back");
            assert!(files(&backups, ".xmpbak").is_empty() && files(&backups, ".kept").len() == 1, "{case}");
            assert!(recover_all(&backups).unwrap().is_empty(), "{case}");
            update(&moved, OLD, NEW, &backups).unwrap();
        }
        fs::remove_dir_all(&renamed).unwrap();
        fs::remove_dir_all(&backups).unwrap();
    }
}

/// At the start every record is gone through, whichever photo it is of: what can be settled is, and the rest is
/// returned with the sidecar's name where the record has it.
#[test]
fn every_interrupted_write_is_settled_at_the_start_or_named() {
    let (dir, sidecar, backups) = folder("start");
    pending(&sidecar, &backups, OLD, NEW);
    fs::write(&sidecar, &NEW[..20]).unwrap();
    assert!(recover_all(&backups).unwrap().is_empty());
    assert_eq!(fs::read(&sidecar).unwrap(), OLD, "a cut-off write is undone");
    assert!(files(&backups, ".xmpbak").is_empty());
    let destination = Destination::new(&sidecar, &backups);
    fs::write(&destination.backup, destination.committed()).unwrap();
    assert!(recover_all(&backups).unwrap().is_empty());
    assert!(!destination.backup.exists(), "a verified write is finished off");
    let record = pending(&sidecar, &backups, OLD, NEW);
    fs::write(&sidecar, OTHER).unwrap();
    fs::write(backups.join("cut.xmpbak"), &record[..record.len() - 1]).unwrap();
    fs::write(backups.join("other.xmpbak"), b"not a record").unwrap();
    let unsettled = recover_all(&backups).unwrap();
    assert_eq!(unsettled.len(), 3);
    let named: Vec<_> = unsettled.iter().filter_map(|left| left.sidecar.as_deref()).collect();
    assert_eq!(named, [&*std::path::absolute(&sidecar).unwrap().to_string_lossy()], "the damaged ones name no sidecar");
    assert_eq!(fs::read(&sidecar).unwrap(), OTHER);
    assert_eq!(files(&backups, ".xmpbak").len(), 3, "all are kept");
    let running = destination.claim().unwrap();
    assert_eq!(recover_all(&backups).unwrap().len(), 2, "a write that is still running is not an interrupted one");
    drop(running);
    assert!(recover_all(&dir.join("no such folder")).unwrap().is_empty());
    fs::remove_dir_all(&dir).unwrap();
}

/// A folder lists `IMG.NEF` and `IMG.nef` only where letter case tells names apart. They are two photos there:
/// `IMG.xmp` is not the one's alone, and `IMG.nef.xmp` is the other's. Where the folder lists the raw in another
/// letter case only, that is the raw itself.
#[test]
fn a_raw_of_the_same_name_in_another_letter_case_shares_the_sidecar() {
    let listed = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    let itself = sorted("dir/IMG.NEF", &listed(&["IMG.nef", "IMG.xmp", "IMG.nef.xmp"]));
    assert!(!itself.shared);
    assert_eq!((itself.stem_named, itself.full_named), (listed(&["IMG.xmp"]), listed(&["IMG.nef.xmp"])));
    let two = sorted("dir/IMG.NEF", &listed(&["IMG.nef.xmp", "IMG.NEF", "IMG.xmp", "IMG.nef", "IMG.NEF.xmp"]));
    assert!(two.shared);
    assert_eq!((two.stem_named, two.full_named), (listed(&["IMG.xmp"]), listed(&["IMG.NEF.xmp"])));
    let other = sorted("dir/IMG.NEF", &listed(&["IMG.NEF", "IMG.nef", "IMG.nef.xmp"]));
    assert!(other.shared && other.full_named.is_empty(), "the other photo's sidecar is not this one's");
    let upper = sorted("dir/IMG.NEF", &listed(&["IMG.NEF", "IMG.nef", "IMG.nef.XMP", "IMG.NEF.XMP"]));
    assert_eq!(upper.full_named, listed(&["IMG.NEF.XMP"]), "the letter case of `.xmp` does not tell the photos apart");
    assert!(sorted("dir/IMG.dng", &listed(&["IMG.dng", "IMG.DNG", "IMG.xmp"])).shared);
    assert!(!sorted("dir/IMG.dng", &listed(&["IMG.dng", "IMG.JPG", "IMG.xmp"])).shared);
}

/// Another window can start a write between the reading of a verified write's record and the claim on it. When that
/// write is cut off in its turn, it is settled in this pass, or named when it can't be.
#[test]
fn a_write_started_after_its_record_was_read_is_settled_or_named() {
    let (dir, sidecar, backups) = folder("newer-record");
    let destination = Destination::new(&sidecar, &backups);
    for (now, settled) in [(&NEW[..20], true), (OTHER, false)] {
        fs::write(&sidecar, OLD).unwrap();
        fs::write(&destination.backup, destination.committed()).unwrap();
        let left = recover_all_at(&backups, |_| {
            pending(&sidecar, &backups, OLD, NEW);
            fs::write(&sidecar, now).unwrap();
        });
        assert_eq!(left.unwrap().len(), usize::from(!settled), "a write that is not settled is reported");
        assert_eq!(fs::read(&sidecar).unwrap(), if settled { OLD } else { OTHER });
        assert_eq!(destination.backup.exists(), !settled);
    }
    fs::write(&destination.backup, destination.committed()).unwrap();
    assert!(recover_all(&backups).unwrap().is_empty());
    assert!(!destination.backup.exists(), "a verified write's record is removed");
    fs::remove_dir_all(&dir).unwrap();
}

/// Where the new version is a start of the earlier one, putting the earlier one back and being cut off can leave
/// exactly the new version. It can't be told from a finished save, so the earlier version is kept.
#[test]
fn a_restore_cut_off_where_the_new_version_ends_keeps_the_earlier_one() {
    let (dir, sidecar, backups) = folder("prefix");
    let old = [NEW, b"<!-- a note another program keeps after the packet -->\n"].concat();
    fs::write(&sidecar, &old).unwrap();
    let record = pending(&sidecar, &backups, &old, NEW);
    fs::write(&sidecar, NEW).unwrap();
    recover(&sidecar, &backups).unwrap();
    assert_eq!(fs::read(&sidecar).unwrap(), NEW);
    assert!(files(&backups, ".xmpbak").is_empty(), "the next save is not held up");
    let kept = files(&backups, ".kept");
    assert_eq!(kept.len(), 1, "the earlier version is still in its record");
    assert_eq!(fs::read(&kept[0]).unwrap(), record);
    fs::remove_dir_all(&dir).unwrap();
}

/// The folder of the backups must be on disk before a sidecar is emptied on the strength of a backup in it.
#[test]
fn a_new_backup_folder_is_flushed_into_the_folders_above_it() {
    let dir = std::env::temp_dir().join(format!("photocraft-xmp-new-folder-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // Empty, it could be new as well.
    fs::write(dir.join("other"), b"").unwrap();
    let backups = dir.join("app").join("sidecar-backups");
    let synced = std::cell::RefCell::new(Vec::new());
    let sync = |parent: &Path| {
        synced.borrow_mut().push(parent.to_path_buf());
        Ok(())
    };
    create_private_with(&backups, sync).unwrap();
    assert!(backups.is_dir());
    assert_eq!(*synced.borrow(), [dir.clone(), dir.join("app")]);
    fs::write(backups.join("claim"), b"").unwrap();
    create_private_with(&backups, sync).unwrap();
    assert_eq!(synced.borrow().len(), 2, "a folder in use needs no flush");
    fs::remove_dir_all(dir.join("app")).unwrap();
    let failed = |parent: &Path| if parent == dir { Ok(()) } else { Err(io::Error::other("the disk is gone")) };
    for _again in 0..2 {
        assert!(create_private_with(&backups, failed).is_err(), "a folder that may not last is not used");
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// Once the raw is moved away, what it left is its own only while no file has its name again and no other raw file came.
#[test]
fn a_sidecar_left_behind_is_nobodys_only_while_the_name_is_free() {
    let (dir, sidecar, _) = folder("left-behind");
    let raw = dir.join("IMG.NEF");
    let raw_name = raw.to_string_lossy().into_owned();
    let full = format!("{raw_name}.xmp");
    fs::write(&full, OTHER).unwrap();
    let left = || left_behind(&raw_name, &[]).map_err(|e| e.kind());
    assert_eq!(left(), Ok(vec![full.clone(), sidecar.to_string_lossy().into_owned()]));
    fs::write(&raw, b"another photograph").unwrap();
    assert_eq!(left(), Err(io::ErrorKind::AlreadyExists));
    fs::remove_file(&raw).unwrap();
    // In another letter case, also where that is another name: `find` gives it a sidecar in any letter case.
    fs::write(dir.join("IMG.nef"), b"another photograph").unwrap();
    assert_eq!(left(), Err(io::ErrorKind::AlreadyExists));
    // One that was there beside the raw is a photo of its own, and the full name in the raw's case is not its.
    if fs::symlink_metadata(&raw).is_err() {
        assert_eq!(twins(&raw_name).unwrap(), ["IMG.nef"]);
        assert_eq!(left_behind(&raw_name, &["IMG.nef".to_string()]).unwrap(), std::slice::from_ref(&full));
    }
    fs::remove_file(dir.join("IMG.nef")).unwrap();
    fs::write(dir.join("img.CR3"), b"another photograph").unwrap();
    assert_eq!(left(), Ok(vec![full]), "IMG.xmp may be the new raw's");
    fs::remove_dir_all(&dir).unwrap();
}

/// Another window of the app may have made the folder, or the one above it, a moment ago and not have flushed it yet.
#[test]
fn a_backup_folder_another_window_has_just_made_is_flushed_too() {
    let dir = std::env::temp_dir().join(format!("photocraft-xmp-their-folder-{}", std::process::id()));
    let app = dir.join("app");
    let backups = app.join("sidecar-backups");
    for (theirs, flushed) in [(&backups, vec![app.clone()]), (&app, vec![dir.clone(), app.clone()])] {
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(theirs).unwrap();
        assert!(create_private_with(&backups, |_| Err(io::Error::other("the disk is gone"))).is_err(), "{theirs:?}");
        let synced = std::cell::RefCell::new(Vec::new());
        create_private_with(&backups, |parent| {
            synced.borrow_mut().push(parent.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert_eq!(*synced.borrow(), flushed, "{theirs:?}");
        assert!(backups.is_dir());
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// What the sidecar is named through leads elsewhere once it is written: the write was made, and its backup is named.
#[test]
fn a_sidecar_another_file_replaced_during_the_write_is_not_called_unwritten() {
    let (dir, sidecar, backups) = folder("replaced-meanwhile");
    let (other, link) = (dir.join("other"), dir.join("link"));
    fs::create_dir(&other).unwrap();
    fs::write(other.join("IMG.xmp"), OTHER).unwrap();
    let point_at = |folder: &Path| {
        #[cfg(windows)]
        {
            let _ = fs::remove_dir(&link);
            let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(folder).output().unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        #[cfg(unix)]
        {
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(folder, &link).unwrap();
        }
    };
    point_at(&dir);
    let result = update_at(&link.join("IMG.xmp"), OLD, NEW, &backups, |step, _| {
        if step == Step::Identify {
            point_at(&other);
        }
        Ok(())
    });
    let error = result.unwrap_err();
    assert_eq!(write_state(&error), WriteState::Unknown, "{error}");
    let kept = files(&backups, ".xmpbak");
    assert!(error.to_string().contains(&*kept[0].to_string_lossy()), "{error}");
    assert_eq!((fs::read(&sidecar).unwrap(), fs::read(other.join("IMG.xmp")).unwrap()), (NEW.to_vec(), OTHER.to_vec()));
    #[cfg(windows)]
    fs::remove_dir(&link).unwrap();
    #[cfg(unix)]
    fs::remove_file(&link).unwrap();
    fs::remove_dir_all(&dir).unwrap();
}

/// After a write that was completed, only an empty file counts as emptied and left so. A start of the new bytes is then
/// another program's, and so is what it writes while it is waited for.
#[test]
fn only_a_file_that_stays_empty_counts_as_left_empty() {
    let (dir, sidecar, _) = folder("left-empty");
    let mut file = OpenOptions::new().read(true).write(true).open(&sidecar).unwrap();
    let mut looks = 0;
    let mut look = |holds: &[u8], then: &dyn Fn(u32)| {
        fs::write(&sidecar, holds).unwrap();
        looks = 0;
        let empty = left_empty(&mut file, || {
            looks += 1;
            then(looks);
            Ok(())
        });
        (empty.unwrap(), looks)
    };
    assert_eq!(look(&NEW[..20], &|_| {}), (false, 0), "a start of the new bytes is not waited for");
    let (empty, looks) = look(b"", &|_| {});
    assert!(empty && looks > 1);
    let written = look(b"", &|look| {
        if look == looks {
            fs::write(&sidecar, &NEW[..20]).unwrap()
        }
    });
    assert_eq!(written, (false, looks), "written at the last moment");
    fs::remove_dir_all(&dir).unwrap();
}

/// Putting the earlier version back can be cut off as well: what that leaves is not taken for another program's work.
#[test]
fn a_cut_off_restore_of_the_earlier_version_is_finished() {
    let (dir, sidecar, backups) = folder("restore");
    pending(&sidecar, &backups, OLD, NEW);
    fs::write(&sidecar, &OLD[..20]).unwrap();
    recover(&sidecar, &backups).unwrap();
    assert_eq!(fs::read(&sidecar).unwrap(), OLD);
    assert!(files(&backups, ".xmpbak").is_empty());
    fs::remove_dir_all(&dir).unwrap();
}

/// `IMG.xmp` is `IMG.NEF`'s while that raw is there: a write to it that can't be settled does not stop `IMG.DNG`.
#[test]
fn another_raws_unsettled_sidecar_does_not_stop_a_dng_of_its_name() {
    let (dir, sidecar, backups) = folder("dng-recover");
    let raw = |name: &str| dir.join(name).to_string_lossy().into_owned();
    fs::write(raw("IMG.DNG"), b"dng").unwrap();
    fs::write(raw("IMG.NEF"), b"nef").unwrap();
    pending(&sidecar, &backups, OLD, NEW);
    fs::write(&sidecar, OTHER).unwrap();
    assert!(recover_raw(&raw("IMG.NEF"), &backups).is_err(), "the raw whose sidecar it is waits");
    recover_raw(&raw("IMG.DNG"), &backups).unwrap();
    assert!(pending_raw(&raw("IMG.NEF"), &backups).unwrap() && !pending_raw(&raw("IMG.DNG"), &backups).unwrap());
    fs::remove_file(raw("IMG.NEF")).unwrap();
    assert!(recover_raw(&raw("IMG.DNG"), &backups).is_err(), "without that raw the sidecar is the DNG's");
    fs::remove_dir_all(&dir).unwrap();
}

/// The variable that tells this test program, started by one of its own tests, in which folder to write over `IMG.xmp`.
/// It holds the folder's name in the temporary folder and never a path ([`own_fixture`]).
#[cfg(windows)]
const OVERWRITE: &str = "PHOTOCRAFT_TEST_OVERWRITE";

/// The file in a test's folder that names the folder: the test that made it has asked for its `IMG.xmp` to be written.
#[cfg(windows)]
const ASKED: &str = "write-over-asked";

/// The start of what [`overwrites_a_file_when_started_by_another_test`] prints when it wrote, and when it was refused.
#[cfg(windows)]
const OVERWRITTEN: &str = "written over";
#[cfg(windows)]
const SHARING_VIOLATION: &str = "refused with a sharing violation";

/// `IMG.xmp` in the folder `name` of the temporary folder, when the test that is running made it and asked for the write:
/// not for a path, a link, a file with a second name, or a folder that holds no request of its own name.
#[cfg(windows)]
fn own_fixture(name: &str) -> Result<PathBuf, String> {
    if !name.starts_with("photocraft-xmp-") || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(format!("{name:?} is not the name of a test's folder"));
    }
    let real = |path: &Path| fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()));
    let dir = std::env::temp_dir().join(name);
    let sidecar = dir.join("IMG.xmp");
    if real(&sidecar)? != real(&std::env::temp_dir())?.join(name).join("IMG.xmp") {
        return Err(format!("{} leads elsewhere", sidecar.display()));
    }
    let links = File::open(&sidecar).and_then(winapi_util::file::information).map_err(|error| error.to_string())?.number_of_links();
    if links != 1 {
        return Err(format!("{} has {links} names", sidecar.display()));
    }
    match fs::read(dir.join(ASKED)) {
        Ok(asked) if asked == name.as_bytes() => Ok(sidecar),
        _ => Err(format!("no test asked for a write in {}", dir.display())),
    }
}

/// What another process does in [`overwrite_from_another_process`], and only for it.
#[cfg(windows)]
#[test]
#[ignore = "started by the tests that write over a sidecar from another process"]
fn overwrites_a_file_when_started_by_another_test() {
    let Ok(name) = std::env::var(OVERWRITE) else { return };
    let sidecar = own_fixture(&name).unwrap();
    match fs::write(sidecar, OTHER) {
        Ok(()) => println!("{OVERWRITTEN}"),
        // ERROR_SHARING_VIOLATION: refused as the file is opened, before it is emptied.
        Err(error) if error.raw_os_error() == Some(32) => println!("{SHARING_VIOLATION}"),
        Err(error) => panic!("{error}"),
    }
}

/// Runs [`overwrites_a_file_when_started_by_another_test`] in a process of its own with `value` in its variable.
#[cfg(windows)]
fn start_overwriting(value: &std::ffi::OsStr, options: &[&str]) -> std::process::Output {
    let name = format!("{}::overwrites_a_file_when_started_by_another_test", module_path!().split_once("::").unwrap().1);
    let output = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &name]).args(options).env(OVERWRITE, value).output().unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).contains("running 1 test"), "{output:?}");
    output
}

/// Writes [`OTHER`] over `IMG.xmp` in `dir`, a test's [`folder`], as a program does that knows nothing of the lock:
/// emptied as it is opened, then written. Whether that program succeeded; when not, it was refused as it opened the
/// file, and nothing else went wrong. Only for Windows: elsewhere a process that is being started holds the locks of the
/// tests running beside this one for a moment.
#[cfg(windows)]
fn overwrite_from_another_process(dir: &Path) -> bool {
    let name = dir.file_name().unwrap();
    fs::write(dir.join(ASKED), name.as_encoded_bytes()).unwrap();
    let output = start_overwriting(name, &["--ignored", "--nocapture"]);
    fs::remove_file(dir.join(ASKED)).unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    let (written, refused) = (said.contains(OVERWRITTEN), said.contains(SHARING_VIOLATION));
    assert!(output.status.success() && written != refused, "{output:?}");
    written
}

/// Another program writes over `IMG.xmp` in `dir` with the `IMG.xmp` in `dir/theirs`. Each of these empties the file
/// as it opens it, and some remove it when they can't go on. Whether it was written.
#[cfg(windows)]
fn write_over(how: &str, dir: &Path) -> bool {
    let run = |program: &str, args: &[&str]| std::process::Command::new(program).args(args).current_dir(dir).output().unwrap().status.code().unwrap();
    match how {
        "cmd copy" => run("cmd", &["/c", "copy", "/Y", r"theirs\IMG.xmp", "IMG.xmp"]) == 0,
        // Below 8 is success. /IS and /IT: also a file that looks the same.
        "robocopy" => run("robocopy", &["theirs", ".", "IMG.xmp", "/R:0", "/IS", "/IT"]) < 8,
        "Copy-Item" => run("powershell", &["-NoProfile", "-Command", r"$ErrorActionPreference = 'Stop'; Copy-Item -Force theirs\IMG.xmp IMG.xmp"]) == 0,
        _ => overwrite_from_another_process(dir),
    }
}

/// While a sidecar is written no other program can open it for writing. One that could would empty the file, be
/// refused by the lock after that, and leave no bytes or no file at all.
#[cfg(windows)]
#[test]
fn a_program_that_writes_over_the_sidecar_during_a_save_is_refused_before_it_empties_it() {
    let mut lost = Vec::new();
    for how in ["cmd copy", "robocopy", "Copy-Item", "another process"] {
        for during in [Step::Compare, Step::Write, Step::Identify, Step::ReadBack, Step::Written, Step::Recorded] {
            let (dir, sidecar, backups) = folder("write-over");
            fs::create_dir(dir.join("theirs")).unwrap();
            fs::write(dir.join("theirs").join("IMG.xmp"), OTHER).unwrap();
            let file = identity_at(&sidecar).unwrap();
            let mut theirs = None;
            let result = update_at(&sidecar, OLD, NEW, &backups, |step, _| {
                if step == during {
                    theirs = Some(write_over(how, &dir));
                }
                Ok(())
            });
            let left = fs::read(&sidecar).ok();
            if left.as_deref() != Some(NEW) || theirs != Some(false) || result.is_err() {
                lost.push(format!("{how} during {during:?}: {:?} bytes left, their copy: {theirs:?}, the save: {result:?}", left.map(|bytes| bytes.len())));
            } else {
                assert_eq!(identity_at(&sidecar).unwrap(), file, "{how} during {during:?}");
                assert_eq!(files(&backups, "").len(), 1, "{how} during {during:?}: only the claim is left");
                // The save is over, and the same program can write.
                assert!(write_over(how, &dir), "{how}");
                assert_eq!(fs::read(&sidecar).unwrap(), OTHER, "{how}");
            }
            fs::remove_dir_all(&dir).unwrap();
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

/// [`OVERWRITE`] can be set by accident, to anything. Nothing is written then, whether this program is run as usual or
/// with its ignored tests: not even in a test's folder, unless that test has asked for it, and never through a link.
#[cfg(windows)]
#[test]
fn an_overwrite_variable_set_by_accident_writes_over_nothing() {
    let (dir, sidecar, _) = folder("write-over-accident");
    let name = dir.file_name().unwrap();
    let values = [sidecar.clone().into_os_string(), dir.clone().into_os_string(), name.into(), Path::new("..").join(name).into_os_string(), "".into()];
    let mut written = Vec::new();
    for value in &values {
        for (options, success) in [(&[][..], true), (&["--include-ignored"][..], false)] {
            let output = start_overwriting(value, options);
            if fs::read(&sidecar).unwrap() != OLD {
                written.push(format!("{value:?} {options:?}"));
                fs::write(&sidecar, OLD).unwrap();
            }
            assert_eq!(output.status.success(), success, "{value:?} {options:?}: {output:?}");
        }
    }
    assert!(written.is_empty(), "{written:#?}");
    assert_eq!(files(&dir, "").len(), 2, "nothing was made beside it");
    assert!(!Path::new(name).exists() && !Path::new("..").join(name).exists(), "nor where this program runs");

    // Asked for by the folder's own test, but the file has a second name outside it.
    let outside = std::env::temp_dir().join(format!("{}-outside.xmp", name.to_string_lossy()));
    let _ = fs::remove_file(&outside);
    fs::hard_link(&sidecar, &outside).unwrap();
    fs::write(dir.join(ASKED), name.as_encoded_bytes()).unwrap();
    assert!(!start_overwriting(name, &["--ignored"]).status.success());
    assert_eq!(fs::read(&outside).unwrap(), OLD);
    fs::remove_file(&outside).unwrap();
    assert!(overwrite_from_another_process(&dir), "without the second name it is written");
    assert_eq!(fs::read(&sidecar).unwrap(), OTHER);
    fs::remove_dir_all(&dir).unwrap();

    // The folder's name leads to another folder (a junction, which needs no privilege).
    let (real, sidecar, _) = folder("write-over-elsewhere");
    fs::write(real.join(ASKED), name.as_encoded_bytes()).unwrap();
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&dir).arg(&real).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    assert!(!start_overwriting(name, &["--ignored"]).status.success());
    assert_eq!(fs::read(&sidecar).unwrap(), OLD);
    fs::remove_dir(&dir).unwrap();
    fs::remove_dir_all(&real).unwrap();
}

/// A sidecar that another program has open for writing is not written, and one that is being written can't be removed
/// or renamed.
#[cfg(windows)]
#[test]
fn a_sidecar_open_for_writing_elsewhere_is_left_alone() {
    let (dir, sidecar, backups) = folder("open-elsewhere");
    let theirs = OpenOptions::new().write(true).open(&sidecar).unwrap();
    let error = update(&sidecar, OLD, NEW, &backups).unwrap_err();
    assert_eq!((error.kind(), write_state(&error)), (io::ErrorKind::WouldBlock, WriteState::Untouched), "{error}");
    assert!(files(&backups, ".xmpbak").is_empty());
    drop(theirs);
    assert_eq!(fs::read(&sidecar).unwrap(), OLD);
    // One that only reads is not in the way.
    let reader = File::open(&sidecar).unwrap();
    update(&sidecar, OLD, NEW, &backups).unwrap();
    drop(reader);
    let held = open_locked(&sidecar).unwrap();
    assert!(fs::remove_file(&sidecar).is_err() && fs::rename(&sidecar, dir.join("other.xmp")).is_err());
    drop(held);
    assert_eq!(fs::read(&sidecar).unwrap(), NEW);
    fs::remove_dir_all(&dir).unwrap();
}

/// Elsewhere the lock is advisory, and another program can empty the sidecar just after it was written. When it
/// leaves it empty, the earlier version is put back at once and both versions are kept.
#[cfg(unix)]
#[test]
fn a_sidecar_another_program_empties_during_a_save_gets_its_earlier_version_back() {
    let (dir, sidecar, backups) = folder("emptied");
    let file = identity_at(&sidecar).unwrap();
    let result = update_at(&sidecar, OLD, NEW, &backups, |step, _| if step == Step::Identify { fs::write(&sidecar, b"") } else { Ok(()) });
    let error = result.unwrap_err();
    assert_eq!(write_state(&error), WriteState::Untouched, "{error}");
    assert_eq!(fs::read(&sidecar).unwrap(), OLD);
    assert_eq!(identity_at(&sidecar).unwrap(), file);
    let kept = files(&backups, ".kept");
    assert_eq!(kept.len(), 1);
    assert!(error.to_string().contains(&*kept[0].to_string_lossy()), "{error}");
    assert!(error.to_string().contains("mix") && error.to_string().contains("check"), "a later write can still spoil it: {error}");
    assert!(files(&backups, ".xmpbak").is_empty(), "the next save is not held up");
    update(&sidecar, OLD, NEW, &backups).unwrap();
    assert_eq!(fs::read(&sidecar).unwrap(), NEW);
    fs::remove_dir_all(&dir).unwrap();
}

/// A program that has emptied the sidecar may be about to write it. It is given time to, and what it writes stays.
#[cfg(unix)]
#[test]
fn a_program_that_empties_the_sidecar_and_then_writes_it_is_not_written_over() {
    let (dir, sidecar, backups) = folder("emptied-then-written");
    // Written while the save waits, however long that takes: no clock decides which comes first.
    let mut theirs = None;
    let result = update_at(&sidecar, OLD, NEW, &backups, |step, _| {
        match step {
            Step::Identify => theirs = Some(File::create(&sidecar)?),
            Step::Wait => theirs.take().map_or(Ok(()), |mut theirs| theirs.write_all(OTHER))?,
            _ => {}
        }
        Ok(())
    });
    assert_eq!(write_state(&result.unwrap_err()), WriteState::Unknown);
    assert_eq!(fs::read(&sidecar).unwrap(), OTHER);
    let record = fs::read(&files(&backups, ".xmpbak")[0]).unwrap();
    assert_conflict(&sidecar, &backups, &record, "theirs");
    fs::remove_dir_all(&dir).unwrap();
}

/// A start of the new bytes, once all of them were written, is what another program cut the file down to. It stays, now
/// and at the next start, and both versions are kept.
#[cfg(unix)]
#[test]
fn a_sidecar_another_program_cuts_short_during_a_save_stays_so() {
    let (dir, sidecar, backups) = folder("cut-short");
    let result = update_at(&sidecar, OLD, NEW, &backups, |step, _| if step == Step::Identify { fs::write(&sidecar, &NEW[..20]) } else { Ok(()) });
    let error = result.unwrap_err();
    assert_eq!(write_state(&error), WriteState::Unknown, "{error}");
    for _restart in 0..2 {
        assert_eq!(fs::read(&sidecar).unwrap(), &NEW[..20]);
        recover(&sidecar, &backups).unwrap();
    }
    let kept = files(&backups, ".kept");
    assert_eq!(kept.len(), 1);
    assert!(error.to_string().contains(&*kept[0].to_string_lossy()), "{error}");
    fs::remove_dir_all(&dir).unwrap();
}

/// A whole version that another program writes over the file during a save stays, and both others are kept.
#[cfg(unix)]
#[test]
fn a_version_another_program_writes_during_a_save_is_kept() {
    let (dir, sidecar, backups) = folder("written-over");
    let result = update_at(&sidecar, OLD, NEW, &backups, |step, _| if step == Step::Identify { fs::write(&sidecar, OTHER) } else { Ok(()) });
    assert_eq!(write_state(&result.unwrap_err()), WriteState::Unknown);
    assert_eq!(fs::read(&sidecar).unwrap(), OTHER);
    let record = fs::read(&files(&backups, ".xmpbak")[0]).unwrap();
    assert_conflict(&sidecar, &backups, &record, "theirs");
    fs::remove_dir_all(&dir).unwrap();
}

/// Another program renames or deletes the claim of a save under way. Windows refuses that. Elsewhere another window of
/// the app can then claim the sidecar anew and store its own record, which the first save must not remove or replace.
#[test]
fn a_save_whose_claim_is_taken_away_leaves_the_record_of_another() {
    for deleted in [false, true] {
        for at in [Step::Compare, Step::Write, Step::Written, Step::Recorded] {
            // Another program has written to the sidecar as well, so the save takes its record back.
            for refused in [false, true] {
                if refused && at != Step::Compare {
                    continue;
                }
                let name = format!("{at:?}, deleted {deleted}, refused {refused}");
                let (dir, sidecar, backups) = folder("claim-taken");
                let destination = Destination::new(&sidecar, &backups);
                let theirs = destination.pending([1, 2, 3], NEW, OTHER);
                let mut taken = false;
                let saved = update_at(&sidecar, OLD, NEW, &backups, |step, bytes| {
                    if step == at {
                        let away = dir.join("away");
                        taken = if deleted { fs::remove_file(&destination.claim) } else { fs::rename(&destination.claim, away) }.is_ok();
                        if taken {
                            let _another = destination.claim()?;
                            fs::write(&destination.backup, &theirs)?;
                        }
                        if refused {
                            bytes.clear();
                        }
                    }
                    Ok(())
                });
                assert!(!(cfg!(windows) && taken), "{name}: the claim could be taken away");
                assert_eq!(fs::read(&sidecar).unwrap(), if refused { OLD } else { NEW }, "{name}");
                if taken {
                    assert!(saved.is_err(), "{name}");
                    assert_eq!(fs::read(&destination.backup).unwrap(), theirs, "{name}: the other record is gone");
                } else {
                    assert_eq!(saved.is_err(), refused, "{name}: {saved:?}");
                    assert!(files(&backups, ".xmpbak").is_empty(), "{name}");
                }
                fs::remove_dir_all(&dir).unwrap();
            }
        }
    }
}

/// A recovery that is slow to act on what it read must not remove, replace or move the record of a save that has
/// claimed the sidecar since.
#[test]
fn a_claim_that_was_taken_away_no_longer_changes_the_record() {
    let (dir, sidecar, backups) = folder("claim-lost");
    let destination = Destination::new(&sidecar, &backups);
    for deleted in [false, true] {
        let late = destination.claim().unwrap();
        fs::write(&destination.backup, destination.committed()).unwrap();
        let taken = if deleted { fs::remove_file(&destination.claim) } else { fs::rename(&destination.claim, dir.join("away")) };
        assert_eq!(taken.is_ok(), !cfg!(windows), "deleted {deleted}: {taken:?}");
        if taken.is_ok() {
            // Without a file under the name, and with another save's.
            assert!(settle_record(&late, &mut None).is_err());
            let another = destination.claim().unwrap();
            assert!(settle_record(&late, &mut None).is_err());
            let theirs = pending(&sidecar, &backups, OLD, NEW);
            for changed in [late.remove(), late.store(b"late"), late.set_aside(&dir.join("aside"))] {
                assert_ne!(changed.unwrap_err().kind(), io::ErrorKind::WouldBlock, "it is not taken for a save under way");
            }
            assert_eq!(fs::read(&destination.backup).unwrap(), theirs);
            another.remove().unwrap();
            assert!(late.remove().is_ok(), "there is none any more");
        } else {
            settle_record(&late, &mut None).unwrap();
        }
        assert!(!destination.backup.exists());
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// Windows keeps the claim's name while it is held, but not what the way to it leads to: a backup folder reached through
/// a junction is another one once that is pointed elsewhere. The record there is another save's, and stays.
#[cfg(windows)]
#[test]
fn a_claim_whose_backup_folder_is_pointed_elsewhere_leaves_the_record_there() {
    let (dir, sidecar, first) = folder("claim-elsewhere");
    let (second, backups) = (dir.join("second"), dir.join("link"));
    create_private(&second).unwrap();
    let point_at = |folder: &Path| {
        let _ = fs::remove_dir(&backups);
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&backups).arg(folder).output().unwrap();
        assert!(made.status.success(), "{made:?}");
    };
    let destination = Destination::new(&sidecar, &backups);
    let theirs = destination.pending([1, 2, 3], NEW, OTHER);
    let another_save_there = || {
        point_at(&second);
        let another = destination.claim().unwrap();
        another.store(&theirs).unwrap();
        another
    };
    // The save takes its record back when it refuses to write, and removes it when it is done.
    for (at, refused) in [(Step::Compare, true), (Step::Recorded, false)] {
        point_at(&first);
        fs::write(&sidecar, OLD).unwrap();
        let mut another = None;
        let saved = update_at(&sidecar, OLD, NEW, &backups, |step, bytes| {
            if step == at {
                another = Some(another_save_there());
                if refused {
                    bytes.clear();
                }
            }
            Ok(())
        });
        assert!(another.is_some() && saved.is_err(), "{at:?}: {saved:?}");
        assert!(fs::read(&destination.backup).is_ok_and(|kept| kept == theirs), "{at:?}: the other record is gone");
        assert_eq!(fs::read(&sidecar).unwrap(), if refused { OLD } else { NEW }, "{at:?}");
    }
    point_at(&first);
    let late = destination.claim().unwrap();
    let another = another_save_there();
    for changed in [late.remove(), late.store(b"late"), late.set_aside(&dir.join("aside"))] {
        assert_ne!(changed.unwrap_err().kind(), io::ErrorKind::WouldBlock, "it is not taken for a save under way");
        assert!(fs::read(&destination.backup).is_ok_and(|kept| kept == theirs), "the other record is gone");
    }
    drop((late, another));
    fs::remove_dir(&backups).unwrap();
    fs::remove_dir_all(&dir).unwrap();
}
