//! `streamUpdates`: the UI's live feed.

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, HeaderName};
use axum::response::Sse;
use axum::response::sse::{Event, KeepAlive};
use futures::Stream;
use kx_core::{CoreHandle, CoreResult};
use kx_types::{EventsPage, EventsQuery};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};
use tokio::time::Instant;
use tokio_stream::wrappers::ReceiverStream;

use crate::AppState;
use crate::error::ApiError;
use crate::extract::Query;

const STATE_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Deserialize)]
pub(crate) struct StreamQuery {
    after: Option<String>,
}

pub(crate) async fn stream_updates(
    State(app): State<AppState>,
    Query(query): Query<StreamQuery>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    // A browser reconnects with the original URL and the header, which is newer.
    let resumed = headers.get(HeaderName::from_static("last-event-id")).and_then(|id| id.to_str().ok());
    let after = resumed.map(str::to_owned).or(query.after);
    // Read once before answering, so a malformed cursor is a problem response.
    let head = next_entry(&app.core, after.clone()).await?.cursor;
    let (sender, receiver) = mpsc::channel(16);
    tokio::spawn(feed(app.core.clone(), after.unwrap_or(head), sender));
    let keep_alive = KeepAlive::new().interval(Duration::from_secs(15)).text("keepalive");
    Ok(Sse::new(ReceiverStream::new(receiver)).keep_alive(keep_alive))
}

/// One entry at a time: the page's cursor is then that entry's SSE id.
async fn next_entry(core: &CoreHandle, after: Option<String>) -> CoreResult<EventsPage> {
    core.events_page(EventsQuery { after, limit: 1, ..EventsQuery::default() }).await
}

fn event(name: &str, data: &impl Serialize) -> Event {
    Event::default().event(name).json_data(data).expect("contract types serialize")
}

/// Runs until the client is gone.
async fn feed(core: CoreHandle, mut cursor: String, out: mpsc::Sender<Result<Event, Infallible>>) {
    let (mut state, mut log, mut jobs) = (core.subscribe_state(), core.subscribe_log(), core.subscribe_jobs());
    log.mark_changed();
    let mut message = event("state", &**state.borrow_and_update());
    loop {
        if out.send(Ok(message)).await.is_err() {
            return;
        }
        let state_due = Instant::now() + STATE_INTERVAL;
        message = loop {
            tokio::select! {
                () = out.closed() => return,
                changed = async { tokio::time::sleep_until(state_due).await; state.changed().await } => {
                    if changed.is_err() {
                        return;
                    }
                    break event("state", &**state.borrow_and_update());
                }
                changed = log.changed() => {
                    if changed.is_err() || !send_log(&core, &mut cursor, &out).await {
                        return;
                    }
                }
                job = jobs.recv() => match job {
                    Ok(job) => if out.send(Ok(event("job", &job))).await.is_err() { return },
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                },
            }
        };
    }
}

/// Sends every entry after `cursor`. `false` ends the stream.
async fn send_log(core: &CoreHandle, cursor: &mut String, out: &mpsc::Sender<Result<Event, Infallible>>) -> bool {
    loop {
        let page = match next_entry(core, Some(cursor.clone())).await {
            Ok(page) => page,
            Err(error) => {
                tracing::error!(%error, "cannot read the event log");
                return false;
            }
        };
        *cursor = page.cursor;
        for entry in &page.events {
            if out.send(Ok(event("log", entry).id(cursor.clone()))).await.is_err() {
                return false;
            }
        }
        if !page.has_more {
            return true;
        }
    }
}
