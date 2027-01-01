//! Rough tick-loop timing on a 32x32 grid (not a Criterion benchmark).
//!
//! Run with:
//!
//! ```text
//! cargo run --release --example bench_tick
//! ```
//!
//! The grid has 32x32 = 1024 cells: column 0 holds value cells and columns
//! 1..31 hold `SUM(base, previous)` formulas, giving chains of length 32 per
//! row. It runs 100 ticks, repeated 5 times; the median wall time is printed.

use std::time::Instant;

use spreadsheet_engine::{Cell, CellId, Engine, FormulaCell, FormulaOp, Grid, ValueCell};

const SIZE: u32 = 32;
const TICKS: u64 = 100;
const RUNS: usize = 5;

fn build_grid() -> Grid {
    let mut grid = Grid::new();
    for row in 0..SIZE {
        for col in 0..SIZE {
            let id = CellId::new(row, col);
            let cell = if col == 0 {
                Cell::Value(ValueCell::number(row as f64 + 1.0))
            } else {
                let base = CellId::new(row, 0);
                let prev = CellId::new(row, col - 1);
                Cell::Formula(FormulaCell::new(FormulaOp::Sum, vec![base, prev]))
            };
            grid.insert(id, cell);
        }
    }
    grid
}

fn run_once() -> (f64, f64) {
    let mut engine = Engine::new(build_grid());
    let start = Instant::now();
    engine
        .run_ticks(TICKS)
        .expect("benchmark grid must be acyclic");
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let checksum: f64 = engine
        .all_values()
        .iter()
        .filter(|(id, _)| id.col == SIZE - 1)
        .filter_map(|(_, v)| v.as_f64())
        .sum();
    (elapsed_ms, checksum)
}

fn main() {
    let mut runs = Vec::with_capacity(RUNS);
    let mut checksum = 0.0;
    for _ in 0..RUNS {
        let (ms, sum) = run_once();
        runs.push(ms);
        checksum = sum;
        assert!((sum - 16_896.0).abs() < 1e-9, "unexpected checksum {}", sum);
    }
    let mut sorted = runs.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = sorted[sorted.len() / 2];
    let per_tick_us = median * 1000.0 / TICKS as f64;
    println!(
        "grid={}x{} cells={} ticks={} runs={}",
        SIZE,
        SIZE,
        SIZE * SIZE,
        TICKS,
        RUNS
    );
    println!("checksum={:.0}", checksum);
    println!("median_ms={:.3} per_tick_us={:.1}", median, per_tick_us);
    let run_list: Vec<String> = runs.iter().map(|t| format!("{:.3}", t)).collect();
    println!("runs_ms=[{}]", run_list.join(", "));
}
