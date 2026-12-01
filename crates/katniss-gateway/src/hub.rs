//! The phone's event hub: the last 200 events with ids (`katniss_core::phone::Ring`), a broadcast to the open streams
//! and the signals that close one (a removed phone, a pause, a newer stream for the same device).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use katniss_core::phone::{Event, Ring};
use serde_json::Value;
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub enum Close {
    /// This phone was removed.
    Device(String),
    /// Everything is paused.
    All,
    /// A newer stream of this device opened (generation): older ones end.
    Replaced(String, u64),
}

pub struct Hub {
    pub ring: Ring,
    pub events: broadcast::Sender<Arc<Event>>,
    pub close: broadcast::Sender<Close>,
    gens: Mutex<HashMap<String, u64>>,
    next_gen: AtomicU64,
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            ring: Ring::default(),
            events: broadcast::channel(512).0,
            close: broadcast::channel(64).0,
            gens: Mutex::new(HashMap::new()),
            next_gen: AtomicU64::new(1),
        }
    }
}

impl Hub {
    /// An event from the daemon (or the gateway's own): numbered, kept, sent to every open stream.
    pub fn push(&self, name: &str, data: Value) -> Arc<Event> {
        let ev = Arc::new(self.ring.push(name, data));
        let _ = self.events.send(ev.clone());
        ev
    }

    /// A stream of `device` opens: it is the only one from now on.
    pub fn open_stream(&self, device: &str) -> u64 {
        let g = self.next_gen.fetch_add(1, Ordering::SeqCst);
        self.gens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(device.to_string(), g);
        let _ = self.close.send(Close::Replaced(device.to_string(), g));
        g
    }

    pub fn close_stream(&self, device: &str, g: u64) {
        let mut m = self.gens.lock().unwrap_or_else(|e| e.into_inner());
        if m.get(device) == Some(&g) {
            m.remove(device);
        }
    }

    pub fn streams(&self) -> usize {
        self.gens.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}
