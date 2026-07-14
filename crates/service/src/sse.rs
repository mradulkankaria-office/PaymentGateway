//! Server-Sent Events manager — the Rust replacement for `sseManager.js`.
//!
//! Unlike the Node version (a single `{ orderId: res }` map), this uses a
//! `tokio::sync::broadcast` channel per order, so multiple browser tabs can
//! watch the same order and slow consumers can't block the sender.

use std::collections::HashMap; // order_no -> channel lookup
use std::sync::{Arc, Mutex}; // Arc = shared ownership; Mutex = interior mutability guarded by a lock

use tokio::sync::broadcast; // multi-producer, multi-consumer async fan-out channel

// Max messages buffered per channel before the oldest is dropped for lagging
// receivers. `const` is a compile-time constant; `usize` is the pointer-sized
// unsigned integer type used for sizes/counts.
const CHANNEL_CAPACITY: usize = 16;

// `Clone` lets AppState clone this cheaply (only the Arc handle is copied, not
// the map). `Default` gives us `SseManager::default()` -> an empty manager.
#[derive(Clone, Default)]
pub struct SseManager {
    // `Arc<Mutex<..>>` is the standard pattern for shared, mutable state across
    // threads/tasks: the Arc lets many clones point at the SAME HashMap, and the
    // Mutex ensures only one task mutates it at a time. Each map value is a
    // broadcast Sender that fans a String out to all subscribers of that order.
    inner: Arc<Mutex<HashMap<String, broadcast::Sender<String>>>>,
}

impl SseManager {
    /// Subscribe to updates for `order_no`, creating the channel if needed.
    // `&self` borrows immutably — mutation happens through the Mutex, not `self`.
    pub fn subscribe(&self, order_no: &str) -> broadcast::Receiver<String> {
        tracing::debug!(order_no, "SSE subscribe requested");
        // Acquire the lock. `.expect` panics only if a previous holder panicked
        // while holding it ("poisoned"); `mut` because we may insert below.
        let mut map = self.inner.lock().expect("sse mutex poisoned");
        // `entry(..).or_insert_with(..)` looks up the key and, only if absent,
        // lazily creates a new broadcast channel. `broadcast::channel` returns a
        // `(Sender, Receiver)` tuple; `.0` keeps just the Sender to store.
        let tx = map
            .entry(order_no.to_string())
            .or_insert_with(|| broadcast::channel(CHANNEL_CAPACITY).0);
        tracing::debug!(
            order_no,
            subscribers = tx.receiver_count(),
            "SSE channel ready; issuing receiver"
        );
        // Hand back a fresh Receiver bound to that Sender; each caller (browser
        // tab) gets its own receiver of the same broadcast.
        tx.subscribe()
    } // lock released here when `map` goes out of scope

    /// Push `data` to every subscriber of `order_no`. No-op if none are listening.
    pub fn send(&self, order_no: &str, data: String) {
        tracing::debug!(order_no, data_len = data.len(), "SSE send requested");
        let map = self.inner.lock().expect("sse mutex poisoned"); // read-only access, no `mut` needed
        // `match` on the Option returned by `get`: Some(sender) vs None.
        match map.get(order_no) {
            Some(tx) => {
                tracing::debug!(
                    order_no,
                    subscribers = tx.receiver_count(),
                    "SSE subscriber found; sending message"
                );
                // `send` errors only when there are zero receivers; we ignore
                // that with `let _ =` since "nobody listening" is acceptable.
                let _ = tx.send(data);
            }
            None => tracing::warn!(order_no, "SSE client not found for order"),
        }
    }
}
