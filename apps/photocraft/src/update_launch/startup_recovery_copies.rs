//! Recovery copies from a retained session whose ordinary writer cannot be verified.

use std::path::{Path, PathBuf};

use photocraft_ui_egui::i18n::{fmt, t};

use super::{problem, session_adoption};

pub(crate) fn offer_startup_recovery_copies(root: &Path, error: &str) -> bool {
    if !session_adoption::pending(root).unwrap_or(false) {
        return false;
    }
    eprintln!("PhotoCraft update recovery: {error}");
    let title = t("PhotoCraft update recovery");
    let prompt = fmt(
        t(
            "{error}\n\nPhotoCraft could not safely reopen this editing session. The original files and recovery records remain in place. Choose Yes to save separate document copies from a readable snapshot. Each copy starts with its own history and save location."
        ),
        &[("error", error)],
    );
    if rfd::MessageDialog::new()
        .set_title(title)
        .set_description(prompt)
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
        && let Some(source) = rfd::FileDialog::new().set_title(t("Choose the update recovery folder")).set_directory(root).pick_folder()
        && let Some(destination) = rfd::FileDialog::new().set_title(t("Choose where to save recovery copies")).pick_folder()
    {
        let (text, level) = match export_copies(root, &source, &destination) {
            Ok(folder) => {
                let location = folder.to_string_lossy();
                (
                    fmt(
                        t("PhotoCraft saved separate document copies in {folder}. The original session remains protected."),
                        &[("folder", location.as_ref())],
                    ),
                    rfd::MessageLevel::Info,
                )
            }
            Err(error) => (
                fmt(t("PhotoCraft could not save recovery copies. The original files remain in place.\n\n{error}"), &[("error", &error)]),
                rfd::MessageLevel::Error,
            ),
        };
        let _ = rfd::MessageDialog::new().set_title(title).set_description(text).set_level(level).show();
    }
    true
}

fn export_copies(root: &Path, source: &Path, destination: &Path) -> Result<PathBuf, String> {
    let parent = destination.canonicalize().map_err(problem)?;
    if parent.starts_with(root.canonicalize().map_err(problem)?) {
        return Err(t("Choose a destination outside the protected update folders.").into());
    }
    let bytes = session_adoption::detached_checkpoint(root, source)?;
    let copies = photocraft_ui_egui::session_recovery_document_copies(&bytes)?;
    if copies.is_empty() {
        return Err(t("This snapshot has no open documents to copy.").into());
    }

    // Keep a fresh destination only after every copy was written. A failed save cleans up
    // only this newly created folder, with no writes to the protected source.
    let output = tempfile::Builder::new().prefix("PhotoCraft-recovery-").tempdir_in(parent).map_err(problem)?;
    for (index, doc) in copies.iter().enumerate() {
        let bytes = photocraft_format::save_to_bytes(doc, &photocraft_format::SaveOptions::default()).map_err(|error| error.to_string())?;
        photocraft_format::write_noreplace(&output.path().join(format!("Recovered-{}.pcraft", index + 1)), &bytes).map_err(|error| error.to_string())?;
    }
    Ok(output.keep())
}
