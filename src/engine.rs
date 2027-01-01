//! Engine — the evaluation loop that drives the living spreadsheet.
//!
//! The engine ticks at a configurable rate, evaluating cells in dependency
//! order, routing A2A messages between cells and recording conservation
//! health. It does not sleep: `tick_rate` is for the caller.

use std::collections::HashMap;
use std::time::Duration;

use crate::a2a::A2ABus;
use crate::cell::{CellId, CellValue, EvalContext};
use crate::conservation::ConservationMonitor;
use crate::error::Result;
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
            // A2A cells are served from the bus before they are evaluated.
            let inbox = self.a2a_bus.drain(&id);
            if let Some(cell) = self.grid.get_mut(&id) {
                let value =
                    engine_internal::evaluate_cell(cell, &ctx, &inputs, &inbox, &mut self.a2a_bus)
                        .value;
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

    /// Run `n` consecutive ticks.
    pub fn run_ticks(&mut self, n: u64) -> Result<()> {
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
    use crate::a2a::{A2ABus, A2AMessage};
    use crate::cell::*;

    pub fn evaluate_cell(
        cell: &mut Cell,
        ctx: &EvalContext,
        inputs: &[(CellId, CellValue)],
        inbox: &[A2AMessage],
        bus: &mut A2ABus,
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
            Cell::A2A(a) => {
                // An A2A cell answers the messages that were queued for it.
                for response in a.process_messages(inbox) {
                    bus.send(response);
                }
                CellResult::ok(a.last_value.clone())
            }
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
    use crate::a2a::{A2ACell, A2AMessage, A2AMessageKind};
    use crate::cell::{Cell, ValueCell};
    use crate::error::Error;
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
    /// Correction in the 0.2 line: a missing reference is still not a
    /// cycle, but the formula that needs it now reports the missing input
    /// as an error value instead of quietly reading it as empty. (Was
    /// `test_engine_formula_missing_ref_is_empty_not_cycle`.)
    fn test_engine_formula_missing_ref_is_an_error_not_a_cycle() {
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
        // The tick succeeds: a missing reference is not a cycle.
        engine.tick().unwrap();
        assert!(matches!(engine.value(&formula), Some(CellValue::Error(_))));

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
}
