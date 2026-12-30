//! A2A cell protocol — cells discover and communicate with each other.
//!
//! In the living spreadsheet, A2A cells are first-class citizens. They can
//! announce their presence, query other cells, and exchange messages — all
//! through the grid's [`A2ABus`]. The bus is in-memory only; nothing here
//! performs network I/O.
//!
//! # Example
//!
//! ```
//! use spreadsheet_engine::{A2ABus, A2AMessage, A2AMessageKind, CellId, CellValue};
//!
//! let mut bus = A2ABus::new();
//! let a = CellId::new(0, 0);
//! let b = CellId::new(0, 1);
//! bus.send(A2AMessage {
//!     from: a,
//!     to: b,
//!     kind: A2AMessageKind::Query,
//!     payload: CellValue::Empty,
//!     tick: 0,
//! });
//! assert_eq!(bus.pending(&b), 1);
//! assert_eq!(bus.total_sent(), 1);
//! assert_eq!(bus.drain(&b).len(), 1);
//! ```

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::cell::{CellId, CellState, CellValue};

// ── A2A Message ──────────────────────────────────────────────────────

/// A message between cells in the A2A protocol.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct A2AMessage {
    pub from: CellId,
    pub to: CellId,
    pub kind: A2AMessageKind,
    pub payload: CellValue,
    pub tick: u64,
}

/// Types of A2A messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum A2AMessageKind {
    /// "I exist and have these capabilities."
    Announce,
    /// "What can you do? / What's your value?"
    Query,
    /// "Here's my current state."
    Update,
    /// "Start a training run with this data." (metadata only; not dispatched)
    Train,
    /// "Advance your simulation by one tick." (metadata only; not dispatched)
    Simulate,
    /// "Generate a MIDI event from your state." (metadata only; not dispatched)
    Midi,
    /// "I'm done with this task." (metadata only; not dispatched)
    Complete,
    /// "Something went wrong." (metadata only; not dispatched)
    Error,
}

// ── A2A Bus ──────────────────────────────────────────────────────────

/// The message bus that routes A2A messages between cells.
///
/// Messages are queued per destination and drained by [`A2ABus::drain`].
/// [`A2ABus::total_sent`] counts every message ever queued, including
/// responses generated during [`crate::Engine::tick`].
#[derive(Debug, Clone, Default)]
pub struct A2ABus {
    /// Pending messages per destination cell.
    inbox: HashMap<CellId, Vec<A2AMessage>>,
    /// Registry of announced cells and their capabilities.
    registry: HashMap<CellId, Vec<String>>,
    /// Total messages queued since creation.
    sent: usize,
}

impl A2ABus {
    /// Create an empty bus.
    pub fn new() -> Self {
        Self::default()
    }

    /// Send a message. It will be queued in the recipient's inbox.
    pub fn send(&mut self, msg: A2AMessage) {
        self.sent += 1;
        self.inbox.entry(msg.to).or_default().push(msg);
    }

    /// Broadcast an announcement to all known cells.
    ///
    /// Targets are visited in ascending [`CellId`] order so queued messages
    /// are deterministic. The sender's capabilities are stored in the
    /// registry for [`A2ABus::find_by_capability`].
    pub fn announce(&mut self, from: CellId, capabilities: Vec<String>, tick: u64) {
        self.registry.insert(from, capabilities.clone());
        let mut targets: Vec<CellId> = self
            .registry
            .keys()
            .copied()
            .filter(|id| *id != from)
            .collect();
        targets.sort();
        for to in targets {
            self.send(A2AMessage {
                from,
                to,
                kind: A2AMessageKind::Announce,
                payload: CellValue::Text(format!("caps:{}", capabilities.join(","))),
                tick,
            });
        }
    }

    /// Drain all pending messages for a cell.
    pub fn drain(&mut self, id: &CellId) -> Vec<A2AMessage> {
        self.inbox.remove(id).unwrap_or_default()
    }

    /// Get the number of pending messages for a cell.
    pub fn pending(&self, id: &CellId) -> usize {
        self.inbox.get(id).map(|v| v.len()).unwrap_or(0)
    }

    /// Find cells with a specific capability, sorted by [`CellId`].
    pub fn find_by_capability(&self, cap: &str) -> Vec<CellId> {
        let mut found: Vec<CellId> = self
            .registry
            .iter()
            .filter(|(_, caps)| caps.iter().any(|c| c == cap))
            .map(|(&id, _)| id)
            .collect();
        found.sort();
        found
    }

    /// All announced cells, sorted by [`CellId`].
    pub fn announced(&self) -> Vec<CellId> {
        let mut ids: Vec<CellId> = self.registry.keys().copied().collect();
        ids.sort();
        ids
    }

    /// Total messages currently queued across all inboxes.
    pub fn total_queued(&self) -> usize {
        self.inbox.values().map(|v| v.len()).sum()
    }

    /// Total messages ever queued on this bus (monotonic counter).
    pub fn total_sent(&self) -> usize {
        self.sent
    }
}

// ── A2A Cell ─────────────────────────────────────────────────────────

/// An A2A endpoint cell — represents an agent that communicates via the bus.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct A2ACell {
    pub agent_id: String,
    pub capabilities: Vec<String>,
    pub state: CellState,
    pub last_value: CellValue,
}

impl A2ACell {
    /// Create an A2A endpoint in [`CellState::Idle`] with an empty value.
    pub fn new(id: impl Into<String>, capabilities: Vec<String>) -> Self {
        Self {
            agent_id: id.into(),
            capabilities,
            state: CellState::Idle,
            last_value: CellValue::Empty,
        }
    }

    /// Process incoming messages and return responses.
    ///
    /// `Query` produces an `Update` response carrying [`A2ACell::last_value`];
    /// `Update` replaces `last_value`. Other message kinds are acknowledged by
    /// draining them but produce no state change or response. The cell moves to
    /// [`CellState::Ready`] if at least one message was handled.
    ///
    /// # Examples
    ///
    /// ```
    /// use spreadsheet_engine::{A2ACell, A2AMessage, A2AMessageKind, CellId, CellState, CellValue};
    ///
    /// let mut cell = A2ACell::new("worker", vec!["rust".into()]);
    /// let update = A2AMessage {
    ///     from: CellId::new(1, 0),
    ///     to: CellId::new(0, 0),
    ///     kind: A2AMessageKind::Update,
    ///     payload: CellValue::Number(7.0),
    ///     tick: 1,
    /// };
    /// assert!(cell.process_messages(&[update]).is_empty());
    /// assert_eq!(cell.last_value, CellValue::Number(7.0));
    /// assert_eq!(cell.state, CellState::Ready);
    /// ```
    pub fn process_messages(&mut self, messages: &[A2AMessage]) -> Vec<A2AMessage> {
        let mut responses = Vec::new();
        let mut handled = false;
        for msg in messages {
            match msg.kind {
                A2AMessageKind::Query => {
                    handled = true;
                    responses.push(A2AMessage {
                        from: msg.to,
                        to: msg.from,
                        kind: A2AMessageKind::Update,
                        payload: self.last_value.clone(),
                        tick: msg.tick,
                    });
                }
                A2AMessageKind::Update => {
                    handled = true;
                    self.last_value = msg.payload.clone();
                }
                _ => {}
            }
        }
        if handled {
            self.state = CellState::Ready;
        }
        responses
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a2a_send_and_drain() {
        let mut bus = A2ABus::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        bus.send(A2AMessage {
            from: a,
            to: b,
            kind: A2AMessageKind::Query,
            payload: CellValue::Empty,
            tick: 0,
        });
        assert_eq!(bus.pending(&b), 1);
        let msgs = bus.drain(&b);
        assert_eq!(msgs.len(), 1);
        assert_eq!(bus.pending(&b), 0);
        assert_eq!(bus.total_sent(), 1);
    }

    #[test]
    fn test_announce() {
        let mut bus = A2ABus::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        bus.announce(a, vec!["rust".into()], 0);
        bus.announce(b, vec!["python".into()], 0);
        // Both announced, each got the other's announcement
        assert_eq!(bus.announced(), vec![a, b]);
        assert_eq!(bus.total_sent(), 1); // b's announcement reached a
        assert_eq!(bus.pending(&a), 1);
        assert_eq!(bus.pending(&b), 0);
    }

    #[test]
    fn test_find_by_capability() {
        let mut bus = A2ABus::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        bus.announce(a, vec!["rust".into(), "ml".into()], 0);
        bus.announce(b, vec!["ml".into()], 0);
        assert_eq!(bus.find_by_capability("ml"), vec![a, b]);
        assert!(bus.find_by_capability("python").is_empty());
    }

    #[test]
    fn test_a2a_cell_process() {
        let mut cell = A2ACell::new("agent-1", vec!["rust".into()]);
        let msgs = vec![A2AMessage {
            from: CellId::new(1, 0),
            to: CellId::new(0, 0),
            kind: A2AMessageKind::Query,
            payload: CellValue::Empty,
            tick: 0,
        }];
        let responses = cell.process_messages(&msgs);
        assert_eq!(responses.len(), 1);
        assert_eq!(responses[0].kind, A2AMessageKind::Update);
        assert_eq!(cell.state, CellState::Ready);
    }

    #[test]
    fn test_a2a_cell_update_then_query() {
        let mut cell = A2ACell::new("agent-2", vec![]);
        let from = CellId::new(1, 0);
        let to = CellId::new(0, 0);
        let update = A2AMessage {
            from,
            to,
            kind: A2AMessageKind::Update,
            payload: CellValue::Number(9.0),
            tick: 1,
        };
        assert!(cell.process_messages(&[update]).is_empty());
        assert_eq!(cell.last_value, CellValue::Number(9.0));
        let query = A2AMessage {
            from,
            to,
            kind: A2AMessageKind::Query,
            payload: CellValue::Empty,
            tick: 2,
        };
        let responses = cell.process_messages(&[query]);
        assert_eq!(responses.len(), 1);
        assert_eq!(responses[0].payload, CellValue::Number(9.0));
    }

    #[test]
    fn test_total_queued() {
        let mut bus = A2ABus::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        bus.send(A2AMessage {
            from: a,
            to: b,
            kind: A2AMessageKind::Query,
            payload: CellValue::Empty,
            tick: 0,
        });
        bus.send(A2AMessage {
            from: b,
            to: a,
            kind: A2AMessageKind::Update,
            payload: CellValue::Number(42.0),
            tick: 0,
        });
        assert_eq!(bus.total_queued(), 2);
        assert_eq!(bus.total_sent(), 2);
    }
}
