//! #27731: one `run` writes several files, every `--out` in the format of its extension and a small `--preview`,
//! and writes none of them when one is refused.

use std::path::{Path, PathBuf};
use std::process::Command;

use photocraft_codecs::{ChannelLayout, Format, Image, decode, encode};

/// The binary, without the variable that turns the GPU on: its notes would be among the warnings.
fn bin() -> Command {
    let mut cmd = crate::command();
    cmd.env_remove("PHOTOCRAFT_GPU");
    cmd
}

/// Runs `cmd`, which must succeed, and returns what it wrote to standard error.
fn ok(cmd: &mut Command) -> String {
    let o = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "exit {:?}\nstdout: {}\nstderr: {stderr}", o.status, String::from_utf8_lossy(&o.stdout));
    stderr
}

/// A folder holding `in.png`: 48 × 32 with a different colour in every pixel, so that a JPEG of it depends on its
/// quality. A file that is opened carries no dates, so two runs on it write the same bytes.
fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let pixels: Vec<u8> = (0..48 * 32u32).flat_map(|i| [(i * 7) as u8, (i * 13) as u8, (i / 3) as u8, 255]).collect();
    let image = Image::from_u8(48, 32, ChannelLayout::Rgba, pixels).unwrap();
    std::fs::write(dir.path().join("in.png"), encode(&image, Format::Png, &Default::default()).unwrap()).unwrap();
    dir
}

/// Done-when 1: each file of a run with several outputs is the file a run with that output alone writes, a layered
/// one and flat ones alike, and a format option reaches the outputs whose format has it. A warning names the file
/// it is about.
#[test]
fn several_outs_are_the_files_that_a_run_for_each_writes() {
    let dir = folder();
    let dir = dir.path();
    for sub in ["all", "each", "plain"] {
        std::fs::create_dir(dir.join(sub)).unwrap();
    }
    let run = |outs: &[PathBuf], extra: &[&str]| {
        let mut cmd = bin();
        cmd.current_dir(dir).args(["run", "in.png", "--cmd", "layer.new.layer", "--cmd", "filter.render.clouds", "--params", r#"{"seed":3}"#]);
        for out in outs {
            cmd.arg("--out").arg(out);
        }
        ok(cmd.args(extra))
    };
    let read = |sub: &str, name: &str| std::fs::read(dir.join(sub).join(name)).unwrap();
    let names = ["a.pcraft", "a.png", "a.jpg"];
    let warned = run(&names.map(|name| Path::new("all").join(name)), &["--quality", "40", "--preview", "all/look.png"]);
    for name in names {
        run(&[Path::new("each").join(name)], &["--quality", "40"]);
        assert!(read("all", name) == read("each", name), "{name} is not the file a run of its own writes");
        // Both flat files lose the layers and say so, each under its name; the document keeps them and says nothing.
        let under_its_name = format!("warning: --out {}: ", Path::new("all").join(name).display());
        assert_eq!(warned.contains(&under_its_name), name != "a.pcraft", "{name}: {warned}");
    }
    // The quality reached the JPEG among the outputs: without it the JPEG is another file.
    run(&[Path::new("plain").join("a.jpg")], &[]);
    assert!(read("all", "a.jpg") != read("plain", "a.jpg"), "--quality made no difference to this picture");
    assert!(dir.join("all/look.png").is_file(), "the preview is written beside the outputs");
}

/// Done-when 2 and 3: an output that is refused, before the run starts or when the outputs are encoded, leaves
/// every file as it was, and the error names it.
#[test]
fn one_refused_output_leaves_every_file_unwritten_and_is_named() {
    let dir = folder();
    let dir = dir.path();
    let input = std::fs::read(dir.join("in.png")).unwrap();
    for (flags, code, named) in [
        // An input file, as a later output and under another spelling.
        (&["--out", "new.png", "--out", "./in.png"][..], 1, "in.png is the input file"),
        // A format that cannot be written: found when the outputs are encoded, after the commands ran and the
        // preview was drawn.
        (&["--out", "new.png", "--out", "bad.xcf", "--preview", "look.png"], 1, "--out bad.xcf: "),
        // One file as two outputs, before it exists.
        (&["--out", "new.png", "--out", "./new.png"], 1, "new.png is named as an output more than once"),
        (&["--out", "new.png", "--preview", "new.png"], 1, "new.png is named as an output more than once"),
        // The preview is never an input file, and is always a PNG.
        (&["--out", "new.png", "--preview", "in.png", "--in-place"], 1, "--preview in.png is an input file"),
        (&["--out", "new.png", "--preview", "look.jpg"], 2, "--preview"),
        // One format cannot name several files, and among several a file without an extension has none.
        (&["--out", "new.png", "--out", "new.jpg", "--format", "png"], 2, "--format"),
        (&["--out", "new.png", "--out", "result"], 2, "--out result has no extension"),
    ] {
        let o = bin().current_dir(dir).args(["run", "in.png", "--cmd", "image.adjustments.invert"]).args(flags).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(code), "{flags:?}: {err}");
        assert!(err.contains(named), "{flags:?}: {err}");
        let files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(files, ["in.png"], "{flags:?} wrote a file");
        assert!(std::fs::read(dir.join("in.png")).unwrap() == input, "{flags:?} changed the input file");
    }
}

/// What a save refuses by rule, a read-only file, is refused before any output is written, as an output and as the
/// preview. A write that fails for another reason leaves the outputs before it, and the run says which they are.
#[test]
fn a_read_only_file_is_refused_first_and_a_failed_write_names_what_was_written() {
    let dir = folder();
    let dir = dir.path();
    let run = |flags: &[&str]| {
        let o = bin().current_dir(dir).args(["run", "in.png", "--cmd", "layer.new.layer"]).args(flags).output().unwrap();
        (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    let locked = dir.join("locked.png");
    std::fs::write(&locked, b"kept").unwrap();
    let mut permissions = std::fs::metadata(&locked).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&locked, permissions.clone()).unwrap();
    let refused =
        [(["--out", "new.png", "--out", "locked.png"], "--out"), (["--out", "new.png", "--preview", "locked.png"], "--preview")].map(|(flags, option)| {
            let (code, err) = run(&flags);
            (code, err.contains(&format!("error: {option} locked.png: ")) && err.contains("read-only"), dir.join("new.png").exists(), err)
        });
    let kept = std::fs::read(&locked).unwrap();
    // Writable again, so that the folder can be removed (Windows refuses to delete the file otherwise).
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&locked, permissions).unwrap();
    for (code, named, written, err) in refused {
        assert_eq!(code, Some(1), "{err}");
        assert!(named, "{err}");
        assert!(!written, "an output was written before the read-only file was refused: {err}");
    }
    assert_eq!(kept, b"kept");

    // The second output's folder is a file, so its write fails. Where such a path cannot be looked up (Linux and
    // macOS), it is still not taken for another output's file.
    let (code, err) = run(&["--out", "new.png", "--out", "in.png/sub.png", "--out", "last.png"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("error: --out in.png/sub.png: "), "{err}");
    assert!(dir.join("new.png").is_file() && !dir.join("last.png").exists(), "{err}");
    // The output that is there has its own warning (the layers were flattened) and is said to be written.
    assert_eq!(err.matches("warning: --out new.png: ").count(), 2, "{err}");
    assert!(err.contains("warning: --out new.png: written before the error"), "{err}");
    assert!(!err.contains("--out last.png"), "{err}");
}

/// The preview is a PNG of the result. A result with no side above 1,200 px keeps its size, and the preview of
/// this one (8-bit, no colour profile) then has the pixels of the PNG output; a larger one is reduced so that its
/// longest side is 1,200 px. It needs no `--out`.
#[test]
fn the_preview_is_the_result_with_its_longest_side_limited() {
    let dir = folder();
    let dir = dir.path();
    let picture = |name: &str| decode(&std::fs::read(dir.join(name)).unwrap()).unwrap();
    ok(bin().current_dir(dir).args(["run", "in.png", "--cmd", "image.adjustments.invert", "--out", "full.png", "--preview", "look.png"]));
    let (look, full) = (picture("look.png"), picture("full.png"));
    assert_eq!(look.dimensions(), (48, 32));
    assert!(look.to_rgba8() == full.to_rgba8(), "the preview is not the picture the output holds");
    assert!(full.to_rgba8() != picture("in.png").to_rgba8(), "the command left the picture as it was");

    let new = r#"{"width":3000,"height":1000,"background":"white"}"#;
    ok(bin().current_dir(dir).args(["run", "--new", new, "--cmd", "image.adjustments.invert", "--preview", "wide.png"]));
    let wide = picture("wide.png");
    assert_eq!(wide.dimensions(), (1200, 400));
    // The white document was inverted before the preview was drawn.
    assert_eq!(wide.to_rgba8()[..4], [0, 0, 0, 255]);
}

/// `run` hands its paths to the automation layer, which takes UTF-8: a preview named otherwise is refused before
/// the run starts, not after its outputs are written.
#[cfg(any(unix, windows))]
#[test]
fn a_preview_name_that_is_not_unicode_is_refused_before_anything_is_written() {
    let dir = folder();
    // `caf?.png`, the `?` a byte (Unix) or a code unit (Windows) that is not text.
    #[cfg(unix)]
    let look = {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(b"caf\xe9.png".to_vec())
    };
    #[cfg(windows)]
    let look = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0x63, 0x61, 0x66, 0xD800, 0x2E, 0x70, 0x6E, 0x67])
    };
    let o = bin().current_dir(dir.path()).args(["run", "in.png", "--out", "new.png", "--preview"]).arg(look).output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains("--preview must be valid UTF-8"), "{err}");
    assert!(!dir.path().join("new.png").exists(), "the output was written: {err}");
}

/// An output that is a link to a file that is not there yet is the file the link leads to, which its write creates:
/// as another output of the run it is refused, and beside a different output both files are written.
#[cfg(unix)]
#[test]
fn an_output_that_is_a_link_to_a_file_not_there_yet_is_that_file() {
    let dir = folder();
    let dir = dir.path();
    std::os::unix::fs::symlink("new.png", dir.join("same.png")).unwrap();
    let o = bin().current_dir(dir).args(["run", "in.png", "--out", "new.png", "--preview", "same.png"]).output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains("same.png is named as an output more than once"), "{err}");
    assert!(!dir.join("new.png").exists(), "the output was written: {err}");

    std::os::unix::fs::symlink("other.png", dir.join("link.png")).unwrap();
    ok(bin().current_dir(dir).args(["run", "in.png", "--out", "new.png", "--out", "link.png"]));
    assert!(dir.join("new.png").is_file() && dir.join("other.png").is_file());
    assert!(dir.join("link.png").is_symlink(), "the link was replaced by a file");
}
