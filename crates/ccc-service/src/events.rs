//! Real-time event bus for SSE (`/v1/events`), file-watcher drift updates,
//! job state transitions, and live MCP activity (Step 6 T1, ui.md §5.0).

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServiceEvent {
    Heartbeat {
        timestamp: String,
    },
    IndexDrift {
        repository_id: String,
        index_current: bool,
        timestamp: String,
    },
    JobStateChanged {
        job_id: String,
        job_type: String,
        state: String,
        timestamp: String,
    },
    McpActivity {
        method: String,
        name: String,
        latency_ms: u64,
        ok: bool,
        timestamp: String,
    },
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<ServiceEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(256)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(16));
        Self { tx }
    }

    pub fn publish(&self, event: ServiceEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServiceEvent> {
        self.tx.subscribe()
    }
}
