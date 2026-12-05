use super::*;

/// One committed revision waiting for an encoder thread.
pub(super) struct QueuedFrame {
    pub(super) seq: u64,
    pub(super) revision: u64,
    pub(super) doc: Arc<Document>,
    /// Capture Frame Now and Start always write, even when the picture looks unchanged.
    pub(super) forced: bool,
    pub(super) attempts: u8,
    pub(super) retry_at: Option<Instant>,
}

/// A JPEG encoded off the UI thread, waiting to be renamed into the frame sequence.
pub(super) struct EncodedFrame {
    pub(super) seq: u64,
    pub(super) revision: u64,
    pub(super) forced: bool,
    pub(super) size: (u32, u32),
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    pub(super) hash: u64,
    pub(super) attempts: u8,
    pub(super) retry_at: Option<Instant>,
}

impl Recorder {
    /// A queued snapshot shares its copy-on-write tiles with the live document and its history.
    /// The tile scratch disk owns those pixels, so a backlog spills to disk instead of keeping
    /// full copies in memory; `queued_timelapse_snapshots_spill_instead_of_staying_resident`
    /// guards that. With the scratch disk off, `set_recording` warns before recording.
    pub(super) fn enqueue_frame(&mut self, revision: u64, doc: Arc<Document>, forced: bool) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.pending.push_back(QueuedFrame { seq, revision, doc, forced, attempts: 0, retry_at: None });
    }

    pub(super) fn clear_pending(&mut self) {
        self.pending.clear();
        for encoded in self.ready.values() {
            let _ = std::fs::remove_file(&encoded.path);
        }
        self.ready.clear();
        self.skipped.clear();
        self.next_commit = self.next_seq;
    }

    /// Any frame still queued, encoding, or waiting to commit.
    pub(super) fn has_pending_work(&self) -> bool {
        !self.pending.is_empty() || self.encoding > 0 || !self.ready.is_empty() || !self.skipped.is_empty()
    }

    pub(super) fn drain_encoded(&mut self, app: &mut PhotocraftApp) {
        while let Ok(result) = self.done_rx.try_recv() {
            self.encoding = self.encoding.saturating_sub(1);
            match result {
                Ok(encoded) => {
                    if encoded.seq < self.next_commit {
                        let _ = std::fs::remove_file(&encoded.path);
                    } else {
                        self.ready.insert(encoded.seq, encoded);
                    }
                }
                Err((mut job, e)) => {
                    if job.seq < self.next_commit {
                        continue;
                    }
                    crate::notices::error(app, crate::i18n::fmt(tl!("Frame {n} failed: {error}"), &[("n", &job.revision.to_string()), ("error", &e)]));
                    job.attempts = job.attempts.saturating_add(1);
                    if job.attempts >= 3 {
                        self.skipped.insert(job.seq);
                        crate::notices::error(app, tl!("Skipping a frame that could not be encoded three times.").to_string());
                    } else {
                        job.retry_at = Some(Instant::now() + Duration::from_secs(5));
                        self.pending.push_front(job);
                    }
                }
            }
        }
    }

    pub(super) fn commit_ready(&mut self, app: &mut PhotocraftApp) {
        loop {
            if self.skipped.remove(&self.next_commit) {
                self.next_commit = self.next_commit.wrapping_add(1);
                continue;
            }
            let Some(encoded) = self.ready.remove(&self.next_commit) else { break };
            if let Some(at) = encoded.retry_at
                && Instant::now() < at
            {
                self.ready.insert(encoded.seq, encoded);
                break;
            }
            self.next_commit = self.next_commit.wrapping_add(1);
            let Some(session) = &mut self.session else {
                let _ = std::fs::remove_file(&encoded.path);
                break;
            };
            let known = (session.state.frame_width, session.state.frame_height);
            let empty = session.state.frame_count == 0;
            if !empty && known != (0, 0) && known != encoded.size {
                let _ = std::fs::remove_file(&encoded.path);
                crate::notices::error(
                    app,
                    tl!(
                        "The document size changed. Export or move the session folder, or clean frames in Timelapse Settings, before recording at the new size."
                    )
                    .to_string(),
                );
                self.stop_recording();
                self.clear_pending();
                return;
            }
            if empty || known == (0, 0) {
                if !empty && jpeg_dimensions(&session.folder.join(frame_name(1))) != Some(encoded.size) {
                    let _ = std::fs::remove_file(&encoded.path);
                    crate::notices::error(
                        app,
                        tl!("This session's frames do not match the document size. Export or move the session folder, or clean frames in Timelapse Settings, before recording at the new size.")
                            .to_string(),
                    );
                    self.stop_recording();
                    self.clear_pending();
                    return;
                }
                session.state.frame_width = encoded.size.0;
                session.state.frame_height = encoded.size.1;
            }
            if !encoded.forced && self.last_hash == Some(encoded.hash) {
                let _ = std::fs::remove_file(&encoded.path);
                continue;
            }
            let n = session.state.frame_count + 1;
            let dest = session.folder.join(frame_name(n));
            if let Err(e) = std::fs::rename(&encoded.path, &dest) {
                crate::notices::error(app, crate::i18n::fmt(tl!("Could not commit frame {n}: {error}"), &[("n", &n.to_string()), ("error", &e.to_string())]));
                self.next_commit = self.next_commit.wrapping_sub(1);
                let mut failed = encoded;
                failed.attempts = failed.attempts.saturating_add(1);
                if failed.attempts >= 3 {
                    self.skipped.insert(failed.seq);
                    let _ = std::fs::remove_file(&failed.path);
                } else {
                    failed.retry_at = Some(Instant::now() + Duration::from_secs(5));
                    self.ready.insert(failed.seq, failed);
                }
                break;
            }
            session.state.frame_count = n;
            session.bytes = session.bytes.saturating_add(encoded.bytes);
            self.last_revision = self.last_revision.max(encoded.revision);
            self.last_hash = Some(encoded.hash);
            if let Err(e) = self.save() {
                crate::notices::error(app, e);
            }
        }
    }

    pub(super) fn dispatch_encoders(&mut self, app: &mut PhotocraftApp) {
        const MAX_ENCODERS: usize = 4;
        while self.encoding < MAX_ENCODERS {
            let now = Instant::now();
            let Some(position) = self.pending.iter().position(|frame| frame.retry_at.is_none_or(|at| at <= now)) else { break };
            let Some(mut job) = self.pending.remove(position) else { break };
            let Some((folder, tag)) = self.session.as_ref().map(|s| (s.folder.clone(), s.state.reference_tag.clone())) else {
                self.pending.push_front(job);
                break;
            };
            let spool = folder.join("spool");
            if let Err(e) = std::fs::create_dir_all(&spool) {
                crate::notices::error(app, crate::i18n::fmt(tl!("Could not create the encoder spool: {error}"), &[("error", &e.to_string())]));
                job.attempts = job.attempts.saturating_add(1);
                if job.attempts >= 3 {
                    self.skipped.insert(job.seq);
                } else {
                    job.retry_at = Some(Instant::now() + Duration::from_secs(5));
                    self.pending.push_back(job);
                }
                break;
            }
            let path = spool.join(format!("{}.jpg", job.seq));
            let seq = job.seq;
            let tx = self.done_tx.clone();
            let repaint = app.ctx().clone();
            let lang = crate::i18n::current();
            self.encoding += 1;
            let spawned = std::thread::Builder::new().name("timelapse-encode".into()).spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::i18n::with_language(lang, || encode_frame(&job, &tag, &path))))
                    .unwrap_or_else(|_| Err(tl!("frame encoder panicked").to_string()));
                let _ = tx.send(match result {
                    Ok(encoded) => Ok(encoded),
                    Err(e) => Err((job, e)),
                });
                repaint.request_repaint();
            });
            if spawned.is_err() {
                self.encoding = self.encoding.saturating_sub(1);
                self.skipped.insert(seq);
                crate::notices::error(app, tl!("Could not start a frame encoder.").to_string());
                break;
            }
        }
    }
}

/// Hide every layer or group whose name starts with `tag` (case-insensitive), at any depth.
pub(super) fn hide_references(layers: &mut [Layer], tag: &str) -> usize {
    let mut hidden = 0;
    for layer in layers {
        if layer.name.to_uppercase().starts_with(tag) {
            if layer.visible {
                layer.visible = false;
                hidden += 1;
            }
        } else if let LayerContent::Group(g) = &mut layer.content {
            hidden += hide_references(&mut g.children, tag);
        }
    }
    hidden
}

/// The document as one timelapse frame shows it: references hidden.
pub(super) fn frame_document(doc: &Document, tag: &str) -> Document {
    let mut copy = doc.clone();
    let tag = tag.trim().to_uppercase();
    if !tag.is_empty() {
        hide_references(&mut copy.layers, &tag);
    }
    copy
}

/// `doc` flattened and fitted inside `max_side` pixels (never enlarged), through the same engine
/// commands as Export As, so depth, colour mode and profile are handled as a real export.
pub(super) fn shrunk(doc: Document, max_side: u32) -> Result<Document, String> {
    let (w, h) = (doc.size.width.max(1), doc.size.height.max(1));
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc, None);
    session.execute("layer.flattenImage", json!({})).map_err(|e| e.to_string())?;
    let scale = f64::from(max_side) / f64::from(w.max(h));
    if scale < 1.0 {
        let fit = |v: u32| (f64::from(v) * scale).round().max(1.0);
        session.execute("image.imageSize", json!({"width": fit(w), "height": fit(h), "resample": "bicubic"})).map_err(|e| e.to_string())?;
    }
    session.active().map(|d| (*d.doc).clone()).ok_or_else(|| tl!("the frame document went missing").to_string())
}

/// Flatten, shrink and JPEG-encode one committed revision on its encoder thread.
pub(super) fn encode_frame(job: &QueuedFrame, tag: &str, path: &Path) -> Result<EncodedFrame, String> {
    let frame = frame_document(&job.doc, tag);
    let frame = shrunk(frame, VIDEO_MAX_SIDE)?;
    let size = (frame.size.width.max(1), frame.size.height.max(1));
    let mut opts = photocraft_io::ExportOptions::default();
    opts.encode.jpeg_quality = FRAME_JPEG_QUALITY;
    let bytes = photocraft_io::export(&frame, "jpg", &opts).map_err(|e| e.to_string())?.bytes;
    let tmp = path.with_extension("jpg.part");
    std::fs::write(&tmp, &bytes).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        crate::i18n::fmt(tl!("write {path}: {error}"), &[("path", &tmp.display().to_string()), ("error", &e.to_string())])
    })?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        crate::i18n::fmt(tl!("rename to {path}: {error}"), &[("path", &path.display().to_string()), ("error", &e.to_string())])
    })?;
    Ok(EncodedFrame {
        seq: job.seq,
        revision: job.revision,
        forced: job.forced,
        size,
        path: path.to_path_buf(),
        bytes: bytes.len() as u64,
        hash: frame_hash(&bytes),
        attempts: 0,
        retry_at: None,
    })
}

pub(super) fn frame_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_the_queue_advances_the_commit_cursor() {
        let mut recorder = Recorder { next_seq: 5, next_commit: 2, ..Default::default() };
        recorder.clear_pending();
        assert_eq!(recorder.next_commit, 5, "late workers below the cursor are discarded");
    }
}
