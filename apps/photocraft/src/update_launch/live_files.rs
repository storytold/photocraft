//! Route native requests to the verified running Windows update editor.

use std::{
    net::TcpStream,
    path::{Path, PathBuf},
    sync::{OnceLock, mpsc::SyncSender},
    time::Instant,
};

use craft::platform::owner_only;
use craft_update::http::sha256_file;
use photocraft_ui_egui::update_receiver::{NewDocumentOutcome, UpdateNewDocumentRequest, UpdateSessionRequest};
use winsafe::{HPROCESS, co, guard::CloseHandleGuard};

use super::{
    Ready,
    admission::{read_record, verify_live_draft, verify_live_files},
    bootstrap_frame, creation_time, pinned_regular_file, problem,
    session_adoption::SessionGrant,
};
use crate::single_instance::{self, Launch, Primary, SendError};

const ROUTE_DIR: &str = "active-file-broker";
const NEW_DOCUMENT_ROUTE_DIR: &str = "active-new-document-broker";
const ROUTE_OWNER: &str = "active-editor.json";

static BROKER: OnceLock<Primary> = OnceLock::new();

/// The desktop has already authenticated the process and committed writer.
/// Publish the endpoint before the editor begins draining its ordinary event queue.
pub(super) fn start(directory: &Path, ready: &Ready, grant: &SessionGrant) -> Result<Primary, String> {
    grant.require_active_pair(directory, ready)?;
    let route = prepare_route(directory, ROUTE_DIR)?;
    let primary = match single_instance::claim(&route, &[]) {
        Launch::Primary(primary) => primary,
        Launch::Forwarded => return Err("the private update file broker already has a listener".into()),
        Launch::Unconfirmed(reason) | Launch::Standalone(reason) => return Err(reason),
    };
    publish_route(&route, ready, primary)
}

pub(super) fn start_new_documents(
    directory: &Path,
    ready: &Ready,
    requests: SyncSender<UpdateNewDocumentRequest>,
    sessions: Option<&SyncSender<UpdateSessionRequest>>,
    ctx: &egui::Context,
) -> Result<(), String> {
    if !verify_live_draft(directory, ready, None)? {
        return Ok(());
    }
    let route = prepare_route(directory, NEW_DOCUMENT_ROUTE_DIR)?;
    let file = if verify_live_files(directory, ready)?.is_some() {
        let directory = directory.to_owned();
        let ready = ready.clone();
        let sessions = sessions.ok_or("the running editor has no file channel")?.clone();
        let context = ctx.clone();
        let handler: single_instance::UpdateRequestHandler = Box::new(move |stream| {
            super::live_document::receive(&directory, &ready, &sessions, &context, stream);
        });
        Some(handler)
    } else {
        None
    };
    let primary = single_instance::bind_update_new_document(&route, requests, ctx, file)?;
    retain(publish_route(&route, ready, primary)?);
    Ok(())
}

fn prepare_route(directory: &Path, name: &str) -> Result<PathBuf, String> {
    let route = directory.join(name);
    let user = owner_only::current_user_sid().map_err(problem)?;
    if !route.try_exists().map_err(problem)? {
        owner_only::create_private_dir(&route, &user).map_err(problem)?;
    }
    super::verify_private_directory(&route, &user)?;
    Ok(route)
}

fn publish_route(route: &Path, ready: &Ready, primary: Primary) -> Result<Primary, String> {
    let bytes = bootstrap_frame(ready)?;
    photocraft_format::atomic_write_no_follow(&route.join(ROUTE_OWNER), &bytes).map_err(problem)?;
    Ok(primary)
}

pub(super) fn retain(broker: Primary) {
    if BROKER.set(broker).is_err() {
        log::warn!("PhotoCraft already retained an update file broker");
    }
}

pub(super) fn shutdown() {
    if let Some(primary) = BROKER.get() {
        primary.shutdown();
    }
}

pub(super) fn forward(directory: &Path, grant: &SessionGrant, paths: &[String]) -> Result<(), String> {
    if !paths.is_empty() {
        super::startup_files::validate_paths(paths)?;
    }
    let route = directory.join(ROUTE_DIR);
    let user = owner_only::current_user_sid().map_err(problem)?;
    let deadline = Instant::now() + single_instance::TIMING.handoff;
    let process = loop {
        let verified = read_owner(&route, &user).and_then(|ready| {
            grant.require_active_pair(directory, &ready)?;
            active_process(directory, &ready)
        });
        match verified {
            Ok(process) => break process,
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::sleep(super::STARTUP_POLL),
        }
    };
    // Sending is one-shot. An unread receipt cannot prove the editor missed
    // the offer, so never retry or redirect it to the original editor.
    match single_instance::forward_active(&route, paths, || {
        if process.WaitForSingleObject(Some(0)).map_err(|error| error.to_string())? != co::WAIT::TIMEOUT {
            return Err("the update file broker exited before receiving the files".into());
        }
        Ok(())
    }) {
        Ok(()) => Ok(()),
        Err(SendError::Retry(reason)) => Err(reason),
        Err(SendError::Unconfirmed(reason)) => {
            log::warn!("Updated editor file-open handoff unconfirmed: {reason}");
            Err(photocraft_ui_egui::i18n::t(
                "PhotoCraft could not confirm that the running window received the files. Check its tabs before opening them again.",
            )
            .to_owned())
        }
    }
}

pub(super) struct LiveNewDocuments {
    root: PathBuf,
    route: PathBuf,
    ready: Ready,
    process: CloseHandleGuard<HPROCESS>,
}

pub(super) fn connect_new_documents(directory: &Path, digest: &str) -> Result<LiveNewDocuments, String> {
    let root = directory.parent().ok_or("the update editor has no private transaction directory")?;
    let user = owner_only::current_user_sid().map_err(problem)?;
    super::verify_private_directory(directory, &user)?;
    let route = directory.join(NEW_DOCUMENT_ROUTE_DIR);
    let ready = read_owner(&route, &user)?;
    if !verify_live_draft(directory, &ready, Some(digest))? {
        return Err("the update grant does not support reconnecting to the running editor".into());
    }
    let process = active_process(directory, &ready)?;
    super::confirm_target_writer(root)?;
    Ok(LiveNewDocuments { root: root.to_path_buf(), route, ready, process })
}

impl LiveNewDocuments {
    pub(super) fn show(&self) -> NewDocumentOutcome {
        single_instance::forward_new_document(&self.route, self.ready.target_pid, || self.confirm_running())
    }

    pub(super) fn connect_file(&self, directory: &Path) -> Result<(super::live_document::FileOffers, TcpStream), String> {
        let scope = verify_live_files(directory, &self.ready)?.ok_or("the running editor does not support live file offers")?;
        let stream = single_instance::connect_update_file(&self.route, self.ready.target_pid, || self.confirm_running())?;
        Ok((scope, stream))
    }

    fn confirm_running(&self) -> Result<(), String> {
        super::confirm_target_writer(&self.root)?;
        if self.process.WaitForSingleObject(Some(0)).map_err(|error| error.to_string())? != co::WAIT::TIMEOUT {
            return Err("the verified updated editor has exited".into());
        }
        Ok(())
    }
}

fn read_owner(route: &Path, user: &str) -> Result<Ready, String> {
    super::verify_private_directory(route, user)?;
    read_record(&route.join(ROUTE_OWNER))
}

pub(super) fn active_process(directory: &Path, ready: &Ready) -> Result<CloseHandleGuard<HPROCESS>, String> {
    let process =
        HPROCESS::OpenProcess(co::PROCESS::QUERY_LIMITED_INFORMATION | co::PROCESS::SYNCHRONIZE, false, ready.target_pid).map_err(|error| error.to_string())?;
    if creation_time(&process)? != ready.target_created {
        return Err("the update file broker's process identity changed".into());
    }
    let image = directory.join(format!("{}.exe", photocraft_ui_egui::UPDATE_APP.id));
    let running: std::path::PathBuf = process.QueryFullProcessImageName(co::PROCESS_NAME::WIN32).map_err(|error| error.to_string())?.into();
    if image.canonicalize().map_err(problem)? != running.canonicalize().map_err(problem)? {
        return Err("the update file broker is running a different editor".into());
    }
    let _pinned = pinned_regular_file(&image)?;
    if sha256_file(&image)? != ready.launch.target_sha256 || process.WaitForSingleObject(Some(0)).map_err(|error| error.to_string())? != co::WAIT::TIMEOUT {
        return Err("the verified update file broker is no longer running".into());
    }
    Ok(process)
}
