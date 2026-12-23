//! Create Droplet on Linux writes a `.desktop` entry beside the `.pcdroplet` that file managers take
//! drops on and that starts `photocraft-cli droplet` on the dropped paths (#25039). A shell script
//! there never received the dropped files.
#![cfg(all(unix, not(target_os = "macos")))]

use super::*;
use std::os::unix::fs::PermissionsExt;

fn tmp(name: &str) -> (tempfile::TempDir, String) {
    let root = tempfile::tempdir().expect("a fixture folder");
    let d = root.path().join(name);
    std::fs::create_dir_all(&d).expect("the fixture folder");
    (root, d.to_string_lossy().into_owned())
}

/// A photocraft-cli stand-in that writes the arguments it receives to `$STUB_OUT`, each ended by a
/// NUL byte (renamed into place, so a reader never sees half of it).
fn cli_stub(dir: &str) -> String {
    let stub = format!("{dir}/cli stub");
    std::fs::write(&stub, "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done > \"$STUB_OUT.part\"\nmv \"$STUB_OUT.part\" \"$STUB_OUT\"\n").unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700)).unwrap();
    stub
}

#[test]
fn create_droplet_writes_a_desktop_launcher_beside_the_droplet() {
    let (_tmp, dir) = tmp("default");
    let r = crate::session()
        .execute(
            "file.automate.createDroplet",
            json!({"path": format!("{dir}/Rotate"), "steps": [["image.imageRotation.90cw", {}]], "output": format!("{dir}/out")}),
        )
        .unwrap();
    let shim = r["shim"].as_str().unwrap_or_else(|| panic!("the default writes a launcher: {r}"));
    assert!(shim.ends_with("/Rotate.desktop"), "{shim}");
    let text = std::fs::read_to_string(shim).unwrap();
    assert!(text.lines().any(|line| line == "[Desktop Entry]") && text.lines().any(|line| line == "Type=Application"), "{text}");
    assert!(std::fs::metadata(shim).unwrap().permissions().mode() & 0o100 != 0, "executable, so a file manager starts it");
}

#[test]
fn the_desktop_launcher_hands_every_dropped_path_to_the_cli_unchanged() {
    let (_tmp, dir) = tmp("dropped-paths");
    // Every character the Exec key quotes or escapes, a line break and a command substitution, in
    // the droplet's folder and name and in the dropped paths.
    let nasty = format!("{dir}/It's $HOME \"100%\" `x` $(touch injected) \\\nline\ttab");
    std::fs::create_dir_all(&nasty).unwrap();
    let r = crate::session()
        .execute("file.automate.createDroplet", json!({"path": format!("{nasty}/Drop %F $1"), "steps": [["image.imageRotation.90cw", {}]], "shim": false}))
        .unwrap();
    let droplet = std::fs::canonicalize(r["path"].as_str().unwrap()).unwrap().to_string_lossy().into_owned();
    let launcher = write_desktop_launcher(&droplet, &UnixCli { argv: vec![cli_stub(&dir)], forward_files: false }).unwrap();
    assert!(launcher.ends_with("/Drop %F $1.desktop"), "the launcher sits next to the droplet and names it: {launcher}");
    assert!(is_a_launcher(&launcher), "a run knows it as the launcher and keeps its error log off it");
    let text = std::fs::read_to_string(&launcher).unwrap();
    let exec = text.lines().find_map(|line| line.strip_prefix("Exec=")).unwrap_or_else(|| panic!("{text}"));
    assert!(exec.ends_with(" %F"), "the dropped files take the place of %F: {exec}");

    // Start it the way a file manager does with files dropped on it.
    let inputs = [format!("{dir}/a & b.png"), format!("{nasty}/c \"d\" $e %f `g`.png"), format!("{dir}/some folder")];
    std::fs::write(&inputs[0], "x").unwrap();
    std::fs::write(&inputs[1], "x").unwrap();
    std::fs::create_dir_all(&inputs[2]).unwrap();
    let out = format!("{dir}/captured.txt");
    let Ok(run) = std::process::Command::new("gio").arg("launch").arg(&launcher).args(&inputs).current_dir(&dir).env("STUB_OUT", &out).output() else {
        eprintln!("gio is not installed: the start through the desktop entry was not run");
        return;
    };
    assert!(run.status.success(), "gio launch: {}", String::from_utf8_lossy(&run.stderr));
    // gio starts the program and returns; the poll waits for the stub to finish.
    for _ in 0..100 {
        if std::path::Path::new(&out).exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let got = std::fs::read_to_string(&out).unwrap_or_else(|_| panic!("the CLI did not run: {}", String::from_utf8_lossy(&run.stderr)));
    let mut wanted = vec!["droplet".to_string(), droplet];
    wanted.extend(inputs);
    assert_eq!(
        got.split_terminator('\0').map(str::to_string).collect::<Vec<_>>(),
        wanted,
        "the droplet and every dropped file and folder reach the CLI as they are"
    );
    assert!(!std::path::Path::new(&format!("{dir}/injected")).exists(), "no part of a path ran as a command");
}

#[test]
fn the_cli_is_looked_up_where_the_linux_builds_put_it() {
    // Order: PHOTOCRAFT_CLI, the Flatpak's own CLI, the running AppImage's, beside the running
    // program, PATH. Only executable files count.
    let (_tmp, dir) = tmp("cli-lookup");
    let put = |sub: &str, name: &str, mode: u32| {
        let folder = format!("{dir}/{sub}");
        std::fs::create_dir_all(&folder).unwrap();
        let file = format!("{folder}/{name}");
        std::fs::write(&file, "").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        file
    };
    let named = put("named", "photocraft-cli", 0o755);
    let image = put("img", "PhotoCraft.AppImage", 0o755);
    let beside = put("app", "photocraft-cli", 0o755);
    put("plain", "photocraft-cli", 0o644);
    let on_path = put("bin", "photocraft-cli", 0o755);
    let app = std::path::PathBuf::from(format!("{dir}/app"));
    let found = |env: &[(&str, String)]| {
        let var = |key: &str| env.iter().find(|(k, _)| *k == key).map(|(_, v)| std::ffi::OsString::from(v));
        unix_cli(&var, Some(app.as_path())).map(|cli| (cli.argv, cli.forward_files))
    };
    let env = [("PHOTOCRAFT_CLI", named.clone()), ("APPIMAGE", image.clone()), ("PATH", format!("{dir}/nowhere:{dir}/plain:{dir}/bin"))];
    assert_eq!(found(&env), Some((vec![named.clone()], false)));
    let flatpak = [("FLATPAK_ID", "ai.storyteller.photocraft".to_string()), ("APPIMAGE", image.clone())];
    let (argv, forward) = found(&flatpak).unwrap();
    assert!(forward && argv.first().is_some_and(|p| p == "flatpak") && argv.last().is_some_and(|id| id == "ai.storyteller.photocraft"), "{argv:?}");
    std::fs::remove_file(&named).unwrap();
    assert_eq!(found(&env), Some((vec![image.clone(), "--cli".to_string()], false)), "without the named CLI the AppImage starts its own");
    std::fs::remove_file(&image).unwrap();
    assert_eq!(found(&env), Some((vec![beside.clone()], false)), "then the CLI beside the program");
    std::fs::remove_file(&beside).unwrap();
    assert_eq!(found(&env), Some((vec![on_path.clone()], false)), "then PATH, past a file that cannot run");
    // A relative PATH entry is kept as the absolute path it names here: the file manager starts the
    // entry from a folder of its own.
    let cwd = std::env::current_dir().unwrap();
    let relative = format!("{}{}", "../".repeat(cwd.components().count()), dir.trim_start_matches('/'));
    let (argv, _) = found(&[("PATH", format!("{relative}/bin"))]).unwrap();
    assert!(argv[0].starts_with('/') && std::fs::canonicalize(&argv[0]).unwrap() == std::fs::canonicalize(&on_path).unwrap(), "{argv:?}");
    std::fs::remove_file(&on_path).unwrap();
    assert_eq!(found(&env), None, "no CLI anywhere");
}

/// A droplet made before #25039 has the `.command` script beside it; a log aimed at that script
/// still leaves it as it was (#25039 review).
#[test]
fn an_error_log_naming_the_older_command_launcher_never_replaces_it() {
    let (_tmp, dir) = tmp("legacy-launcher");
    let input = format!("{dir}/a.png");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 3})).unwrap();
    crate::file_cmds::save_doc(&s.active().unwrap().doc, &input, None).unwrap();
    let legacy = format!("{dir}/Fails.command");
    let dp = crate::session()
        .execute(
            "file.automate.createDroplet",
            json!({"path": format!("{dir}/Fails"), "steps": [["layer.delete", {"layer": 999}]], "output": format!("{dir}/out"), "errors": "log", "errorLog": &legacy, "shim": true}),
        )
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .to_string();
    let script = format!("#!/bin/sh\n{SHIM_MARKER}\nexec photocraft-cli droplet '{dp}' \"$@\"\n");
    std::fs::write(&legacy, &script).unwrap();
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": dp, "input": [input]})).unwrap();
    assert_eq!(std::fs::read_to_string(&legacy).unwrap(), script, "{legacy} still holds the launcher, not the log");
    assert!(r["errorLogError"].as_str().is_some_and(|e| e.contains("must not replace")), "{r}");
}
