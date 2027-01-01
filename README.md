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
spreadsheet-engine = "0.2.2"
```

## Corrections in the 0.2 line

The 0.2 line changes nine behaviours; each is pinned by a test in
`tests/repair.rs` or `tests/repair_api.rs`:

1. **Stateful cells advance.** `Engine::tick()` mutates the cells in place,
   so training epochs, simulation ticks, MIDI events and formula caches
   persist across ticks. Before, every tick evaluated a clone and threw it
   away, so nothing a cell learned survived.
2. **Formula inputs are read.** A formula reads its own `inputs`, whether or
   not they were also declared as dependencies, and `Grid::insert`
   registers them as dependencies. Before, an input that was not declared
   was silently skipped.
3. **A missing reference is not a cycle.** A dependency on a cell that is not
   in the grid is ignored by the topological sort. Before, it was reported as
   a cycle.
4. **Bad formula input is an error.** A division by zero, an empty input, an
   error or a NaN among the inputs, an odd number of pairs (PARETO) or
   triplets (CONSERVE), a `population_size` below 2 and a mutation rate
   outside 0..=1 all yield `CellValue::Error` instead of a number that
   looks ordinary.
5. **EVOLVE cannot panic.** Its population size and total work are bounded;
   a population of 1 is refused rather than indexing an empty population.
6. **ENTROPY keeps negative values apart.** The histogram bins by value, so
   -1 and -2 are two bins, not one.
7. **A grid can be saved as JSON.** `Grid` is `serde`-serialisable, with
   the `CellId` keys written as lists of pairs.
8. **`health` returns `Option`.** `Engine::health` and
   `ConservationMonitor::health`/`record` return `None` when there are no
   agents: no agents means no reading, not a healthy fleet. The last 10 000
   readings are kept.
9. **A zero or negative conservation budget is not healthy.** Before, a
   budget of zero (or less) with agents present returned `1.0`; the 0.2
   derivation is `0.0`, because a budget of zero with any spend is a
   violation and a negative budget is not a budget.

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
| `Formula` | Evaluates an enum `FormulaOp` over its ordered `Vec<CellId>` inputs. Inputs are auto-registered as dependencies on `Grid::insert`, and read from the formula itself at evaluation time. |
| `Agent` | Evaluates to the mean of its capability scores (0.0 when empty). Carries `gamma`/`eta`/`budget` for conservation checks. No LLM call. |
| `Training` | Advances one synthetic epoch per tick (`loss = 1/sqrt(epoch)`); becomes `Ready` on the final epoch. |
| `Simulation` | Advances one tick per engine tick; moves `state_vector[0]` by `x' = 0.99*x - 0.01*sin(x)`. An empty or non-finite state vector is refused with an error. |
| `A2A` | Drains pending messages from `Engine::a2a_bus`, answers `Query` with an `Update` carrying `last_value`, applies incoming `Update` payloads. |
| `Midi` | Sonifies its lowest-`CellId` dependency into raw 3-byte MIDI note-on messages; records `last_event`. |

## Formula operations

Formulas are enum-based; there is no string formula parser or A1 range syntax.
Inputs are resolved in order. A missing or unresolved input is an error
(`Error("missing input <id>")`), and an input that is an error or not a
finite number is refused before the operation runs.

| `FormulaOp` | Behaviour | Empty input |
|---|---|---|
| `Add`, `Sub`, `Mul` | Fold numeric inputs left to right; needs at least 2 numbers | `Error` |
| `Div` | Fold left to right; zero divisor (abs < 1e-12) yields `Error("DIV: division by zero")` | `Error` |
| `Sum` | Sum of numeric inputs | `Number(0.0)` |
| `Average` | Mean of numeric inputs | `Error("AVERAGE: no numbers")` |
| `Count` | Count of non-empty inputs (any type) | `Number(0.0)` |
| `Max`, `Min` | Numeric extreme | `Error("MAX: no numbers")` / `Error("MIN: no numbers")` |
| `Identity` | First input (or `Empty`) | `Empty` |
| `Entropy` | Shannon entropy of a 0.01-precision histogram; signed bins keep negative values distinct | `Error("ENTROPY: no numbers")` |
| `Pareto` | Count non-dominated points from consecutive `(x, y)` pairs; an odd number of numbers is malformed input | `Error` |
| `Evolve { generations, population_size, mutation_rate }` | Deterministic seeded mutation/selection maximizing sum of absolute values; `population_size` below 2, a mutation rate outside 0..=1, or a run above the work cap is refused | `Error` |
| `Species { k }` | Count occupied bins after splitting the numeric range into `k` bins (1-D binning, not k-means); `k == 0` is refused | `Error` |
| `Conserve` | Health of `(gamma, eta, budget)` triplets: `1 - mean(|gamma+eta-budget|) / max(max_budget, 0.01)`, clamped to 0..1; a number of numbers that is not a multiple of three is refused | `Error` |

A formula result that is `CellValue::Error` puts the cell in `CellState::Error`;
otherwise `CellState::Ready`. The latest result is kept in `FormulaCell::cached`.

## Evaluation model

- `Grid::eval_order()` runs Kahn's algorithm over each cell's inputs (its
  declared dependencies and, for a formula, its inputs). Dependencies on cells
  that do not exist are ignored (a missing reference is not a cycle). Of the
  cells that are ready, the smallest address is taken next, so the evaluation
  order is deterministic (ascending `CellId`).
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

The crate has no `unsafe` code and two runtime dependencies: `serde` (with
`derive`, for the serializable cell/value types) and `thiserror` (for
`Error`). `tokio` and `uuid` were removed in 0.2.0 because they were never
used in `src/`; `serde_json` is a dev-dependency only (the tests use it to
round-trip a grid through JSON).

## Honest limits

- **Synchronous only.** No `async`, no Tokio, no background loop, no threads.
  `Engine::tick_rate` is stored configuration metadata; the engine never sleeps.
  Earlier docs claimed "async evaluation"; that claim was false and is removed.
- **No LLM or network I/O.** `Agent` cells average capability scores; `A2A`
  messages live in an in-memory `A2ABus` only. Only `Query` (answered with
  `Update`) and `Update` (stored) change state; other message kinds are drained
  without dispatch.
- **No formula string parser / A1 ranges.** Formulas use `Vec<CellId>` and
  `FormulaOp`. Inserting a formula registers its inputs as dependencies, and
  a formula's inputs are read at evaluation time, so changing
  `FormulaCell::inputs` after insertion takes effect on the next tick.
- **Heuristics, not guarantees.** `Evolve` is a deterministic seeded
  mutation/selection heuristic, not a global optimizer. `Species` is 1-D range
  binning, not k-means. `Pareto` only counts non-dominated pairs.
- **Conservation semantics.** Fleet `health` compares `sum(gamma + eta)` across
  all `Agent` cells against the monitor's `total_budget`, not against the sum of
  per-agent budgets. It returns `None` when the grid has no agents.
  Non-finite totals/budgets saturate to `0.0`; zero or negative budgets with
  agents return `0.0` (a budget of zero with any spend is a violation).
  Individual `violations` check each agent's `|gamma + eta - budget| <= tolerance`.
- **Synthetic training/simulation.** Training loss is `1/sqrt(epoch)`.
  Simulation only updates `state_vector[0]` with a damped oscillator, and
  refuses an empty or non-finite state vector.
  `TrainingCell::data_sources`, `checkpoint_every`, `SimulationCell::inputs`, and
  `tick_interval` are metadata only.
- **MIDI is raw bytes.** `MidiCell` emits up to 3-byte note-on/note-off
  messages (max six notes for a vector chord); there is no MIDI file writer and
  no `cmidi-core` integration.
- **`CellResult::eval_time`** defaults to zero; the engine does not measure
  per-cell evaluation time (callers can set it with `CellResult::with_time`).
