# spreadsheet-engine

Core engine for living AI spreadsheets — every cell can be a value, a formula,
an agent, a training job, a simulation, an A2A endpoint, or a MIDI generator.

The crate is a **synchronous, single-threaded, dependency-light** Rust library:
cells live in a sparse grid, dependencies form a DAG, and `Engine::tick()`
evaluates cells in deterministic topological order, mutates stateful cells in
place, routes in-memory A2A messages, and records conservation health.

- Docs: <https://docs.rs/spreadsheet-engine>
- Repository: <https://github.com/SuperInstance/spreadsheet-engine>
- Changelog: [CHANGELOG.md](CHANGELOG.md)
- License: MIT

## Install

```toml
[dependencies]
spreadsheet-engine = "0.2"
```

## Quick start

```rust
use spreadsheet_engine::{
    Cell, CellId, CellValue, Engine, FormulaCell, FormulaOp, Grid, ValueCell,
};

let mut grid = Grid::with_budget(1.0, 0.01);
let a = CellId::new(0, 0);
let b = CellId::new(0, 1);
let sum = CellId::new(0, 2);
grid.insert(a, Cell::Value(ValueCell::from(42)));
grid.insert(b, Cell::Value(ValueCell::from(8)));
// Inserting a Formula cell registers its inputs as dependencies automatically.
grid.insert(sum, Cell::Formula(FormulaCell::new(FormulaOp::Sum, vec![a, b])));

let mut engine = Engine::new(grid);
engine.tick().unwrap();
assert_eq!(engine.value(&sum), Some(&CellValue::Number(50.0)));
```

## Cell types

| Cell enum variant | Behaviour |
|---|---|
| `Value` | Stores a `CellValue` (number, text, bool, ternary, vector, empty, error). Evaluates to itself. |
| `Formula` | Evaluates an enum `FormulaOp` over its ordered `Vec<CellId>` inputs. Inputs are auto-registered as dependencies on `Grid::insert`. |
| `Agent` | Evaluates to the mean of its capability scores (0.0 when empty). Carries `gamma`/`eta`/`budget` for conservation checks. No LLM call. |
| `Training` | Advances one synthetic epoch per tick (`loss = 1/sqrt(epoch)`); becomes `Ready` on the final epoch. |
| `Simulation` | Advances one tick per engine tick; moves `state_vector[0]` by `x' = 0.99*x - 0.01*sin(x)`. |
| `A2A` | Drains pending messages from `Engine::a2a_bus`, answers `Query` with an `Update` carrying `last_value`, applies incoming `Update` payloads. |
| `Midi` | Sonifies its lowest-`CellId` dependency into raw 3-byte MIDI note-on messages; records `last_event`. |

## Formula operations

Formulas are enum-based; there is no string formula parser or A1 range syntax.
Inputs are resolved in order, and a missing/unresolved input becomes
`CellValue::Empty` at its position (numeric reductions skip empties).

| `FormulaOp` | Behaviour | Empty input |
|---|---|---|
| `Add`, `Sub`, `Mul` | Fold numeric inputs left to right; needs at least 2 numbers | `Error` |
| `Div` | Fold left to right; zero divisor (abs < 1e-12) yields `Error("DIV: division by zero")` | `Error` |
| `Sum` | Sum of numeric inputs | `Number(0.0)` |
| `Average` | Mean of numeric inputs | `Error("AVERAGE: no numbers")` |
| `Count` | Count of non-empty inputs (any type) | `Number(0.0)` |
| `Max`, `Min` | Numeric extreme | `Error("MAX: no numbers")` / `Error("MIN: no numbers")` |
| `Identity` | First input (or `Empty`) | `Empty` |
| `Entropy` | Shannon entropy of a 0.01-precision histogram; signed bins keep negative values distinct | `Number(0.0)` |
| `Pareto` | Count non-dominated points from consecutive `(x, y)` pairs; odd trailing value ignored; duplicates both count | `Number(0.0)` |
| `Evolve { generations, population_size, mutation_rate }` | Deterministic seeded mutation/selection maximizing sum of absolute values; `population_size == 0` yields `Error` | `Vector([])` |
| `Species { k }` | Count occupied bins after splitting the numeric range into `k` bins (1-D binning, not k-means); `k == 0` yields 0 | `Number(0.0)` |
| `Conserve` | Health of `(gamma, eta, budget)` triplets: `1 - mean(|gamma+eta-budget|) / max(max_budget, 0.01)`, clamped to 0..1 | `Number(1.0)` |

A formula result that is `CellValue::Error` puts the cell in `CellState::Error`;
otherwise `CellState::Ready`. The latest result is kept in `FormulaCell::cached`.

## Evaluation model

- `Grid::eval_order()` runs Kahn's algorithm. Dependencies on cells that do not
exist are ignored (a missing reference is not a cycle). Ready cells are popped
from a sorted set, so evaluation order is deterministic (ascending `CellId`).
- A dependency cycle makes `eval_order()` return `None` and `Engine::tick()`
return `Error::CycleDetected`; the tick counter is not advanced on error.
- `Engine::tick()` mutates cells in place (training epochs, simulation steps,
MIDI events, formula caches persist across ticks), prunes cached values for
removed cells, and records one conservation sample.

```text
+--------------------+        +-----------------------+
|        Grid        |        |        Engine         |
|  cells: HashMap    |<------>|  tick():              |
|  dependencies      |        |   eval_order()        |
|  dependents        |        |   evaluate in order   |
+--------------------+        |   A2A drain/respond   |
                              |   conservation.record |
+--------------------+        +-----------------------+
|   Cell enum        |                   |
| Value Agent ...    |        +-----------------------+
+--------------------+        | ConservationMonitor   |
                              | health/violations     |
                              +-----------------------+
```

## Examples and proof-of-work

```sh
# Deterministic demo: asserts expectations, prints a golden FNV-1a 64 digest.
cargo run --release --example demo
# -> golden_digest=0x9a2bd8e753216821 (on the toolchain recorded in RESULTS.md)

# Rough tick-loop timing: 32x32 grid (1024 cells), 100 ticks, median of 5 runs.
cargo run --release --example bench_tick

cargo test
cargo test --doc
cargo clippy --all-targets -- -D warnings
```

The demo builds Value + Formula + Agent + Training + Simulation + MIDI + A2A
cells, ticks five times, asserts evaluation order, computed values, health,
A2A routing count, MIDI bytes, and prints the digest over all prior lines in
`RESULTS.md`.

The crate has no `unsafe` code and only two runtime dependencies: `serde`
(with `derive`, for the serializable cell/value types) and `thiserror` (for
`Error`). `tokio`, `uuid`, and `serde_json` were removed in 0.2.0 because they
were never used in `src/`.

## Honest limits

- **Synchronous only.** No `async`, no Tokio, no background loop, no threads.
  `Engine::tick_rate` is stored configuration metadata; the engine never sleeps.
  Earlier docs claimed "async evaluation"; that claim was false and is removed.
- **No LLM or network I/O.** `Agent` cells average capability scores; `A2A`
  messages live in an in-memory `A2ABus` only. Only `Query` (answered with
  `Update`) and `Update` (stored) change state; other message kinds are drained
  without dispatch.
- **No formula string parser / A1 ranges.** Formulas use `Vec<CellId>` and
  `FormulaOp`. Inserting a formula registers its inputs as dependencies, but
  mutating `FormulaCell::inputs` after insertion does not update graph edges
  (call `Grid::add_dependency` or re-insert the cell).
- **Heuristics, not guarantees.** `Evolve` is a deterministic seeded
  mutation/selection heuristic, not a global optimizer. `Species` is 1-D range
  binning, not k-means. `Pareto` only counts non-dominated pairs.
- **Conservation semantics.** Fleet `health` compares `sum(gamma + eta)` across
  all `Agent` cells against the monitor's `total_budget`, not against the sum of
  per-agent budgets. Non-finite totals/budgets saturate to `0.0`; zero or
  negative budgets with agents return `1.0` (no ratio to score). Individual
  `violations` check each agent's `|gamma + eta - budget| <= tolerance`.
- **Synthetic training/simulation.** Training loss is `1/sqrt(epoch)`.
  Simulation only updates `state_vector[0]` with a damped oscillator.
  `TrainingCell::data_sources`, `checkpoint_every`, `SimulationCell::inputs`, and
  `tick_interval` are metadata only.
- **MIDI is raw bytes.** `MidiCell` emits up to 3-byte note-on/note-off
  messages (max six notes for a vector chord); there is no MIDI file writer and
  no `cmidi-core` integration.
- **`CellResult::eval_time`** defaults to zero; the engine does not measure
  per-cell evaluation time (callers can set it with `CellResult::with_time`).
