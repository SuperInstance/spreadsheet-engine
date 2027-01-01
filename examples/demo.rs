//! Deterministic proof-of-work demo for `spreadsheet-engine`.
//!
//! Run with:
//!
//! ```text
//! cargo run --release --example demo
//! ```
//!
//! Builds a small grid with Value, Formula, Agent, Training, Simulation, MIDI,
//! and A2A cells, ticks it five times, asserts the expected values, and prints
//! a golden FNV-1a 64 digest over every line before the digest.

use std::fmt::Write as _;

use spreadsheet_engine::{
    A2ACell, A2AMessage, A2AMessageKind, AgentCell, Cell, CellId, CellState, CellValue, Engine,
    FormulaCell, FormulaOp, Grid, MidiCell, SimulationCell, TrainingCell, ValueCell,
};

const TICKS: u64 = 5;

fn fnv1a64(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

struct Transcript {
    text: String,
    digest: u64,
}

impl Transcript {
    fn new() -> Self {
        Self {
            text: String::new(),
            digest: 0xcbf2_9ce4_8422_2325,
        }
    }

    fn line(&mut self, line: impl AsRef<str>) {
        let line = line.as_ref();
        self.digest = fnv1a64(self.digest, line.as_bytes());
        self.digest = fnv1a64(self.digest, b"\n");
        self.text.push_str(line);
        self.text.push('\n');
    }

    fn finish(mut self) {
        let digest = self.digest;
        self.line(format!("golden_digest=0x{:016x}", digest));
        print!("{}", self.text);
    }
}

fn fmt_value(value: Option<&CellValue>) -> String {
    match value {
        None => "none".to_string(),
        Some(CellValue::Number(n)) => format!("{:.4}", n),
        Some(CellValue::Vector(v)) => {
            let parts: Vec<String> = v.iter().map(|x| format!("{:.4}", x)).collect();
            format!("[{}]", parts.join(","))
        }
        Some(other) => other.to_string(),
    }
}

fn fmt_event(event: Option<[u8; 3]>) -> String {
    match event {
        Some([a, b, c]) => format!("[{},{},{}]", a, b, c),
        None => "none".to_string(),
    }
}

fn main() {
    let mut grid = Grid::with_budget(2.0, 0.01);

    // Row 0: A1 is a SUM formula placed before its inputs by address, so the
    // printed evaluation order must still evaluate B1 and C1 first.
    let a1 = CellId::new(0, 0);
    let b1 = CellId::new(0, 1);
    let c1 = CellId::new(0, 2);
    let d1 = CellId::new(0, 3);
    // Row 1: two balanced agents, a 5-epoch training cell, a 2-D simulation.
    let e1 = CellId::new(1, 0);
    let f1 = CellId::new(1, 1);
    let g1 = CellId::new(1, 2);
    let h1 = CellId::new(1, 3);
    // Row 2: MIDI sonifier, A2A server, A2A client.
    let i1 = CellId::new(2, 0);
    let j1 = CellId::new(2, 1);
    let k1 = CellId::new(2, 2);

    grid.insert(
        a1,
        Cell::Formula(FormulaCell::new(FormulaOp::Sum, vec![b1, c1])),
    );
    grid.insert(b1, Cell::Value(ValueCell::from(10)));
    grid.insert(c1, Cell::Value(ValueCell::from(20)));
    grid.insert(
        d1,
        Cell::Formula(FormulaCell::new(FormulaOp::Average, vec![b1, c1, a1])),
    );

    let mut planner = AgentCell::new("planner", 1.0)
        .with_capability("plan", 0.8)
        .with_capability("code", 0.6);
    planner.gamma = 0.6;
    planner.eta = 0.4;
    grid.insert(e1, Cell::Agent(planner));

    let mut worker = AgentCell::new("worker", 1.0).with_capability("code", 0.9);
    worker.gamma = 0.3;
    worker.eta = 0.7;
    grid.insert(f1, Cell::Agent(worker));

    grid.insert(g1, Cell::Training(TrainingCell::new("tiny-mlp", 5)));
    let mut sim = SimulationCell::new("oscillator", 2).with_state(vec![1.0, 0.0]);
    sim.sim.max_ticks = 4;
    grid.insert(h1, Cell::Simulation(sim));

    grid.insert(i1, Cell::Midi(MidiCell::new("sonify", 2, 60)));
    grid.add_dependency(i1, a1);

    let mut server = A2ACell::new("server", vec!["echo".into()]);
    server.last_value = CellValue::Number(42.0);
    grid.insert(j1, Cell::A2A(server));
    grid.insert(k1, Cell::A2A(A2ACell::new("client", vec!["ask".into()])));

    let mut engine = Engine::new(grid);

    // Two announcements and one query before the first tick.
    engine.a2a_bus.announce(j1, vec!["echo".into()], 0);
    engine.a2a_bus.announce(k1, vec!["ask".into()], 0);
    engine.a2a_bus.send(A2AMessage {
        from: k1,
        to: j1,
        kind: A2AMessageKind::Query,
        payload: CellValue::Empty,
        tick: 0,
    });

    let mut out = Transcript::new();

    let order = engine.grid.eval_order().expect("demo grid must be acyclic");
    let order_labels: Vec<String> = order.iter().map(|id| id.label()).collect();
    out.line(format!("eval_order={}", order_labels.join(",")));
    assert_eq!(
        order_labels,
        vec!["B1", "C1", "A1", "D1", "A2", "B2", "C2", "D2", "A3", "B3", "C3"]
    );

    for tick in 1..=TICKS {
        engine.tick().expect("tick should succeed");
        let (training_epoch, training_done) = match engine.grid.get(&g1) {
            Some(Cell::Training(t)) => (t.training.current_epoch, t.is_done()),
            other => panic!("expected training cell, got {:?}", other),
        };
        let (sim_tick, sim_done, sim_state) = match engine.grid.get(&h1) {
            Some(Cell::Simulation(s)) => (s.sim.tick, s.is_done(), s.state),
            other => panic!("expected simulation cell, got {:?}", other),
        };
        out.line(format!(
            "tick={} {}={} {}={} {}={} {}={} {}={} {}={} {}={} {}={} {}={} health={:.4} violations={} training_epoch={} training_done={} sim_tick={} sim_done={} sim_state={:?}",
            tick,
            a1.label(),
            fmt_value(engine.value(&a1)),
            d1.label(),
            fmt_value(engine.value(&d1)),
            e1.label(),
            fmt_value(engine.value(&e1)),
            f1.label(),
            fmt_value(engine.value(&f1)),
            g1.label(),
            fmt_value(engine.value(&g1)),
            h1.label(),
            fmt_value(engine.value(&h1)),
            i1.label(),
            fmt_value(engine.value(&i1)),
            j1.label(),
            fmt_value(engine.value(&j1)),
            k1.label(),
            fmt_value(engine.value(&k1)),
            engine.health().unwrap_or(f64::NAN),
            engine.conservation.violations(&engine.grid).len(),
            training_epoch,
            training_done,
            sim_tick,
            sim_done,
            sim_state,
        ));
    }

    // Per-cell state after the final tick.
    let training_progress = match engine.grid.get(&g1) {
        Some(Cell::Training(t)) => {
            assert_eq!(t.training.current_epoch, 5);
            assert_eq!(t.state, CellState::Ready);
            assert!(t.is_done());
            t.progress()
        }
        other => panic!("expected training cell, got {:?}", other),
    };
    let sim_after = match engine.grid.get(&h1) {
        Some(Cell::Simulation(s)) => {
            assert_eq!(s.sim.tick, 4);
            assert_eq!(s.state, CellState::Ready);
            assert!(s.is_done());
            s.sim.state_vector.clone()
        }
        other => panic!("expected simulation cell, got {:?}", other),
    };

    let (midi_on, midi_off) = match engine.grid.get(&i1) {
        Some(Cell::Midi(m)) => (m.last_event, Some(m.note_off())),
        other => panic!("expected midi cell, got {:?}", other),
    };
    assert_eq!(midi_on, Some([0x92, 72, 100]));
    assert_eq!(midi_off, Some([0x82, 72, 0]));

    // Value assertions.
    assert_eq!(engine.tick, TICKS);
    assert_eq!(engine.value(&a1), Some(&CellValue::Number(30.0)));
    assert_eq!(engine.value(&d1), Some(&CellValue::Number(20.0)));
    assert!(matches!(engine.value(&e1), Some(CellValue::Number(n)) if (n - 0.7).abs() < 1e-12));
    assert!(matches!(engine.value(&f1), Some(CellValue::Number(n)) if (n - 0.9).abs() < 1e-12));
    assert!(
        matches!(engine.value(&g1), Some(CellValue::Number(n)) if (n - 1.0 / 5.0_f64.sqrt()).abs() < 1e-12)
    );
    assert_eq!(engine.value(&j1), Some(&CellValue::Number(42.0)));
    assert_eq!(engine.value(&k1), Some(&CellValue::Number(42.0)));
    assert_eq!(engine.value(&i1), Some(&CellValue::Text("MIDI ch2".into())));

    // Conservation assertions.
    assert_eq!(engine.health(), Some(1.0));
    assert!(engine.conservation.violations(&engine.grid).is_empty());
    assert_eq!(engine.conservation.history.len(), TICKS as usize);
    assert!((engine.conservation.total_gamma(&engine.grid) - 0.9).abs() < 1e-12);
    assert!((engine.conservation.total_eta(&engine.grid) - 1.1).abs() < 1e-12);

    // A2A assertions: k1->j1 query, k1 announcement to j1, j1 Update response.
    assert_eq!(engine.a2a_bus.total_sent(), 3);
    assert_eq!(engine.a2a_bus.total_queued(), 0);
    assert_eq!(engine.a2a_bus.find_by_capability("echo"), vec![j1]);
    assert_eq!(engine.a2a_bus.announced(), vec![j1, k1]);

    out.line(format!(
        "conservation health={:.4} healthy={} violations={} total_gamma={:.4} total_eta={:.4} history_len={} trend={:?}",
        engine.health().unwrap_or(f64::NAN),
        engine.conservation.is_healthy(&engine.grid),
        engine.conservation.violations(&engine.grid).len(),
        engine.conservation.total_gamma(&engine.grid),
        engine.conservation.total_eta(&engine.grid),
        engine.conservation.history.len(),
        engine.conservation.trend(),
    ));
    out.line(format!(
        "a2a sent={} queued={} announced={} echo_capable={}",
        engine.a2a_bus.total_sent(),
        engine.a2a_bus.total_queued(),
        engine
            .a2a_bus
            .announced()
            .iter()
            .map(|id| id.label())
            .collect::<Vec<_>>()
            .join(","),
        engine
            .a2a_bus
            .find_by_capability("echo")
            .iter()
            .map(|id| id.label())
            .collect::<Vec<_>>()
            .join(","),
    ));
    out.line(format!(
        "midi cell={} channel=2 note_on={} note_off={} state={:?}",
        i1.label(),
        fmt_event(midi_on),
        fmt_event(midi_off),
        match engine.grid.get(&i1) {
            Some(Cell::Midi(m)) => m.state,
            _ => CellState::Idle,
        }
    ));
    out.line(format!(
        "training cell={} epoch=5 progress={:.4} state={:?} done=true",
        g1.label(),
        training_progress,
        CellState::Ready
    ));
    out.line(format!(
        "simulation cell={} tick=4 state=Ready converged={} state_vector={}",
        h1.label(),
        sim_after.iter().all(|x| x.abs() < 1e-8),
        {
            let parts: Vec<String> = sim_after.iter().map(|x| format!("{:.4}", x)).collect();
            format!("[{}]", parts.join(","))
        }
    ));

    let mut final_line = String::new();
    final_line.push_str("final values");
    for cell_id in [a1, b1, c1, d1, e1, f1, g1, h1, i1, j1, k1] {
        let _ = write!(
            final_line,
            " {}={}",
            cell_id.label(),
            fmt_value(engine.value(&cell_id))
        );
    }
    out.line(final_line);

    out.finish();
}
