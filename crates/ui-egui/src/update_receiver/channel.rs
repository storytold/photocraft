//! The private PhotoCraft document exchange after the desktop host admits the staged process.

use std::io::{BufRead, Read, Write};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender},
};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{ExplicitUpdateOffer, GrantedDocument};

// Allow the UTF-8 representation of a long Windows path while bounding each complete message.
const MAX_FRAME_BYTES: usize = 256 * 1024;
const FIRST_OFFER: u64 = 1;
const FIRST_NEW_DOCUMENT: u64 = FIRST_OFFER + 1;
const EDITOR_REPLY_LIMIT: Duration = Duration::from_secs(45);

/// The document exchange bound to the nonce of an already authenticated desktop launch.
/// The host must match the exact child and release before giving the adapter its pipes.
pub struct ExplicitUpdateChannel {
    launch_nonce: String,
}

/// The source editor's result after attempting the one file offer.
#[derive(Debug, PartialEq, Eq)]
pub enum OfferOutcome {
    /// No bytes were offered to the child.
    NotSent(String),
    /// The document already has a tab in the receiving editor.
    Open,
    /// The matching receiver confirmed that it refused the offer.
    Refused(String),
    /// The offer may have arrived. Keep the source claims and never resubmit on this channel.
    Indeterminate(String),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    launch_nonce: String,
    sequence: u64,
    path: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    launch_nonce: String,
    sequence: u64,
    outcome: ReceiptOutcome,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum ReceiptOutcome {
    Open {},
    Refused { reason: String },
}

/// One New Document dialog request, delivered on a native editor's UI thread.
pub struct UpdateNewDocumentRequest {
    deadline: Instant,
    reply: mpsc::Sender<NewDocumentOutcome>,
}

impl UpdateNewDocumentRequest {
    pub fn new(deadline: Instant) -> (Self, mpsc::Receiver<NewDocumentOutcome>) {
        let (reply, result) = mpsc::channel();
        (Self { deadline, reply }, result)
    }

    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    pub fn complete(self, outcome: NewDocumentOutcome) {
        let _ = self.reply.send(outcome);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum NewDocumentOutcome {
    Shown,
    Refused(String),
    Unavailable(String),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NewDocumentCommand {
    launch_nonce: String,
    sequence: u64,
    action: NewDocumentAction,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum NewDocumentAction {
    ShowNewDocument,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NewDocumentReceipt {
    launch_nonce: String,
    sequence: u64,
    outcome: NewDocumentResult,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum NewDocumentResult {
    Shown {},
    Refused { reason: String },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RecoveredNewDocumentReady {
    launch_nonce: String,
    state: RecoveredNewDocumentState,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RecoveredNewDocumentState {
    RecoveryDrained,
}

impl ExplicitUpdateChannel {
    /// Bind the one-document exchange to the nonce verified by the desktop startup handshake.
    pub fn new(launch_nonce: String) -> Result<Self, String> {
        if launch_nonce.len() != 64 || !launch_nonce.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return Err("invalid update launch identity".into());
        }
        Ok(Self { launch_nonce })
    }

    /// Offer one file after the source claims are installed, on the admitted child's pipes.
    /// Call from the host's worker, which enforces the overall process and pipe deadline.
    pub fn offer(&self, path: String, output: &mut impl Write, input: &mut impl BufRead) -> OfferOutcome {
        if !super::is_native_update_document_path(&path) {
            return OfferOutcome::NotSent("the selected file is not an absolute PhotoCraft document path".into());
        }
        let offer = Offer { launch_nonce: self.launch_nonce.clone(), sequence: FIRST_OFFER, path };
        let frame = match encode(&offer) {
            Ok(frame) => frame,
            Err(error) => return OfferOutcome::NotSent(error),
        };
        // A pipe write can fail after delivering bytes, and a reply can disappear after Open.
        if let Err(error) = output.write_all(&frame).and_then(|()| output.flush()) {
            return OfferOutcome::Indeterminate(error.to_string());
        }
        let receipt = match read::<Receipt>(input) {
            Ok(receipt) if receipt.launch_nonce == offer.launch_nonce && receipt.sequence == offer.sequence => receipt,
            Ok(_) => return OfferOutcome::Indeterminate("the update receipt does not match this offer".into()),
            Err(error) => return OfferOutcome::Indeterminate(error),
        };
        match receipt.outcome {
            ReceiptOutcome::Open {} => OfferOutcome::Open,
            ReceiptOutcome::Refused { reason } => OfferOutcome::Refused(reason),
        }
    }

    /// Forward the first matching parent offer to the parked native editor and return its reply.
    /// The caller creates the bounded editor channel and starts this worker only after readiness.
    /// `authorize` must provide the attested file revision and reservation before forwarding.
    pub fn receive(
        &self,
        input: &mut impl BufRead,
        output: &mut impl Write,
        editor: SyncSender<ExplicitUpdateOffer>,
        context: &egui::Context,
        authorize: impl FnOnce(&str) -> Result<GrantedDocument, String>,
    ) -> Result<bool, String> {
        let reply_finished = Arc::new(AtomicBool::new(false));
        let result = self.receive_inner(input, output, &editor, context, authorize, Arc::clone(&reply_finished));
        // A known refusal can close the empty window only after the wire reply was attempted.
        reply_finished.store(true, Ordering::Release);
        // Also wake an empty fenced editor after EOF, a malformed frame or a refused reply.
        drop(editor);
        context.request_repaint();
        result
    }

    fn receive_inner(
        &self,
        input: &mut impl BufRead,
        output: &mut impl Write,
        editor: &SyncSender<ExplicitUpdateOffer>,
        context: &egui::Context,
        authorize: impl FnOnce(&str) -> Result<GrantedDocument, String>,
        reply_finished: Arc<AtomicBool>,
    ) -> Result<bool, String> {
        let offer: Offer = read(input)?;
        if offer.launch_nonce != self.launch_nonce || offer.sequence != FIRST_OFFER {
            return Err("the file offer does not match the admitted update launch".into());
        }
        let outcome = match authorize(&offer.path) {
            Err(reason) => ReceiptOutcome::Refused { reason },
            Ok(authorization) => {
                let (reply, result) = mpsc::channel();
                editor
                    .try_send(ExplicitUpdateOffer { path: offer.path, authorization, reply, reply_finished })
                    .map_err(|_| "the update editor is no longer waiting for a file")?;
                context.request_repaint();
                match result.recv_timeout(EDITOR_REPLY_LIMIT).map_err(|error| error.to_string())? {
                    Ok(()) => ReceiptOutcome::Open {},
                    Err(reason) => ReceiptOutcome::Refused { reason },
                }
            }
        };
        let opened = matches!(outcome, ReceiptOutcome::Open {});
        let bytes = encode(&Receipt { launch_nonce: self.launch_nonce.clone(), sequence: offer.sequence, outcome })?;
        output.write_all(&bytes).and_then(|()| output.flush()).map_err(|error| error.to_string())?;
        Ok(opened)
    }

    /// Wait for the new child to finish draining ordinary profile recovery after the startup Ready.
    pub fn await_recovered_new_document_route(&self, input: &mut impl BufRead) -> Result<(), String> {
        let ready: RecoveredNewDocumentReady = read(input)?;
        if ready.launch_nonce != self.launch_nonce {
            return Err("the recovered New Document route does not match this launch".into());
        }
        Ok(())
    }

    /// The UI signals only after the recovered profile's startup work has drained.
    pub fn announce_recovered_new_document_route(&self, drained: mpsc::Receiver<()>, on_ready: impl FnOnce(), output: &mut impl Write) -> Result<(), String> {
        drained.recv_timeout(EDITOR_REPLY_LIMIT).map_err(|error| error.to_string())?;
        on_ready();
        let frame = encode(&RecoveredNewDocumentReady { launch_nonce: self.launch_nonce.clone(), state: RecoveredNewDocumentState::RecoveryDrained })?;
        output.write_all(&frame).and_then(|()| output.flush()).map_err(|error| error.to_string())
    }

    /// Run on the source worker after B confirms Open or its recovered route announces readiness.
    pub fn send_new_documents(
        &self,
        requests: mpsc::Receiver<UpdateNewDocumentRequest>,
        output: &mut impl Write,
        input: &mut impl BufRead,
        context: &egui::Context,
    ) {
        let mut sequence = FIRST_NEW_DOCUMENT;
        while let Ok(request) = requests.recv() {
            if request.expired() {
                continue;
            }
            let result = self.show_new_document(sequence, output, input);
            let keep_channel = !matches!(result, NewDocumentOutcome::Unavailable(_));
            request.complete(result);
            context.request_repaint();
            if !keep_channel {
                break;
            }
            let Some(next) = sequence.checked_add(1) else { break };
            sequence = next;
        }
    }

    /// Run on the admitted child's inherited pipe. Only the UI thread can acknowledge opening a dialog.
    pub fn receive_new_documents(
        &self,
        input: &mut impl BufRead,
        output: &mut impl Write,
        editor: SyncSender<UpdateNewDocumentRequest>,
        context: &egui::Context,
    ) -> Result<(), String> {
        let mut sequence = FIRST_NEW_DOCUMENT;
        while !input.fill_buf().map_err(|error| error.to_string())?.is_empty() {
            let command: NewDocumentCommand = read(input)?;
            if command.launch_nonce != self.launch_nonce || command.sequence != sequence {
                return Err("the new document request does not match the admitted update launch".into());
            }
            let (request, reply) = UpdateNewDocumentRequest::new(Instant::now() + EDITOR_REPLY_LIMIT);
            editor.try_send(request).map_err(|_| "the updated editor cannot show New Document")?;
            context.request_repaint();
            let outcome = match reply.recv_timeout(EDITOR_REPLY_LIMIT).map_err(|error| error.to_string())? {
                NewDocumentOutcome::Shown => NewDocumentResult::Shown {},
                NewDocumentOutcome::Refused(reason) => NewDocumentResult::Refused { reason },
                NewDocumentOutcome::Unavailable(reason) => return Err(reason),
            };
            let bytes = encode(&NewDocumentReceipt { launch_nonce: self.launch_nonce.clone(), sequence, outcome })?;
            output.write_all(&bytes).and_then(|()| output.flush()).map_err(|error| error.to_string())?;
            sequence = sequence.checked_add(1).ok_or("the new document request sequence is exhausted")?;
        }
        Ok(())
    }

    fn show_new_document(&self, sequence: u64, output: &mut impl Write, input: &mut impl BufRead) -> NewDocumentOutcome {
        let mut exchange = || {
            let bytes = encode(&NewDocumentCommand { launch_nonce: self.launch_nonce.clone(), sequence, action: NewDocumentAction::ShowNewDocument })?;
            output.write_all(&bytes).and_then(|()| output.flush()).map_err(|error| error.to_string())?;
            let receipt: NewDocumentReceipt = read(input)?;
            if receipt.launch_nonce != self.launch_nonce || receipt.sequence != sequence {
                return Err("the new document receipt does not match its request".to_owned());
            }
            Ok(match receipt.outcome {
                NewDocumentResult::Shown {} => NewDocumentOutcome::Shown,
                NewDocumentResult::Refused { reason } => NewDocumentOutcome::Refused(reason),
            })
        };
        exchange().unwrap_or_else(NewDocumentOutcome::Unavailable)
    }
}

fn encode(frame: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(frame).map_err(|error| error.to_string())?;
    if bytes.len() >= MAX_FRAME_BYTES {
        return Err("the update frame is too large".into());
    }
    bytes.push(b'\n');
    Ok(bytes)
}

fn read<T: DeserializeOwned>(input: &mut impl BufRead) -> Result<T, String> {
    let mut bytes = Vec::new();
    Read::take(input, (MAX_FRAME_BYTES + 1) as u64).read_until(b'\n', &mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_FRAME_BYTES || bytes.last() != Some(&b'\n') {
        return Err("the update frame was incomplete or too large".into());
    }
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDINARY: &str = r"C:\fixtures\ordinary.pcraft";

    #[test]
    fn the_bound_offer_returns_the_editors_open_receipt() {
        let nonce = "21".repeat(32);
        let (send, requests) = mpsc::sync_channel::<ExplicitUpdateOffer>(1);
        let ctx = egui::Context::default();
        let request = encode(&Offer { launch_nonce: nonce.clone(), sequence: FIRST_OFFER, path: ORDINARY.into() }).unwrap();
        let mut receipt = Vec::new();
        let reply_finished = std::thread::scope(|scope| {
            let editor = scope.spawn(move || {
                let offer = requests.recv().unwrap();
                assert_eq!(offer.path, ORDINARY);
                assert_eq!(offer.authorization.revision, "43".repeat(32));
                assert!(offer.authorization.reservation.is_valid());
                assert!(!offer.reply_finished.load(Ordering::Acquire));
                offer.reply.send(Ok(())).unwrap();
                offer.reply_finished
            });
            ExplicitUpdateChannel::new(nonce.clone())
                .unwrap()
                .receive(&mut request.as_slice(), &mut receipt, send, &ctx, |path| {
                    assert_eq!(path, ORDINARY);
                    Ok(GrantedDocument {
                        revision: "43".repeat(32),
                        grant_digest: "54".repeat(32),
                        reservation: serde_json::from_value(serde_json::json!({"name": "12".repeat(16), "file": "34".repeat(16)})).unwrap(),
                    })
                })
                .unwrap();
            editor.join().unwrap()
        });
        assert!(reply_finished.load(Ordering::Acquire));
        let mut sent = Vec::new();
        assert_eq!(ExplicitUpdateChannel::new(nonce).unwrap().offer(ORDINARY.into(), &mut sent, &mut receipt.as_slice()), OfferOutcome::Open);
        assert_eq!(sent, request);
    }

    #[test]
    fn recovered_new_document_route_requires_a_matching_drained_reply() {
        let channel = ExplicitUpdateChannel::new("17".repeat(32)).unwrap();
        let other = ExplicitUpdateChannel::new("31".repeat(32)).unwrap();
        let (ready, drained) = mpsc::channel();
        ready.send(()).unwrap();
        let mut frame = Vec::new();
        channel.announce_recovered_new_document_route(drained, || {}, &mut frame).unwrap();
        assert!(channel.await_recovered_new_document_route(&mut frame.as_slice()).is_ok());
        assert!(other.await_recovered_new_document_route(&mut frame.as_slice()).is_err());
        assert!(channel.await_recovered_new_document_route(&mut &b""[..]).is_err());

        let (ready, disconnected) = mpsc::channel();
        drop(ready);
        let mut incomplete = Vec::new();
        assert!(channel.announce_recovered_new_document_route(disconnected, || panic!("recovery has not drained"), &mut incomplete).is_err());
        assert!(incomplete.is_empty());
    }

    #[test]
    fn new_document_requires_the_native_reply_and_uses_a_separate_sequence() {
        let nonce = "17".repeat(32);
        let ctx = egui::Context::default();
        let channel = ExplicitUpdateChannel::new(nonce.clone()).unwrap();
        let command =
            encode(&NewDocumentCommand { launch_nonce: nonce.clone(), sequence: FIRST_NEW_DOCUMENT, action: NewDocumentAction::ShowNewDocument }).unwrap();
        let (send, requests) = mpsc::sync_channel::<UpdateNewDocumentRequest>(1);
        let mut wire_reply = Vec::new();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let request = requests.recv().unwrap();
                assert!(!request.expired());
                request.complete(NewDocumentOutcome::Shown);
            });
            channel.receive_new_documents(&mut command.as_slice(), &mut wire_reply, send, &ctx).unwrap();
        });
        let mut written = Vec::new();
        assert_eq!(channel.show_new_document(FIRST_NEW_DOCUMENT, &mut written, &mut wire_reply.as_slice()), NewDocumentOutcome::Shown);
        assert_eq!(written, command);
        assert!(matches!(channel.show_new_document(FIRST_NEW_DOCUMENT + 1, &mut Vec::new(), &mut wire_reply.as_slice()), NewDocumentOutcome::Unavailable(_)));
    }

    #[test]
    fn incomplete_or_foreign_receipts_keep_delivery_uncertain() {
        let nonce = "21".repeat(32);
        let refused = |launch_nonce: String| {
            encode(&Receipt { launch_nonce, sequence: FIRST_OFFER, outcome: ReceiptOutcome::Refused { reason: "file is already claimed".into() } }).unwrap()
        };
        let mut incomplete = refused(nonce.clone());
        incomplete.pop();
        let mut unknown = serde_json::to_vec(&serde_json::json!({
            "launch_nonce": nonce,
            "sequence": FIRST_OFFER,
            "outcome": {"status": "pending"},
        }))
        .unwrap();
        unknown.push(b'\n');
        for reply in [incomplete, refused("32".repeat(32)), unknown, Vec::new()] {
            let mut sent = Vec::new();
            let outcome = ExplicitUpdateChannel::new(nonce.clone()).unwrap().offer(ORDINARY.into(), &mut sent, &mut reply.as_slice());
            assert!(matches!(outcome, OfferOutcome::Indeterminate(_)));
            assert!(!sent.is_empty());
        }
        let mut sent = Vec::new();
        let matching = refused(nonce.clone());
        assert_eq!(
            ExplicitUpdateChannel::new(nonce).unwrap().offer(ORDINARY.into(), &mut sent, &mut matching.as_slice()),
            OfferOutcome::Refused("file is already claimed".into())
        );
    }
}
