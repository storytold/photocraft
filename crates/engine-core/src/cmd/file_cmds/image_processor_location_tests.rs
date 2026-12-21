//! #13895: Image Processor destination routing for folder inputs.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

const COMMAND: &str = "file.scripts.imageProcessor";
const PIXELS: &[u8] = b"P6\n2 1\n255\n\xff\0\0\0\xff\0";

fn source(root: &Path, name: &str) -> io::Result<PathBuf> {
    let file = root.join(name);
    let parent = file.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "fixture path has no parent"))?;
    fs::create_dir_all(parent)?;
    fs::write(&file, PIXELS)?;
    Ok(file)
}

fn run(p: Value) -> Result<Vec<PathBuf>, Box<dyn std::error::Error>> {
    let result = crate::session().execute(COMMAND, p)?;
    assert_eq!(result["errors"], json!([]), "{result}");
    let files: Vec<PathBuf> = serde_json::from_value(result["files"].clone())?;
    assert!(files.iter().all(|path| path.is_file()), "{result}");
    Ok(files)
}

#[test]
fn same_location_routes_each_source_into_its_own_format_folders_without_an_output_argument() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir().unwrap();
    let a = source(root.path(), "a.ppm")?;
    let b = source(root.path(), "sub/b.ppm")?;
    let params = json!({"input":root.path(),"includeSubfolders":true,"saveInSameLocation":true,"keepFolderStructure":true,"jpeg":{},"psd":{}});
    let files = run(params.clone())?;
    assert_eq!(files, ["JPEG/a.jpg", "sub/JPEG/b.jpg", "PSD/a.psd", "sub/PSD/b.psd"].map(|name| root.path().join(name)));
    let next = run(params)?;
    assert_eq!(next, ["JPEG/a_1.jpg", "sub/JPEG/b_1.jpg", "PSD/a_1.psd", "sub/PSD/b_1.psd"].map(|name| root.path().join(name)));
    for file in [a, b] {
        assert_eq!(fs::read(file).unwrap(), PIXELS);
    }
    Ok(())
}

#[test]
fn flat_destination_groups_by_format_and_keeps_duplicate_basenames_separate() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("src");
    source(&input, "tile.ppm")?;
    source(&input, "sub/tile.ppm")?;
    let output = root.path().join("out");
    fs::create_dir(&output)?;
    let files = run(json!({
        "input":input,"includeSubfolders":true,"output":output,"saveInSameLocation":false,"jpeg":{},"psd":{},"tiff":{}
    }))?;
    assert_eq!(files, ["JPEG/tile.jpg", "JPEG/tile_1.jpg", "PSD/tile.psd", "PSD/tile_1.psd", "TIFF/tile.tif", "TIFF/tile_1.tif"].map(|name| output.join(name)));
    Ok(())
}

#[test]
fn keep_structure_routes_by_source_subfolder_without_format_folders() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("src");
    let output = root.path().join("out");
    source(&input, "a.ppm")?;
    source(&input, "sub/deeper/b.ppm")?;
    fs::create_dir(&output)?;
    let files = run(json!({"input":input,"includeSubfolders":true,"output":output,"keepFolderStructure":true,"format":"tiff"}))?;
    assert_eq!(files, ["a.tif", "sub/deeper/b.tif"].map(|name| output.join(name)));
    assert!(!output.join("TIFF").exists());
    Ok(())
}

#[test]
fn existing_callers_keep_their_paths_for_folder_sources_and_open_documents() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("src");
    let output = root.path().join("legacy");
    source(&input, "sub/a.ppm")?;
    assert_eq!(run(json!({"input":input,"includeSubfolders":true,"output":output,"format":"png"}))?, [output.join("sub/a.png")]);
    let mut session = crate::session();
    session.execute("file.new", json!({"name":"Open Image","width":2,"height":1})).unwrap();
    let saved = session.execute(COMMAND, json!({"source":"current","output":output,"saveInSameLocation":true,"format":"png"})).unwrap();
    assert_eq!(serde_json::from_value::<Vec<PathBuf>>(saved["files"].clone()).unwrap(), [output.join("Open Image.png")]);
    Ok(())
}

#[test]
fn explicit_destination_must_exist_before_processing() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let input = source(root.path(), "tile.ppm")?;
    let output = root.path().join("missing");
    let mut session = crate::session();

    let result = session.execute(COMMAND, json!({"input":[input],"output":output,"saveInSameLocation":false,"jpeg":{}}));
    assert!(matches!(result, Err(ref error) if error.to_string().contains("Please specify a destination folder.")), "{result:?}");
    assert!(!output.exists());

    let input = root.path().join("missing-source");
    for mut params in [json!({"keepFolderStructure":true}), json!({"saveInSameLocation":false,"output":""})] {
        params["input"] = json!(input);
        params["jpeg"] = json!(false);
        let error = session.execute(COMMAND, params.clone()).unwrap_err();
        assert!(error.to_string().contains("You must save to at least one file type."), "{error}");
        params["jpeg"] = json!({});
        let error = session.execute(COMMAND, params).unwrap_err();
        assert!(error.to_string().contains("Please specify a destination folder."), "{error}");
    }
    let result = session.execute(COMMAND, json!({"input":input,"output":output,"keepFolderStructure":true,"format":"jpg"}));
    assert!(matches!(result, Err(ref error) if error.to_string().contains("Please specify a destination folder.")), "{result:?}");

    let result = session.execute(COMMAND, json!({"input":input,"output":output,"keepFolderStructure":true,"jpeg":false}));
    assert!(matches!(result, Err(ref error) if error.to_string().contains("You must save to at least one file type.")), "{result:?}");
    assert!(!output.exists());
    Ok(())
}

#[test]
fn changed_route_after_preflight_preserves_the_previous_format_report() -> Result<(), Box<dyn std::error::Error>> {
    use super::{ImageProcessorOutput, ProcessorInputs, image_processor_folder_inputs, processor_format, run_preflighted_formats};

    let root = tempfile::tempdir()?;
    let input = source(root.path(), "tile.ppm")?;
    let output = ImageProcessorOutput::Folder { path: root.path().to_str().unwrap(), keep_structure: false };
    let inputs = ProcessorInputs::Folder(image_processor_folder_inputs(&json!({"input":[input]}), output)?);
    let session = crate::session();
    let formats = [processor_format(&session, "jpeg", "jpg", &json!({}))?.unwrap(), processor_format(&session, "psd", "psd", &json!({}))?.unwrap()];
    let formats = formats.into_iter().inspect(|format| {
        if format.extension == "psd" {
            fs::write(root.path().join("PSD"), b"occupied").unwrap();
        }
    });
    let result = run_preflighted_formats(&session, &inputs, output, formats, None)?;
    assert_eq!(serde_json::from_value::<Vec<PathBuf>>(result["files"].clone())?, [root.path().join("JPEG/tile.jpg")]);
    assert_eq!(result["errors"][0]["format"], "psd");
    Ok(())
}

#[test]
fn malformed_location_flags_are_rejected_before_creating_any_output() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir().unwrap();
    let input = source(root.path(), "tile.ppm")?;
    let output = root.path().join("out");
    let legacy = root.path().join("legacy");
    crate::session().execute(COMMAND, json!({"input":[input],"output":legacy,"saveInSameLocation":null,"keepFolderStructure":null}))?;
    assert!(legacy.join("tile.jpg").is_file());
    for flag in ["saveInSameLocation", "keepFolderStructure"] {
        let mut p = json!({"input":[input],"output":output,"format":"jpg"});
        p[flag] = json!("true");
        let error = crate::session().execute(COMMAND, p).unwrap_err();
        assert!(error.to_string().contains(&format!("{flag} must be true or false")), "{error}");
    }
    assert!(!output.exists());
    Ok(())
}

#[test]
fn keeping_folders_never_replaces_a_source_in_the_selected_output_folder() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir().unwrap();
    let input = source(root.path(), "tile.ppm")?;
    let output = root.path().join("out");
    let first = run(json!({"input":[input],"output":output,"format":"psd"}))?;
    let original = &first[0];
    let before = fs::read(original).unwrap();
    let files = run(json!({"input":[original],"output":output,"keepFolderStructure":true,"format":"psd"}))?;
    assert_eq!(files, [output.join("tile_1.psd")]);
    assert_eq!(fs::read(original).unwrap(), before);
    Ok(())
}

#[cfg(unix)]
#[test]
fn explicit_routes_do_not_follow_subdirectories_outside_the_selected_roots() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("src");
    let outside = root.path().join("outside");
    let output = root.path().join("out");
    source(&input, "a.ppm")?;
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&output).unwrap();
    std::os::unix::fs::symlink(&outside, output.join("JPEG")).unwrap();
    let p = json!({"input":input,"output":output,"saveInSameLocation":false,"format":"jpg"});
    assert!(crate::session().execute(COMMAND, p).unwrap_err().to_string().contains("directory inside the selected folder"));
    source(&outside, "b.ppm")?;
    std::os::unix::fs::symlink(&outside, input.join("other")).unwrap();
    let p = json!({"input":input,"includeSubfolders":true,"saveInSameLocation":true,"format":"jpg"});
    assert!(crate::session().execute(COMMAND, p).unwrap_err().to_string().contains("directory inside the selected folder"));
    assert!(!outside.join("JPEG").exists());
    Ok(())
}

#[test]
fn invalid_later_destination_does_not_write_an_earlier_format() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let input = root.path().join("src");
    source(&input, "tile.ppm")?;
    let output = root.path().join("out");
    fs::create_dir(&output)?;
    fs::write(output.join("PSD"), b"existing file")?;

    let result = crate::session().execute(COMMAND, json!({"input":input,"output":output,"saveInSameLocation":false,"jpeg":{},"psd":{}}));
    assert!(matches!(result, Err(ref error) if error.to_string().contains("not a directory")), "{result:?}");
    assert!(!output.join("JPEG/tile.jpg").exists(), "all destinations must be checked before writing");
    assert_eq!(fs::read(output.join("PSD"))?, b"existing file");
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn same_location_does_not_reprocess_generated_images_through_folder_links() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    // A reserved name above the chosen source root must not suppress its inputs.
    let root = fixture.path().join("PSD").join("source");
    source(&root, "a.ppm")?;
    source(&root, "ALPHA/b.ppm")?;
    let params = json!({"input":root,"includeSubfolders":true,"saveInSameLocation":true,"jpeg":{}});
    assert_eq!(run(params.clone())?, ["JPEG/a.jpg", "ALPHA/JPEG/b.jpg"].map(|name| root.join(name)));
    source(&root, "JPEG/archive/previous.ppm")?;

    let make_link = |name: &str, target: &str| -> io::Result<()> {
        let link = root.join(name);
        let target = root.join(target);
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link)?;
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&target, &link).is_err() {
            let result = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command",
                    "$ErrorActionPreference = 'Stop'; New-Item -ItemType Junction -Path $env:PHOTOCRAFT_TEST_LINK -Value $env:PHOTOCRAFT_TEST_TARGET | Out-Null"])
                .env("PHOTOCRAFT_TEST_LINK", &link)
                .env("PHOTOCRAFT_TEST_TARGET", &target)
                .output()?;
            if !result.status.success() {
                return Err(io::Error::other(String::from_utf8_lossy(&result.stderr)));
            }
        }
        Ok(())
    };
    make_link("copies", "JPEG")?;
    make_link("archive", "JPEG/archive")?;
    // A reserved alias must not make its ordinary target disappear from the walk.
    make_link("TIFF", "ALPHA")?;
    assert_eq!(run(params)?, ["JPEG/a_1.jpg", "ALPHA/JPEG/b_1.jpg"].map(|name| root.join(name)));
    Ok(())
}
