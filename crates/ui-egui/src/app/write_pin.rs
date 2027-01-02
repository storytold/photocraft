//! The folder an automation save or open recorded a document's file in, pinned (#26102).
//!
//! An automation save records where it wrote below the write root, spelled as the root was configured while that
//! spelling still names the held folder (`AuthorizedWorkspace::write_location`, #21863). Such a spelling goes through
//! the root's link (a symlink or junction). Once that link points at another folder, the recorded path names a file
//! there, not the one the grant wrote. So the folder is pinned when the file is recorded: the folder that holds the
//! file, with links resolved (and its device and inode on Unix). A later save without a path, the mockup export's
//! guard and the detaching of other tabs check it again. While the path still leads to the pinned folder nothing
//! changes. Once it leads elsewhere, a save without a path is refused with what to do instead, and the guard and the
//! detaching compare the file where it was pinned.

use std::path::{Path, PathBuf};

/// The folder of a recorded file, as it was when the file was recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WritePin {
    /// The document's file, as recorded.
    file: String,
    /// The folder holding it, resolved when it was recorded.
    folder: Folder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Folder {
    path: PathBuf,
    /// Device and inode on Unix: a folder put in place of the pinned one under the same path is another folder.
    #[cfg(unix)]
    id: (u64, u64),
}

impl Folder {
    /// The folder that holds `file` now, links resolved.
    pub(crate) fn holding(file: &str) -> Option<Folder> {
        Folder::at(Path::new(file).parent().filter(|p| !p.as_os_str().is_empty())?)
    }

    /// The folder `dir` names now, links resolved.
    #[cfg(not(target_arch = "wasm32"))]
    fn at(dir: &Path) -> Option<Folder> {
        let path = std::fs::canonicalize(dir).ok()?;
        #[cfg(unix)]
        let id = {
            use std::os::unix::fs::MetadataExt;
            let meta = std::fs::metadata(&path).ok()?;
            (meta.dev(), meta.ino())
        };
        Some(Folder {
            path,
            #[cfg(unix)]
            id,
        })
    }

    /// No file system on the web: nothing is pinned.
    #[cfg(target_arch = "wasm32")]
    fn at(_dir: &Path) -> Option<Folder> {
        None
    }
}

impl WritePin {
    /// Pins the folder that holds `file` now; `None` when there is none to pin (no such folder, or on the web).
    pub(crate) fn new(file: &str) -> Option<Self> {
        Some(Self { file: file.to_owned(), folder: Folder::holding(file)? })
    }

    /// The recorded file this pin is for.
    pub(crate) fn file(&self) -> &str {
        &self.file
    }

    /// Whether the recorded path no longer leads to the pinned folder: a link on the way was pointed elsewhere, or
    /// the folder was moved, replaced or removed.
    pub(crate) fn moved(&self) -> bool {
        Folder::holding(&self.file).is_none_or(|now| now != self.folder)
    }

    /// Whether `folder` is the pinned one.
    pub(crate) fn is_in(&self, folder: &Folder) -> bool {
        self.folder == *folder
    }

    /// The file where it was pinned: its name in the pinned folder, while that folder is still where it was. `None`
    /// when the pinned folder was moved or replaced too (its old path may name another folder now), or when the path
    /// isn't lossless text.
    pub(crate) fn pinned_file(&self) -> Option<String> {
        if Folder::at(&self.folder.path).is_none_or(|now| now != self.folder) {
            return None;
        }
        let name = Path::new(&self.file).file_name()?;
        self.folder.path.join(name).to_str().map(str::to_owned)
    }
}

/// Why a save without a path refuses a file whose pinned folder moved. The way out differs: a request can pass `path`,
/// a person in the window chooses Save As.
pub(crate) fn moved_message(file: &str, by_automation: bool) -> String {
    let template = if by_automation {
        tl!(
            "`{file}` was recorded by an automation save or open, and the folder on its path now leads somewhere else (a link to it was changed or the folder was moved), so saving there would not write the file the document came from; choose where to save with Save As, or pass `path`"
        )
    } else {
        tl!(
            "`{file}` was recorded by an automation save or open, and the folder on its path now leads somewhere else (a link to it was changed or the folder was moved), so saving there would not write the file the document came from; choose where to save with Save As"
        )
    };
    crate::i18n::fmt(template, &[("file", file)])
}
