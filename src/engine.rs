//! Engine — the evaluation loop that drives the living spreadsheet.
//!
//! The engine ticks at a configurable rate, evaluating cells in dependency
//! order and recording conservation health. It does not route A2A messages
//! (call [`A2ABus`] yourself) and does not sleep: `tick_rate` is for the caller.

#[cfg(test)]
use crate::cell::Cell;
use crate::cell::EvalContext;
use std::collections::HashMap;
use std::time::Duration;

use crate::a2a::A2ABus;
use crate::cell::{CellId, CellValue};
use crate::conservation::ConservationMonitor;
use crate::grid::Grid;

/// The core engine driving the living spreadsheet.
pub struct Engine {
    /// The grid of cells.
    pub grid: Grid,
    /// A2A message bus for inter-cell communication.
    pub a2a_bus: A2ABus,
    /// Conservation monitor.
    pub conservation: ConservationMonitor,
    /// Current tick counter.
    pub tick: u64,
    /// Tick rate for real-time simulation.
    pub tick_rate: Duration,
    /// Cached values from the last tick.
    values: HashMap<CellId, CellValue>,
}

impl Engine {
    /// Create a new engine around a grid.
    pub fn new(grid: Grid) -> Self {
        let budget = grid.total_budget;
        let tolerance = grid.tolerance;
        Self {
            grid,
            a2a_bus: A2ABus::new(),
            conservation: ConservationMonitor::new(budget, tolerance),
            tick: 0,
            tick_rate: Duration::from_millis(100),
            values: HashMap::new(),
        }
    }

    /// Set the tick rate for real-time updates.
    pub fn with_tick_rate(mut self, rate: Duration) -> Self {
        self.tick_rate = rate;
        self
    }

    /// Execute one tick: evaluate every cell, inputs first. Training,
    /// simulation and formula cells keep their new state in the grid.
    pub fn tick(&mut self) -> crate::error::Result<()> {
        let order = self
            .grid
            .eval_order()
            .ok_or_else(|| crate::error::Error::CycleDetected("grid".into()))?;
        self.tick += 1;
        self.values.retain(|id, _| self.grid.get(id).is_some());

        for id in order {
            let inputs: Vec<(CellId, CellValue)> = self
                .grid
                .inputs_of(&id)
                .into_iter()
                .filter_map(|input| {
                    self.grid.get(&input)?;
                    Some((input, self.values.get(&input)?.clone()))
                })
                .collect();
            let ctx = EvalContext {
                dependencies: inputs.iter().cloned().collect(),
                tick: self.tick,
                total_budget: self.grid.total_budget,
            };
            if let Some(cell) = self.grid.get_mut(&id) {
                let value = engine_internal::evaluate_cell(cell, &ctx, &inputs).value;
                self.values.insert(id, value);
            }
        }

        // Record conservation
        self.conservation.record(self.tick, &self.grid);

        Ok(())
    }

    /// Get the current value of a cell.
    pub fn value(&self, id: &CellId) -> Option<&CellValue> {
        self.values.get(id)
    }

    /// Get all current values.
    pub fn all_values(&self) -> &HashMap<CellId, CellValue> {
        &self.values
    }

    /// Run N ticks.
    pub fn run_ticks(&mut self, n: u64) -> crate::error::Result<()> {
        for _ in 0..n {
            self.tick()?;
        }
        Ok(())
    }

    /// Current grid health (0.0 to 1.0); `None` with no agent cells.
    pub fn health(&self) -> Option<f64> {
        self.conservation.health(&self.grid)
    }

    /// Number of cells in the grid.
    pub fn cell_count(&self) -> usize {
        self.grid.len()
    }
}

// Internal module to keep evaluate_cell private
mod engine_internal {
    use crate::cell::*;

    pub fn evaluate_cell(
        cell: &mut Cell,
        ctx: &EvalContext,
        inputs: &[(CellId, CellValue)],
    ) -> CellResult {
        match cell {
            Cell::Value(v) => CellResult::ok(v.value.clone()),
            Cell::Agent(a) => {
                // Agent evaluation: the mean of its capability scores
                let score: f64 =
                    a.capabilities.values().sum::<f64>() / a.capabilities.len().max(1) as f64;
                if score.is_finite() {
                    CellResult::ok(CellValue::Number(score))
                } else {
                    CellResult::err("capability score is not finite")
                }
            }
            Cell::Training(t) => CellResult::ok(t.step()),
            Cell::Simulation(s) => CellResult::ok(s.step()),
            Cell::A2A(a) => CellResult::ok(a.last_value.clone()),
            Cell::Midi(m) => {
                // MIDI cells sonify their first input, in (row, column) order
                if let Some((_, value)) = inputs.first() {
                    m.sonify(value);
                }
                CellResult::ok(CellValue::Text(format!("MIDI ch{}", m.channel)))
            }
            Cell::Formula(f) => {
                let mut values = Vec::with_capacity(f.inputs.len());
                for id in &f.inputs {
                    match ctx.dependencies.get(id) {
                        Some(v) => values.push(v.clone()),
                        None => {
                            let value = CellValue::Error(format!("missing input {id}"));
                            f.cached = value.clone();
                            f.state = CellState::Error;
                            return CellResult {
                                value,
                                ..CellResult::err("")
                            };
                        }
                    }
                }
                CellResult::ok(f.evaluate(&values))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::ValueCell;

    #[test]
    fn test_engine_single_tick() {
        let mut grid = Grid::new();
        grid.insert(CellId::new(0, 0), Cell::Value(ValueCell::from(42)));
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        assert_eq!(
            engine.value(&CellId::new(0, 0)),
            Some(&CellValue::Number(42.0))
        );
    }

    #[test]
    fn test_engine_dependency_order() {
        let mut grid = Grid::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        grid.insert(a, Cell::Value(ValueCell::from(10)));
        grid.insert(b, Cell::Value(ValueCell::from(20)));
        grid.add_dependency(b, a); // b depends on a
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        assert!(engine.value(&a).is_some());
        assert!(engine.value(&b).is_some());
    }

    #[test]
    fn test_engine_run_ticks() {
        let mut grid = Grid::new();
        grid.insert(CellId::new(0, 0), Cell::Value(ValueCell::from(1)));
        let mut engine = Engine::new(grid);
        engine.run_ticks(10).unwrap();
        assert_eq!(engine.tick, 10);
    }

    #[test]
    fn test_engine_with_agent() {
        let mut grid = Grid::new();
        let mut agent = crate::cell::AgentCell::new("alice", 1.0);
        agent.capabilities.insert("rust".into(), 0.9);
        agent.capabilities.insert("python".into(), 0.7);
        grid.insert(CellId::new(0, 0), Cell::Agent(agent));
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        let val = engine.value(&CellId::new(0, 0));
        assert!(matches!(val, Some(CellValue::Number(n)) if *n > 0.0));
    }

    #[test]
    fn test_engine_health() {
        let mut grid = Grid::new();
        grid.insert(CellId::new(0, 0), Cell::Value(ValueCell::from(1)));
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        assert!(engine.health().is_none());
    }

    #[test]
    fn test_engine_training_cell() {
        let mut grid = Grid::new();
        grid.insert(
            CellId::new(0, 0),
            Cell::Training(crate::training::TrainingCell::new("model-x", 50)),
        );
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        let val = engine.value(&CellId::new(0, 0));
        assert!(val.is_some());
    }

    #[test]
    fn test_engine_simulation_cell() {
        let mut grid = Grid::new();
        let mut sim = crate::simulation::SimulationCell::new("test-sim", 2);
        sim = sim.with_state(vec![1.0, -0.5]);
        grid.insert(CellId::new(0, 0), Cell::Simulation(sim));
        let mut engine = Engine::new(grid);
        engine.run_ticks(5).unwrap();
        assert!(engine.tick >= 5);
    }

    #[test]
    fn test_engine_formula_cell() {
        let mut grid = Grid::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        let c = CellId::new(0, 2);
        grid.insert(a, Cell::Value(ValueCell::from(3)));
        grid.insert(b, Cell::Value(ValueCell::from(4)));
        let formula = crate::formula::FormulaCell::new(crate::formula::FormulaOp::Sum, vec![a, b]);
        grid.insert(c, Cell::Formula(formula));
        grid.add_dependency(c, a);
        grid.add_dependency(c, b);
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        // Formula should evaluate to 3 + 4 = 7
        let val = engine.value(&c);
        assert!(
            matches!(val, Some(CellValue::Number(n)) if (*n - 7.0).abs() < 0.01),
            "Expected 7.0, got {:?}",
            val
        );
    }
}
