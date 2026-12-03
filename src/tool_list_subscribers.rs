// SPDX-License-Identifier: AGPL-3.0-only

//! Active `subscriptions/listen` streams (protocol 2026-07-28) that accepted
//! `notifications/tools/list_changed`.
//!
//! The registry is shared by the MCP server, which adds a sink for each open
//! listen request, and the official bridge, which notifies every sink when its
//! tools come back. The lock is held only to copy or edit the list, never
//! across an `.await`.

use std::sync::{Arc, Mutex, MutexGuard};

use rmcp::service::{SubscriptionSendError, SubscriptionSink};

#[derive(Clone, Default)]
pub(crate) struct ToolListSubscribers {
    inner: Arc<Mutex<Registry>>,
}

#[derive(Default)]
struct Registry {
    next_key: u64,
    sinks: Vec<(u64, SubscriptionSink)>,
}

impl std::fmt::Debug for ToolListSubscribers {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ToolListSubscribers")
            .field("active", &self.len())
            .finish()
    }
}

/// Removes its sink from the registry when dropped, including when the
/// `listen` future is dropped before it returns.
pub(crate) struct Registration {
    subscribers: ToolListSubscribers,
    key: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.subscribers.remove(self.key);
    }
}

impl ToolListSubscribers {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Registers a sink until the returned guard is dropped.
    pub(crate) fn register(&self, sink: SubscriptionSink) -> Registration {
        let mut registry = self.lock();
        let key = registry.next_key;
        registry.next_key = registry.next_key.wrapping_add(1);
        registry.sinks.push((key, sink));
        Registration {
            subscribers: self.clone(),
            key,
        }
    }

    fn remove(&self, key: u64) {
        self.lock().sinks.retain(|(existing, _)| *existing != key);
    }

    /// Number of registered subscriptions.
    pub(crate) fn len(&self) -> usize {
        self.lock().sinks.len()
    }

    /// Sends one scoped `notifications/tools/list_changed` to every active
    /// subscription and drops the ones that are already closed. Returns how
    /// many notifications were sent.
    pub(crate) async fn notify_tool_list_changed(&self) -> usize {
        let snapshot: Vec<(u64, SubscriptionSink)> = self.lock().sinks.clone();
        let mut sent = 0;
        for (key, sink) in snapshot {
            match sink.notify_tool_list_changed().await {
                Ok(()) => sent += 1,
                Err(SubscriptionSendError::SubscriptionClosed) => self.remove(key),
                Err(_) => {
                    tracing::warn!("could not announce the official MCP tools to a subscription");
                }
            }
        }
        sent
    }
}
