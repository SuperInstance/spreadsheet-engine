//! Formula evaluator — standard math + evolutionary operations.
//!
//! The living spreadsheet supports not just `SUM` and `AVERAGE` but also
//! evolutionary formulas from the SuperInstance ecosystem:
//!
//! - `EVOLVE` — genetic optimization over cell values
//! - `SPECIES` — cluster cells by similarity
//! - `PARETO` — find Pareto-optimal cells
//! - `ENTROPY` — measure diversity of a range
//! - `CONSERVE` — track conservation law across cells

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::cell::{CellId, CellState, CellValue};

// ── Formula Operations ───────────────────────────────────────────────

/// Operations a formula cell can perform.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FormulaOp {
    /// Arithmetic: ADD, SUB, MUL, DIV.
    Add,
    Sub,
    Mul,
    Div,
    /// Sum a range of cells.
    Sum,
    /// Average of a range.
    Average,
    /// Count non-empty cells.
    Count,
    /// Maximum value in range.
    Max,
    /// Minimum value in range.
    Min,
    /// No-op (identity).
    Identity,
    /// Genetic optimization: mutate cell values, select fittest, repeat.
    /// Params: generations, population_size, mutation_rate.
    Evolve {
        generations: u32,
        population_size: usize,
        mutation_rate: f64,
    },
    /// Cluster cells by similarity (k-means over ternary vectors).
    Species {
        k: usize,
    },
    /// Find Pareto-optimal cells (multi-objective).
    Pareto,
    /// Shannon entropy of a range (diversity measure).
    Entropy,
    /// Track conservation: verify γ + η = budget across cells.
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
    /// Input cell IDs this formula reads from.
    pub inputs: Vec<CellId>,
    /// Cached result from last evaluation.
    pub cached: CellValue,
    pub state: CellState,
}

impl FormulaCell {
    pub fn new(op: FormulaOp, inputs: Vec<CellId>) -> Self {
        Self {
            operation: op,
            inputs,
            cached: CellValue::Empty,
            state: CellState::Idle,
        }
    }

    /// Evaluate this formula given the resolved input values.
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
            FormulaOp::Div => arithmetic(
                values,
                |a, b| {
                    if b.abs() < 1e-12 {
                        f64::NAN
                    } else {
                        a / b
                    }
                },
            ),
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
            FormulaOp::Max => {
                let nums: Vec<f64> = values.iter().filter_map(|v| v.as_f64()).collect();
                CellValue::Number(nums.iter().copied().fold(f64::NEG_INFINITY, f64::max))
            }
            FormulaOp::Min => {
                let nums: Vec<f64> = values.iter().filter_map(|v| v.as_f64()).collect();
                CellValue::Number(nums.iter().copied().fold(f64::INFINITY, f64::min))
            }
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

// ── Arithmetic helper ────────────────────────────────────────────────

fn arithmetic(values: &[CellValue], op: impl Fn(f64, f64) -> f64) -> CellValue {
    let nums: Vec<f64> = values.iter().filter_map(|v| v.as_f64()).collect();
    if nums.len() < 2 {
        return CellValue::Error("Need at least 2 values".into());
    }
    let result = nums[1..].iter().fold(nums[0], |acc, &v| op(acc, v));
    CellValue::Number(result)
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
    let step = || (fastrand::f64() - 0.5) * 2.0;
    let fitness = |a: &[f64]| a.iter().map(|x| x.abs()).sum::<f64>();
    let by_fitness = |a: &Vec<f64>, b: &Vec<f64>| fitness(b).total_cmp(&fitness(a));
    let mut population: Vec<Vec<f64>> = (0..pop_size)
        .map(|_| nums.iter().map(|&v| v + step()).collect())
        .collect();
    for _ in 0..generations {
        // The fitter half survives and breeds mutated copies.
        population.sort_by(by_fitness);
        population.truncate(pop_size / 2);
        let parents = population.len();
        while population.len() < pop_size {
            let child = population[fastrand::usize(..parents)]
                .iter()
                .map(|&v| {
                    if fastrand::f64() < mutation_rate {
                        v + step()
                    } else {
                        v
                    }
                })
                .collect();
            population.push(child);
        }
    }
    population.sort_by(by_fitness);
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
}
