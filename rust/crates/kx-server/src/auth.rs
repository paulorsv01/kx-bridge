//! Authentication.
//!
//! - Two static tokens, one per listener. A listener accepts only its own
//!   token: the other one is `403 forbidden`, anything else is
//!   `401 unauthorized`.
//! - `Authorization: Bearer <token>` or `X-Api-Key: <token>`, the header
//!   OrcaSlicer sends.
//! - Stream tokens for `<img>` and EventSource URLs, which cannot carry
//!   headers: HMACs bound to a scope and an expiry, accepted in `?token=` on
//!   the routes of their scope.

use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use kx_core::Surface;
use kx_types::{ProblemCode, StreamToken, StreamTokenScope, Timestamp};
use sha2::Sha256;

use crate::AppState;
use crate::error::{ApiError, OrcaError};

pub(crate) const STREAM_TOKEN_TTL: Duration = Duration::from_secs(5 * 60);

/// How a group of routes is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// The listener's token.
    Api,
    /// The listener's token, or a stream token of this scope.
    ApiOrStreamToken(StreamTokenScope),
    /// The listener's token, with errors in the shape OrcaSlicer reads.
    Moonraker,
}

/// What a listener accepts.
pub(crate) struct Auth {
    /// Signs stream tokens; random, so they end with the process.
    key: [u8; 32],
    own: Vec<u8>,
    other: Vec<u8>,
}

impl Auth {
    /// `own` opens this listener. `other` belongs to the other listener.
    pub(crate) fn new(own: &str, other: &str) -> Self {
        let mut auth = Self { key: rand::random(), own: Vec::new(), other: Vec::new() };
        auth.own = auth.tag(own);
        auth.other = auth.tag(other);
        auth
    }

    fn mac(&self, data: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::new_from_slice(&self.key).expect("HMAC accepts any key length");
        mac.update(data.as_bytes());
        mac
    }

    fn tag(&self, data: &str) -> Vec<u8> {
        self.mac(data).finalize().into_bytes().to_vec()
    }

    /// `verify_slice` compares in constant time.
    fn check(&self, presented: &str) -> Result<(), ProblemCode> {
        let mac = self.mac(presented);
        if mac.clone().verify_slice(&self.own).is_ok() {
            Ok(())
        } else if mac.verify_slice(&self.other).is_ok() {
            Err(ProblemCode::Forbidden)
        } else {
            Err(ProblemCode::Unauthorized)
        }
    }

    pub(crate) fn mint_stream_token(&self, scope: StreamTokenScope, now: Timestamp) -> StreamToken {
        let expires_at = now.saturating_add(STREAM_TOKEN_TTL);
        let payload = format!("{scope}.{}", expires_at.unix_millis());
        let signature = URL_SAFE_NO_PAD.encode(self.tag(&payload));
        StreamToken { token: format!("{payload}.{signature}"), expires_at }
    }

    pub(crate) fn verify_stream_token(&self, token: &str, scope: StreamTokenScope, now: Timestamp) -> bool {
        let verify = || {
            let (payload, signature) = token.rsplit_once('.')?;
            self.mac(payload).verify_slice(&URL_SAFE_NO_PAD.decode(signature).ok()?).ok()?;
            let (token_scope, expires) = payload.split_once('.')?;
            Some(token_scope == scope.as_str() && now.unix_millis() < expires.parse().ok()?)
        };
        verify().unwrap_or(false)
    }
}

fn presented_token(headers: &HeaderMap) -> Option<&str> {
    let text = |name| headers.get(name).and_then(|value: &axum::http::HeaderValue| value.to_str().ok());
    let bearer = text(header::AUTHORIZATION.as_str())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token);
    bearer.or_else(|| text("x-api-key")).map(str::trim)
}

fn check(state: &AppState, access: Access, request: &Request) -> Result<(), ProblemCode> {
    if let Some(presented) = presented_token(request.headers()) {
        return state.auth.check(presented);
    }
    // Stream tokens are URL-safe, so the raw query is enough.
    let token = request.uri().query().and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("token=")));
    match (access, token) {
        // Only the UI listener mints them.
        (Access::ApiOrStreamToken(scope), Some(token))
            if state.surface == Surface::Ui && state.auth.verify_stream_token(token, scope, state.clock.now()) =>
        {
            Ok(())
        }
        _ => Err(ProblemCode::Unauthorized),
    }
}

/// Route middleware enforcing `access`.
pub(crate) async fn require(
    State((state, access)): State<(AppState, Access)>,
    request: Request,
    next: Next,
) -> Response {
    let Err(code) = check(&state, access, &request) else { return next.run(request).await };
    let message = match code {
        ProblemCode::Forbidden => "this token belongs to the other listener",
        _ => "missing or invalid token",
    };
    if access == Access::Moonraker {
        let status = StatusCode::from_u16(code.http_status()).expect("the table holds valid statuses");
        OrcaError::new(status, message).into_response()
    } else {
        ApiError::new(code, message).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis).unwrap()
    }

    #[test]
    fn stream_tokens_are_bound_to_scope_expiry_and_process() {
        let auth = Auth::new("own", "other");
        let minted = auth.mint_stream_token(StreamTokenScope::Camera, at(1_000_000));
        assert_eq!(minted.expires_at, at(1_300_000));
        let camera = |token: &str, now| auth.verify_stream_token(token, StreamTokenScope::Camera, at(now));
        assert!(camera(&minted.token, 1_299_999));
        assert!(!camera(&minted.token, 1_300_000));
        assert!(!camera(&minted.token.replace("1300000", "9300000"), 1_000_000));
        assert!(!auth.verify_stream_token(&minted.token, StreamTokenScope::Stream, at(1_000_000)));
        let forged = minted.token.replace("camera", "stream");
        assert!(!auth.verify_stream_token(&forged, StreamTokenScope::Stream, at(1_000_000)));
        let restarted = Auth::new("own", "other");
        assert!(!restarted.verify_stream_token(&minted.token, StreamTokenScope::Camera, at(1_000_000)));
    }
}
