//! `photocraft -`: the image piped on standard input opens as a new document (#9468), as in
//! `cat image.png | photocraft -`, `photocraft - < image.png` or `wl-paste | photocraft -`. Only an
//! explicit `-` reads standard input: a launcher or desktop shortcut can hand the app a pipe that
//! never closes, and reading it unasked would hang the launch. The launch keeps its own process
//! (`single_instance::LaunchContext::stdin`): the bytes can't be handed to the running one as a path.

use photocraft_ui_egui::{PhotocraftApp, i18n};

/// Set by [`hand_on`] on the CPU-compatibility relaunch when this launch's read failed: the new
/// process reports that error rather than read standard input, which the failed read may have
/// left part-read (the tail of an oversized stream could otherwise open as an image).
const READ_ERROR_ENV: &str = "PHOTOCRAFT_PIPED_READ_ERROR";

/// Read the piped image to its end, before the window opens, at most
/// [`PIPE_LIMIT`](photocraft_format::read::PIPE_LIMIT) bytes. A terminal is refused rather than
/// waited on: nothing was piped in. The error is shown once the app is up ([`open`]).
pub(crate) fn read() -> Result<Vec<u8>, String> {
    read_from(std::env::var_os(READ_ERROR_ENV), || {
        use std::io::IsTerminal as _;
        let stdin = std::io::stdin();
        if stdin.is_terminal() {
            return Err("it is a terminal; pipe an image in, as in `photocraft - < image.png`".into());
        }
        photocraft_format::read::read_pipe(&mut stdin.lock(), photocraft_format::read::PIPE_LIMIT).map_err(|e| e.to_string())
    })
}

/// [`read`] with the relaunch's handed-on error and the stdin read given: an error handed on is
/// the result, and standard input is not read.
fn read_from(handed_on: Option<std::ffi::OsString>, read_stdin: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
    match handed_on {
        Some(error) => Err(error.to_string_lossy().into_owned()),
        None => read_stdin(),
    }
}

/// Hand what [`read`] returned on to the CPU-compatibility relaunch, which repeats this launch's
/// arguments, `-` included. The bytes are returned, to be written to the new process's standard
/// input once it is spawned; a failed read goes in [`READ_ERROR_ENV`] instead, with standard input
/// closed. Without `-` (`None`) the relaunch inherits standard input as before.
pub(crate) fn hand_on(relaunch: &mut std::process::Command, piped: Option<Result<Vec<u8>, String>>) -> Option<Vec<u8>> {
    match piped? {
        Ok(bytes) => {
            relaunch.stdin(std::process::Stdio::piped()).env_remove(READ_ERROR_ENV);
            Some(bytes)
        }
        Err(error) => {
            relaunch.stdin(std::process::Stdio::null()).env(READ_ERROR_ENV, error);
            None
        }
    }
}

/// Write the bytes [`hand_on`] returned to the spawned relaunch's standard input, then close it.
/// A failed write means the new process stopped reading (it exited), so nothing will open the
/// image: the error says so, for the startup report, instead of the launch ending as a success.
pub(crate) fn write_handed_on(stdin: Option<impl std::io::Write>, bytes: Option<Vec<u8>>) -> Result<(), String> {
    let (Some(bytes), Some(mut pipe)) = (bytes, stdin) else { return Ok(()) };
    pipe.write_all(&bytes).map_err(|e| format!("CPU compatibility mode did not receive the image piped on standard input: {e}"))
}

/// Open what [`read`] returned as a new document. Its format comes from the bytes; it is named as
/// File › New names one (the first free "Untitled-N") and has no path, so File › Save asks where
/// to save it. A failure is shown as an error: a read as "Couldn't open standard input: …", a
/// decode under the document's name, as a background open reports it.
pub(crate) fn open(app: &mut PhotocraftApp, piped: Result<&[u8], &str>) {
    match piped {
        Err(e) => app.open_failed(i18n::t("standard input"), e),
        Ok(bytes) => {
            // Opens still decoding hold their names too (a template opened from the command line).
            let taken = |n: &str| app.session.documents().iter().any(|d| d.doc.name == n) || app.jobs.opens.iter().any(|o| o.name == n);
            let name = photocraft_engine::file_cmds::untitled_name(i18n::t("Untitled"), taken);
            if let Err(e) = app.open_bytes(&name, bytes) {
                app.open_failed(&name, &e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_engine::Session;
    use photocraft_ui_egui::Services;

    /// The app under test, boxed as `PhotocraftApp::new` returns it.
    fn app() -> Box<PhotocraftApp> {
        let services = Services {
            import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
                photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            ..Default::default()
        };
        PhotocraftApp::new(Session::new(), services)
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgba, vec![90; (w * h * 4) as usize]).unwrap();
        photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
    }

    /// #9468: piped bytes open by their content as an untitled document with no path, so Save
    /// asks where to save; a second one takes the next name.
    #[test]
    fn a_piped_image_opens_untitled_without_a_path() {
        let mut app = app();
        open(&mut app, Ok(&png(7, 4)));
        open(&mut app, Ok(&png(3, 2)));
        let docs = app.session.documents();
        assert_eq!(docs.len(), 2, "{}", app.ui.status);
        assert_eq!((docs[0].doc.name.as_str(), docs[0].doc.size.width, docs[0].doc.size.height), ("Untitled-1", 7, 4));
        assert_eq!(docs[1].doc.name, "Untitled-2");
        assert!(docs.iter().all(|d| d.path.is_none()), "nothing to save back to");
        assert!(!app.ui.status_error, "{}", app.ui.status);
    }

    /// #9978 review: a name an open still decoding holds (a template from the command line opens
    /// as "Untitled-N") isn't given to the piped image too.
    #[test]
    fn a_piped_image_skips_the_name_of_an_open_still_decoding() {
        let mut app = app();
        app.jobs.opens.push(photocraft_ui_egui::jobs_ui::OpenTab {
            job: photocraft_engine::jobs::JobId(1),
            name: "Untitled-1".into(),
            path: None,
            error_source: None,
            slot: None,
            order: None,
        });
        open(&mut app, Ok(&png(5, 5)));
        let names: Vec<&str> = app.session.documents().iter().map(|d| d.doc.name.as_str()).collect();
        assert_eq!(names, ["Untitled-2"], "{}", app.ui.status);
    }

    /// #9468: an empty pipe (or any failed read) and bytes that aren't an image are errors in the
    /// status bar and a notice, with no document and no panic.
    #[test]
    fn empty_or_garbage_input_is_an_error_not_a_document() {
        let mut app = app();
        open(&mut app, Err("nothing was piped in"));
        assert!(app.ui.status_error && app.ui.status.contains("standard input: nothing was piped in"), "{}", app.ui.status);
        for garbage in [&b"plain text, not an image"[..], &[0u8; 64], &png(7, 4)[..24]] {
            app.ui.status.clear();
            app.ui.status_error = false;
            open(&mut app, Ok(garbage));
            assert!(app.ui.status_error && app.ui.status.contains("Untitled-1"), "{}", app.ui.status);
        }
        assert!(app.session.documents().is_empty());
    }

    /// The relaunch's view of [`READ_ERROR_ENV`].
    fn handed_error(relaunch: &std::process::Command) -> Option<Option<String>> {
        relaunch.get_envs().find(|(k, _)| *k == READ_ERROR_ENV).map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    /// #9978 review: a read that failed (more than the limit, say) is handed to the
    /// CPU-compatibility relaunch as that error, so it never reads the rest of the stream; the
    /// bytes of a good read go to its standard input; without `-` nothing changes.
    #[test]
    fn the_relaunch_gets_the_bytes_or_the_failed_read_never_the_rest_of_the_stream() {
        let mut relaunch = std::process::Command::new("photocraft");
        assert_eq!(hand_on(&mut relaunch, Some(Err("more than 4.00 GB was piped in".into()))), None);
        assert_eq!(handed_error(&relaunch), Some(Some("more than 4.00 GB was piped in".into())));

        let mut relaunch = std::process::Command::new("photocraft");
        assert_eq!(hand_on(&mut relaunch, Some(Ok(b"image".to_vec()))).as_deref(), Some(&b"image"[..]));
        assert_eq!(handed_error(&relaunch), Some(None), "an inherited error is cleared");

        let mut relaunch = std::process::Command::new("photocraft");
        assert_eq!(hand_on(&mut relaunch, None), None);
        assert_eq!(handed_error(&relaunch), None);

        // The new process reports the handed-on error without reading standard input.
        let reported = read_from(Some("more than 4.00 GB was piped in".into()), || panic!("standard input was read"));
        assert_eq!(reported, Err("more than 4.00 GB was piped in".to_string()));
        assert_eq!(read_from(None, || Ok(b"image".to_vec())), Ok(b"image".to_vec()));
    }

    /// #9978 review: the bytes reach the relaunch's standard input; a relaunch that stopped
    /// reading is an error to report, not a silent success; without bytes nothing is written.
    #[test]
    fn a_failed_hand_on_write_is_an_error() {
        let mut written = Vec::new();
        assert_eq!(write_handed_on(Some(&mut written), Some(b"image".to_vec())), Ok(()));
        assert_eq!(written, b"image");

        struct Closed;
        impl std::io::Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let error = write_handed_on(Some(Closed), Some(b"image".to_vec())).unwrap_err();
        assert!(error.contains("did not receive the image piped on standard input"), "{error}");

        assert_eq!(write_handed_on(Some(Closed), None), Ok(()), "no `-`: nothing to write");
        assert_eq!(write_handed_on(None::<Closed>, Some(b"image".to_vec())), Ok(()));
    }
}
