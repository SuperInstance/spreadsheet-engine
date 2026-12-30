//! Engine — the evaluation loop that drives the living spreadsheet.
//!
//! The engine is synchronous: each [`Engine::tick`] evaluates all cells in
//! deterministic dependency order, routes pending A2A messages, mutates cells
//! in place (training epochs advance, simulations move, formulas cache), and
//! records a conservation reading. There is no background thread, no async
//! runtime, and [`Engine::tick_rate`] is stored configuration only.
//!
//! # Example
//!
//! ```
//! use spreadsheet_engine::{Cell, CellId, CellValue, Engine, FormulaCell, FormulaOp, Grid, ValueCell};
//!
//! let mut grid = Grid::new();
//! let a = CellId::new(0, 0);
//! let b = CellId::new(0, 1);
//! let sum = CellId::new(0, 2);
//! grid.insert(a, Cell::Value(ValueCell::from(2)));
//! grid.insert(b, Cell::Value(ValueCell::from(5)));
//! grid.insert(sum, Cell::Formula(FormulaCell::new(FormulaOp::Sum, vec![a, b])));
//!
//! let mut engine = Engine::new(grid);
//! engine.tick().unwrap();
//! assert_eq!(engine.value(&sum), Some(&CellValue::Number(7.0)));
//! assert_eq!(engine.tick, 1);
//! ```

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::a2a::{A2ABus, A2AMessage};
use crate::cell::{Cell, CellId, CellResult, CellValue, EvalContext};
use crate::conservation::ConservationMonitor;
use crate::error::{Error, Result};
use crate::grid::Grid;

/// The core engine driving the living spreadsheet.
pub struct Engine {
    /// The grid of cells.
    pub grid: Grid,
    /// A2A message bus for inter-cell communication.
    pub a2a_bus: A2ABus,
    /// Conservation monitor.
    pub conservation: ConservationMonitor,
    /// Current tick counter (incremented once per successful tick).
    pub tick: u64,
    /// Tick rate for real-time simulation (configuration metadata only; the
    /// engine never sleeps or spawns a loop).
    pub tick_rate: Duration,
    /// Cached values from the last tick.
    values: HashMap<CellId, CellValue>,
}

impl Engine {
    /// Create a new engine around a grid.
    ///
    /// The conservation monitor starts with the grid's `total_budget` and
    /// `tolerance`.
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

    /// Execute one tick: evaluate all cells in dependency order.
    ///
    /// Cells are mutated in place, so training jobs advance one epoch per
    /// tick, simulations advance one step per tick, and formula caches persist.
    /// A2A cells drain their inbox from [`Engine::a2a_bus`], process messages,
    /// and queue responses on the same bus. Values cached for cells removed
    /// from the grid are dropped.
    ///
    /// # Errors
    ///
    /// Returns [`Error::CycleDetected`] when the grid contains a dependency
    /// cycle. The tick counter is not advanced on error.
    ///
    /// # Examples
    ///
    /// ```
    /// use spreadsheet_engine::{
    ///     A2ACell, A2AMessage, A2AMessageKind, Cell, CellId, CellValue, Engine, Grid,
    /// };
    ///
    /// let mut grid = Grid::new();
    /// let server = CellId::new(0, 0);
    /// let client = CellId::new(0, 1);
    /// let mut server_cell = A2ACell::new("server", vec!["echo".into()]);
    /// server_cell.last_value = CellValue::Number(42.0);
    /// grid.insert(server, Cell::A2A(server_cell));
    /// grid.insert(client, Cell::A2A(A2ACell::new("client", vec!["ask".into()])));
    ///
    /// let mut engine = Engine::new(grid);
    /// engine.a2a_bus.send(A2AMessage {
    ///     from: client,
    ///     to: server,
    ///     kind: A2AMessageKind::Query,
    ///     payload: CellValue::Empty,
    ///     tick: 0,
    /// });
    /// engine.tick().unwrap();
    /// assert_eq!(engine.value(&client), Some(&CellValue::Number(42.0)));
    /// assert_eq!(engine.a2a_bus.total_sent(), 2); // query + response
    /// ```
    pub fn tick(&mut self) -> Result<()> {
        // Compute the order first so a cycle does not advance the tick counter.
        let order = self
            .grid
            .eval_order()
            .ok_or_else(|| Error::CycleDetected("grid".into()))?;
        self.tick += 1;

        let present: HashSet<CellId> = self.grid.cell_ids().collect();
        self.values.retain(|id, _| present.contains(id));

        for id in order {
            let mut dep_set = self.grid.dependencies_for(&id);
            // Include a formula's declared inputs even if the cell's inputs
            // field was edited after insertion.
            if let Some(Cell::Formula(formula)) = self.grid.get(&id) {
                for input in &formula.inputs {
                    dep_set.insert(*input);
                }
            }
            let deps: HashMap<CellId, CellValue> = dep_set
                .iter()
                .map(|dep| {
                    (
                        *dep,
                        self.values.get(dep).cloned().unwrap_or(CellValue::Empty),
                    )
                })
                .collect();

            let ctx = EvalContext {
                dependencies: deps,
                tick: self.tick,
                total_budget: self.grid.total_budget,
            };

            let inbox = self.a2a_bus.drain(&id);
            let result = match self.grid.get_mut(&id) {
                Some(cell) => engine_internal::evaluate_cell(cell, &ctx, &inbox, &mut self.a2a_bus),
                None => continue,
            };

            self.values.insert(id, result.value);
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

    /// Run `n` consecutive ticks.
    pub fn run_ticks(&mut self, n: u64) -> Result<()> {
        for _ in 0..n {
            self.tick()?;
        }
        Ok(())
    }

    /// Current grid health (0.0–1.0).
    pub fn health(&self) -> f64 {
        self.conservation.health(&self.grid)
    }

    /// Number of cells in the grid.
    pub fn cell_count(&self) -> usize {
        self.grid.len()
    }
}

// Internal module to keep evaluate_cell private
mod engine_internal {
    use super::*;

    pub fn evaluate_cell(
        cell: &mut Cell,
        ctx: &EvalContext,
        inbox: &[A2AMessage],
        bus: &mut A2ABus,
    ) -> CellResult {
        match cell {
            Cell::Value(v) => CellResult::ok(v.value.clone()),
            Cell::Agent(a) => {
                // Agent evaluation: compute fitness from capabilities
                let score: f64 =
                    a.capabilities.values().sum::<f64>() / a.capabilities.len().max(1) as f64;
                CellResult::ok(CellValue::Number(score))
            }
            Cell::Training(t) => {
                let val = t.step();
                CellResult::ok(val)
            }
            Cell::Simulation(s) => {
                let val = s.step();
                CellResult::ok(val)
            }
            Cell::A2A(a) => {
                let responses = a.process_messages(inbox);
                for response in responses {
                    bus.send(response);
                }
                CellResult::ok(a.last_value.clone())
            }
            Cell::Midi(m) => {
                // MIDI cells sonify their first dependency (lowest CellId, for
                // determinism) and expose their channel as their cell value.
                let dep_val = ctx
                    .dependencies
                    .iter()
                    .min_by_key(|(id, _)| **id)
                    .map(|(_, value)| value.clone())
                    .unwrap_or(CellValue::Number(0.0));
                m.sonify(&dep_val);
                CellResult::ok(CellValue::Text(format!("MIDI ch{}", m.channel)))
            }
            Cell::Formula(f) => {
                let input_values: Vec<CellValue> = f
                    .inputs
                    .iter()
                    .map(|id| {
                        ctx.dependencies
                            .get(id)
                            .cloned()
                            .unwrap_or(CellValue::Empty)
                    })
                    .collect();
                let result = f.evaluate(&input_values);
                CellResult::ok(result)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a2a::{A2ACell, A2AMessageKind};
    use crate::cell::ValueCell;
    use crate::formula::{FormulaCell, FormulaOp};
    use crate::midi::MidiCell;
    use crate::simulation::SimulationCell;
    use crate::training::TrainingCell;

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
        assert!(engine.health() > 0.0);
    }

    #[test]
    fn test_engine_training_cell() {
        let mut grid = Grid::new();
        grid.insert(
            CellId::new(0, 0),
            Cell::Training(TrainingCell::new("model-x", 50)),
        );
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        let val = engine.value(&CellId::new(0, 0));
        assert!(val.is_some());
    }

    #[test]
    fn test_engine_training_advances_across_ticks() {
        let id = CellId::new(0, 0);
        let mut grid = Grid::new();
        grid.insert(id, Cell::Training(TrainingCell::new("model-x", 5)));
        let mut engine = Engine::new(grid);
        engine.run_ticks(3).unwrap();
        match engine.grid.get(&id) {
            Some(Cell::Training(t)) => {
                assert_eq!(t.training.current_epoch, 3);
                assert!(t.progress() > 0.5);
            }
            other => panic!("expected training cell, got {:?}", other),
        }
        let expected_loss = 1.0 / 3.0_f64.sqrt();
        assert!(
            matches!(engine.value(&id), Some(CellValue::Number(n)) if (*n - expected_loss).abs() < 1e-12)
        );
    }

    #[test]
    fn test_engine_simulation_cell() {
        let mut grid = Grid::new();
        let mut sim = SimulationCell::new("test-sim", 2);
        sim = sim.with_state(vec![1.0, -0.5]);
        grid.insert(CellId::new(0, 0), Cell::Simulation(sim));
        let mut engine = Engine::new(grid);
        engine.run_ticks(5).unwrap();
        assert!(engine.tick >= 5);
    }

    #[test]
    fn test_engine_simulation_advances_across_ticks() {
        let id = CellId::new(0, 0);
        let mut grid = Grid::new();
        grid.insert(
            id,
            Cell::Simulation(SimulationCell::new("sim", 1).with_state(vec![1.0])),
        );
        let mut engine = Engine::new(grid);
        engine.run_ticks(4).unwrap();
        match engine.grid.get(&id) {
            Some(Cell::Simulation(s)) => assert_eq!(s.sim.tick, 4),
            other => panic!("expected simulation cell, got {:?}", other),
        }
        assert!(matches!(engine.value(&id), Some(CellValue::Vector(v)) if v.len() == 1));
    }

    #[test]
    fn test_engine_formula_cell() {
        let mut grid = Grid::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        let c = CellId::new(0, 2);
        grid.insert(a, Cell::Value(ValueCell::from(3)));
        grid.insert(b, Cell::Value(ValueCell::from(4)));
        let formula = FormulaCell::new(FormulaOp::Sum, vec![a, b]);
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

    #[test]
    fn test_engine_formula_inputs_without_manual_dependencies() {
        let mut grid = Grid::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        let c = CellId::new(0, 2);
        grid.insert(a, Cell::Value(ValueCell::from(10)));
        grid.insert(b, Cell::Value(ValueCell::from(20)));
        grid.insert(
            c,
            Cell::Formula(FormulaCell::new(FormulaOp::Sum, vec![a, b])),
        );
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        assert_eq!(engine.value(&c), Some(&CellValue::Number(30.0)));
        // Formula cache is written back into the cell.
        match engine.grid.get(&c) {
            Some(Cell::Formula(f)) => assert_eq!(f.cached, CellValue::Number(30.0)),
            other => panic!("expected formula cell, got {:?}", other),
        }
    }

    #[test]
    fn test_engine_formula_missing_ref_is_empty_not_cycle() {
        let mut grid = Grid::new();
        let a = CellId::new(0, 0);
        let formula = CellId::new(0, 1);
        let missing = CellId::new(9, 9);
        grid.insert(a, Cell::Value(ValueCell::from(5)));
        grid.insert(
            formula,
            Cell::Formula(FormulaCell::new(FormulaOp::Sum, vec![a, missing])),
        );
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        assert_eq!(engine.value(&formula), Some(&CellValue::Number(5.0)));

        // AVERAGE over only a missing reference yields a formula error value.
        let mut grid2 = Grid::new();
        let avg = CellId::new(0, 0);
        grid2.insert(
            avg,
            Cell::Formula(FormulaCell::new(FormulaOp::Average, vec![missing])),
        );
        let mut engine2 = Engine::new(grid2);
        engine2.tick().unwrap();
        assert!(matches!(engine2.value(&avg), Some(CellValue::Error(_))));
    }

    #[test]
    fn test_engine_cycle_errors_and_keeps_tick() {
        let mut grid = Grid::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        grid.insert(a, Cell::Value(ValueCell::from(1)));
        grid.insert(b, Cell::Value(ValueCell::from(2)));
        grid.add_dependency(a, b);
        grid.add_dependency(b, a);
        let mut engine = Engine::new(grid);
        let err = engine.tick().unwrap_err();
        assert!(matches!(err, Error::CycleDetected(_)));
        assert_eq!(engine.tick, 0);
        assert!(engine.run_ticks(2).is_err());
        assert_eq!(engine.tick, 0);
    }

    #[test]
    fn test_engine_remove_cell_clears_cached_value() {
        let mut grid = Grid::new();
        let a = CellId::new(0, 0);
        grid.insert(a, Cell::Value(ValueCell::from(1)));
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        assert!(engine.value(&a).is_some());
        engine.grid.remove(&a);
        engine.tick().unwrap();
        assert!(engine.value(&a).is_none());
        assert_eq!(engine.cell_count(), 0);
    }

    #[test]
    fn test_engine_midi_uses_lowest_dependency_id() {
        let mut grid = Grid::new();
        let a = CellId::new(0, 0);
        let b = CellId::new(0, 1);
        let midi = CellId::new(0, 2);
        grid.insert(a, Cell::Value(ValueCell::from(12)));
        grid.insert(b, Cell::Value(ValueCell::from(0)));
        grid.insert(midi, Cell::Midi(MidiCell::new("m", 0, 60)));
        // Add the higher ID first to ensure order of insertion does not matter.
        grid.add_dependency(midi, b);
        grid.add_dependency(midi, a);
        let mut engine = Engine::new(grid);
        engine.tick().unwrap();
        match engine.grid.get(&midi) {
            Some(Cell::Midi(m)) => assert_eq!(m.last_event, Some([0x90, 72, 100])),
            other => panic!("expected midi cell, got {:?}", other),
        }
    }

    #[test]
    fn test_engine_a2a_tick_routes_messages() {
        let mut grid = Grid::new();
        let server = CellId::new(0, 0);
        let client = CellId::new(0, 1);
        let mut server_cell = A2ACell::new("server", vec!["echo".into()]);
        server_cell.last_value = CellValue::Number(42.0);
        grid.insert(server, Cell::A2A(server_cell));
        grid.insert(
            client,
            Cell::A2A(A2ACell::new("client", vec!["ask".into()])),
        );

        let mut engine = Engine::new(grid);
        engine.a2a_bus.send(A2AMessage {
            from: client,
            to: server,
            kind: A2AMessageKind::Query,
            payload: CellValue::Empty,
            tick: 0,
        });
        engine.tick().unwrap();
        assert_eq!(engine.value(&client), Some(&CellValue::Number(42.0)));
        assert_eq!(engine.a2a_bus.total_sent(), 2);
        assert_eq!(engine.a2a_bus.total_queued(), 0);
    }
}
