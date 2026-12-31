use super::*;
use std::pin::Pin;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};

use async_wsocket::Message;
use futures::channel::mpsc;
use futures::future::BoxFuture;
use futures::{Sink, StreamExt};
use nostr_sdk::error::Error as SdkError;
use nostr_sdk::transport::websocket::{WebSocketSink, WebSocketStream};
use serde_json::{Value, json};

const FIXTURE_PASSWORD: &str = "synthetic-dm-fixture-password";

pub(super) struct DmFixtureBinding {
    pub(super) seed_relays: Vec<String>,
    pub(super) resources: Option<DmResources>,
}

impl gpui::Global for DmFixtureBinding {}

#[derive(Debug, Default)]
pub(super) struct FixtureTrace {
    targets: Mutex<Vec<String>>,
    requests: Mutex<Vec<Value>>,
    publications: Mutex<Vec<(String, Event)>>,
    phases: Mutex<Vec<String>>,
    rejected_targets: Mutex<Vec<String>>,
    live_halves: AtomicUsize,
    closed_sinks: AtomicUsize,
}

impl FixtureTrace {
    pub(super) fn record(&self, phase: &str) {
        self.phases.lock().unwrap().push(phase.to_string());
    }
}

struct FixtureLease(Arc<FixtureTrace>);

impl FixtureLease {
    fn new(trace: &Arc<FixtureTrace>) -> Self {
        trace.live_halves.fetch_add(1, Ordering::SeqCst);
        Self(trace.clone())
    }
}

impl Drop for FixtureLease {
    fn drop(&mut self) {
        self.0.live_halves.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Debug)]
struct FixtureTransport {
    events: Vec<Event>,
    trace: Arc<FixtureTrace>,
}

impl WebSocketTransport for FixtureTransport {
    fn support_ping(&self) -> bool {
        false
    }

    fn connect<'a>(
        &'a self,
        url: &'a url::Url,
        proxy: Option<std::net::SocketAddr>,
    ) -> BoxFuture<'a, Result<(WebSocketSink, WebSocketStream), SdkError>> {
        Box::pin(async move {
            assert!(proxy.is_none(), "fixture must not use a proxy");
            self.trace.targets.lock().unwrap().push(url.to_string());
            let (tx, rx) = mpsc::unbounded();
            let sink = FixtureSink {
                tx,
                target: url.to_string(),
                events: self.events.clone(),
                lease: FixtureLease::new(&self.trace),
            };
            let stream = futures::stream::unfold(
                (rx, FixtureLease::new(&self.trace)),
                async |(mut rx, lease)| rx.next().await.map(|item| (item, (rx, lease))),
            );
            Ok((
                Box::pin(sink) as WebSocketSink,
                Box::pin(stream) as WebSocketStream,
            ))
        })
    }
}

struct FixtureSink {
    tx: mpsc::UnboundedSender<Result<Message, SdkError>>,
    target: String,
    events: Vec<Event>,
    lease: FixtureLease,
}

impl FixtureSink {
    fn reply(&self, value: Value) -> Result<(), SdkError> {
        self.tx
            .unbounded_send(Ok(Message::Text(value.to_string())))
            .map_err(SdkError::transport)
    }
}

impl Sink<Message> for FixtureSink {
    type Error = SdkError;

    fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), SdkError>> {
        Poll::Ready(Ok(()))
    }

    fn start_send(self: Pin<&mut Self>, message: Message) -> Result<(), SdkError> {
        let Message::Text(text) = message else {
            return Ok(());
        };
        let request: Value = serde_json::from_str(&text).map_err(SdkError::transport)?;
        self.lease.0.requests.lock().unwrap().push(request.clone());
        match request[0].as_str() {
            Some("REQ") => {
                let id = &request[1];
                let filters: Vec<Filter> = request.as_array().expect("SDK request array")[2..]
                    .iter()
                    .cloned()
                    .map(serde_json::from_value)
                    .collect::<Result<_, _>>()
                    .map_err(SdkError::transport)?;
                for event in &self.events {
                    if filters
                        .iter()
                        .any(|filter| filter.match_event(event, Default::default()))
                    {
                        self.reply(json!(["EVENT", id, event]))?;
                    }
                }
                self.reply(json!(["EOSE", id]))?;
            }
            Some("EVENT") => {
                let event: Event =
                    serde_json::from_value(request[1].clone()).map_err(SdkError::transport)?;
                self.lease.0.record(&format!("publish:{}", self.target));
                self.lease
                    .0
                    .publications
                    .lock()
                    .unwrap()
                    .push((self.target.clone(), event.clone()));
                let accepted = !self
                    .lease
                    .0
                    .rejected_targets
                    .lock()
                    .unwrap()
                    .contains(&self.target);
                self.reply(json!([
                    "OK",
                    event.id.to_hex(),
                    accepted,
                    if accepted {
                        ""
                    } else {
                        "blocked: synthetic refusal"
                    }
                ]))?;
            }
            _ => {}
        }
        Ok(())
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), SdkError>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), SdkError>> {
        self.lease.0.closed_sinks.fetch_add(1, Ordering::SeqCst);
        self.tx.close_channel();
        Poll::Ready(Ok(()))
    }
}

fn bind_sync_fixture(
    cx: &mut gpui::TestAppContext,
    keys: Keys,
    seed_relays: Vec<String>,
    events: Vec<Event>,
) -> (tempfile::TempDir, PathBuf, Arc<FixtureTrace>) {
    let directory = tempfile::tempdir().expect("isolated DM fixture directory");
    let db_path = directory.path().join("messages.db");
    let trace = Arc::new(FixtureTrace::default());
    let resources = DmResources {
        keys,
        password: Zeroizing::new(FIXTURE_PASSWORD.to_string()),
        db_path: db_path.clone(),
        transport: Arc::new(FixtureTransport {
            events,
            trace: trace.clone(),
        }),
        trace: trace.clone(),
        fetch_max_events: None,
        remove_self_copy_relays: false,
    };
    cx.update(|cx| {
        cx.set_global(DmFixtureBinding {
            seed_relays,
            resources: Some(resources),
        });
    });
    (directory, db_path, trace)
}

fn fixture_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("offline fixture runtime")
}

async fn assert_fixture_disconnected(trace: &FixtureTrace) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while trace.live_halves.load(Ordering::SeqCst) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("SDK must release both fake socket halves after disconnect");
    assert_eq!(
        trace.closed_sinks.load(Ordering::SeqCst),
        trace.targets.lock().unwrap().len(),
        "each connected fake sink must receive close, not just be abandoned"
    );
}

fn inbox_event(keys: &Keys, created_at: u64, relays: &[&str]) -> Event {
    let mut builder = EventBuilder::new(Kind::Custom(DM_INBOX_RELAYS_KIND), "")
        .custom_created_at(nostr_sdk::prelude::Timestamp::from_secs(created_at));
    for relay in relays {
        builder = builder.tag(Tag::parse(["relay", *relay]).unwrap());
    }
    builder.finalize(keys).unwrap()
}

async fn answer_fixture_send(
    cx: &mut gpui::TestAppContext,
    trace: &FixtureTrace,
    send: impl std::future::Future<Output = Result<DmSendReport, String>>,
    answer: &str,
) -> (Result<DmSendReport, String>, String) {
    futures::pin_mut!(send);
    let detail = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Poll::Ready(result) = futures::poll!(send.as_mut()) {
                panic!("send returned before the actual native prompt: {result:?}");
            }
            cx.run_until_parked();
            if let Some((message, detail)) = cx.pending_prompt() {
                assert!(message.contains("Send encrypted NIP-17 DM"));
                break detail;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("discovery must reach the native approval prompt");
    assert!(
        trace
            .phases
            .lock()
            .unwrap()
            .iter()
            .any(|phase| phase == "discovery")
    );
    assert!(
        !trace
            .phases
            .lock()
            .unwrap()
            .iter()
            .any(|phase| phase == "identity")
    );
    assert!(trace.publications.lock().unwrap().is_empty());

    cx.simulate_prompt_answer(answer);
    let result = tokio::time::timeout(Duration::from_secs(15), send)
        .await
        .expect("fake ACK workflow must complete within its bound");
    assert_fixture_disconnected(trace).await;
    (result, detail)
}

fn assert_phase_order(trace: &FixtureTrace, expected: &[&str]) {
    let phases = trace.phases.lock().unwrap();
    let mut cursor = 0;
    for phase in expected {
        cursor += phases[cursor..]
            .iter()
            .position(|actual| actual == phase)
            .unwrap_or_else(|| {
                panic!("missing ordered phase {phase:?} after {cursor}: {phases:?}")
            })
            + 1;
    }
}

#[gpui::test]
fn send_m2_missing_resources_refuse_before_discovery_or_native_access(
    cx: &mut gpui::TestAppContext,
) {
    // No settings, window, Tokio runtime, keychain or store binding exists.
    let error = futures::executor::block_on(send_dm(
        Keys::generate().public_key().to_hex(),
        "synthetic".into(),
        &mut cx.to_async(),
    ))
    .expect_err("public send must fail before discovery can construct a client");
    assert_eq!(error, "DM fixture resources are not bound.");
    // The private discovery API requires a bound resource reference; there
    // is no default client/resource branch for a caller to fall back to.
    assert_eq!(DmResources::bind(&mut cx.to_async()).err().unwrap(), error);
}

#[gpui::test]
fn send_m2_cancel_stops_after_discovery_and_native_prompt(cx: &mut gpui::TestAppContext) {
    let recipient = Keys::generate();
    let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["wss://seed.example.com".into()],
        vec![metadata],
    );
    cx.add_empty_window();
    let mut async_cx = cx.to_async();
    fixture_runtime().block_on(async {
        let (result, detail) = answer_fixture_send(
            cx,
            &trace,
            send_dm(
                recipient.public_key().to_hex(),
                "cancelled synthetic DM".into(),
                &mut async_cx,
            ),
            "Cancel",
        )
        .await;
        assert_eq!(
            result.unwrap_err(),
            "Cancelled: encrypted DM was not signed or sent."
        );
        assert!(detail.contains("Recipient NIP-17 inbox relays"));
        assert!(detail.contains("wss://inbox.example.com"));
    });
    assert_eq!(
        *trace.phases.lock().unwrap(),
        ["discovery", "discovery_events", "approval_requested"]
    );
    assert_eq!(*trace.targets.lock().unwrap(), ["wss://seed.example.com/"]);
    assert!(trace.publications.lock().unwrap().is_empty());
    assert!(!path.exists());
}

#[gpui::test]
fn send_m2_approved_signed_event_uses_distinct_targets_and_real_wraps(
    cx: &mut gpui::TestAppContext,
) {
    let assessor = signer();
    let submitter = signer();
    let sender = Keys::new(SdkSecretKey::from_slice(&*assessor.to_zeroizing_bytes()).unwrap());
    let recipient = Keys::new(SdkSecretKey::from_slice(&*submitter.to_zeroizing_bytes()).unwrap());
    let assessment = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
    let content = signed_rubric_event(&assessor, &assessment, &pubkey_hex(&submitter));
    let metadata = inbox_event(
        &recipient,
        1_700_000_000,
        &[
            "wss://inbox1.example.com",
            "wss://127.0.0.1:9",
            "wss://inbox2.example.com",
        ],
    );
    let unrelated = inbox_event(
        &Keys::generate(),
        1_700_000_500,
        &["wss://unrelated.example.com"],
    );
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        sender.clone(),
        vec!["wss://seed.example.com".into()],
        vec![metadata, unrelated],
    );
    trace
        .rejected_targets
        .lock()
        .unwrap()
        .push("wss://inbox2.example.com/".into());
    cx.add_empty_window();
    let mut async_cx = cx.to_async();
    let report = fixture_runtime().block_on(async {
        let (result, detail) = answer_fixture_send(
            cx,
            &trace,
            send_signed_event_dm(
                recipient.public_key().to_hex(),
                content.clone(),
                "Synthetic assessment summary".into(),
                &mut async_cx,
            ),
            "Send DM",
        )
        .await;
        assert!(detail.contains("Synthetic assessment summary"));
        assert!(detail.contains("Signed event:"));
        assert!(detail.contains("wss://inbox1.example.com"));
        assert!(detail.contains("wss://inbox2.example.com"));
        assert!(!detail.contains("127.0.0.1"));
        assert!(!detail.contains("unrelated.example.com"));
        result.expect("recipient success survives one rejected inbox")
    });
    assert_eq!(report.relays_accepted, 1);
    assert_eq!(report.relays_failed, 1);
    let publications = trace.publications.lock().unwrap();
    assert_eq!(publications.len(), 3);
    assert!(
        publications[..2]
            .iter()
            .all(|(target, _)| target.starts_with("wss://inbox"))
    );
    assert_eq!(publications[2].0, "wss://seed.example.com/");
    for (_, wrap) in &publications[..2] {
        let message = unwrap_nip17_dm(&recipient, wrap).unwrap().unwrap();
        assert_eq!(message.content, content);
        assert_eq!(message.rumor_id, report.message.rumor_id);
        assert_eq!(message.sender_pubkey_hex, sender.public_key().to_hex());
        assert!(unwrap_nip17_dm(&sender, wrap).is_err());
    }
    let self_copy = unwrap_nip17_dm(&sender, &publications[2].1)
        .unwrap()
        .unwrap();
    assert!(self_copy.outgoing);
    assert_eq!(self_copy.peer_pubkey_hex, recipient.public_key().to_hex());
    assert_eq!(self_copy.content, content);
    assert!(unwrap_nip17_dm(&recipient, &publications[2].1).is_err());
    let stored = DmStore::open(&path, FIXTURE_PASSWORD)
        .unwrap()
        .messages_for_peer(&recipient.public_key().to_hex())
        .unwrap();
    assert_eq!(stored, [report.message]);
    assert_phase_order(
        &trace,
        &[
            "discovery",
            "approval_requested",
            "approved",
            "identity",
            "recipient_wrap",
            "self_wrap",
            "publish:wss://seed.example.com/",
            "stored",
        ],
    );
    assert_eq!(
        trace
            .phases
            .lock()
            .unwrap()
            .iter()
            .filter(|phase| *phase == "identity")
            .count(),
        1
    );
}

#[gpui::test]
fn send_m2_zero_recipient_acks_attempt_self_copy_before_error(cx: &mut gpui::TestAppContext) {
    let recipient = Keys::generate();
    let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["wss://seed.example.com".into()],
        vec![metadata],
    );
    trace
        .rejected_targets
        .lock()
        .unwrap()
        .push("wss://inbox.example.com/".into());
    cx.add_empty_window();
    let mut async_cx = cx.to_async();
    fixture_runtime().block_on(async {
        let (result, _) = answer_fixture_send(
            cx,
            &trace,
            send_dm(
                recipient.public_key().to_hex(),
                "negative recipient ACK".into(),
                &mut async_cx,
            ),
            "Send DM",
        )
        .await;
        assert_eq!(
            result.unwrap_err(),
            "No relay accepted the encrypted DM (1 failed)."
        );
    });
    let publications = trace.publications.lock().unwrap();
    assert_eq!(publications.len(), 2);
    assert_eq!(publications[0].0, "wss://inbox.example.com/");
    assert_eq!(publications[1].0, "wss://seed.example.com/");
    assert!(!path.exists());
}

#[gpui::test]
fn send_m2_recipient_sdk_error_exits_before_self_copy(cx: &mut gpui::TestAppContext) {
    let recipient = Keys::generate();
    // A valid public-host URL whose path the SDK's RelayUrl parser refuses.
    // All registration fails, so actual SDK send_event returns Err(no relays),
    // unlike negative ACKs which aggregate to Ok with zero successes.
    let sdk_refused = "wss://inbox.example.com/path/https://other.example.com";
    assert!(is_public_wss_relay(sdk_refused));
    assert!(nostr_sdk::prelude::RelayUrl::parse(sdk_refused).is_err());
    let metadata = inbox_event(&recipient, 1_700_000_000, &[sdk_refused]);
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["wss://seed.example.com".into()],
        vec![metadata],
    );
    cx.add_empty_window();
    let mut async_cx = cx.to_async();
    fixture_runtime().block_on(async {
        let (result, detail) = answer_fixture_send(
            cx,
            &trace,
            send_dm(
                recipient.public_key().to_hex(),
                "registration refusal".into(),
                &mut async_cx,
            ),
            "Send DM",
        )
        .await;
        assert!(detail.contains(sdk_refused));
        assert!(
            result
                .unwrap_err()
                .starts_with("Failed to send NIP-17 gift wrap:")
        );
    });
    assert_eq!(*trace.targets.lock().unwrap(), ["wss://seed.example.com/"]);
    assert!(trace.publications.lock().unwrap().is_empty());
    assert_phase_order(
        &trace,
        &["approved", "identity", "recipient_wrap", "self_wrap"],
    );
    assert!(!path.exists());
}

#[gpui::test]
fn send_m2_self_copy_rejection_preserves_recipient_success(cx: &mut gpui::TestAppContext) {
    let recipient = Keys::generate();
    let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["wss://seed.example.com".into()],
        vec![metadata],
    );
    trace
        .rejected_targets
        .lock()
        .unwrap()
        .push("wss://seed.example.com/".into());
    cx.add_empty_window();
    let mut async_cx = cx.to_async();
    fixture_runtime().block_on(async {
        let (result, _) = answer_fixture_send(
            cx,
            &trace,
            send_dm(
                recipient.public_key().to_hex(),
                "self-copy negative ACK".into(),
                &mut async_cx,
            ),
            "Send DM",
        )
        .await;
        let report = result.expect("self-copy relay failure must not erase recipient success");
        assert_eq!(report.relays_accepted, 1);
        assert_eq!(report.relays_failed, 0);
    });
    assert_eq!(trace.publications.lock().unwrap().len(), 2);
    assert!(path.exists());
    assert_phase_order(
        &trace,
        &[
            "publish:wss://inbox.example.com/",
            "publish:wss://seed.example.com/",
            "stored",
        ],
    );
}

#[gpui::test]
fn send_m2_self_copy_sdk_error_preserves_recipient_success_and_store(
    cx: &mut gpui::TestAppContext,
) {
    let recipient = Keys::generate();
    let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["wss://seed.example.com".into()],
        vec![metadata],
    );
    cx.update(|cx| {
        cx.global_mut::<DmFixtureBinding>()
            .resources
            .as_mut()
            .unwrap()
            .remove_self_copy_relays = true;
    });
    cx.add_empty_window();
    let mut async_cx = cx.to_async();
    let report = fixture_runtime().block_on(async {
        let (result, _) = answer_fixture_send(
            cx,
            &trace,
            send_dm(
                recipient.public_key().to_hex(),
                "self-copy SDK-state failure".into(),
                &mut async_cx,
            ),
            "Send DM",
        )
        .await;
        result.expect("self-copy SDK Err must retain recipient success")
    });
    assert_eq!(report.relays_accepted, 1);
    assert_eq!(report.relays_failed, 0);
    assert!(report.message.outgoing);
    let publications = trace.publications.lock().unwrap();
    assert_eq!(
        publications.len(),
        1,
        "no self-copy EVENT can be sent without relays"
    );
    assert_eq!(publications[0].0, "wss://inbox.example.com/");
    let delivered = unwrap_nip17_dm(&recipient, &publications[0].1)
        .unwrap()
        .unwrap();
    assert_eq!(delivered.rumor_id, report.message.rumor_id);
    assert_eq!(delivered.content, "self-copy SDK-state failure");
    let stored = DmStore::open(&path, FIXTURE_PASSWORD)
        .unwrap()
        .messages_for_peer(&recipient.public_key().to_hex())
        .unwrap();
    assert_eq!(stored, [report.message]);
    let error_phase = trace
        .phases
        .lock()
        .unwrap()
        .iter()
        .find(|phase| phase.starts_with("self_copy_sdk_error:"))
        .expect("actual SDK Err must enter the existing warning arm")
        .clone();
    assert!(
        error_phase.contains("relay/s not specified"),
        "{error_phase}"
    );
    assert_phase_order(
        &trace,
        &[
            "approved",
            "identity",
            "publish:wss://inbox.example.com/",
            "self_copy_relays_removed",
            &error_phase,
            "stored",
        ],
    );
    assert_eq!(
        *trace.targets.lock().unwrap(),
        ["wss://seed.example.com/", "wss://inbox.example.com/"]
    );
    assert_eq!(trace.live_halves.load(Ordering::SeqCst), 0);
    assert_eq!(trace.closed_sinks.load(Ordering::SeqCst), 2);
}

#[gpui::test]
fn send_m2_discovery_error_falls_back_to_seeds_before_cancel(cx: &mut gpui::TestAppContext) {
    let recipient = Keys::generate();
    let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["wss://seed.example.com".into()],
        vec![metadata],
    );
    cx.update(|cx| {
        cx.global_mut::<DmFixtureBinding>()
            .resources
            .as_mut()
            .unwrap()
            .fetch_max_events = Some(0)
    });
    cx.add_empty_window();
    let mut async_cx = cx.to_async();
    fixture_runtime().block_on(async {
        let (result, detail) = answer_fixture_send(
            cx,
            &trace,
            send_dm(
                recipient.public_key().to_hex(),
                "discovery error fallback".into(),
                &mut async_cx,
            ),
            "Cancel",
        )
        .await;
        assert!(result.unwrap_err().starts_with("Cancelled:"));
        assert!(detail.contains("Seed relays (fallback"));
        assert!(detail.contains("wss://seed.example.com"));
        assert!(!detail.contains("wss://inbox.example.com"));
    });
    assert_phase_order(
        &trace,
        &["discovery", "discovery_error", "approval_requested"],
    );
    assert!(!path.exists());
}

#[gpui::test]
fn send_m2_newest_invalid_metadata_does_not_select_older_valid_list(cx: &mut gpui::TestAppContext) {
    let recipient = Keys::generate();
    let older = inbox_event(&recipient, 1_700_000_000, &["wss://older.example.com"]);
    let newest = inbox_event(&recipient, 1_700_000_001, &["ws://127.0.0.1:9"]);
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["wss://seed.example.com".into()],
        vec![older, newest],
    );
    cx.add_empty_window();
    let mut async_cx = cx.to_async();
    fixture_runtime().block_on(async {
        let (result, detail) = answer_fixture_send(
            cx,
            &trace,
            send_dm(
                recipient.public_key().to_hex(),
                "newest-invalid fallback".into(),
                &mut async_cx,
            ),
            "Cancel",
        )
        .await;
        assert!(result.unwrap_err().starts_with("Cancelled:"));
        assert!(detail.contains("Seed relays (fallback"));
        assert!(!detail.contains("older.example.com"));
    });
    assert_phase_order(
        &trace,
        &["discovery", "discovery_events", "approval_requested"],
    );
    assert_eq!(*trace.targets.lock().unwrap(), ["wss://seed.example.com/"]);
    assert!(!path.exists());
}

#[gpui::test]
fn send_m2_missing_metadata_falls_back_and_can_deliver(cx: &mut gpui::TestAppContext) {
    let recipient = Keys::generate();
    let unrelated = inbox_event(
        &Keys::generate(),
        1_700_000_000,
        &["wss://unrelated.example.com"],
    );
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["wss://seed.example.com".into()],
        vec![unrelated],
    );
    cx.add_empty_window();
    let mut async_cx = cx.to_async();
    fixture_runtime().block_on(async {
        let (result, detail) = answer_fixture_send(
            cx,
            &trace,
            send_dm(
                recipient.public_key().to_hex(),
                "no metadata fallback".into(),
                &mut async_cx,
            ),
            "Send DM",
        )
        .await;
        assert_eq!(result.expect("fallback relay accepted").relays_accepted, 1);
        assert!(detail.contains("Seed relays (fallback"));
    });
    assert_phase_order(
        &trace,
        &[
            "discovery_empty",
            "approval_requested",
            "identity",
            "stored",
        ],
    );
    let publications = trace.publications.lock().unwrap();
    assert_eq!(publications.len(), 2);
    assert!(
        publications
            .iter()
            .all(|(target, _)| target == "wss://seed.example.com/")
    );
    assert!(path.exists());
}

#[test]
fn discovery_m2_timestamp_tie_uses_event_id_before_screening() {
    let keys = Keys::generate();
    let first = inbox_event(&keys, 1_700_000_000, &["wss://first.example.com"]);
    let second = inbox_event(&keys, 1_700_000_000, &["ws://127.0.0.1:9"]);
    let expected = if first.id > second.id {
        vec!["wss://first.example.com".to_string()]
    } else {
        Vec::new()
    };
    assert_eq!(
        extract_dm_inbox_relays(&[first.clone(), second.clone()]),
        expected
    );
    assert_eq!(extract_dm_inbox_relays(&[second, first]), expected);
}

#[gpui::test]
fn sync_m1_requires_fixture_before_native_resources(cx: &mut gpui::TestAppContext) {
    // No settings, Tokio runtime, keychain or store is initialized here.
    let error = futures::executor::block_on(sync_dms(&mut cx.to_async()))
        .expect_err("missing binding must refuse before native resource access");
    assert_eq!(error, "DM fixture resources are not bound.");
}

#[gpui::test]
fn sync_m1_rejects_forbidden_seeds_before_client_or_store(cx: &mut gpui::TestAppContext) {
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["ws://127.0.0.1:9".into(), "wss://2130706433".into()],
        Vec::new(),
    );
    let error = futures::executor::block_on(sync_dms(&mut cx.to_async()))
        .expect_err("DM admission must reject the shared guard's plain-WS exception");
    assert!(error.contains("No usable public wss://"), "{error}");
    assert!(trace.targets.lock().unwrap().is_empty());
    assert!(!path.exists());
    cx.update(|cx| assert!(cx.global::<DmFixtureBinding>().resources.is_some()));
}

#[gpui::test]
fn sync_m1_fetches_decrypts_and_stores_with_scoped_resources(cx: &mut gpui::TestAppContext) {
    let alice = Keys::generate();
    let bob = Keys::generate();
    let bob_pubkey = bob.public_key().to_hex();
    let (wrap, rumor_id, _) =
        wrap_nip17_dm(&alice, &bob.public_key(), "synthetic sync DM").expect("synthetic gift wrap");
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        bob,
        vec!["ws://127.0.0.1:9".into(), "wss://sync.example.com".into()],
        vec![wrap],
    );
    fixture_runtime().block_on(async {
        let report = sync_dms(&mut cx.to_async())
            .await
            .expect("actual sync workflow");
        assert_eq!(report.fetched_wraps, 1);
        assert_eq!(report.newly_stored, 1);
        assert!(report.failed_relays.is_empty());
        assert_eq!(report.threads.len(), 1);
        assert_eq!(
            report.threads[0].peer_pubkey_hex,
            alice.public_key().to_hex()
        );
        assert_fixture_disconnected(&trace).await;
    });
    assert_eq!(*trace.targets.lock().unwrap(), ["wss://sync.example.com/"]);
    let requests = trace.requests.lock().unwrap();
    let request = requests
        .iter()
        .find(|request| request[0] == "REQ" && request[2]["kinds"] == json!([1059]))
        .expect("SDK kind:1059 REQ");
    assert_eq!(request[2]["kinds"], json!([1059]));
    assert_eq!(request[2]["#p"], json!([bob_pubkey]));
    assert_eq!(request[2]["limit"], 100);
    let store = DmStore::open(&path, FIXTURE_PASSWORD).expect("reopen fixture SQLCipher store");
    let messages = store
        .messages_for_peer(&alice.public_key().to_hex())
        .expect("stored messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].rumor_id, rumor_id);
    assert_eq!(messages[0].content, "synthetic sync DM");
    assert!(!messages[0].outgoing);
    let error = futures::executor::block_on(sync_dms(&mut cx.to_async()))
        .expect_err("consumed invocation binding must not fall back to native resources");
    assert_eq!(error, "DM fixture resources are not bound.");
}

#[gpui::test]
fn sync_discovers_and_queries_own_kind_10050_inbox_relays(cx: &mut gpui::TestAppContext) {
    let alice = Keys::generate();
    let bob = Keys::generate();
    let inbox_event = EventBuilder::new(Kind::Custom(DM_INBOX_RELAYS_KIND), "")
        .tag(Tag::parse(["relay", "wss://inbox.example.com"]).expect("relay tag"))
        .finalize(&bob)
        .expect("kind:10050 event");
    let (wrap, rumor_id, _) =
        wrap_nip17_dm(&alice, &bob.public_key(), "delivered to inbox").expect("gift wrap");
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        bob,
        vec!["wss://seed.example.com".into()],
        vec![inbox_event, wrap],
    );
    fixture_runtime().block_on(async {
        let report = sync_dms(&mut cx.to_async())
            .await
            .expect("sync with kind:10050 discovery");
        assert_eq!(report.fetched_wraps, 1);
        assert_eq!(report.newly_stored, 1);
        assert_fixture_disconnected(&trace).await;
    });
    let targets = trace.targets.lock().unwrap().clone();
    assert!(
        targets.iter().any(|t| t == "wss://seed.example.com/"),
        "expected seed relay in {targets:?}"
    );
    assert!(
        targets.iter().any(|t| t == "wss://inbox.example.com/"),
        "expected discovered kind:10050 inbox relay in {targets:?}"
    );
    let store = DmStore::open(&path, FIXTURE_PASSWORD).expect("reopen store");
    let messages = store
        .messages_for_peer(&alice.public_key().to_hex())
        .expect("messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].rumor_id, rumor_id);
}

#[test]
fn dm_db_path_scopes_by_active_identity_pubkey() {
    let alice = Keys::generate().public_key();
    let bob = Keys::generate().public_key();
    let alice_path = dm_db_path_for_pubkey(&alice);
    let bob_path = dm_db_path_for_pubkey(&bob);
    assert_ne!(alice_path, bob_path);
    assert!(
        alice_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == format!("messages-{}.db", alice.to_hex()))
    );
}

#[gpui::test]
fn sync_m1_wrong_recipient_is_not_stored(cx: &mut gpui::TestAppContext) {
    let (wrap, _, _) = wrap_nip17_dm(
        &Keys::generate(),
        &Keys::generate().public_key(),
        "not ours",
    )
    .expect("gift wrap for someone else");
    let (_directory, path, trace) = bind_sync_fixture(
        cx,
        Keys::generate(),
        vec!["wss://sync.example.com".into()],
        vec![wrap],
    );
    fixture_runtime().block_on(async {
        let report = sync_dms(&mut cx.to_async())
            .await
            .expect("sync rejects unrelated event");
        assert_eq!(report.newly_stored, 0);
        assert!(report.threads.is_empty());
        assert_fixture_disconnected(&trace).await;
    });
    assert!(
        DmStore::open(&path, FIXTURE_PASSWORD)
            .unwrap()
            .list_threads()
            .unwrap()
            .is_empty()
    );
}

#[gpui::test]
fn sync_m1_fetch_error_disconnects_before_return(cx: &mut gpui::TestAppContext) {
    let bob = Keys::generate();
    let (wrap, _, _) = wrap_nip17_dm(&Keys::generate(), &bob.public_key(), "buffer failure")
        .expect("synthetic gift wrap");
    let (_directory, path, trace) =
        bind_sync_fixture(cx, bob, vec!["wss://sync.example.com".into()], vec![wrap]);
    cx.update(|cx| {
        cx.global_mut::<DmFixtureBinding>()
            .resources
            .as_mut()
            .unwrap()
            .fetch_max_events = Some(0);
    });
    fixture_runtime().block_on(async {
        let error = sync_dms(&mut cx.to_async())
            .await
            .expect_err("SDK buffer refusal");
        assert!(
            error.contains("Failed to fetch NIP-17 gift wraps:"),
            "{error}"
        );
        assert!(error.contains("too many fetched events"), "{error}");
        assert_fixture_disconnected(&trace).await;
    });
    assert!(!path.exists(), "fetch error must precede persistence");
}

#[test]
fn nip17_gift_wrap_round_trips_for_recipient_and_fails_for_third_party() {
    let alice = Keys::generate();
    let bob = Keys::generate();
    let eve = Keys::generate();

    let (wrap, rumor_id, _created_at) =
        wrap_nip17_dm(&alice, &bob.public_key(), "Meet at dawn (NIP-17)")
            .expect("gift wrap succeeds");
    assert_eq!(wrap.kind, Kind::GiftWrap);
    assert_ne!(
        wrap.pubkey,
        alice.public_key(),
        "ephemeral wrap pubkey hides sender"
    );

    let bob_msg = unwrap_nip17_dm(&bob, &wrap)
        .expect("bob unwraps")
        .expect("yields kind:14 DM");
    assert_eq!(bob_msg.rumor_id, rumor_id);
    assert_eq!(bob_msg.content, "Meet at dawn (NIP-17)");
    assert_eq!(bob_msg.sender_pubkey_hex, alice.public_key().to_hex());
    assert_eq!(bob_msg.peer_pubkey_hex, alice.public_key().to_hex());
    assert!(!bob_msg.outgoing);

    assert!(
        unwrap_nip17_dm(&eve, &wrap).is_err(),
        "unrelated third party must not decrypt NIP-44/NIP-59 gift wrap"
    );
}

#[test]
fn dm_store_encrypts_at_rest_with_sqlcipher_and_lists_threads() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("messages.db");
    let store = DmStore::open(&db_path, "strong-test-passphrase").expect("opens sqlcipher");
    let peer = Keys::generate().public_key().to_hex();
    let me = Keys::generate().public_key().to_hex();

    let m1 = DmMessage {
        rumor_id: "r1".into(),
        peer_pubkey_hex: peer.clone(),
        sender_pubkey_hex: peer.clone(),
        created_at: 100,
        content: "hello".into(),
        outgoing: false,
    };
    let m2 = DmMessage {
        rumor_id: "r2".into(),
        peer_pubkey_hex: peer.clone(),
        sender_pubkey_hex: me,
        created_at: 200,
        content: "hi back".into(),
        outgoing: true,
    };
    assert!(store.insert(&m1, Some("w1")).expect("insert m1"));
    assert!(!store.insert(&m1, Some("w1")).expect("idempotent m1"));
    assert!(store.insert(&m2, Some("w2")).expect("insert m2"));

    let threads = store.list_threads().expect("threads");
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].message_count, 2);
    assert_eq!(threads[0].last_message, "hi back");

    let msgs = store.messages_for_peer(&peer).expect("messages");
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].content, "hello");
    assert_eq!(msgs[1].content, "hi back");
    drop(store);

    // Opening with the wrong passphrase must fail.
    assert!(DmStore::open(&db_path, "wrong-passphrase").is_err());
}

#[test]
fn parse_recipient_pubkey_rejects_secret_keys() {
    let err = parse_recipient_pubkey("nsec1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq")
        .expect_err("nsec must be refused");
    assert!(err.contains("secret key"));
}

#[test]
fn canonical_admission_preserves_public_wss_and_refuses_reserved_forms() {
    for allowed in [
        "wss://relay.example.com",
        "wss://relay.primal.net",
        "wss://RELAY.example.com:443/path",
        "wss://8.8.8.8",
        "wss://[2606:4700:4700::1111]",
    ] {
        assert!(
            is_public_wss_relay(allowed),
            "public WSS rejected: {allowed}"
        );
    }
    // Canonical IP/reserved-name checks deliberately tighten the old
    // hand-parsed admission; translation policy matches the shared guard.
    for denied in [
        "ws://127.0.0.1:9",
        "ws://relay.example.com",
        "ws://relay.primal.net",
        "wss://user:pass@relay.example.com",
        "wss://user:pass@relay.primal.net",
        "wss://127.0.0.1:43301",
        "wss://10.0.0.1",
        "wss://192.168.1.5",
        "wss://169.254.169.254",
        "wss://[fd00::1]",
        "wss://127.1",
        "wss://2130706433",
        "wss://0x7f000001",
        "wss://[::ffff:127.0.0.1]",
        "wss://[64:ff9b::808:808]",
        "wss://[64:ff9b:1::808:808]",
        "wss://192.0.2.1",
        "wss://[2001:db8::1]",
        "wss://relay.local.",
        "wss://relay.internal",
        "wss://localhost.",
        "wss://relay.example.com:bad",
        "wss://[::1",
    ] {
        assert!(
            !is_public_wss_relay(denied),
            "unsafe DM relay admitted: {denied}"
        );
    }
}

#[test]
fn sync_m1_guard_refuses_private_dns_answer() {
    #[derive(Debug)]
    struct PrivateResolver(Arc<AtomicUsize>);

    impl hkask_mcp_server::nostr_transport::HostResolver for PrivateResolver {
        fn resolve<'a>(
            &'a self,
            host: &'a str,
            port: u16,
        ) -> BoxFuture<'a, std::io::Result<Vec<std::net::SocketAddr>>> {
            Box::pin(async move {
                assert_eq!(host, "sync.example.com");
                assert_eq!(port, 443);
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(vec!["127.0.0.1:9".parse().unwrap()])
            })
        }
    }

    let resolutions = Arc::new(AtomicUsize::new(0));
    let transport = hkask_mcp_server::nostr_transport::GuardedWebsocketTransport::with_resolver(
        Arc::new(PrivateResolver(resolutions.clone())),
        false,
    );
    let url = url::Url::parse("wss://sync.example.com").unwrap();
    assert!(is_public_wss_relay(url.as_str()));
    let error = fixture_runtime().block_on(async {
        match transport.connect(&url, None).await {
            Ok(_) => panic!("private DNS answer must be refused before dialing"),
            Err(error) => error,
        }
    });
    assert!(
        error.to_string().contains("non-public address 127.0.0.1"),
        "{error}"
    );
    assert_eq!(resolutions.load(Ordering::SeqCst), 1);
}

#[test]
fn extract_dm_inbox_relays_picks_newest_filters_ssrf_dedups_and_caps_at_three() {
    let keys = Keys::generate();
    let older = EventBuilder::new(Kind::Custom(DM_INBOX_RELAYS_KIND), "")
        .custom_created_at(nostr_sdk::prelude::Timestamp::from_secs(1_700_000_000))
        .tag(Tag::parse(["relay", "wss://old.example.com"]).expect("tag"))
        .finalize(&keys)
        .expect("sign older");
    let newer = EventBuilder::new(Kind::Custom(DM_INBOX_RELAYS_KIND), "")
        .custom_created_at(nostr_sdk::prelude::Timestamp::from_secs(1_700_000_500))
        .tag(Tag::parse(["relay", "ws://insecure.example.com"]).expect("tag"))
        .tag(Tag::parse(["relay", "wss://127.0.0.1:7447"]).expect("tag"))
        .tag(Tag::parse(["relay", "wss://10.0.0.5"]).expect("tag"))
        .tag(Tag::parse(["relay", "wss://inbox1.example.com/"]).expect("tag"))
        .tag(Tag::parse(["relay", "wss://INBOX1.example.com"]).expect("tag"))
        .tag(Tag::parse(["relay", "wss://inbox2.example.com"]).expect("tag"))
        .tag(Tag::parse(["relay", "wss://inbox3.example.com"]).expect("tag"))
        .tag(Tag::parse(["relay", "wss://inbox4.example.com"]).expect("tag"))
        .finalize(&keys)
        .expect("sign newer");

    let extracted = extract_dm_inbox_relays(&[older, newer]);
    assert_eq!(
        extracted,
        vec![
            "wss://inbox1.example.com".to_string(),
            "wss://inbox2.example.com".to_string(),
            "wss://inbox3.example.com".to_string(),
        ]
    );
}

#[test]
fn filter_public_wss_seed_relays_blocks_loopback_private_and_ws() {
    let filtered = filter_public_wss_seed_relays(&[
        "ws://127.0.0.1:7447".to_string(),
        "wss://169.254.169.254/".to_string(),
        "wss://10.0.0.5".to_string(),
        "wss://relay.example.com/".to_string(),
        "wss://RELAY.example.com".to_string(),
        "".to_string(),
    ]);
    assert_eq!(filtered, vec!["wss://relay.example.com".to_string()]);
}

// --- Signed assessment DM path -------------------------------------

mod won_fixtures {
    use hkask_nostr_signer::SecretKey;
    use hkask_won::{
        EventRef, Evidence, EvidenceKind, Offer, Outcome, RubricAuthority, RubricOutcome,
        RubricResult, Verdict, encode_offer, encode_rubric_result,
    };
    use nostr_sdk::prelude::{Keys, ToBech32};

    pub(super) fn signer() -> SecretKey {
        let keys = Keys::generate();
        let nsec = keys
            .secret_key()
            .to_bech32()
            .expect("generated nsec bech32");
        SecretKey::from_nsec(&nsec).expect("generated nsec parses")
    }

    pub(super) fn pubkey_hex(key: &SecretKey) -> String {
        hex::encode(key.x_only_public_key())
    }

    fn rubric_assessment() -> hkask_rubric::RubricAssessment {
        use hkask_rubric::{
            Assignment, Authority, Criterion, CriterionClass, CriterionRationale,
            DecisionRationale, ExecutionMode, ExecutionPlan, ExecutionStage, Finding, ProducedBy,
            RubricAssessment, Scale, Verdict as RubricVerdict, compute_decision,
        };

        let criteria = vec![Criterion {
            id: "r1".into(),
            class: CriterionClass::Gate,
            statement: "tests pass".into(),
            authority: Authority::Deterministic,
            weight: 0,
            tier: None,
            scale: Scale::Binary,
            evidence_rule: "CI output".into(),
            verifiability_risks: Vec::new(),
        }];
        let findings = vec![Finding {
            criterion_id: "r1".into(),
            verdict: RubricVerdict::Pass,
            authority: Authority::Deterministic,
            assessor: "evaluator".into(),
            produced_by: ProducedBy::Human,
            confirmed_by: Some("evaluator".into()),
            evidence_refs: vec!["git-commit".into()],
            note: "tests pass".into(),
            rating: None,
            judgment_delta: None,
        }];
        let decision = compute_decision(&criteria, &findings, None);
        let rationale = DecisionRationale {
            criterion_rationales: vec![CriterionRationale {
                criterion_id: "r1".into(),
                verdict: RubricVerdict::Pass,
                authority: Authority::Deterministic,
                assessor: "evaluator".into(),
                evidence_refs: vec!["git-commit".into()],
                explanation: "tests pass".into(),
                revision_guidance: String::new(),
                reinforcement_guidance: "keep the tests".into(),
            }],
            blocking_reasons: vec![],
            revision_guidance: vec![],
            future_work_guidance: vec!["keep the evidence".into()],
            confidence_basis: "deterministic gate passed".into(),
            residual_unknowns: vec![],
            declared_assumptions: vec![],
            advisory_flags: vec![],
            dispute_path: "human review".into(),
        };
        RubricAssessment {
            criteria,
            execution: ExecutionPlan {
                stage: ExecutionStage::HumanManaged,
                reviewer: Some("evaluator".into()),
                assignments: vec![Assignment {
                    criterion_id: "r1".into(),
                    authority: Authority::Deterministic,
                    mode: ExecutionMode::HumanRecorded,
                    assignee: "evaluator".into(),
                }],
                transitions: vec![],
            },
            findings,
            decision,
            rationale,
            limitations: vec!["fixture only; no repository bytes read".into()],
        }
    }

    pub(super) fn rubric_result(assessor: &str, submitter: &str) -> RubricResult {
        RubricResult {
            v: 1,
            verdict: Verdict::Satisfied,
            assessor: assessor.into(),
            submitter: submitter.into(),
            rubrics: vec![RubricOutcome {
                id: "r1".into(),
                outcome: Outcome::Pass,
                authority: RubricAuthority::Deterministic,
                evidence: vec![Evidence {
                    kind: EvidenceKind::GitCommit,
                    value: "01".repeat(20),
                }],
            }],
            assessment: rubric_assessment(),
            notes: Some("verified at the pinned commit".into()),
        }
    }

    pub(super) fn signed_rubric_event(
        signer: &SecretKey,
        result: &RubricResult,
        submitter_pubkey: &str,
    ) -> String {
        let submission_ref = EventRef {
            event_id: "11".repeat(32),
            coordinate: None,
            relay_hint: None,
            author_pubkey: Some(submitter_pubkey.into()),
        };
        let condition_ref = EventRef {
            event_id: "22".repeat(32),
            coordinate: Some(format!("39101:{}:condition-1", pubkey_hex(signer))),
            relay_hint: None,
            author_pubkey: Some(pubkey_hex(signer)),
        };
        let unsigned = encode_rubric_result(
            result,
            &submission_ref,
            &condition_ref,
            submitter_pubkey,
            &"33".repeat(32),
            &"44".repeat(32),
        )
        .expect("rubric result encodes");
        hkask_nostr_signer::sign_won_event(
            signer,
            unsigned.kind,
            1_700_000_000,
            unsigned.tags,
            &unsigned.content,
        )
        .expect("WoN event signs")
        .to_json()
    }

    pub(super) fn signed_offer_event(signer: &SecretKey) -> String {
        let signer_hex = pubkey_hex(signer);
        let condition_ref = EventRef {
            event_id: "ab".repeat(32),
            coordinate: Some(format!("39101:{signer_hex}:condition-1")),
            relay_hint: None,
            author_pubkey: Some(signer_hex.clone()),
        };
        let offer = Offer {
            v: 1,
            summary: "test offer".into(),
            expires_at: 1_767_225_600,
        };
        let unsigned =
            encode_offer(&offer, "offer-1", &condition_ref, &signer_hex).expect("offer encodes");
        hkask_nostr_signer::sign_won_event(
            signer,
            unsigned.kind,
            1_700_000_000,
            unsigned.tags,
            &unsigned.content,
        )
        .expect("WoN event signs")
        .to_json()
    }
}

use won_fixtures::{pubkey_hex, rubric_result, signed_offer_event, signed_rubric_event, signer};

#[test]
fn signed_assessment_dm_accepts_assessor_signed_rubric_result_for_submitter() {
    let assessor = signer();
    let submitter = signer();
    let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
    let json = signed_rubric_event(&assessor, &result, &pubkey_hex(&submitter));
    let recipient_npub = PublicKey::from_hex(&pubkey_hex(&submitter))
        .expect("submitter pubkey")
        .to_bech32()
        .expect("submitter npub");

    let verified = validate_signed_assessment_dm(&recipient_npub, &json)
        .expect("assessor-signed Rubric Result addressed to the submitter verifies");

    assert_eq!(verified.author_pubkey, pubkey_hex(&assessor));
    assert!(matches!(
        verified.event,
        hkask_won::WonEvent::RubricResult(decoded) if decoded == result
    ));
}

#[test]
fn signed_assessment_dm_rejects_wrong_signer() {
    let assessor = signer();
    let attacker = signer();
    let submitter = signer();
    let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
    // The event names `assessor` but is signed by a different key.
    let json = signed_rubric_event(&attacker, &result, &pubkey_hex(&submitter));

    let err = validate_signed_assessment_dm(&pubkey_hex(&submitter), &json)
        .expect_err("a Rubric Result signed by anyone other than its assessor is refused");

    assert!(err.contains("signer is not its assessor"), "{err}");
}

#[test]
fn signed_assessment_dm_rejects_wrong_recipient() {
    let assessor = signer();
    let submitter = signer();
    let other = signer();
    let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
    let json = signed_rubric_event(&assessor, &result, &pubkey_hex(&submitter));

    let err = validate_signed_assessment_dm(&pubkey_hex(&other), &json)
        .expect_err("a Rubric Result addressed to a different recipient is refused");

    assert!(
        err.contains("DM recipient is not the Rubric Result's submitter"),
        "{err}"
    );
}

#[test]
fn signed_assessment_dm_rejects_non_rubric_result_won_event() {
    let signer = signer();
    let json = signed_offer_event(&signer);

    let err = validate_signed_assessment_dm(&pubkey_hex(&signer), &json)
        .expect_err("a non-Rubric-Result WoN event is refused");

    assert!(err.contains("not a Rubric Result"), "{err}");
}

#[gpui::test]
async fn send_signed_event_dm_rejects_wrong_recipient_before_approval(
    cx: &mut gpui::TestAppContext,
) {
    let assessor = signer();
    let submitter = signer();
    let other = signer();
    let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
    let json = signed_rubric_event(&assessor, &result, &pubkey_hex(&submitter));
    let mut async_cx = cx.to_async();

    let err = send_signed_event_dm(
        pubkey_hex(&other),
        json,
        "summary".to_string(),
        &mut async_cx,
    )
    .await
    .expect_err("wrong recipient must fail before any approval prompt");

    assert!(
        err.contains("DM recipient is not the Rubric Result's submitter"),
        "{err}"
    );
}

#[gpui::test]
async fn send_signed_event_dm_rejects_non_rubric_result_before_approval(
    cx: &mut gpui::TestAppContext,
) {
    let signer = signer();
    let json = signed_offer_event(&signer);
    let mut async_cx = cx.to_async();

    let err = send_signed_event_dm(
        pubkey_hex(&signer),
        json,
        "summary".to_string(),
        &mut async_cx,
    )
    .await
    .expect_err("non-Rubric-Result WoN event must fail before any approval prompt");

    assert!(err.contains("not a Rubric Result"), "{err}");
}

#[gpui::test]
async fn assessment_dm_approval_requires_an_open_window(cx: &mut gpui::TestAppContext) {
    let recipient = Keys::generate().public_key();
    let mut async_cx = cx.to_async();

    let err = request_dm_approval(&mut async_cx, &recipient, "label", &[], "detail")
        .await
        .expect_err("no open window must refuse the send");

    assert!(
        err.contains("requires an open editor window for approval"),
        "{err}"
    );
}

#[test]
fn dm_store_rejects_nul_passphrase_before_creating_database() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("dm.db");
    let synthetic_passphrase = "bad\0passphrase";

    let error = match DmStore::open(&path, synthetic_passphrase) {
        Ok(_) => panic!("NUL passphrase must be refused"),
        Err(error) => error,
    };

    assert!(error.contains("NUL"), "the refusal names the NUL problem");
    assert!(
        !error.contains(synthetic_passphrase),
        "the refusal must not echo the passphrase"
    );
    assert!(!path.exists(), "refusal must not create the database file");
}
