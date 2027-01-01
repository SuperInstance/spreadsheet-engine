# RESULTS — spreadsheet-engine 0.1.0 -> 0.2.0

Task: `cue-04` (runner `plans/plan_runner.py`, area `crate-improve`, priority P1).
Working copy: `.research-cache/outside-fixes/spreadsheet-engine-0.1.0/` (extracted
from the published 0.1.0 tarball; source of record).
Measured: 2026-12-29 on Linux (WSL2), `rustc 1.99.1 (58cf8f9c3 2026-10-13)`,
`cargo 1.99.1`, `clippy 0.1.99`.

Evidence labels: **[proved]** = asserted by a passing test/example; **[measured]**
= observed from a real command on this host; **[design]** = an intentional
scope/behaviour choice; **[inferred]** = reasoned but not directly tested;
**[unverified]** = not checked here.

## Dependency cleanup

`grep -rn 'tokio\|uuid\|serde_json' src` before removal: **0 matches** [measured].
`serde` derives are used across modules; `thiserror` is used in `error.rs`;
`serde_json` had 0 references anywhere in `src/` [measured].

| Metric | Before (0.1.0) | After (0.2.0) | Evidence |
|---|---:|---:|---|
| Declared dependencies | `serde`, `serde_json`, `thiserror`, `tokio` (full), `uuid` | `serde` (derive), `thiserror` | [measured] |
| `cargo tree --edges normal \| wc -l` | 49 | 17 | [measured] |
| Packages in `Cargo.lock` (`^name = ` count) | 74 | 10 | [measured] |

`cargo tree --edges normal` after: only `serde` (+ `serde_core`, `serde_derive`,
`proc-macro2`, `quote`, `syn`, `unicode-ident`) and `thiserror` (+ `thiserror-impl`)
[measured]. `Cargo.toml.orig` was moved to
`../spreadsheet-engine-Cargo.toml.orig` so packaging can proceed [measured].

## Compiler / clippy cleanup

| Metric | Before (0.1.0) | After (0.2.0) | Evidence |
|---|---:|---:|---|
| `cargo build` warnings (lib) | 9 (unused imports/variable) | 0 | [measured] |
| `cargo clippy --all-targets` | 9 lib + 12 test warnings (7 duplicates), 2 `approx_constant` deny errors | 0 warnings / 0 errors with `-D warnings` | [measured] |
| `cargo fmt --check` | not clean (rustfmt changes required) | PASS | [measured] |
| `RUSTDOCFLAGS='-D warnings' cargo doc --no-deps` | not checked at baseline | PASS | [measured] |

Mechanical fixes only: unused imports (`AgentCell`, `CellId`, `Error`,
`FormulaCell`, `Duration`, `CellResult`, `EvalContext`, `CellState`, `Cell`),
unused `result`/`n` bindings, needless `mut`, `map_or(false, ...)` -> matches,
and the test literal `3.14` (clippy `approx_constant`) -> `3.5`.

## Tests

| Metric | Before (0.1.0) | After (0.2.0) | Evidence |
|---|---:|---:|---|
| Unit tests (`cargo test --lib`) | 67 | 102 | [measured] |
| Doctests (`cargo test --doc`) | 1 | 17 | [measured] |
| Total (`cargo test`) | 68 | 119 | [measured] |

All pass in debug and release. New unit tests cover the audited defects below
(all **[proved]** by passing assertions):

- `formula`: empty ranges (`Sum`/`Average`/`Count`/`Max`/`Min`), division by zero
  (single and fold), non-numeric inputs skipped, negative-value entropy bins,
  Pareto edge cases (empty, odd tail, duplicates), `Conserve` short/partial
  inputs, deterministic `Evolve`, `Evolve` population sizes 0/1/empty input,
  `Species` k=0/1/flat/empty, error state caching, `Identity`.
- `grid`: 3-node cycle, self-cycle, missing/dangling dependencies ignored,
  deterministic sorted evaluation order, formula inputs auto-registered,
  removal cleaning edges, `dependents_of` sorted.
- `engine`: formula inputs without manual `add_dependency`, missing reference
  resolves as `Empty`, cycle error leaves `tick` unchanged, training advances
  across ticks, simulation advances across ticks, cached values pruned on cell
  removal, deterministic lowest-`CellId` MIDI dependency, A2A query/response
  routed inside `tick`.
- `conservation`: NaN/infinite/overflow saturation to 0, large-error saturation,
  zero/negative budget behaviour, NaN agent reported as a violation, trend
  improving/degrading/stable.
- `cell`/`midi`/`training`/`simulation`/`a2a`: label formatting (AA columns),
  number/ternary/vector MIDI events and clamps, vector `last_event`,
  final-epoch `Ready`, zero-epoch training, empty-state convergence, max-tick
  progress, `A2ABus::total_sent`, deterministic announce/find ordering.

## Golden demo (`examples/demo.rs`)

Command: `cargo run --release --example demo` [measured]. The demo builds a
2-budget grid with 11 cells (Value, Formula, Agent, Training, Simulation, MIDI,
A2A), ticks 5 times, asserts all expected values in code, and prints an FNV-1a
64 digest over every line before the digest line.

Recorded output summary:

```text
eval_order=B1,C1,A1,D1,A2,B2,C2,D2,A3,B3,C3
tick=1 A1=30.0000 D1=20.0000 A2=0.7000 B2=0.9000 C2=1.0000 D2=[0.9816,0.0000] A3=MIDI ch2 B3=42.0000 C3=42.0000 health=1.0000 violations=0 training_epoch=1 training_done=false sim_tick=1 sim_done=false sim_state=Running
...
tick=5 A1=30.0000 D1=20.0000 A2=0.7000 B2=0.9000 C2=0.4472 D2=[0.9280,0.0000] A3=MIDI ch2 B3=42.0000 C3=42.0000 health=1.0000 violations=0 training_epoch=5 training_done=true sim_tick=4 sim_done=true sim_state=Ready
conservation health=1.0000 healthy=true violations=0 total_gamma=0.9000 total_eta=1.1000 history_len=5 trend=Stable
a2a sent=3 queued=0 announced=B3,C3 echo_capable=B3
midi cell=A3 channel=2 note_on=[146,72,100] note_off=[130,72,0] state=Ready
training cell=C2 epoch=5 progress=1.0000 state=Ready done=true
simulation cell=D2 tick=4 state=Ready converged=false state_vector=[0.9280,0.0000]
final values A1=30.0000 B1=10.0000 C1=20.0000 D1=20.0000 A2=0.7000 B2=0.9000 C2=0.4472 D2=[0.9280,0.0000] A3=MIDI ch2 B3=42.0000 C3=42.0000
golden_digest=0x9a2bd8e753216821
```

- Golden digest: **`0x9a2bd8e753216821`** [measured; assertions pass = [proved]].
- Asserted in code: evaluation order, `A1 = 30`, `D1 = 20`, agent scores
  `0.7`/`0.9`, training loss at epoch 5 = `1/sqrt(5)` (~0.4472), simulation
  completes at max ticks 4, `B3 = C3 = 42` after A2A query/update, MIDI
  `[146,72,100]`/`[130,72,0]`, health `1.0`, zero violations, gamma `0.9`,
  eta `1.1`, A2A `total_sent == 3`, `total_queued == 0`, announced `[B3, C3]`,
  echo capability `[B3]`.
- Determinism: `eval_order` sorted, `Evolve` seeded from inputs, `Midi` picks
  lowest `CellId`, A2A targets sorted, no wall-clock randomness in the path
  [proved by repeated runs producing the same digest].

## Tick-loop timing (`examples/bench_tick.rs`)

Command: `cargo run --release --example bench_tick` [measured]. Grid: 32x32 =
1024 cells (column 0 `Value`, columns 1..31 `Formula(Sum)` chains of length 32
per row), 100 ticks per run, 5 runs, release profile.

```text
grid=32x32 cells=1024 ticks=100 runs=5
checksum=16896
median_ms=35.772 per_tick_us=357.7
runs_ms=[35.361, 35.718, 36.072, 35.772, 35.967]
```

- Median wall time per 100-tick run: **35.772 ms**; **357.7 us/tick** for
  1024 cells with ~1,984 dependency edges [measured].
- Checksum over the final column is asserted equal to `16896` on every run
  [proved].
- This is a rough wall-clock measurement on this host; repeated runs observed
  medians of 35.772 ms, 36.737 ms, and 38.696 ms (about 358–387 us/tick). It is
  not a Criterion benchmark and not comparable across hosts [measured].

## Defects fixed (summary)

1. `Engine::tick` evaluated cloned cells and discarded mutations; now mutates
   in place (`TrainingCell`, `SimulationCell`, `MidiCell`, `FormulaCell` state
   persist) [proved].
2. `Engine::tick` never touched `a2a_bus`; now drains/processes/responds for
   `A2A` cells [proved].
3. `FormulaOp::Div` by zero produced `NaN`; now `Error("DIV: division by zero")`
   [proved].
4. `FormulaOp::Max`/`Min` on empty ranges produced `±Infinity`; now `Error`
   [proved].
5. `FormulaCell::state` stayed `Ready` on error results; now `Error` [proved].
6. `Evolve` used `SystemTime` nanos (non-deterministic) and panicked for
   `population_size` 0/1; now seeded SplitMix64, errors on 0, handles 1 [proved].
7. `Entropy` cast negative bins to `u64` (saturating to 0); now signed `i64`
   bins [proved].
8. `Grid::eval_order` returned `None` when a dependency referenced a missing
   cell and used nondeterministic HashMap order; now ignores dangling refs and
   emits sorted deterministic order [proved].
9. `Grid::insert` did not register formula inputs; now auto-registers them
   [proved].
10. Missing formula inputs were dropped by `filter_map`; now kept as `Empty` at
    their positional slot [proved].
11. `Engine::tick` incremented `tick` before cycle detection; now leaves it
    unchanged on error, and prunes cached values for removed cells [proved].
12. `Midi` sonified an arbitrary `HashMap` dependency; now lowest `CellId`;
    vector chords record `last_event` [proved].
13. `TrainingCell::step` stayed `Running` on the final epoch; now `Ready`
    [proved].
14. `ConservationMonitor::health` lacked explicit non-finite/overflow guards;
    now saturates non-finite/overflow to 0 and clamps to 0..1 [proved].

By-design limits preserved and documented in README/rustdoc: synchronous model,
no LLM/network I/O, enum formulas (no string parser/A1 ranges), heuristic
Evolve/Species/Pareto semantics, synthetic training/simulation, raw 3-byte MIDI
events, fleet health compares sum(gamma+eta) to monitor `total_budget`,
metadata-only `tick_rate`/`data_sources`/`inputs`/`tick_interval`.

## Gates

All run from `.research-cache/outside-fixes/spreadsheet-engine-0.1.0/`:

| Gate | Result | Evidence |
|---|---|---|
| `cargo test` | PASS — 102 unit + 17 doctests | [measured] |
| `cargo test --release` | PASS — 102 unit + 17 doctests | [measured] |
| `cargo test --doc` | PASS — 17 doctests | [measured] |
| `cargo clippy --all-targets -- -D warnings` | PASS — 0 diagnostics | [measured] |
| `cargo fmt --check` | PASS | [measured] |
| `cargo run --release --example demo` | PASS — digest `0x9a2bd8e753216821` | [measured]/[proved] |
| `cargo package --allow-dirty --no-verify` | PASS — `target/package/spreadsheet-engine-0.2.0.crate` | [measured] |
| extra: `RUSTDOCFLAGS='-D warnings' cargo doc --no-deps` | PASS | [measured] |

`cargo publish` was **not** run (publisher gates publication).

## Assumptions / open risks

- Manifest metadata sets `readme = "README.md"`,
  `documentation = "https://docs.rs/spreadsheet-engine"`, and
  `homepage = "https://github.com/SuperInstance/spreadsheet-engine"` [design].
- Removing `tokio`, `uuid`, and `serde_json` can break downstream crates that
  accidentally relied on them through this crate's dependency graph; those
  crates should add their own dependency [inferred].
- MSRV was not tested; only `rustc 1.99.1` was used. `BTreeSet::pop_first`
  (used in `eval_order`) requires Rust 1.66+ [inferred].
- Golden digest includes formatted floating-point output (`{:.4}`); the digest
  is stable on this toolchain and architecture, and may change if libm rounding
  differs across platforms [unverified across platforms].
- `cargo package --allow-dirty --no-verify` checks packaging layout only; the
  package was not test-built from the `.crate` tarball after extraction
  [unverified].
- No real LLM, network, or `cmidi-core` integration exists or was added; these
  remain honest limits, not defects [design].
