//! # spreadsheet-engine — Core Engine for Living AI Spreadsheets
//!
//! A small, synchronous, single-threaded evaluation engine for spreadsheets
//! whose cells can be plain values, formulas, agents, training jobs,
//! simulations, A2A endpoints, or MIDI generators.
//!
//! Every cell is an enum variant stored in a sparse [`Grid`] keyed by
//! [`CellId`]. [`Engine::tick`] evaluates cells in deterministic dependency
//! order, mutates stateful cells in place, routes in-memory A2A messages, and
//! records a conservation health reading.
//!
//! **This crate is synchronous.** There is no async runtime, no network I/O,
//! and no LLM call. Earlier documentation mentioned "async evaluation" and
//! declared unused `tokio`/`uuid` dependencies; both were removed in 0.2.0.
//!
//! ## Quick Start
//!
//! ```
//! use spreadsheet_engine::{
//!     Cell, CellId, CellValue, Engine, FormulaCell, FormulaOp, Grid, ValueCell,
//! };
//!
//! let mut grid = Grid::with_budget(1.0, 0.01);
//! let a = CellId::new(0, 0);
//! let b = CellId::new(0, 1);
//! let sum = CellId::new(0, 2);
//! grid.insert(a, Cell::Value(ValueCell::from(42)));
//! grid.insert(b, Cell::Value(ValueCell::from(8)));
//! grid.insert(sum, Cell::Formula(FormulaCell::new(FormulaOp::Sum, vec![a, b])));
//!
//! let mut engine = Engine::new(grid);
//! engine.tick().unwrap();
//! assert_eq!(engine.value(&sum), Some(&CellValue::Number(50.0)));
//! ```
//!
//! ## Cell Types
//!
//! | Type | Purpose | Example |
//! |------|---------|---------|
//! | `Value` | Plain data | `42`, `"hello"`, `true` |
//! | `Agent` | Capability scores + conservation state | LLM-cell stand-in, classifier |
//! | `Training` | Synthetic training loop (epochs + loss curve) | fine-tuning stand-in |
//! | `Simulation` | Tick-based state vector | damped oscillator |
//! | `A2A` | In-memory agent-to-agent endpoint | query/update routing |
//! | `Midi` | MIDI note-on event generator | sonification |
//! | `Formula` | Enum-defined formula over cell inputs | `SUM`, `EVOLVE`, `PARETO` |
//!
//! ## Architecture
//!
//! ```text
//! +--------------------+        +-----------------------+
//! |        Grid        |        |        Engine         |
//! |  cells: HashMap    |<------>|  tick():              |
//! |  dependencies      |        |   eval_order()        |
//! |  dependents        |        |   evaluate in order   |
//! +--------------------+        |   A2A drain/respond   |
//!                               |   conservation.record |
//! +--------------------+        +-----------------------+
//! |   Cell enum        |                   |
//! | Value Agent ...    |        +-----------------------+
//! +--------------------+        | ConservationMonitor   |
//!                               | health/violations     |
//!                               +-----------------------+
//! ```
//!
//! ## Honest Limits
//!
//! - Synchronous and single-threaded: no async, no background loop.
//!   `Engine::tick_rate` is stored metadata, not a scheduler.
//! - No LLM/network calls: `Agent` cells evaluate their capability map; A2A
//!   messages live in an in-memory bus only.
//! - No string formula parser and no A1 range syntax: formulas take an ordered
//!   `Vec<CellId>` and an enum `FormulaOp`.
//! - `EVOLVE` is a deterministic seeded mutation/selection heuristic, not a
//!   general-purpose optimizer; `SPECIES` is 1-D range binning, not k-means;
//!   `PARETO` counts non-dominated pairs.
//! - `Midi` emits raw 3-byte note-on/note-off messages (no MIDI file writer and
//!   no cmidi-core dependency).
//! - Training loss is a synthetic `1/sqrt(epoch)` curve, not a real model.

pub mod a2a;
pub mod cell;
pub mod conservation;
pub mod engine;
pub mod error;
pub mod formula;
pub mod grid;
pub mod midi;
pub mod simulation;
pub mod training;

pub use a2a::{A2ABus, A2ACell, A2AMessage, A2AMessageKind};
pub use cell::{AgentCell, Cell, CellId, CellResult, CellState, CellValue, EvalContext, ValueCell};
pub use conservation::{ConservationMonitor, ConservationTrend};
pub use engine::Engine;
pub use error::Error;
pub use formula::{FormulaCell, FormulaOp};
pub use grid::Grid;
pub use midi::MidiCell;
pub use simulation::{SimulationCell, SimulationState};
pub use training::{TrainingCell, TrainingState};
