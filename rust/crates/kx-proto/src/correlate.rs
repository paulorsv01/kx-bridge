//! Request/reply correlation (protocol.md §8.6).
//!
//! Two rules, kept apart on purpose:
//! - **Success needs a msgid match.** A report without a msgid updates state
//!   and never confirms a waiting request (scope item 5).
//! - **A rejection may be attributed without a msgid**, but only when exactly
//!   one request of that `type/action` is in flight. A refused
//!   `multiColorBox/setInfo` has its own shape and goes to the last `setInfo`
//!   sent within 10 s (scope item 19).

use kx_core::ports::{CommandRejection, RequestId};
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::wire::{Message, ReplyPolicy};

const SET_INFO: &str = "multiColorBox/setInfo";

/// What a waiting `send` learns.
pub type Reply = Result<(), CommandRejection>;

struct InFlight {
    id: RequestId,
    command: &'static str,
    slot_index: Option<u8>,
    attribute_without_msgid: bool,
    expires_at: Instant,
    waiter: Option<oneshot::Sender<Reply>>,
}

/// The requests whose replies can still be attributed.
#[derive(Default)]
pub struct Correlator {
    in_flight: Vec<InFlight>,
}

impl Correlator {
    /// Tracks a request until its attribution window closes. The receiver
    /// resolves on an attributable reply; it errors when the window closes.
    pub fn track(
        &mut self,
        id: RequestId,
        command: &'static str,
        slot_index: Option<u8>,
        policy: ReplyPolicy,
        now: Instant,
    ) -> oneshot::Receiver<Reply> {
        self.expire(now);
        let (tx, rx) = oneshot::channel();
        self.in_flight.push(InFlight {
            id,
            command,
            slot_index,
            attribute_without_msgid: policy.attribute_without_msgid,
            expires_at: now + policy.window,
            waiter: Some(tx),
        });
        rx
    }

    /// Drops a request that was never published.
    pub fn forget(&mut self, id: &RequestId) {
        self.in_flight.retain(|r| &r.id != id);
    }

    /// Drops everything in flight (the session ended).
    pub fn clear(&mut self) {
        self.in_flight.clear();
    }

    /// Applies an inbound message. Returns the rejection when the message is
    /// a failure attributable to one request; that message is then an answer,
    /// not a state report. Each request is rejected at most once.
    pub fn on_message(&mut self, message: &Message, now: Instant) -> Option<CommandRejection> {
        self.expire(now);
        if let Some(msgid) = &message.msgid
            && let Some(index) = self.in_flight.iter().position(|r| &r.id.0 == msgid)
        {
            if message.is_failure() {
                return Some(self.reject(index, message));
            }
            // Stay tracked: a failure may still follow an early ACK.
            if let Some(waiter) = self.in_flight[index].waiter.take() {
                let _ = waiter.send(Ok(()));
            }
            return None;
        }
        if message.is_set_info_refusal() {
            let index = self.in_flight.iter().rposition(|r| r.command == SET_INFO)?;
            return Some(self.reject(index, message));
        }
        if message.msgid.is_some() || !message.is_failure() {
            return None;
        }
        let name = format!("{}/{}", message.msg_type, message.action.as_deref()?);
        let mut candidates =
            self.in_flight.iter().enumerate().filter(|(_, r)| r.attribute_without_msgid && r.command == name);
        match (candidates.next(), candidates.next()) {
            (Some((index, _)), None) => Some(self.reject(index, message)),
            (Some(_), Some(_)) => {
                tracing::warn!(command = %name, code = ?message.code, "failure without msgid while several requests are in flight; attributed to none");
                None
            }
            _ => None,
        }
    }

    fn reject(&mut self, index: usize, message: &Message) -> CommandRejection {
        let request = self.in_flight.remove(index);
        let rejection = CommandRejection {
            request_id: request.id,
            command: request.command,
            printer_code: message.failure_code(),
            message: message.msg.clone(),
            slot_index: request.slot_index,
        };
        if let Some(waiter) = request.waiter {
            let _ = waiter.send(Err(rejection.clone()));
        }
        rejection
    }

    fn expire(&mut self, now: Instant) {
        self.in_flight.retain(|r| r.expires_at > now);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use kx_core::ports::Command;
    use kx_types::ColorHex;
    use serde_json::{Value, json};

    use super::*;
    use crate::wire::{decode_message, encode_command};

    fn message(suffix: &str, payload: Value) -> Message {
        let topic = format!("anycubic/anycubicCloud/v1/printer/public/20030/dev/{suffix}");
        decode_message(&topic, payload.to_string().as_bytes()).unwrap()
    }

    fn track(c: &mut Correlator, id: &str, command: &Command, now: Instant) -> oneshot::Receiver<Reply> {
        let request = encode_command(command);
        let slot = match command {
            Command::SetSlotInfo { slot_index, .. } => Some(*slot_index),
            _ => None,
        };
        c.track(RequestId(id.into()), request.name, slot, request.policy, now)
    }

    fn pause() -> Command {
        Command::PrintPause { task_id: "7".into() }
    }

    fn set_info(slot_index: u8) -> Command {
        Command::SetSlotInfo { box_id: -1, slot_index, material: "PLA".into(), color: ColorHex::from_rgb(1, 2, 3) }
    }

    /// Scope item 5: a spontaneous report must not confirm a pending pause.
    #[tokio::test]
    async fn a_report_without_msgid_never_confirms_a_request() {
        let mut c = Correlator::default();
        let now = Instant::now();
        let mut rx = track(&mut c, "a", &pause(), now);
        let pushed =
            message("print/report", json!({"type": "print", "action": "pause", "state": "printing", "code": 200}));
        assert_eq!(c.on_message(&pushed, now), None);
        assert!(rx.try_recv().is_err(), "still waiting");

        let echoed = message("print/report", json!({"type": "print", "action": "pause", "msgid": "a", "code": 200}));
        assert_eq!(c.on_message(&echoed, now), None);
        assert_eq!(rx.try_recv(), Ok(Ok(())));
    }

    /// Scope item 5: with one candidate the failure is attributed, with two
    /// it is attributed to neither.
    #[tokio::test]
    async fn a_failure_without_msgid_needs_exactly_one_candidate() {
        let refused = message("print/report", json!({"type": "print", "action": "pause", "code": 10112, "msg": "no"}));
        let now = Instant::now();

        let mut c = Correlator::default();
        let mut rx = track(&mut c, "a", &pause(), now);
        let rejection = c.on_message(&refused, now).expect("attributed");
        assert_eq!((rejection.request_id.0.as_str(), rejection.printer_code), ("a", Some(10112)));
        assert_eq!(rx.try_recv(), Ok(Err(rejection)));
        assert_eq!(c.on_message(&refused, now), None, "a duplicate delivery rejects nothing");

        let mut c = Correlator::default();
        let (_a, _b) = (track(&mut c, "a", &pause(), now), track(&mut c, "b", &pause(), now));
        assert_eq!(c.on_message(&refused, now), None);
    }

    /// Scope items 19 and 48a: each refused `setInfo` is its own rejection
    /// with its slot, and a refusal with none in flight is nobody's.
    #[tokio::test]
    async fn a_refused_set_info_goes_to_the_last_one_sent() {
        let refused = message(
            "multiColorBox/report",
            json!({"type": "multiColorBox", "state": "failed", "code": 10501, "data": []}),
        );
        let now = Instant::now();
        let mut c = Correlator::default();
        assert_eq!(c.on_message(&refused, now), None);
        for (id, slot) in [("a", 1), ("b", 3)] {
            let _rx = track(&mut c, id, &set_info(slot), now);
            let rejection = c.on_message(&refused, now).expect("attributed");
            assert_eq!(rejection.request_id.0, id);
            assert_eq!(rejection.slot_index, Some(slot));
            assert_eq!(rejection.printer_code, Some(10501));
        }
    }

    /// A late failure must not hit a request whose window closed.
    #[tokio::test]
    async fn attribution_stops_when_the_window_closes() {
        let refused = message("multiColorBox/report", json!({"state": "failed", "data": []}));
        let now = Instant::now();
        let mut c = Correlator::default();
        let _rx = track(&mut c, "a", &set_info(0), now);
        assert_eq!(c.on_message(&refused, now + Duration::from_secs(11)), None);
    }
}
