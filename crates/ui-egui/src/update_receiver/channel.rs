//! The private PhotoCraft document exchange after the desktop host admits the staged process.

use std::io::{BufRead, Read, Write};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender},
};
use std::time::Duration;

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{ClaimedOpenStatus, ExplicitUpdateOffer, GrantedDocument};

// Allow the UTF-8 representation of a long Windows path while bounding each complete message.
const MAX_FRAME_BYTES: usize = 256 * 1024;
const FIRST_OFFER: u64 = 1;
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
    /// The receiving editor accepted the ordinary Open job or its prompt.
    Pending,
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
    Pending {},
    Refused { reason: String },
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
    pub fn offer(self, path: String, output: &mut impl Write, input: &mut impl BufRead) -> OfferOutcome {
        if !super::is_native_update_document_path(&path) {
            return OfferOutcome::NotSent("the selected file is not an absolute PhotoCraft document path".into());
        }
        let offer = Offer { launch_nonce: self.launch_nonce, sequence: FIRST_OFFER, path };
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
            ReceiptOutcome::Pending {} => OfferOutcome::Pending,
            ReceiptOutcome::Refused { reason } => OfferOutcome::Refused(reason),
        }
    }

    /// Forward the first matching parent offer to the parked native editor and return its reply.
    /// The caller creates the bounded editor channel and starts this worker only after readiness.
    /// `authorize` must provide the attested file revision and reservation before forwarding.
    pub fn receive(
        self,
        input: &mut impl BufRead,
        output: &mut impl Write,
        editor: SyncSender<ExplicitUpdateOffer>,
        context: &egui::Context,
        authorize: impl FnOnce(&str) -> Result<GrantedDocument, String>,
    ) -> Result<(), String> {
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
        self,
        input: &mut impl BufRead,
        output: &mut impl Write,
        editor: &SyncSender<ExplicitUpdateOffer>,
        context: &egui::Context,
        authorize: impl FnOnce(&str) -> Result<GrantedDocument, String>,
        reply_finished: Arc<AtomicBool>,
    ) -> Result<(), String> {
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
                    Ok(ClaimedOpenStatus::Open) => ReceiptOutcome::Open {},
                    Ok(ClaimedOpenStatus::Pending) => ReceiptOutcome::Pending {},
                    Err(reason) => ReceiptOutcome::Refused { reason },
                }
            }
        };
        let bytes = encode(&Receipt { launch_nonce: self.launch_nonce, sequence: offer.sequence, outcome })?;
        output.write_all(&bytes).and_then(|()| output.flush()).map_err(|error| error.to_string())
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
    fn the_bound_offer_preserves_the_editors_pending_result() {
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
                offer.reply.send(Ok(ClaimedOpenStatus::Pending)).unwrap();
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
        assert_eq!(ExplicitUpdateChannel::new(nonce).unwrap().offer(ORDINARY.into(), &mut sent, &mut receipt.as_slice()), OfferOutcome::Pending);
        assert_eq!(sent, request);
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
            "outcome": {"status": "pending", "extra": true},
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
