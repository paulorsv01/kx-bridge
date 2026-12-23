//! One MQTT session: connect, then run until it breaks (protocol.md §4-§5).
//!
//! The session owns its socket because rumqttc's event loop has no hook for
//! the options that detect an unplugged printer (scope item 8). It uses
//! rumqttc's MQTT 3.1.1 codec.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt as _, StreamExt as _};
use kx_types::LinkReason;
use rumqttc::mqttbytes::QoS;
use rumqttc::mqttbytes::v4::{Codec, Connect, ConnectReturnCode, Packet, Publish, Subscribe};
use rustls_pki_types::ServerName;
use socket2::{SockRef, TcpKeepalive};
use tokio::net::{TcpSocket, TcpStream, lookup_host};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_rustls::client::TlsStream;
use tokio_util::codec::Framed;

use crate::MqttCredentials;

const CLIENT_ID: &str = "kx_bridge_rs";
const KEEP_ALIVE_S: u16 = 60;
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TLS_TIMEOUT: Duration = Duration::from_secs(5);
const CONNACK_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PACKET: usize = 8 * 1024 * 1024;

/// Silence after which the session sends a PINGREQ.
const PING_AFTER: Duration = Duration::from_secs(5);
/// Silence after which the printer counts as gone. Together with
/// `TCP_USER_TIMEOUT` (Linux) this keeps detection under 20 s (scope item 8).
/// Any inbound byte counts, so it does not depend on the printer answering
/// PINGREQ: poll replies arrive every 3 s.
const DEAD_AFTER: Duration = Duration::from_secs(15);

/// Why a connection attempt or a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken {
    pub reason: LinkReason,
    pub message: String,
}

impl Broken {
    pub fn new(reason: LinkReason, message: impl Into<String>) -> Self {
        Self { reason, message: message.into() }
    }

    fn dropped(message: impl Into<String>) -> Self {
        Self::new(LinkReason::SessionDropped, message)
    }
}

/// A publish on its way to the socket. `written` resolves once the frame was
/// handed to the kernel, and errors when the session died first.
pub struct Outgoing {
    pub topic: String,
    pub payload: Vec<u8>,
    pub written: oneshot::Sender<()>,
}

pub struct Endpoint<'a> {
    pub host: &'a str,
    pub port: u16,
    pub tls: Arc<rustls::ClientConfig>,
    pub credentials: &'a MqttCredentials,
    pub subscription: String,
}

pub struct Session {
    framed: Framed<TlsStream<TcpStream>, Codec>,
}

impl Session {
    /// TCP, TLS, CONNECT and SUBSCRIBE.
    pub async fn connect(endpoint: Endpoint<'_>) -> Result<Self, Broken> {
        let unreachable = |e: io::Error| Broken::new(LinkReason::Unreachable, e.to_string());
        let tcp = timeout(TCP_CONNECT_TIMEOUT, open_socket(endpoint.host, endpoint.port))
            .await
            .map_err(|_| Broken::new(LinkReason::Unreachable, "TCP connect timed out"))?
            .map_err(unreachable)?;
        // The printer's certificate names no host; the verifier pins it.
        let name = ServerName::try_from(endpoint.host.to_owned())
            .map_err(|_| Broken::new(LinkReason::Unreachable, format!("invalid host {:?}", endpoint.host)))?;
        let tls = timeout(TLS_TIMEOUT, tokio_rustls::TlsConnector::from(endpoint.tls).connect(name, tcp))
            .await
            .map_err(|_| Broken::new(LinkReason::TlsFailed, "TLS handshake timed out"))?
            .map_err(|e| Broken::new(LinkReason::TlsFailed, e.to_string()))?;

        let codec = Codec { max_incoming_size: MAX_PACKET, max_outgoing_size: MAX_PACKET };
        let mut session = Self { framed: Framed::new(tls, codec) };
        let mut connect = Connect::new(CLIENT_ID);
        connect.keep_alive = KEEP_ALIVE_S;
        connect.clean_session = true;
        connect.set_login(&endpoint.credentials.username, &endpoint.credentials.password);
        session.write(Packet::Connect(connect)).await?;
        let answer = timeout(CONNACK_TIMEOUT, session.framed.next())
            .await
            .map_err(|_| Broken::dropped("no CONNACK"))?
            .ok_or_else(|| Broken::dropped("closed before CONNACK"))?
            .map_err(|e| Broken::dropped(e.to_string()))?;
        match answer {
            Packet::ConnAck(ack) => match ack.code {
                ConnectReturnCode::Success => {}
                ConnectReturnCode::NotAuthorized | ConnectReturnCode::BadUserNamePassword => {
                    return Err(Broken::new(LinkReason::CredentialsRejected, "the printer refused the credentials"));
                }
                other => return Err(Broken::dropped(format!("CONNECT refused: {other:?}"))),
            },
            _ => return Err(Broken::dropped("expected CONNACK")),
        }
        let mut subscribe = Subscribe::new(endpoint.subscription, QoS::AtMostOnce);
        subscribe.pkid = 1;
        session.write(Packet::Subscribe(subscribe)).await?;
        Ok(session)
    }

    /// Pumps messages both ways until the session breaks. `poll` returns the
    /// queries of one poll tick.
    pub async fn run(
        mut self,
        outgoing: &mut mpsc::Receiver<Outgoing>,
        poll_interval: Duration,
        mut poll: impl FnMut() -> Vec<(String, Vec<u8>)>,
        mut on_publish: impl FnMut(&str, &[u8]),
    ) -> Broken {
        let mut ticks = tokio::time::interval(poll_interval);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_heard = Instant::now();
        let mut pinged = false;
        loop {
            let deadline = last_heard + if pinged { DEAD_AFTER } else { PING_AFTER };
            let result = tokio::select! {
                packet = self.framed.next() => match packet {
                    Some(Ok(packet)) => {
                        last_heard = Instant::now();
                        pinged = false;
                        if let Packet::Publish(publish) = packet {
                            on_publish(&publish.topic, &publish.payload);
                        }
                        Ok(())
                    }
                    Some(Err(e)) => Err(Broken::dropped(e.to_string())),
                    None => Err(Broken::dropped("the printer closed the connection")),
                },
                message = outgoing.recv() => match message {
                    Some(Outgoing { topic, payload, written }) => {
                        let result = self.publish(topic, payload).await;
                        if result.is_ok() {
                            let _ = written.send(());
                        }
                        result
                    }
                    None => Err(Broken::dropped("the link was shut down")),
                },
                _ = ticks.tick() => self.publish_all(poll()).await,
                () = sleep_until(deadline) => {
                    if pinged {
                        Err(Broken::dropped(format!("no data for {} s", DEAD_AFTER.as_secs())))
                    } else {
                        pinged = true;
                        self.write(Packet::PingReq).await
                    }
                }
            };
            if let Err(broken) = result {
                return broken;
            }
        }
    }

    async fn publish_all(&mut self, messages: Vec<(String, Vec<u8>)>) -> Result<(), Broken> {
        for (topic, payload) in messages {
            self.publish(topic, payload).await?;
        }
        Ok(())
    }

    async fn publish(&mut self, topic: String, payload: Vec<u8>) -> Result<(), Broken> {
        self.write(Packet::Publish(Publish::new(topic, QoS::AtMostOnce, payload))).await
    }

    async fn write(&mut self, packet: Packet) -> Result<(), Broken> {
        timeout(DEAD_AFTER, self.framed.send(packet))
            .await
            .map_err(|_| Broken::dropped("the socket accepts no data"))?
            .map_err(|e| Broken::dropped(e.to_string()))
    }
}

async fn open_socket(host: &str, port: u16) -> io::Result<TcpStream> {
    let address = lookup_host((host, port))
        .await?
        .find(|a| a.is_ipv4())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no IPv4 address"))?;
    let socket = TcpSocket::new_v4()?;
    let options = SockRef::from(&socket);
    let keepalive =
        TcpKeepalive::new().with_time(Duration::from_secs(5)).with_interval(Duration::from_secs(3)).with_retries(3);
    options.set_tcp_keepalive(&keepalive)?;
    // Without it a send in flight falls back to tcp_retries2, 13-30+ minutes.
    #[cfg(target_os = "linux")]
    options.set_tcp_user_timeout(Some(DEAD_AFTER))?;
    socket.set_nodelay(true)?;
    socket.connect(address).await
}
