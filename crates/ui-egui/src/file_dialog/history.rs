//! Session-wide folder choice for Paths export. Form fields and app commands use the same host
//! file service, so observe answers here without changing the per-purpose folders it keeps.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use craft::host::{FileError, Files, PendingPick, PickId, PickKind, PickRequest, Picked, WriteIntent};

#[derive(Default)]
struct History {
    folder_picks: HashSet<PickId>,
    last_dir: Option<PathBuf>,
}

pub(crate) struct FileDialogHistory {
    files: Arc<dyn Files>,
    history: Mutex<History>,
}

impl FileDialogHistory {
    pub(crate) fn new(files: Arc<dyn Files>) -> Self {
        Self { files, history: Mutex::default() }
    }

    pub(crate) fn last_dir(&self) -> Option<PathBuf> {
        self.history.lock().unwrap_or_else(|error| error.into_inner()).last_dir.clone()
    }
}

impl Files for FileDialogHistory {
    fn pick(&self, request: PickRequest) -> PickId {
        let folder = request.kind == PickKind::Folder;
        let id = self.files.pick(request);
        if folder {
            self.history.lock().unwrap_or_else(|error| error.into_inner()).folder_picks.insert(id);
        }
        id
    }

    fn take_answer(&self, id: PickId) -> Option<Picked> {
        let picked = self.files.take_answer(id)?;
        let mut history = self.history.lock().unwrap_or_else(|error| error.into_inner());
        let folder = history.folder_picks.remove(&id);
        let dir = match &picked {
            Picked::Paths(paths) => paths.last().and_then(|path| if folder { Some(path.as_path()) } else { path.parent() }),
            Picked::Saved { path, .. } => path.parent(),
            _ => None,
        };
        if let Some(dir) = dir.filter(|dir| !dir.as_os_str().is_empty()) {
            history.last_dir = Some(dir.to_path_buf());
        }
        Some(picked)
    }

    fn forget(&self, id: PickId) {
        self.history.lock().unwrap_or_else(|error| error.into_inner()).folder_picks.remove(&id);
        self.files.forget(id);
    }

    fn pending_pick(&self) -> Option<PendingPick> {
        self.files.pending_pick()
    }

    fn read_metadata(&self, path: &Path) -> Result<(bool, u64), FileError> {
        self.files.read_metadata(path)
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FileError> {
        self.files.read(path)
    }

    fn write(&self, path: &Path, bytes: &[u8], intent: WriteIntent) -> Result<bool, FileError> {
        self.files.write(path, bytes, intent)
    }

    fn exists(&self, path: &Path) -> bool {
        self.files.exists(path)
    }

    fn last_folder(&self, purpose: &str) -> Option<PathBuf> {
        self.files.last_folder(purpose)
    }

    fn save(&self, request: PickRequest, bytes: Vec<u8>) -> PickId {
        self.files.save(request, bytes)
    }

    fn can_pick(&self) -> bool {
        self.files.can_pick()
    }

    fn browser_saves(&self) -> bool {
        self.files.browser_saves()
    }

    fn saves_to_page(&self) -> bool {
        self.files.saves_to_page()
    }

    fn answer_next(&self, picked: Picked) -> Result<(), FileError> {
        self.files.answer_next(picked)
    }
}
