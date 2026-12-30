# Changelog

All notable changes to this crate are documented here.

## [0.2.0] - 2026-12-29

Documentation, proof-of-work, dependency cleanup, and correctness fixes.
No public Rust item was removed and no public struct gained a field, so
existing callers compile unchanged except where behaviour-affecting fixes below
say otherwise.

### Removed

- Removed unused dependencies `tokio` (with `features = ["full"]`), `uuid`, and
  `serde_json`. `grep -rn 'tokio\|uuid\|serde_json' src` had zero matches; they
  pulled in a large transitive tree without being referenced. `serde` (derive)
  and `thiserror` remain and are used.
- Removed the false "async evaluation / `CellEval` trait" claims from crate and
  `cell` module docs. The engine is synchronous.

### Added

- `README.md` (overview, quick start, cell-type and formula tables,
  architecture diagram, examples, honest limits), `CHANGELOG.md`, and
  `RESULTS.md` (measured proof-of-work and evidence labels).
- Crate metadata: `readme = "README.md"`,
  `documentation = "https://docs.rs/spreadsheet-engine"`, and `homepage`.
- Examples: `examples/demo.rs` (deterministic end-to-end demo with assertions
  and an FNV-1a 64 golden digest) and `examples/bench_tick.rs` (rough 32x32
  tick-loop timing).
- 16 new doctests (17 total, up from 1) across crate, cell, formula, grid,
  engine, conservation, a2a, midi, training, and simulation docs.
- `A2ABus::total_sent()` monotonic message counter.
- `CellId` now derives `PartialOrd, Ord`.
- Root re-exports for `CellValue`, `A2AMessageKind`, and `ConservationTrend`
  (previously only reachable via their modules).

### Fixed

- **Engine state persistence:** `Engine::tick` now mutates cells in place via
  `Grid::get_mut`. In 0.1.0 the engine evaluated a clone and discarded it, so
  `TrainingCell` epochs, `SimulationCell` ticks, `MidiCell::last_event`, and
  `FormulaCell::cached`/`state` never persisted across ticks.
- **A2A routing in ticks:** `Engine::tick` now drains each A2A cell's inbox
  from `Engine::a2a_bus`, lets the cell process messages, and queues responses
  on the bus. Previously `a2a_bus` was never consulted by the engine.
- **Grid topological sort:** `eval_order()` now ignores dependencies on cells
  that are not present in the grid (0.1.0 inserted them into the in-degree map
  and returned `None`, misreporting a missing reference as a cycle). It also
  emits independent cells in ascending `CellId` order, making evaluation order
  deterministic instead of HashMap-order dependent.
- **Formula input wiring:** `Grid::insert` registers `FormulaCell::inputs` as
  dependencies automatically, so formulas no longer silently receive no inputs
  unless the caller also called `add_dependency`.
- **Missing formula inputs:** inputs are mapped positionally to
  `CellValue::Empty` when unresolved instead of being dropped by `filter_map`.
- **Formula edge cases:**
  - `Div` by zero returns `Error("DIV: division by zero")` (was `Number(NaN)`).
  - `Max`/`Min` on an empty/non-numeric range return an `Error` (was `±Infinity`).
  - `Average` on empty already returned an error; now `state` becomes
    `CellState::Error` for any error result (was always `Ready`).
  - `Entropy` uses signed `i64` bins so negative values remain distinct instead
    of all saturating to bin 0.
  - `Evolve` is deterministic: seeded from its inputs/parameters with SplitMix64
    instead of `SystemTime` nanos, so equal inputs produce equal outputs.
  - `Evolve` with `population_size == 0` returns an `Error` (was panic);
    `population_size == 1` no longer panics (`max(1)` survivor count);
    `mutation_rate` is clamped to `0..=1` (non-finite -> 0).
- **Engine cycle handling:** `tick()` computes `eval_order` before incrementing
  `tick`, so a failed tick leaves the counter unchanged. Cached values for
  cells removed from the grid are pruned on the next tick.
- **Deterministic MIDI input:** `Engine` sonifies the lowest-`CellId`
  dependency of a `Midi` cell (previously arbitrary `HashMap` first value).
  `MidiCell::sonify` now records `last_event` for vector chords too, so
  `note_off()` matches the last chord note.
- **Training completion:** `TrainingCell::step` marks the cell `Ready` on the
  final epoch (previously it stayed `Running` until one extra step).
- **Conservation saturation:** `ConservationMonitor::health` explicitly returns
  `0.0` for non-finite totals/budgets or overflowing sums and clamps the result
  to `0..=1`; existing zero/negative-budget behaviour (`1.0`) is preserved and
  documented.
- **A2A determinism:** `announce` target order, `announced()`, and
  `find_by_capability()` are sorted by `CellId`; `A2ACell::process_messages`
  moves the cell to `Ready` when it handled at least one message.
- **Compiler/clippy cleanliness:** removed all unused imports, unused variables,
  unnecessary `mut`, and replaced the `3.14` test literal that tripped
  `clippy::approx_constant`; `cargo clippy --all-targets -- -D warnings` and
  `cargo fmt --check` are clean.

### Behaviour-affecting notes (0.1.0 -> 0.2.0)

These follow from the fixes above and are documented rather than silent:

- `FormulaOp::Div` zero-divisor results changed from `Number(NaN)` to `Error`.
- `FormulaOp::Max`/`Min` empty results changed from `±Infinity` to `Error`.
- `FormulaCell::state` becomes `Error` when evaluation yields an error value.
- `Evolve` no longer uses wall-clock randomness, so repeated evaluations with
  the same inputs are reproducible (0.1.0 was non-deterministic).
- `eval_order()` no longer returns `None` for dangling/missing references, and
  its order among independent cells is now sorted rather than arbitrary.
- `Grid::insert` now creates dependency edges for formula inputs; replacing a
  cell keeps previously registered edges (call `remove` first to clear them).
- `Engine::tick` now persists mutations into the grid, so stateful cells
  advance once per tick instead of repeating their first step.
- `Midi` dependency selection is deterministic (lowest `CellId`).
- `TrainingCell` reaches `Ready` on the last epoch rather than one tick later.
- `serde_json`, `tokio`, and `uuid` are no longer direct dependencies; code
  that relied on them being re-exported/transitively available must depend on
  them directly.
