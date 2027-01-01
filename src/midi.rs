//! MIDI cell — converts grid values into raw MIDI note messages.
//!
//! A MIDI cell turns a numeric, ternary, or vector value into 3-byte
//! note-on messages. Conservation violations can be represented as
//! dissonance by the caller; nothing here inspects conservation directly.
//!
//! # Example
//!
//! ```
//! use spreadsheet_engine::{CellValue, MidiCell};
//!
//! let mut midi = MidiCell::new("lead", 2, 60); // channel 2, middle C
//! let events = midi.sonify(&CellValue::Number(1.0));
//! assert_eq!(events, vec![[0x92, 61, 100]]);
//! assert_eq!(midi.note_off(), [0x82, 61, 0]);
//! ```

use serde::{Deserialize, Serialize};

use crate::cell::{CellState, CellValue};

/// A cell that generates MIDI events from its state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MidiCell {
    pub name: String,
    pub state: CellState,
    /// MIDI channel (clamped to 0–15 on construction).
    pub channel: u8,
    /// Base pitch (MIDI note number, clamped to 0–127 on construction).
    pub base_note: u8,
    /// Current velocity (1–127; default 100).
    pub velocity: u8,
    /// Last generated MIDI event bytes.
    pub last_event: Option<[u8; 3]>,
}

impl MidiCell {
    /// Create a MIDI cell; `channel` is clamped to 15 and `base_note` to 127.
    pub fn new(name: impl Into<String>, channel: u8, base_note: u8) -> Self {
        Self {
            name: name.into(),
            state: CellState::Idle,
            channel: channel.min(15),
            base_note: base_note.min(127),
            velocity: 100,
            last_event: None,
        }
    }

    /// Generate MIDI note-on events from a cell value.
    ///
    /// - `Number(n)`: one note; the truncated integer value is clamped to
    ///   ±12 semitones from `base_note`.
    /// - `Ternary(t)`: one note — `base_note - 2` for -1, `base_note` for 0,
    ///   `base_note + 4` for +1.
    /// - `Vector(v)`: up to six notes, each `n * 12` semitones from
    ///   `base_note` rounded to the nearest semitone.
    /// - Anything else: no events.
    ///
    /// Marks the cell [`CellState::Ready`] and records the last emitted event
    /// (including for vector chords).
    pub fn sonify(&mut self, value: &CellValue) -> Vec<[u8; 3]> {
        // The fields are public, so keep the bytes inside the MIDI ranges.
        self.channel = self.channel.min(15);
        self.base_note = self.base_note.min(127);
        self.velocity = self.velocity.min(127);
        let events = match value {
            CellValue::Number(n) if n.is_finite() => {
                // Map number to pitch offset from base_note
                let offset = (*n as i16).clamp(-12, 12) as i8;
                let note = (self.base_note as i16 + offset as i16).clamp(0, 127) as u8;
                let event = [0x90 | self.channel, note, self.velocity];
                self.last_event = Some(event);
                vec![event]
            }
            CellValue::Ternary(t) => {
                // Ternary → three notes: below/root/above
                let note = match t {
                    -1 => self.base_note.saturating_sub(2), // two semitones below
                    0 => self.base_note,                    // root
                    1 => self.base_note.saturating_add(4),  // major third above
                    _ => self.base_note,
                };
                let event = [0x90 | self.channel, note.min(127), self.velocity];
                self.last_event = Some(event);
                vec![event]
            }
            CellValue::Vector(v) => {
                // Each element → one note in a chord
                let events: Vec<[u8; 3]> = v
                    .iter()
                    .take(6)
                    .map(|&n| {
                        let offset = (n * 12.0).round() as i8;
                        let note = (self.base_note as i16 + offset as i16).clamp(0, 127) as u8;
                        [0x90 | self.channel, note, self.velocity]
                    })
                    .collect();
                // A chord also records the last note it emitted.
                if let Some(last) = events.last() {
                    self.last_event = Some(*last);
                }
                events
            }
            _ => vec![],
        };
        self.state = CellState::Ready;
        events
    }

    /// Generate a note-off event for the last emitted note (or `base_note`).
    pub fn note_off(&self) -> [u8; 3] {
        let note = self.last_event.map(|e| e[1]).unwrap_or(self.base_note);
        [0x80 | self.channel, note, 0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_midi_sonify_number() {
        let mut m = MidiCell::new("test", 0, 60); // C4
        let events = m.sonify(&CellValue::Number(0.0));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0][1], 60); // C4
    }

    #[test]
    fn test_midi_sonify_number_is_clamped() {
        let mut m = MidiCell::new("test", 0, 60);
        assert_eq!(m.sonify(&CellValue::Number(100.0)), vec![[0x90, 72, 100]]);
        assert_eq!(m.sonify(&CellValue::Number(-100.0)), vec![[0x90, 48, 100]]);
    }

    #[test]
    fn test_midi_sonify_ternary() {
        let mut m = MidiCell::new("test", 0, 60);
        let events = m.sonify(&CellValue::Ternary(1));
        assert_eq!(events[0][1], 64); // E4 (major third above C4)
        assert_eq!(m.sonify(&CellValue::Ternary(-1))[0][1], 58);
        assert_eq!(m.sonify(&CellValue::Ternary(0))[0][1], 60);
    }

    #[test]
    fn test_midi_sonify_vector() {
        let mut m = MidiCell::new("test", 0, 60);
        let events = m.sonify(&CellValue::Vector(vec![0.0, 1.0, -1.0]));
        assert_eq!(events.len(), 3);
        assert_eq!(events[1][1], 72);
        assert_eq!(events[2][1], 48);
        assert_eq!(m.last_event, Some(events[2]));
    }

    #[test]
    fn test_midi_sonify_other_values_emit_nothing() {
        let mut m = MidiCell::new("test", 0, 60);
        assert!(m.sonify(&CellValue::Empty).is_empty());
        assert!(m.sonify(&CellValue::Text("x".into())).is_empty());
        assert_eq!(m.last_event, None);
    }

    #[test]
    fn test_midi_note_off() {
        let mut m = MidiCell::new("test", 0, 60);
        m.sonify(&CellValue::Number(2.0));
        let off = m.note_off();
        assert_eq!(off[0], 0x80);
        assert_eq!(off[1], 62);
        assert_eq!(off[2], 0);
    }

    #[test]
    fn test_midi_channel_clamp() {
        let m = MidiCell::new("test", 20, 60); // channel > 15
        assert_eq!(m.channel, 15);
        let m2 = MidiCell::new("test", 0, 200);
        assert_eq!(m2.base_note, 127);
    }
}
