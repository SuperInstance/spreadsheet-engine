//! Formula evaluator — standard math + evolutionary operations.
//!
//! The living spreadsheet supports not just `SUM` and `AVERAGE` but also
//! evolutionary formulas from the SuperInstance ecosystem:
//!
//! - `EVOLVE` — deterministic seeded mutation/selection over cell values
//! - `SPECIES` — count occupied 1-D bins (range partition, not k-means)
//! - `PARETO` — count non-dominated pairs
//! - `ENTROPY` — measure binned diversity of a range
//! - `CONSERVE` — track conservation law across (gamma, eta, budget) triplets
//!
//! Formulas take already-resolved input values; there is no string formula
//! parser and no A1 range syntax. Unknown or missing dependencies arrive as
//! [`CellValue::Empty`] and are skipped by numeric reductions.
//!
//! # Examples
//!
//! ```
//! use spreadsheet_engine::{CellValue, FormulaCell, FormulaOp};
//!
//! let mut sum = FormulaCell::new(FormulaOp::Sum, vec![]);
//! assert_eq!(
//!     sum.evaluate(&[CellValue::Number(1.0), CellValue::Empty, CellValue::Number(2.0)]),
//!     CellValue::Number(3.0)
//! );
//!
//! let mut div = FormulaCell::new(FormulaOp::Div, vec![]);
//! assert!(div.evaluate(&[CellValue::Number(1.0), CellValue::Number(0.0)]).is_error());
//! ```

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::cell::{CellId, CellState, CellValue};

// ── Formula Operations ───────────────────────────────────────────────

/// Operations a formula cell can perform.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FormulaOp {
    /// Add numeric inputs left to right.
    Add,
    /// Subtract numeric inputs left to right.
    Sub,
    /// Multiply numeric inputs left to right.
    Mul,
    /// Divide numeric inputs left to right; a zero divisor yields an error.
    Div,
    /// Sum numeric inputs; an empty range sums to `0.0`.
    Sum,
    /// Average numeric inputs; an empty range yields an error.
    Average,
    /// Count non-empty inputs of any type.
    Count,
    /// Maximum numeric input; an empty range yields an error.
    Max,
    /// Minimum numeric input; an empty range yields an error.
    Min,
    /// No-op (identity): first input, or [`CellValue::Empty`].
    Identity,
    /// Heuristic evolutionary search: mutate, keep the fittest half, repeat.
    /// Params: generations, population_size, mutation_rate.
    Evolve {
        generations: u32,
        population_size: usize,
        mutation_rate: f64,
    },
    /// Cluster cells by similarity (k-means over ternary vectors).
    Species { k: usize },
    /// Find Pareto-optimal cells (multi-objective).
    Pareto,
    /// Shannon entropy of a binned histogram of the numeric inputs.
    Entropy,
    /// Health of `(gamma, eta, budget)` triplets, 1.0 when nothing to check.
    Conserve,
}

impl std::fmt::Display for FormulaOp {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            FormulaOp::Add => write!(f, "ADD"),
            FormulaOp::Sub => write!(f, "SUB"),
            FormulaOp::Mul => write!(f, "MUL"),
            FormulaOp::Div => write!(f, "DIV"),
            FormulaOp::Sum => write!(f, "SUM"),
            FormulaOp::Average => write!(f, "AVERAGE"),
            FormulaOp::Count => write!(f, "COUNT"),
            FormulaOp::Max => write!(f, "MAX"),
            FormulaOp::Min => write!(f, "MIN"),
            FormulaOp::Evolve { .. } => write!(f, "EVOLVE"),
            FormulaOp::Species { .. } => write!(f, "SPECIES"),
            FormulaOp::Pareto => write!(f, "PARETO"),
            FormulaOp::Entropy => write!(f, "ENTROPY"),
            FormulaOp::Conserve => write!(f, "CONSERVE"),
            FormulaOp::Identity => write!(f, "IDENTITY"),
        }
    }
}

// ── Formula Cell ─────────────────────────────────────────────────────

/// A cell containing a formula that operates over a range of inputs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormulaCell {
    pub operation: FormulaOp,
    /// Input cell IDs this formula reads from (in order).
    pub inputs: Vec<CellId>,
    /// Cached result from last evaluation.
    pub cached: CellValue,
    pub state: CellState,
}

impl FormulaCell {
    /// Create an unevaluated formula cell.
    pub fn new(op: FormulaOp, inputs: Vec<CellId>) -> Self {
        Self {
            operation: op,
            inputs,
            cached: CellValue::Empty,
            state: CellState::Idle,
        }
    }

    /// Evaluate this formula given the resolved input values.
    ///
    /// `state` becomes [`CellState::Error`] when the result is a
    /// [`CellValue::Error`], otherwise [`CellState::Ready`]; `cached` always
    /// holds the latest result.
    ///
    /// # Examples
    ///
    /// ```
    /// use spreadsheet_engine::{CellState, CellValue, FormulaCell, FormulaOp};
    ///
    /// let mut f = FormulaCell::new(FormulaOp::Average, vec![]);
    /// assert_eq!(
    ///     f.evaluate(&[CellValue::Number(2.0), CellValue::Number(4.0)]),
    ///     CellValue::Number(3.0)
    /// );
    /// assert_eq!(f.state, CellState::Ready);
    ///
    /// assert!(f.evaluate(&[]).is_error());
    /// assert_eq!(f.state, CellState::Error);
    /// ```
    pub fn evaluate(&mut self, values: &[CellValue]) -> CellValue {
        // An error or a non-finite number among the inputs is never skipped.
        let bad = values.iter().find_map(|v| match v {
            CellValue::Error(e) => Some(e.clone()),
            CellValue::Number(n) if !n.is_finite() => Some("input is not finite".into()),
            _ => None,
        });
        if let Some(e) = bad {
            self.cached = CellValue::Error(e);
            self.state = CellState::Error;
            return self.cached.clone();
        }
        let result = match &self.operation {
            FormulaOp::Add => arithmetic(values, |a, b| a + b),
            FormulaOp::Sub => arithmetic(values, |a, b| a - b),
            FormulaOp::Mul => arithmetic(values, |a, b| a * b),
            // A zero divisor is refused with a message that says so, rather
            // than producing a NaN that the finite-result guard below would
            // turn into a generic error.
            FormulaOp::Div => divide(values),
            FormulaOp::Sum => {
                let sum: f64 = values.iter().filter_map(|v| v.as_f64()).sum();
                CellValue::Number(sum)
            }
            FormulaOp::Average => {
                let nums: Vec<f64> = values.iter().filter_map(|v| v.as_f64()).collect();
                if nums.is_empty() {
                    CellValue::Error("AVERAGE: no numbers".into())
                } else {
                    CellValue::Number(nums.iter().sum::<f64>() / nums.len() as f64)
                }
            }
            FormulaOp::Count => {
                CellValue::Number(values.iter().filter(|v| !v.is_empty()).count() as f64)
            }
            // An empty or non-numeric range is an error, not an infinity.
            FormulaOp::Max => {
                numeric_extreme(values, f64::NEG_INFINITY, f64::max, "MAX: no numbers")
            }
            FormulaOp::Min => numeric_extreme(values, f64::INFINITY, f64::min, "MIN: no numbers"),
            FormulaOp::Identity => values.first().cloned().unwrap_or(CellValue::Empty),
            FormulaOp::Entropy => compute_entropy(values),
            FormulaOp::Pareto => compute_pareto(values),
            FormulaOp::Evolve {
                generations,
                population_size,
                mutation_rate,
            } => simulate_evolve(values, *generations, *population_size, *mutation_rate),
            FormulaOp::Species { k } => simulate_species(values, *k),
            FormulaOp::Conserve => compute_conserve(values),
        };
        let result = match result {
            CellValue::Number(n) if !n.is_finite() => CellValue::Error("no finite result".into()),
            other => other,
        };
        self.cached = result.clone();
        self.state = if result.is_error() {
            CellState::Error
        } else {
            CellState::Ready
        };
        result
    }
}

// ── Arithmetic helpers ───────────────────────────────────────────────

fn arithmetic(values: &[CellValue], op: impl Fn(f64, f64) -> f64) -> CellValue {
    let nums: Vec<f64> = values.iter().filter_map(|v| v.as_f64()).collect();
    if nums.len() < 2 {
        return CellValue::Error("Need at least 2 values".into());
    }
    let result = nums[1..].iter().fold(nums[0], |acc, &v| op(acc, v));
    CellValue::Number(result)
}

fn divide(values: &[CellValue]) -> CellValue {
    let nums: Vec<f64> = values.iter().filter_map(|v| v.as_f64()).collect();
    if nums.len() < 2 {
        return CellValue::Error("Need at least 2 values".into());
    }
    let mut acc = nums[0];
    for &v in &nums[1..] {
        if v.abs() < 1e-12 {
            return CellValue::Error("DIV: division by zero".into());
        }
        acc /= v;
    }
    CellValue::Number(acc)
}

fn numeric_extreme(
    values: &[CellValue],
    init: f64,
    op: impl Fn(f64, f64) -> f64,
    empty_msg: &str,
) -> CellValue {
    let nums: Vec<f64> = values.iter().filter_map(|v| v.as_f64()).collect();
    if nums.is_empty() {
        return CellValue::Error(empty_msg.into());
    }
    CellValue::Number(nums.iter().copied().fold(init, op))
}

// ── Entropy ──────────────────────────────────────────────────────────

/// Shannon entropy: H = -Σ p_i * log2(p_i).
fn numbers(values: &[CellValue]) -> Vec<f64> {
    values.iter().filter_map(|v| v.as_f64()).collect()
}

fn error(msg: &str) -> CellValue {
    CellValue::Error(msg.into())
}

fn compute_entropy(values: &[CellValue]) -> CellValue {
    let nums = numbers(values);
    if nums.is_empty() {
        return error("ENTROPY: no numbers");
    }
    // Shannon entropy of the values rounded to 0.01.
    let mut counts: HashMap<u64, usize> = HashMap::new();
    for &n in &nums {
        // Adding 0.0 makes -0.0 and 0.0 the same bin.
        *counts
            .entry(((n * 100.0).round() + 0.0).to_bits())
            .or_insert(0) += 1;
    }
    let total = nums.len() as f64;
    let mut counts: Vec<usize> = counts.into_values().collect();
    counts.sort_unstable();
    let entropy: f64 = counts
        .iter()
        .map(|&c| {
            let p = c as f64 / total;
            -p * p.log2()
        })
        .sum();
    CellValue::Number(entropy)
}

fn compute_pareto(values: &[CellValue]) -> CellValue {
    let nums = numbers(values);
    if nums.is_empty() || nums.len() % 2 != 0 || nums.len() > MAX_INPUTS {
        return error("PARETO: need pairs of numbers, at most 10000 numbers");
    }
    // Consecutive pairs are (objective1, objective2); larger is better.
    let points: Vec<[f64; 2]> = nums.chunks(2).map(|c| [c[0], c[1]]).collect();
    let count = points
        .iter()
        .filter(|p| {
            !points
                .iter()
                .any(|q| q[0] >= p[0] && q[1] >= p[1] && (q[0] > p[0] || q[1] > p[1]))
        })
        .count();
    CellValue::Number(count as f64)
}

/// Most numbers PARETO and EVOLVE take.
const MAX_INPUTS: usize = 10_000;
/// Most gene evaluations (generations x population x inputs) of one EVOLVE.
const MAX_EVOLVE_WORK: u64 = 10_000_000;

fn fitness(individual: &[f64]) -> f64 {
    individual.iter().map(|x| x.abs()).sum()
}

/// Deterministic SplitMix64 generator; no time or OS entropy involved.
struct SeededRng {
    state: u64,
}

impl SeededRng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)` with 53 bits of precision.
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn index(&mut self, len: usize) -> usize {
        if len == 0 {
            return 0;
        }
        (self.next_u64() % len as u64) as usize
    }
}

fn seed_from_inputs(nums: &[f64], generations: u32, pop_size: usize, mutation_rate: f64) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &v in nums {
        hash = (hash ^ v.to_bits()).wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash = (hash ^ generations as u64).wrapping_mul(0x0000_0100_0000_01B3);
    hash = (hash ^ pop_size as u64).wrapping_mul(0x0000_0100_0000_01B3);
    let rate_bits = if mutation_rate.is_nan() {
        u64::MAX
    } else {
        mutation_rate.to_bits()
    };
    (hash ^ rate_bits).wrapping_mul(0x0000_0100_0000_01B3)
}

/// Simple genetic search: random mutations, keep fittest, repeat.
/// Fitness = sum of absolute values (maximize total energy).
///
/// The search is deterministic: the seed is derived from the inputs, so the
/// same cell always evolves the same way. An empty input, a population below
/// 2, a mutation rate outside 0..=1, or a run larger than
/// [`MAX_EVOLVE_WORK`] gene evaluations is refused rather than run.
fn simulate_evolve(
    values: &[CellValue],
    generations: u32,
    pop_size: usize,
    mutation_rate: f64,
) -> CellValue {
    let nums = numbers(values);
    if nums.is_empty() {
        return error("EVOLVE: no numbers");
    }
    let work = (u64::from(generations) + 1)
        .saturating_mul(pop_size as u64)
        .saturating_mul(nums.len() as u64);
    if pop_size < 2 || nums.len() > MAX_INPUTS || work > MAX_EVOLVE_WORK {
        return error("EVOLVE: population must be 2 or more, and the run not too large");
    }
    if !(0.0..=1.0).contains(&mutation_rate) {
        return error("EVOLVE: mutation rate must be between 0 and 1");
    }
    let mut rng = SeededRng::new(seed_from_inputs(
        &nums,
        generations,
        pop_size,
        mutation_rate,
    ));
    let mut population: Vec<Vec<f64>> = (0..pop_size)
        .map(|_| {
            nums.iter()
                .map(|&v| v + (rng.next_f64() - 0.5) * 2.0)
                .collect()
        })
        .collect();

    let survivors = (pop_size / 2).max(1);
    for _ in 0..generations {
        // The fitter half survives and breeds mutated copies.
        population.sort_by(|a, b| {
            fitness(b)
                .partial_cmp(&fitness(a))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        population.truncate(survivors);
        let parents = population.clone();
        while population.len() < pop_size {
            let parent = &parents[rng.index(parents.len())];
            let child: Vec<f64> = parent
                .iter()
                .map(|&v| {
                    if rng.next_f64() < mutation_rate {
                        v + (rng.next_f64() - 0.5) * 2.0
                    } else {
                        v
                    }
                })
                .collect();
            population.push(child);
        }
    }

    population.sort_by(|a, b| {
        fitness(b)
            .partial_cmp(&fitness(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let best = population.swap_remove(0);
    if best.iter().all(|x| x.is_finite()) {
        CellValue::Vector(best)
    } else {
        error("EVOLVE: overflow")
    }
}

fn simulate_species(values: &[CellValue], k: usize) -> CellValue {
    let nums = numbers(values);
    if nums.is_empty() || k == 0 {
        return error("SPECIES: need numbers and k of 1 or more");
    }
    let min = nums.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = nums.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let range = max - min;
    if !range.is_finite() {
        return error("SPECIES: range too large");
    }
    if range == 0.0 {
        return CellValue::Number(1.0);
    }
    // Occupied bins among k equally spaced centres.
    let bins: std::collections::HashSet<usize> = nums
        .iter()
        .map(|&n| ((n - min) / range * (k as f64 - 1.0)).round() as usize)
        .collect();
    CellValue::Number(bins.len() as f64)
}

fn compute_conserve(values: &[CellValue]) -> CellValue {
    // Conservation: consecutive triplets (gamma, eta, budget); gamma + eta = budget.
    let nums = numbers(values);
    if nums.is_empty() || nums.len() % 3 != 0 {
        return error("CONSERVE: need triplets of numbers");
    }
    let count = (nums.len() / 3) as f64;
    let total_error: f64 = nums.chunks(3).map(|c| (c[0] + c[1] - c[2]).abs()).sum();
    let largest = nums.chunks(3).map(|c| c[2]).fold(0.0_f64, f64::max);
    if !total_error.is_finite() {
        return error("CONSERVE: overflow");
    }
    let health = 1.0 - (total_error / count / largest.max(0.01)).min(1.0);
    CellValue::Number(health)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_formula_add() {
        let mut f = FormulaCell::new(FormulaOp::Add, vec![CellId::new(0, 0), CellId::new(0, 1)]);
        let result = f.evaluate(&[CellValue::Number(3.0), CellValue::Number(4.0)]);
        assert_eq!(result, CellValue::Number(7.0));
    }

    #[test]
    fn test_formula_mul() {
        let mut f = FormulaCell::new(FormulaOp::Mul, vec![CellId::new(0, 0), CellId::new(0, 1)]);
        let result = f.evaluate(&[CellValue::Number(3.0), CellValue::Number(4.0)]);
        assert_eq!(result, CellValue::Number(12.0));
    }

    #[test]
    fn test_formula_div() {
        let mut f = FormulaCell::new(FormulaOp::Div, vec![CellId::new(0, 0), CellId::new(0, 1)]);
        let result = f.evaluate(&[CellValue::Number(10.0), CellValue::Number(2.0)]);
        assert_eq!(result, CellValue::Number(5.0));
    }

    #[test]
    fn test_formula_div_by_zero() {
        let mut f = FormulaCell::new(FormulaOp::Div, vec![CellId::new(0, 0), CellId::new(0, 1)]);
        let result = f.evaluate(&[CellValue::Number(10.0), CellValue::Number(0.0)]);
        assert!(result.is_error() || result.as_f64().is_some_and(|v| v.is_nan()));
    }

    #[test]
    fn test_formula_sum() {
        let mut f = FormulaCell::new(FormulaOp::Sum, vec![]);
        let result = f.evaluate(&[
            CellValue::Number(1.0),
            CellValue::Number(2.0),
            CellValue::Number(3.0),
        ]);
        assert_eq!(result, CellValue::Number(6.0));
    }

    #[test]
    fn test_formula_average() {
        let mut f = FormulaCell::new(FormulaOp::Average, vec![]);
        let result = f.evaluate(&[CellValue::Number(2.0), CellValue::Number(4.0)]);
        assert_eq!(result, CellValue::Number(3.0));
    }

    #[test]
    fn test_formula_count() {
        let mut f = FormulaCell::new(FormulaOp::Count, vec![]);
        let result = f.evaluate(&[
            CellValue::Number(1.0),
            CellValue::Empty,
            CellValue::Number(3.0),
        ]);
        assert_eq!(result, CellValue::Number(2.0)); // counts non-empty
    }

    #[test]
    fn test_formula_max_min() {
        let mut f = FormulaCell::new(FormulaOp::Max, vec![]);
        let result = f.evaluate(&[
            CellValue::Number(1.0),
            CellValue::Number(5.0),
            CellValue::Number(3.0),
        ]);
        assert_eq!(result, CellValue::Number(5.0));

        let mut f2 = FormulaCell::new(FormulaOp::Min, vec![]);
        let result2 = f2.evaluate(&[
            CellValue::Number(1.0),
            CellValue::Number(5.0),
            CellValue::Number(3.0),
        ]);
        assert_eq!(result2, CellValue::Number(1.0));
    }

    #[test]
    fn test_formula_empty_ranges() {
        let mut sum = FormulaCell::new(FormulaOp::Sum, vec![]);
        assert_eq!(sum.evaluate(&[]), CellValue::Number(0.0));

        let mut count = FormulaCell::new(FormulaOp::Count, vec![]);
        assert_eq!(count.evaluate(&[]), CellValue::Number(0.0));

        let mut avg = FormulaCell::new(FormulaOp::Average, vec![]);
        assert_eq!(
            avg.evaluate(&[]),
            CellValue::Error("AVERAGE: no numbers".into())
        );

        let mut max = FormulaCell::new(FormulaOp::Max, vec![]);
        assert_eq!(
            max.evaluate(&[CellValue::Empty]),
            CellValue::Error("MAX: no numbers".into())
        );

        let mut min = FormulaCell::new(FormulaOp::Min, vec![]);
        assert_eq!(
            min.evaluate(&[]),
            CellValue::Error("MIN: no numbers".into())
        );
    }

    #[test]
    fn test_formula_non_numeric_inputs_are_skipped() {
        let mut sum = FormulaCell::new(FormulaOp::Sum, vec![]);
        let result = sum.evaluate(&[
            CellValue::Number(2.0),
            CellValue::Text("x".into()),
            CellValue::Empty,
            CellValue::Bool(true),
        ]);
        assert_eq!(result, CellValue::Number(3.0));
    }

    #[test]
    fn test_formula_entropy() {
        let mut f = FormulaCell::new(FormulaOp::Entropy, vec![]);
        // All same → entropy = 0
        let result = f.evaluate(&[
            CellValue::Number(1.0),
            CellValue::Number(1.0),
            CellValue::Number(1.0),
        ]);
        assert_eq!(result, CellValue::Number(0.0));
    }

    #[test]
    fn test_formula_entropy_diverse() {
        let mut f = FormulaCell::new(FormulaOp::Entropy, vec![]);
        // Diverse values → entropy > 0
        let result = f.evaluate(&[
            CellValue::Number(1.0),
            CellValue::Number(2.0),
            CellValue::Number(3.0),
            CellValue::Number(4.0),
        ]);
        if let CellValue::Number(h) = result {
            assert!(h > 0.0, "Diverse values should have positive entropy");
        }
    }

    #[test]
    fn test_formula_pareto() {
        let mut f = FormulaCell::new(FormulaOp::Pareto, vec![]);
        // 3 points: (1,5), (3,3), (5,1) — all Pareto-optimal
        let result = f.evaluate(&[
            CellValue::Number(1.0),
            CellValue::Number(5.0),
            CellValue::Number(3.0),
            CellValue::Number(3.0),
            CellValue::Number(5.0),
            CellValue::Number(1.0),
        ]);
        if let CellValue::Number(n) = result {
            assert!(n >= 1.0, "At least 1 Pareto point");
        }
    }

    #[test]
    fn test_formula_conserve() {
        let mut f = FormulaCell::new(FormulaOp::Conserve, vec![]);
        // (0.3, 0.2, 0.5) → γ+η=budget, conserved
        let result = f.evaluate(&[
            CellValue::Number(0.3),
            CellValue::Number(0.2),
            CellValue::Number(0.5),
        ]);
        if let CellValue::Number(h) = result {
            assert!(h > 0.9, "Should be healthy: {}", h);
        }
    }

    #[test]
    fn test_formula_conserve_violated() {
        let mut f = FormulaCell::new(FormulaOp::Conserve, vec![]);
        // (0.9, 0.8, 0.5) → γ+η >> budget, violated
        let result = f.evaluate(&[
            CellValue::Number(0.9),
            CellValue::Number(0.8),
            CellValue::Number(0.5),
        ]);
        if let CellValue::Number(h) = result {
            assert!(h < 1.0, "Should be unhealthy: {}", h);
        }
    }

    #[test]
    fn test_formula_evolve() {
        let mut f = FormulaCell::new(
            FormulaOp::Evolve {
                generations: 10,
                population_size: 20,
                mutation_rate: 0.3,
            },
            vec![],
        );
        let result = f.evaluate(&[
            CellValue::Number(1.0),
            CellValue::Number(2.0),
            CellValue::Number(3.0),
        ]);
        // Should return a vector (the fittest individual)
        assert!(matches!(result, CellValue::Vector(_)));
    }

    #[test]
    fn test_formula_evolve_is_deterministic() {
        let op = FormulaOp::Evolve {
            generations: 8,
            population_size: 12,
            mutation_rate: 0.25,
        };
        let input = [
            CellValue::Number(1.0),
            CellValue::Number(-2.0),
            CellValue::Number(0.5),
        ];
        let mut a = FormulaCell::new(op.clone(), vec![]);
        let mut b = FormulaCell::new(op, vec![]);
        let ra = a.evaluate(&input);
        let rb = b.evaluate(&input);
        assert_eq!(ra, rb);
        // Same cell evaluated twice also returns the same result.
        assert_eq!(a.evaluate(&input), ra);
    }

    #[test]
    /// Correction in the 0.2 line: a population below 2 and an empty input
    /// are refused rather than answered. (Was
    /// `test_formula_evolve_small_populations`, which expected a
    /// population of 1 to run and an empty input to give an empty vector.)
    fn test_formula_evolve_small_populations_and_empty_input() {
        let input = [CellValue::Number(1.0), CellValue::Number(2.0)];

        let mut one = FormulaCell::new(
            FormulaOp::Evolve {
                generations: 3,
                population_size: 1,
                mutation_rate: 0.5,
            },
            vec![],
        );
        // A population of 1 cannot breed: it is refused, not a panic.
        assert!(one.evaluate(&input).is_error());

        let mut zero = FormulaCell::new(
            FormulaOp::Evolve {
                generations: 3,
                population_size: 0,
                mutation_rate: 0.5,
            },
            vec![],
        );
        assert!(zero.evaluate(&input).is_error());

        let mut empty = FormulaCell::new(
            FormulaOp::Evolve {
                generations: 3,
                population_size: 4,
                mutation_rate: 0.5,
            },
            vec![],
        );
        assert!(empty.evaluate(&[]).is_error());
    }

    #[test]
    fn test_formula_species() {
        let mut f = FormulaCell::new(FormulaOp::Species { k: 3 }, vec![]);
        let result = f.evaluate(&[
            CellValue::Number(1.0),
            CellValue::Number(50.0),
            CellValue::Number(99.0),
        ]);
        if let CellValue::Number(n) = result {
            assert!(n >= 1.0, "Should find at least 1 species");
        }
    }

    #[test]
    fn test_formula_display() {
        assert_eq!(format!("{}", FormulaOp::Add), "ADD");
        assert_eq!(
            format!(
                "{}",
                FormulaOp::Evolve {
                    generations: 10,
                    population_size: 20,
                    mutation_rate: 0.3
                }
            ),
            "EVOLVE"
        );
    }

    #[test]
    fn test_formula_cached() {
        let mut f = FormulaCell::new(FormulaOp::Sum, vec![]);
        f.evaluate(&[CellValue::Number(1.0), CellValue::Number(2.0)]);
        assert_eq!(f.cached, CellValue::Number(3.0));
        assert_eq!(f.state, CellState::Ready);
    }

    #[test]
    fn test_formula_error_state() {
        let mut f = FormulaCell::new(FormulaOp::Max, vec![]);
        let result = f.evaluate(&[CellValue::Empty]);
        assert!(result.is_error());
        assert_eq!(f.state, CellState::Error);
        assert!(f.cached.is_error());
    }

    #[test]
    fn test_formula_identity() {
        let mut f = FormulaCell::new(FormulaOp::Identity, vec![]);
        assert_eq!(
            f.evaluate(&[CellValue::Number(4.0)]),
            CellValue::Number(4.0)
        );
        assert_eq!(f.evaluate(&[]), CellValue::Empty);
    }

    #[test]
    fn test_evolve_doctest_equivalent() {
        let op = FormulaOp::Evolve {
            generations: 5,
            population_size: 8,
            mutation_rate: 0.2,
        };
        let mut a = FormulaCell::new(op.clone(), vec![]);
        let mut b = FormulaCell::new(op, vec![]);
        let input = [CellValue::Number(1.0), CellValue::Number(2.0)];
        assert_eq!(a.evaluate(&input), b.evaluate(&input));
    }

    #[test]
    /// Correction in the 0.2 line: a partial triplet is malformed input
    /// and is refused, not silently ignored. (Was
    /// `test_formula_conserve_short_and_partial_inputs`.)
    fn test_formula_conserve_rejects_odd_input() {
        let mut f = FormulaCell::new(FormulaOp::Conserve, vec![]);
        assert!(f
            .evaluate(&[CellValue::Number(1.0), CellValue::Number(2.0)])
            .is_error());
        assert!(f
            .evaluate(&[
                CellValue::Number(0.5),
                CellValue::Number(0.5),
                CellValue::Number(1.0),
                CellValue::Number(99.0),
            ])
            .is_error());
        // A whole triplet is scored: gamma + eta == budget => health 1.0.
        assert_eq!(
            f.evaluate(&[
                CellValue::Number(0.5),
                CellValue::Number(0.5),
                CellValue::Number(1.0),
            ]),
            CellValue::Number(1.0)
        );
    }

    #[test]
    fn test_formula_div_by_zero_in_fold() {
        let mut f = FormulaCell::new(FormulaOp::Div, vec![]);
        let result = f.evaluate(&[
            CellValue::Number(100.0),
            CellValue::Number(5.0),
            CellValue::Number(0.0),
        ]);
        assert!(result.is_error());
    }

    #[test]
    fn test_formula_entropy_negative_values_stay_distinct() {
        let mut f = FormulaCell::new(FormulaOp::Entropy, vec![]);
        let diverse = f.evaluate(&[
            CellValue::Number(-1.0),
            CellValue::Number(-2.0),
            CellValue::Number(-3.0),
        ]);
        assert!(matches!(diverse, CellValue::Number(h) if h > 0.0));

        let same = f.evaluate(&[CellValue::Number(-1.0), CellValue::Number(-1.0)]);
        assert_eq!(same, CellValue::Number(0.0));
    }

    #[test]
    /// Correction in the 0.2 line: PARETO needs whole pairs; an empty or
    /// odd-length input is malformed and is refused. (Was
    /// `test_formula_pareto_edge_cases`.)
    fn test_formula_pareto_rejects_odd_input() {
        let mut f = FormulaCell::new(FormulaOp::Pareto, vec![]);
        assert!(f.evaluate(&[]).is_error());
        assert!(f.evaluate(&[CellValue::Number(1.0)]).is_error());
        // A trailing unpaired value is refused too.
        assert!(f
            .evaluate(&[
                CellValue::Number(2.0),
                CellValue::Number(2.0),
                CellValue::Number(1.0),
                CellValue::Number(1.0),
                CellValue::Number(9.0),
            ])
            .is_error());
        // Two whole pairs, one dominated: one non-dominated point.
        assert_eq!(
            f.evaluate(&[
                CellValue::Number(2.0),
                CellValue::Number(2.0),
                CellValue::Number(1.0),
                CellValue::Number(1.0),
            ]),
            CellValue::Number(1.0)
        );
        // Duplicate points are both non-dominated.
        assert_eq!(
            f.evaluate(&[
                CellValue::Number(1.0),
                CellValue::Number(1.0),
                CellValue::Number(1.0),
                CellValue::Number(1.0)
            ]),
            CellValue::Number(2.0)
        );
    }

    #[test]
    /// Correction in the 0.2 line: SPECIES needs k of at least 1 and a
    /// non-empty input; both are refused otherwise. (Was
    /// `test_formula_species_edge_cases`.)
    fn test_formula_species_rejects_k_zero_and_empty_input() {
        let mut zero = FormulaCell::new(FormulaOp::Species { k: 0 }, vec![]);
        assert!(zero.evaluate(&[CellValue::Number(1.0)]).is_error());

        let mut one = FormulaCell::new(FormulaOp::Species { k: 1 }, vec![]);
        assert_eq!(
            one.evaluate(&[CellValue::Number(1.0), CellValue::Number(2.0)]),
            CellValue::Number(1.0)
        );

        let mut flat = FormulaCell::new(FormulaOp::Species { k: 3 }, vec![]);
        assert_eq!(
            flat.evaluate(&[CellValue::Number(5.0), CellValue::Number(5.0)]),
            CellValue::Number(1.0)
        );

        assert!(flat.evaluate(&[]).is_error());
    }
}
