//! [`KobraLink`]: the connection supervisor, the request API and inbound
//! dispatch (protocol.md §4-§8).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use kx_core::ports::{
    BoxFuture, Clock, Command, CommandOutcome, CommandRejection, Inbound, LinkError, PrinterLink, Report, RequestId,
    SentCommand, StorageEntry, UploadError, UploadRequest,
};
use kx_types::{Link, LinkReason, LinkStatus};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};

use crate::correlate::Correlator;
use crate::session::{Broken, Endpoint, Outgoing, Session};
use crate::wire::{self, Envelope, Message, Request, Topics};
use crate::{MqttCredentials, ProtoConfig, ProtoError, credentials, tls, upload};

/// Reconnect delays (scope item 7); the last one repeats forever.
const BACKOFF: [Duration; 6] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];
/// A session shorter than this does not reset the backoff, so a printer that
/// accepts and drops us at once is not hammered every 2 s.
const STABLE_SESSION: Duration = Duration::from_secs(30);
/// Failures logged at WARN before the log goes quiet.
const LOUD_FAILURES: usize = 5;
const REPORT_BUFFER: usize = 1024;
/// More pages than any printer storage holds; stops a printer that ignores
/// `page_num` from looping us forever.
const MAX_PAGES: u32 = 50;

/// The printer link. Owns one supervisor task, stopped on drop.
pub struct KobraLink {
    shared: Arc<Shared>,
    supervisor: JoinHandle<()>,
}

impl Drop for KobraLink {
    fn drop(&mut self) {
        self.supervisor.abort();
    }
}

struct Shared {
    config: ProtoConfig,
    clock: Arc<dyn Clock>,
    link: watch::Sender<Link>,
    reports: broadcast::Sender<Inbound>,
    print_polling: AtomicBool,
    state: Mutex<State>,
    /// File actions run one at a time: their answers are matched by action
    /// only, so two overlapping ones could swap answers (scope item 6).
    file_actions: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
    /// Present only while online.
    online: Option<Online>,
    correlator: Correlator,
    file_waiter: Option<(&'static str, oneshot::Sender<Message>)>,
    upload_url: Option<String>,
}

struct Online {
    outgoing: mpsc::Sender<Outgoing>,
    topics: Topics,
}

impl KobraLink {
    /// Validates the configuration and starts the supervisor. Returns at once;
    /// the link reports `connecting` until the first CONNACK.
    pub fn start(config: ProtoConfig, clock: Arc<dyn Clock>) -> Result<Self, ProtoError> {
        let tls = tls::client_config(&config)?;
        if config.poll_interval.is_zero() {
            return Err(ProtoError::Config("poll_interval must be positive".into()));
        }
        let since = clock.now();
        let shared = Arc::new(Shared {
            config,
            clock,
            link: watch::Sender::new(Link { status: LinkStatus::Connecting, reason: None, since, message: None }),
            reports: broadcast::Sender::new(REPORT_BUFFER),
            print_polling: AtomicBool::new(false),
            state: Mutex::default(),
            file_actions: tokio::sync::Mutex::default(),
        });
        let supervisor = tokio::spawn(supervise(shared.clone(), tls));
        Ok(Self { shared, supervisor })
    }
}

/// What a session needs to authenticate and address its topics.
struct Identity {
    credentials: MqttCredentials,
    topics: Topics,
}

/// The only owner of the connection (protocol.md §5).
///
/// While the refused credentials are being fetched again the link is
/// `connecting` with reason `credentials_rejected`; it becomes `offline` with
/// that reason only when fresh ones are refused too, which is what raises the
/// error (scope item 9).
async fn supervise(shared: Arc<Shared>, tls: Arc<rustls::ClientConfig>) {
    let mut failures = 0;
    let mut identity = shared.configured_identity();
    loop {
        let started = Instant::now();
        let broken = shared.attempt(&tls, &mut identity).await;
        shared.go_offline();
        if started.elapsed() >= STABLE_SESSION {
            failures = 0;
        }
        let delay = BACKOFF[failures.min(BACKOFF.len() - 1)];
        failures += 1;
        if failures <= LOUD_FAILURES {
            tracing::warn!(reason = %broken.reason, message = %broken.message, retry_in = ?delay, "printer link down");
        } else {
            tracing::debug!(reason = %broken.reason, message = %broken.message, retry_in = ?delay, "printer link down");
        }
        shared.set_link(LinkStatus::Offline, Some(&broken));
        sleep(delay).await;
        shared.set_link(LinkStatus::Connecting, Some(&broken));
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("link state lock")
    }

    fn set_link(&self, status: LinkStatus, broken: Option<&Broken>) {
        let link = Link {
            status,
            reason: broken.map(|b| b.reason),
            since: self.clock.now(),
            message: broken.map(|b| b.message.clone()),
        };
        self.link.send_replace(link);
    }

    fn configured_identity(&self) -> Option<Identity> {
        let credentials = self.config.credentials.clone()?;
        let device_id = self.config.device_id.clone()?;
        Some(Identity { credentials, topics: Topics::new(&self.config.mode_id, device_id) })
    }

    async fn fetch_identity(&self) -> Result<Identity, Broken> {
        let config = &self.config;
        let fetched = credentials::fetch(&config.host, config.http_port, self.clock.now().unix_millis())
            .await
            .map_err(|e| Broken::new(LinkReason::Unreachable, e.to_string()))?;
        let device_id = config.device_id.clone().unwrap_or(fetched.device_id);
        let credentials = MqttCredentials { username: fetched.username, password: fetched.password };
        Ok(Identity { credentials, topics: Topics::new(&config.mode_id, device_id) })
    }

    /// Connects and runs one session. Returns why it ended.
    async fn attempt(self: &Arc<Self>, tls: &Arc<rustls::ClientConfig>, identity: &mut Option<Identity>) -> Broken {
        let mut fresh = false;
        loop {
            if identity.is_none() {
                match self.fetch_identity().await {
                    Ok(fetched) => *identity = Some(fetched),
                    Err(broken) => return broken,
                }
                fresh = true;
            }
            let current = identity.as_ref().expect("identity was just set");
            let endpoint = Endpoint {
                host: &self.config.host,
                port: self.config.mqtt_port,
                tls: tls.clone(),
                credentials: &current.credentials,
                subscription: current.topics.subscription(),
            };
            match Session::connect(endpoint).await {
                Ok(session) => return self.run(session, current.topics.clone()).await,
                Err(broken) if broken.reason == LinkReason::CredentialsRejected => {
                    *identity = None;
                    if fresh {
                        return broken;
                    }
                    tracing::warn!("the printer refused the credentials; fetching them again");
                    self.set_link(LinkStatus::Connecting, Some(&broken));
                }
                Err(broken) => return broken,
            }
        }
    }

    async fn run(self: &Arc<Self>, session: Session, topics: Topics) -> Broken {
        let (outgoing, mut queue) = mpsc::channel(64);
        self.state().online = Some(Online { outgoing, topics: topics.clone() });
        self.set_link(LinkStatus::Online, None);
        tracing::info!("printer link online");
        let poll = || {
            let mut names = vec!["info/query", "multiColorBox/getInfo"];
            if self.print_polling.load(Ordering::Relaxed) {
                names.push("print/query");
            }
            names.into_iter().map(|name| self.encode(&topics, &wire::query(name), &new_request_id())).collect()
        };
        let on_publish = |topic: &str, payload: &[u8]| self.dispatch(topic, payload);
        session.run(&mut queue, self.config.poll_interval, poll, on_publish).await
    }

    fn go_offline(&self) {
        let mut state = self.state();
        state.online = None;
        state.correlator.clear();
        state.file_waiter = None;
    }

    fn encode(&self, topics: &Topics, request: &Request, id: &RequestId) -> (String, Vec<u8>) {
        let envelope = Envelope {
            msg_type: request.msg_type(),
            action: request.action(),
            msgid: &id.0,
            timestamp: self.clock.now().unix_millis(),
            data: &request.data,
        };
        (topics.publish(request.family, request.msg_type()), envelope.to_bytes())
    }

    /// Hands a request to the session and waits until it was written. Fails at
    /// once while offline (scope item 11).
    async fn publish(&self, request: &Request, id: &RequestId) -> Result<(), LinkError> {
        let (written, was_written) = oneshot::channel();
        {
            let state = self.state();
            let online = state.online.as_ref().ok_or(LinkError::Offline)?;
            let (topic, payload) = self.encode(&online.topics, request, id);
            online.outgoing.try_send(Outgoing { topic, payload, written }).map_err(|e| match e {
                mpsc::error::TrySendError::Closed(_) => LinkError::Offline,
                mpsc::error::TrySendError::Full(_) => LinkError::Transport("too many queued commands".into()),
            })?;
        }
        was_written.await.map_err(|_| LinkError::Offline)
    }

    /// Runs on the session task for every inbound message; never waits.
    fn dispatch(&self, topic: &str, payload: &[u8]) {
        let message = match wire::decode_message(topic, payload) {
            Ok(message) => message,
            Err(error) => {
                tracing::warn!(%error, bytes = payload.len(), "dropping an inbound message");
                return;
            }
        };
        let rejection = {
            let mut state = self.state();
            if let Some(url) = wire::upload_url(&message) {
                state.upload_url = Some(url);
            }
            // `code: 0` is the empty ACK; the real answer follows.
            if message.suffix == "file/report"
                && message.code != Some(0)
                && let Some((name, _)) = &state.file_waiter
                && name.split_once('/').map(|(_, action)| action) == message.action.as_deref()
                && let Some((_, waiter)) = state.file_waiter.take()
            {
                let _ = waiter.send(message.clone());
            }
            state.correlator.on_message(&message, Instant::now())
        };
        let report = match rejection {
            Some(rejection) => {
                tracing::warn!(command = rejection.command, code = ?rejection.printer_code, message = ?rejection.message, "the printer rejected a command");
                Report::Rejection(rejection)
            }
            None if message.is_set_info_refusal() => {
                tracing::warn!(code = ?message.code, "a slot edit was refused, but none is in flight");
                return;
            }
            None => wire::decode_report(&message),
        };
        self.emit(message.msgid.map(RequestId), report);
    }

    fn emit(&self, msgid: Option<RequestId>, report: Report) {
        // An error only means nobody is listening yet.
        let _ = self.reports.send(Inbound { received_at: self.clock.now(), msgid, report });
    }

    async fn send(&self, command: Command) -> Result<CommandOutcome, LinkError> {
        let request = wire::encode_command(&command);
        let id = new_request_id();
        let slot_index = match &command {
            Command::SetSlotInfo { slot_index, .. } => Some(*slot_index),
            _ => None,
        };
        // Tracked before the publish: the answer may arrive before we resume.
        let reply = self.state().correlator.track(id.clone(), request.name, slot_index, request.policy, Instant::now());
        if let Err(error) = self.publish(&request, &id).await {
            self.state().correlator.forget(&id);
            return Err(error);
        }
        tracing::info!(command = request.name, "command published");
        let sent = SentCommand { request_id: id, command: request.name, sent_at: self.clock.now() };
        let Some(wait) = request.policy.wait else {
            return Ok(CommandOutcome::Published(sent));
        };
        match timeout(wait, reply).await {
            Ok(Ok(Ok(()))) => Ok(CommandOutcome::Confirmed(sent)),
            Ok(Ok(Err(rejection))) => Err(LinkError::Rejected(rejection)),
            // No answer, or the session ended after the publish.
            Ok(Err(_)) | Err(_) => Ok(CommandOutcome::Unconfirmed(sent)),
        }
    }

    /// Runs one file action and returns its `file/report`.
    async fn file_action(&self, request: Request) -> Result<Message, LinkError> {
        let _turn = self.file_actions.lock().await;
        let id = new_request_id();
        let (tx, answer) = oneshot::channel();
        self.state().file_waiter = Some((request.name, tx));
        let result = async {
            self.publish(&request, &id).await?;
            match timeout(wire::FILE_ACTION_TIMEOUT, answer).await {
                Ok(answer) => answer.map_err(|_| LinkError::Offline),
                Err(_) => Err(LinkError::Timeout { command: request.name, timeout: wire::FILE_ACTION_TIMEOUT }),
            }
        }
        .await;
        self.state().file_waiter = None;
        let message = result?;
        if message.is_failure() {
            let rejection = CommandRejection {
                request_id: id.clone(),
                command: request.name,
                printer_code: message.failure_code(),
                message: message.msg.clone(),
                slot_index: None,
            };
            self.emit(Some(id), Report::Rejection(rejection.clone()));
            return Err(LinkError::Rejected(rejection));
        }
        Ok(message)
    }

    async fn list_storage(&self) -> Result<Vec<StorageEntry>, LinkError> {
        let mut entries: Vec<StorageEntry> = Vec::new();
        for page in 1..=MAX_PAGES {
            let message = self.file_action(wire::list_local(page)).await?;
            let (records, count) = wire::storage_page(message.payload.get("data").unwrap_or(&Value::Null));
            let known = entries.len();
            for record in records {
                if !entries.iter().any(|e| e.filename == record.filename) {
                    entries.push(record);
                }
            }
            // A full page with nothing new means the firmware ignores page_num.
            if count < wire::LIST_PAGE_SIZE || entries.len() == known {
                break;
            }
        }
        Ok(entries)
    }

    async fn upload(&self, request: UploadRequest) -> Result<(), UploadError> {
        let url = {
            let state = self.state();
            if state.online.is_none() {
                return Err(UploadError::Offline);
            }
            state.upload_url.clone().ok_or(UploadError::NoUploadUrl)?
        };
        let token = upload::session_token(&url).ok_or(UploadError::NoUploadUrl)?;
        upload::upload(&self.config.host, self.config.http_port, token, &request).await
    }
}

fn new_request_id() -> RequestId {
    RequestId(uuid::Uuid::new_v4().to_string())
}

impl PrinterLink for KobraLink {
    fn link(&self) -> watch::Receiver<Link> {
        self.shared.link.subscribe()
    }

    fn reports(&self) -> broadcast::Receiver<Inbound> {
        self.shared.reports.subscribe()
    }

    fn send(&self, command: Command) -> BoxFuture<'_, Result<CommandOutcome, LinkError>> {
        Box::pin(self.shared.send(command))
    }

    fn list_storage(&self) -> BoxFuture<'_, Result<Vec<StorageEntry>, LinkError>> {
        Box::pin(self.shared.list_storage())
    }

    fn delete_from_storage(&self, printer_filename: String) -> BoxFuture<'_, Result<(), LinkError>> {
        Box::pin(async move { self.shared.file_action(wire::delete_batch(&printer_filename)).await.map(|_| ()) })
    }

    fn upload(&self, request: UploadRequest) -> BoxFuture<'_, Result<(), UploadError>> {
        Box::pin(self.shared.upload(request))
    }

    fn set_print_polling(&self, active: bool) {
        self.shared.print_polling.store(active, Ordering::Relaxed);
    }
}
