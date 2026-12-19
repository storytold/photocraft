//! Create Droplet on Windows writes a `.lnk` shortcut beside the `.pcdroplet` that File Explorer
//! accepts drops on and that starts `photocraft-cli droplet` on the dropped paths (#13718).
//! Neighbours pinned here: the Unix `.command` shim stays byte-identical, `shim: false` writes
//! nothing, and a launcher that cannot be written is reported while the droplet stays saved.

use super::*;

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("photocraft-droplet-win-shim-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

/// Creates the droplet at `path` with one rotation step.
fn create(dir: &str, path: String, shim: Option<bool>) -> Result<Value> {
    let mut p = json!({"path": path, "steps": [["image.imageRotation.90cw", {}]], "format": "png", "output": format!("{dir}/out")});
    if let Some(shim) = shim {
        p["shim"] = json!(shim);
    }
    crate::session().execute("file.automate.createDroplet", p)
}

#[cfg(windows)]
/// A photocraft-cli stand-in, compiled with the toolchain running this test, that writes the
/// arguments it receives to `%STUB_OUT%`, one per line.
fn cli_stub(dir: &str) -> String {
    let stub_rs = format!(r"{dir}\cli stub.rs");
    let stub_exe = format!(r"{dir}\cli stub.exe");
    std::fs::write(
        &stub_rs,
        "fn main() {\n    let a: Vec<String> = std::env::args().collect();\n    std::fs::write(std::env::var(\"STUB_OUT\").unwrap(), a[1..].join(\"\\n\")).unwrap();\n}\n",
    )
    .unwrap();
    // The `CARGO` of the run, not the compile-time one: the archive may be built on Linux, where
    // that path does not exist here. Without a toolchain beside it, rustc comes from PATH.
    let rustc = std::env::var_os("CARGO")
        .map(|cargo| std::path::Path::new(&cargo).with_file_name("rustc.exe"))
        .filter(|rustc| rustc.is_file())
        .unwrap_or_else(|| "rustc".into());
    let build = std::process::Command::new(rustc)
        .args(["--edition", "2021", "--crate-name", "cli_stub", "-O"])
        .arg(&stub_rs)
        .arg("-o")
        .arg(&stub_exe)
        .output()
        .unwrap();
    assert!(build.status.success(), "stub build: {}", String::from_utf8_lossy(&build.stderr));
    stub_exe
}

#[cfg(windows)]
/// Opens the shortcut through the shell with `dropped` after its own arguments, quoted the way
/// Explorer quotes a drop (only a path holding a space), and answers what the stub CLI recorded.
/// The shell resolves the link and starts its target directly, as for a drop on it; no cmd.exe
/// parses the line.
fn open_with(link: &str, dropped: &[String], dir: &str) -> Vec<String> {
    let out = format!(r"{dir}\captured.txt");
    let _ = std::fs::remove_file(&out);
    let line: Vec<String> = dropped.iter().map(|p| if p.contains(' ') { format!("\"{p}\"") } else { p.clone() }).collect();
    let run = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "Start-Process -FilePath $env:PC_LINK -ArgumentList $env:PC_DROPPED -Wait"])
        .env("PC_LINK", link)
        .env("PC_DROPPED", line.join(" "))
        .env("STUB_OUT", &out)
        .output()
        .unwrap();
    // `-Wait` waits for the program the link started; the poll only covers a shell that hands the
    // start on to another process.
    for _ in 0..100 {
        if std::path::Path::new(&out).exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let text = std::fs::read_to_string(&out).unwrap_or_else(|_| panic!("the CLI did not run: {}", String::from_utf8_lossy(&run.stderr)));
    text.split('\n').map(str::to_string).collect()
}

#[cfg(windows)]
#[test]
fn windows_shortcut_hands_every_dropped_path_to_the_cli_unchanged() {
    let dir = tmp("dropped-paths");
    let nasty = format!(r"{dir}\Café & 100% ^ (2)");
    let pics = format!(r"{dir}\pics");
    std::fs::create_dir_all(&nasty).unwrap();
    std::fs::create_dir_all(&pics).unwrap();
    let r = create(&nasty, format!(r"{nasty}\Droplet 1 & ^ 2%"), Some(false)).unwrap();
    let droplet = r["path"].as_str().unwrap().to_string();
    let link = write_windows_shortcut(&droplet, std::path::Path::new(&cli_stub(&dir))).unwrap();
    assert_eq!(link, format!("{droplet}.lnk"), "the shortcut sits next to the droplet and names it");

    // `a&calc&b.png` and `x^y%z%.png` hold no space, so Explorer passes them unquoted: a `.cmd`
    // launcher had cmd.exe run `calc` and drop the caret here.
    let inputs = [
        format!(r"{pics}\a&calc&b.png"),
        format!(r"{pics}\x^y%z%.png"),
        format!(r"{pics}\po!p!.png"),
        format!(r"{nasty}\img 100% & café (1)^.png"),
        format!(r"{dir}\some folder & (x)"),
    ];
    for input in &inputs[..4] {
        std::fs::write(input, "x").unwrap();
    }
    std::fs::create_dir_all(&inputs[4]).unwrap();
    let got = open_with(&link, &inputs, &dir);
    let mut wanted = vec!["droplet".to_string(), droplet];
    wanted.extend(inputs);
    assert_eq!(got, wanted, "the droplet and every dropped file and folder reach the CLI as they are");
}

#[cfg(windows)]
#[test]
fn windows_shortcuts_of_droplets_sharing_a_stem_stay_apart() {
    // `a.json` and `a.pcdroplet` in one folder: each droplet keeps its own shortcut, and each
    // shortcut runs its own droplet (a stem-named launcher was overwritten by the second).
    let dir = tmp("shared-stem");
    let stub = cli_stub(&dir);
    let json_droplet = create(&dir, format!(r"{dir}\a.json"), Some(false)).unwrap()["path"].as_str().unwrap().to_string();
    let droplet = create(&dir, format!(r"{dir}\a"), Some(false)).unwrap()["path"].as_str().unwrap().to_string();
    let json_link = write_windows_shortcut(&json_droplet, std::path::Path::new(&stub)).unwrap();
    let link = write_windows_shortcut(&droplet, std::path::Path::new(&stub)).unwrap();
    assert_ne!(json_link, link);
    let input = vec![format!(r"{dir}\in.png")];
    assert_eq!(open_with(&json_link, &input, &dir)[1], json_droplet);
    assert_eq!(open_with(&link, &input, &dir)[1], droplet);
}

#[cfg(windows)]
#[test]
fn windows_cli_is_looked_up_like_an_install_lays_it_out() {
    // Order: PHOTOCRAFT_CLI, beside the running program, per-user install, per-machine install,
    // per-machine x86 install (the 64-bit MSI's default), PATH. The installer does not add its
    // folder to PATH, so a PATH-only lookup misses a default install.
    let dir = tmp("cli-lookup");
    let put = |sub: &str| {
        let folder = format!(r"{dir}\{sub}");
        std::fs::create_dir_all(&folder).unwrap();
        let exe = format!(r"{folder}\photocraft-cli.exe");
        std::fs::write(&exe, "").unwrap();
        std::path::PathBuf::from(exe)
    };
    let named = put("named");
    let beside = put("app");
    let user = put(r"local\Programs\ArtCraft\PhotoCraft");
    let machine = put(r"pf\ArtCraft\PhotoCraft");
    let x86 = put(r"pf86\ArtCraft\PhotoCraft");
    let on_path = put("bin");
    let mut env: Vec<(&str, String)> = vec![
        ("PHOTOCRAFT_CLI", named.to_string_lossy().into_owned()),
        ("LOCALAPPDATA", format!(r"{dir}\local")),
        ("ProgramFiles", format!(r"{dir}\pf")),
        ("ProgramFiles(x86)", format!(r"{dir}\pf86")),
        ("PATH", format!(r"{dir}\nowhere;{dir}\bin")),
    ];
    let app = std::path::PathBuf::from(format!(r"{dir}\app"));
    let found = |env: &[(&str, String)], beside: bool| {
        let var = |key: &str| env.iter().find(|(k, _)| *k == key).map(|(_, v)| std::ffi::OsString::from(v));
        windows_cli(&var, beside.then_some(app.as_path()))
    };
    for (gone, next) in [(&named, &beside), (&beside, &user), (&user, &machine), (&machine, &x86), (&x86, &on_path)] {
        assert_eq!(found(&env[..], true).as_ref(), Some(gone), "the earlier candidates are gone");
        std::fs::remove_file(gone).unwrap();
        assert_eq!(found(&env[..], true).as_ref(), Some(next), "without {gone:?} the next candidate is used");
    }
    std::fs::remove_file(&on_path).unwrap();
    assert_eq!(found(&env[..], true), None, "no CLI anywhere: no target for a shortcut");
    // A variable that is unset or empty is skipped, not read as the current folder.
    env.retain(|(k, _)| *k == "PATH");
    let on_path = put("bin");
    assert_eq!(found(&env[..], false), Some(on_path));
}

#[cfg(target_os = "macos")]
#[test]
fn the_unix_command_shim_is_unchanged() {
    // Guard test, passes before and after: the Windows branch must not touch it.
    let dir = tmp("unix-unchanged");
    let r = create(&dir, format!("{dir}/Rotate"), Some(true)).unwrap();
    let droplet = r["path"].as_str().unwrap().to_string();
    let shim = r["shim"].as_str().unwrap();
    assert!(shim.ends_with("Rotate.command"), "{shim}");
    let text = std::fs::read_to_string(shim).unwrap();
    assert!(text.starts_with("#!/bin/sh\n# PhotoCraft droplet: runs the action on the files given (or dropped).\n"), "{text}");
    assert!(text.contains("if [ -n \"${PHOTOCRAFT_CLI:-}\" ]; then"), "PHOTOCRAFT_CLI keeps priority: {text}");
    assert!(text.contains("elif [ -x /Applications/PhotoCraft.app/Contents/MacOS/photocraft-cli ]; then"), "the bundle lookup stays: {text}");
    let abs = std::fs::canonicalize(&droplet).unwrap().to_string_lossy().into_owned();
    // write_shim escapes an apostrophe in the path by the shell quote-splice rule; the
    // expectation applies the same escape, so a TMPDIR like /tmp/o'connor still matches.
    let quoted_abs = abs.replace('\'', "'\\''");
    assert!(text.contains(&format!("exec \"$cli\" droplet '{quoted_abs}' \"$@\"")), "the canonicalized droplet path stays single-quoted: {text}");
}

#[test]
fn explicit_shim_false_writes_no_launcher() {
    // Guard test, passes before and after: the shim:false neighbour is unchanged.
    let dir = tmp("explicit-false");
    let r = create(&dir, format!("{dir}/Rotate"), Some(false)).unwrap();
    assert!(r["shim"].is_null(), "{r}");
    assert!(r.get("shimWarning").is_none(), "{r}");
    assert!(!std::path::Path::new(&format!("{dir}/Rotate.pcdroplet.lnk")).exists());
    assert!(!std::path::Path::new(&format!("{dir}/Rotate.command")).exists());
    assert!(!std::path::Path::new(&format!("{dir}/Rotate.desktop")).exists());
}

#[test]
fn a_launcher_that_cannot_be_written_is_reported_and_the_droplet_kept() {
    // A folder where the launcher goes makes writing it fail on every platform (on Windows a
    // missing photocraft-cli.exe fails it first, which answers the same way).
    let dir = tmp("launcher-fails");
    #[cfg(windows)]
    let blocker = format!("{dir}/Rotate.pcdroplet.lnk");
    #[cfg(not(windows))]
    let blocker = format!("{dir}/Rotate.{LAUNCHER_SUFFIX}");
    std::fs::create_dir_all(&blocker).unwrap();
    let r = create(&dir, format!("{dir}/Rotate"), None).unwrap();
    assert!(std::path::Path::new(r["path"].as_str().unwrap()).is_file(), "the droplet is saved: {r}");
    assert!(r["shim"].is_null(), "no launcher is named when none was written: {r}");
    assert!(r["shimWarning"].as_str().is_some_and(|w| !w.is_empty()), "the answer says the launcher is missing: {r}");
    // Asked for by name, the launcher is still a failure of the command.
    assert!(create(&dir, format!("{dir}/Rotate"), Some(true)).is_err());
}
