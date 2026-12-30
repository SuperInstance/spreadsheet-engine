//! Conservation monitoring across the grid.
//!
//! Tracks γ + η = budget across all agent cells, computing fleet-wide
//! health and detecting violations before they cascade. Fleet health compares
//! the sum of all agents' `gamma + eta` against the monitor's `total_budget`
//! (not against the sum of individual agent budgets).
//!
//! # Example
//!
//! ```
//! use spreadsheet_engine::{AgentCell, Cell, CellId, ConservationMonitor, Grid};
//!
//! let mut grid = Grid::with_budget(1.0, 0.01);
//! let mut agent = AgentCell::new("planner", 1.0);
//! agent.gamma = 0.6;
//! agent.eta = 0.4;
//! grid.insert(CellId::new(0, 0), Cell::Agent(agent));
//!
//! let monitor = ConservationMonitor::new(1.0, 0.01);
//! assert_eq!(monitor.health(&grid), 1.0);
//! assert!(monitor.is_healthy(&grid));
//! assert!((monitor.total_gamma(&grid) - 0.6).abs() < 1e-12);
//! ```

use crate::cell::{Cell, CellId};
use crate::grid::Grid;

/// Grid-wide conservation monitor.
#[derive(Debug, Clone)]
pub struct ConservationMonitor {
    /// Total budget for the entire grid.
    pub total_budget: f64,
    /// Per-cell tolerance.
    pub tolerance: f64,
    /// History of health readings (tick → health).
    pub history: Vec<(u64, f64)>,
}

impl ConservationMonitor {
    /// Create a monitor with a total budget and per-cell tolerance.
    pub fn new(total_budget: f64, tolerance: f64) -> Self {
        Self {
            total_budget,
            tolerance,
            history: Vec::new(),
        }
    }

    /// Compute fleet-wide conservation health (0.0–1.0).
    ///
    /// - No agent cells → `1.0` (trivially healthy).
    /// - Non-finite totals or budget (for example `NaN`, or sums that overflow
    ///   to infinity) → `0.0` (saturated, never reported as healthy).
    /// - A zero or negative budget with agents → `1.0` (there is no meaningful
    ///   ratio to score; this matches the 0.1.0 behaviour).
    pub fn health(&self, grid: &Grid) -> f64 {
        let mut total_gamma = 0.0;
        let mut total_eta = 0.0;
        let mut agent_count = 0;

        for (_, cell) in grid.cells() {
            if let Cell::Agent(a) = cell {
                total_gamma += a.gamma;
                total_eta += a.eta;
                agent_count += 1;
            }
        }

        if agent_count == 0 {
            return 1.0; // No agents = trivially healthy
        }
        let total = total_gamma + total_eta;
        if !total.is_finite() || !self.total_budget.is_finite() {
            return 0.0;
        }
        if self.total_budget <= 1e-12 {
            return 1.0;
        }

        let error = (total - self.total_budget).abs();
        (1.0 - (error / self.total_budget).min(1.0)).clamp(0.0, 1.0)
    }

    /// Record a health reading for a given tick and return it.
    pub fn record(&mut self, tick: u64, grid: &Grid) -> f64 {
        let h = self.health(grid);
        self.history.push((tick, h));
        h
    }

    /// Agents violating their individual budgets (unsorted).
    ///
    /// An agent with a NaN conservation error is reported as a violation.
    pub fn violations(&self, grid: &Grid) -> Vec<CellId> {
        grid.cells()
            .filter(|(_, c)| matches!(c, Cell::Agent(a) if !a.is_healthy(self.tolerance)))
            .map(|(id, _)| id)
            .collect()
    }

    /// Total γ across all agents.
    pub fn total_gamma(&self, grid: &Grid) -> f64 {
        grid.cells()
            .filter_map(|(_, c)| {
                if let Cell::Agent(a) = c {
                    Some(a.gamma)
                } else {
                    None
                }
            })
            .sum()
    }

    /// Total η across all agents.
    pub fn total_eta(&self, grid: &Grid) -> f64 {
        grid.cells()
            .filter_map(|(_, c)| {
                if let Cell::Agent(a) = c {
                    Some(a.eta)
                } else {
                    None
                }
            })
            .sum()
    }

    /// Whether the entire grid is conserving: fleet health > 0.9 and no
    /// individual agent violations.
    pub fn is_healthy(&self, grid: &Grid) -> bool {
        self.health(grid) > 0.9 && self.violations(grid).is_empty()
    }

    /// Trend: is health improving or degrading over recent ticks?
    ///
    /// Compares the first and last readings in the last five samples; a
    /// difference within ±0.05 is [`ConservationTrend::Stable`].
    pub fn trend(&self) -> ConservationTrend {
        if self.history.len() < 2 {
            return ConservationTrend::Stable;
        }
        let recent = &self.history[self.history.len().saturating_sub(5)..];
        let first = recent.first().map(|(_, h)| *h).unwrap_or(1.0);
        let last = recent.last().map(|(_, h)| *h).unwrap_or(1.0);
        let diff = last - first;
        if diff > 0.05 {
            ConservationTrend::Improving
        } else if diff < -0.05 {
            ConservationTrend::Degrading
        } else {
            ConservationTrend::Stable
        }
    }
}

/// Trend direction for conservation health.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConservationTrend {
    /// Health rose by more than 0.05 over the recent window.
    Improving,
    /// Health stayed within ±0.05 over the recent window.
    Stable,
    /// Health fell by more than 0.05 over the recent window.
    Degrading,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::AgentCell;

    fn make_grid_with_agents(agents: &[(f64, f64, f64)]) -> Grid {
        let mut grid = Grid::new();
        for (i, &(gamma, eta, budget)) in agents.iter().enumerate() {
            let mut a = AgentCell::new(format!("agent-{}", i), budget);
            a.gamma = gamma;
            a.eta = eta;
            grid.insert(CellId::new(i as u32, 0), Cell::Agent(a));
        }
        grid
    }

    #[test]
    fn test_healthy_grid() {
        let grid = make_grid_with_agents(&[(0.3, 0.2, 0.5), (0.4, 0.1, 0.5)]);
        let mon = ConservationMonitor::new(1.0, 0.01);
        assert_eq!(mon.health(&grid), 1.0);
        assert!(mon.is_healthy(&grid));
    }

    #[test]
    fn test_empty_grid_healthy() {
        let grid = Grid::new();
        let mon = ConservationMonitor::new(1.0, 0.01);
        assert_eq!(mon.health(&grid), 1.0);
    }

    #[test]
    fn test_violations() {
        let grid = make_grid_with_agents(&[(0.3, 0.2, 0.5), (0.8, 0.5, 0.5)]);
        let mon = ConservationMonitor::new(1.0, 0.01);
        let viols = mon.violations(&grid);
        assert_eq!(viols, vec![CellId::new(1, 0)]);
        assert!(!mon.is_healthy(&grid));
    }

    #[test]
    fn test_record_and_trend() {
        let mut grid = make_grid_with_agents(&[(0.3, 0.2, 0.5)]);
        let mut mon = ConservationMonitor::new(0.5, 0.01);
        mon.record(0, &grid);
        assert_eq!(mon.history.len(), 1);
        // Add more readings
        mon.record(1, &grid);
        mon.record(2, &grid);
        assert_eq!(mon.trend(), ConservationTrend::Stable);

        grid = make_grid_with_agents(&[(0.1, 0.1, 0.5)]); // sum 0.2 vs budget 0.5
        mon.record(3, &grid);
        mon.record(4, &grid);
        // history window is the last five readings: [1.0, 1.0, 1.0, 0.4, 0.4]
        assert_eq!(mon.trend(), ConservationTrend::Degrading);
    }

    #[test]
    fn test_trend_improving() {
        let mut mon = ConservationMonitor::new(1.0, 0.01);
        mon.history = vec![(0, 0.5), (1, 0.9)];
        assert_eq!(mon.trend(), ConservationTrend::Improving);
    }

    #[test]
    fn test_totals() {
        let grid = make_grid_with_agents(&[(0.3, 0.2, 0.5), (0.4, 0.1, 0.5)]);
        let mon = ConservationMonitor::new(1.0, 0.01);
        assert!((mon.total_gamma(&grid) - 0.7).abs() < 0.01);
        assert!((mon.total_eta(&grid) - 0.3).abs() < 0.01);
    }

    #[test]
    fn test_non_finite_and_overflow_saturate_to_zero() {
        let mon = ConservationMonitor::new(1.0, 0.01);

        let nan_grid = make_grid_with_agents(&[(f64::NAN, 0.5, 1.0)]);
        assert_eq!(mon.health(&nan_grid), 0.0);
        assert!(!mon.is_healthy(&nan_grid));
        assert_eq!(mon.violations(&nan_grid).len(), 1);

        let inf_grid = make_grid_with_agents(&[(f64::INFINITY, 0.0, 1.0)]);
        assert_eq!(mon.health(&inf_grid), 0.0);

        let overflow_grid = make_grid_with_agents(&[(f64::MAX, f64::MAX, 1.0)]);
        assert_eq!(mon.health(&overflow_grid), 0.0);

        let nan_budget = ConservationMonitor::new(f64::NAN, 0.01);
        let grid = make_grid_with_agents(&[(0.5, 0.5, 1.0)]);
        assert_eq!(nan_budget.health(&grid), 0.0);
    }

    #[test]
    fn test_zero_or_negative_budget_is_trivially_healthy() {
        let grid = make_grid_with_agents(&[(0.5, 0.5, 1.0)]);
        assert_eq!(ConservationMonitor::new(0.0, 0.01).health(&grid), 1.0);
        assert_eq!(ConservationMonitor::new(-1.0, 0.01).health(&grid), 1.0);
    }

    #[test]
    fn test_health_saturates_at_zero_for_large_error() {
        let grid = make_grid_with_agents(&[(10.0, 10.0, 1.0)]);
        let mon = ConservationMonitor::new(1.0, 0.01);
        assert_eq!(mon.health(&grid), 0.0);
    }
}
