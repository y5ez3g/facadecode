//! Connections kept open while another machine still waits on a result from this one.
//!
//! A `facade send -r` waits for its reply and a remote start waits for its start result over
//! the same connection the request came on. When only one machine can open that connection,
//! it must not close for being idle before the result arrives. Each side keeps its end until
//! the result is handed over or the wait ends; then the usual idle delay applies.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::network::RouteHold;

/// The longest a start result is waited for. The result normally arrives within the first
/// message's 30-second delivery; the hold ends as soon as it is handed over.
pub(crate) const START_RESULT_WAIT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct ResultWaits(Mutex<HashMap<String, oneshot::Sender<()>>>);

impl ResultWaits {
    /// Keeps `hold` until [`Self::release`] names `key`, or for at most `wait`.
    pub(crate) fn keep(&self, key: String, hold: RouteHold, wait: Duration) {
        let until = Instant::now() + wait;
        let (done, released) = oneshot::channel::<()>();
        {
            let mut waits = self.0.lock().unwrap();
            waits.retain(|_, done| !done.is_closed());
            waits.insert(key, done);
        }
        tokio::spawn(async move {
            let _hold = hold;
            tokio::select! {
                _ = released => {}
                () = tokio::time::sleep_until(until) => {}
            }
        });
    }

    pub(crate) fn release(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }
}

pub(crate) fn reply_key(origin_machine: &str, request_id: &str) -> String {
    format!("reply {origin_machine} {request_id}")
}

pub(crate) fn start_key(machine_id: &str, message_id: &str) -> String {
    format!("start {machine_id} {message_id}")
}
