//! Simulation cell — tick-based updates synchronized with fleet-midi pulse.
//!
//! A simulation cell advances in discrete ticks. Multiple simulation cells
//! can be stepped by the same engine tick for coordinated fleet simulation.
//!
//! # Example
//!
//! ```
//! use spreadsheet_engine::{CellState, CellValue, SimulationCell};
//!
//! let mut sim = SimulationCell::new("osc", 1).with_state(vec![0.0]);
//! let value = sim.step();
//! assert_eq!(sim.sim.tick, 1);
//! assert_eq!(value, CellValue::Vector(vec![0.0]));
//! assert!(sim.sim.converged);
//! assert_eq!(sim.state, CellState::Ready);
//! assert!(sim.is_done());
//! ```

use serde::{Deserialize, Serialize};

use crate::cell::{CellId, CellState, CellValue};

/// State of a running simulation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulationState {
    pub tick: u64,
    pub max_ticks: u64,
    /// Custom state vector (e.g., position, velocity).
    pub state_vector: Vec<f64>,
    /// Whether the simulation has converged.
    pub converged: bool,
}

/// A cell that runs a tick-based simulation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulationCell {
    pub name: String,
    pub state: CellState,
    pub sim: SimulationState,
    /// How often this simulation ticks (metadata only; the engine steps it
    /// every tick).
    pub tick_interval: u64,
    /// Cells this simulation reads from (metadata only; not read by the engine).
    pub inputs: Vec<CellId>,
}

impl SimulationCell {
    /// Create an idle simulation with a zeroed state vector of `dimensions` entries.
    pub fn new(name: impl Into<String>, dimensions: usize) -> Self {
        Self {
            name: name.into(),
            state: CellState::Idle,
            sim: SimulationState {
                tick: 0,
                max_ticks: 1000,
                state_vector: vec![0.0; dimensions],
                converged: false,
            },
            tick_interval: 1,
            inputs: vec![],
        }
    }

    /// Set input cell references (metadata only).
    pub fn with_inputs(mut self, inputs: Vec<CellId>) -> Self {
        self.inputs = inputs;
        self
    }

    /// Advance the simulation by one tick.
    ///
    /// Default behavior: damped oscillation on `state_vector[0]`
    /// (`x' = 0.99 * x - 0.01 * sin(x)`); other components are unchanged.
    /// Converges when the squared norm of the state vector drops below `1e-8`,
    /// or stops at `max_ticks`.
    pub fn step(&mut self) -> CellValue {
        if self.sim.converged || self.sim.tick >= self.sim.max_ticks {
            self.state = CellState::Ready;
            return CellValue::Vector(self.sim.state_vector.clone());
        }
        self.sim.tick += 1;

        // Simple damped oscillation: x' = 0.99*x - 0.01*sin(x)
        if !self.sim.state_vector.is_empty() {
            let x = self.sim.state_vector[0];
            self.sim.state_vector[0] = x * 0.99 - 0.01 * x.sin();
        }

        // Check convergence
        let energy: f64 = self.sim.state_vector.iter().map(|x| x * x).sum();
        if energy < 1e-8 {
            self.sim.converged = true;
            self.state = CellState::Ready;
        } else {
            self.state = CellState::Running;
        }

        CellValue::Vector(self.sim.state_vector.clone())
    }

    /// Set the initial state vector (does not reset tick or convergence).
    pub fn with_state(mut self, state: Vec<f64>) -> Self {
        self.sim.state_vector = state;
        self
    }

    /// Progress fraction (`tick / max_ticks`; 0.0 when `max_ticks == 0`).
    pub fn progress(&self) -> f64 {
        if self.sim.max_ticks == 0 {
            return 0.0;
        }
        self.sim.tick as f64 / self.sim.max_ticks as f64
    }

    /// Is the simulation done (converged or max ticks reached)?
    pub fn is_done(&self) -> bool {
        self.sim.converged || self.sim.tick >= self.sim.max_ticks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simulation_step() {
        let mut s = SimulationCell::new("test-sim", 3);
        s.sim.state_vector = vec![1.0, 0.5, -0.3];
        let result = s.step();
        assert_eq!(s.sim.tick, 1);
        assert_eq!(s.state, CellState::Running);
        assert!(matches!(result, CellValue::Vector(_)));
        let expected = 0.99 - 0.01 * 1.0_f64.sin();
        match result {
            CellValue::Vector(v) => {
                assert_eq!(v.len(), 3);
                assert!((v[0] - expected).abs() < 1e-12);
                assert_eq!(v[1], 0.5);
                assert_eq!(v[2], -0.3);
            }
            other => panic!("expected vector, got {:?}", other),
        }
    }

    #[test]
    fn test_simulation_convergence() {
        let mut s = SimulationCell::new("test-sim", 1);
        s.sim.state_vector = vec![0.0001];
        let value = s.step();
        let energy: f64 = s.sim.state_vector.iter().map(|x| x * x).sum();
        assert!(energy < 0.01);
        assert!(s.sim.converged);
        assert_eq!(s.state, CellState::Ready);
        assert!(matches!(value, CellValue::Vector(_)));
    }

    #[test]
    fn test_simulation_empty_state_converges() {
        let mut s = SimulationCell::new("empty", 0);
        s.step();
        assert!(s.sim.converged);
        assert!(s.is_done());
    }

    #[test]
    fn test_simulation_max_ticks() {
        let mut s = SimulationCell::new("test-sim", 1).with_state(vec![1.0]);
        s.sim.max_ticks = 2;
        s.step();
        s.step();
        assert_eq!(s.state, CellState::Running);
        let result = s.step();
        assert!(s.is_done());
        assert_eq!(s.state, CellState::Ready);
        assert!(matches!(result, CellValue::Vector(_)));
        assert_eq!(s.progress(), 1.0);
    }

    #[test]
    fn test_simulation_zero_max_ticks_progress() {
        let mut s = SimulationCell::new("zero", 1);
        s.sim.max_ticks = 0;
        assert_eq!(s.progress(), 0.0);
        assert!(s.is_done());
    }

    #[test]
    fn test_simulation_progress() {
        let mut s = SimulationCell::new("test-sim", 1);
        s.sim.max_ticks = 100;
        s.step();
        assert!(s.progress() > 0.0);
    }
}
