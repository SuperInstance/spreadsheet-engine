//! Error types for the spreadsheet engine.

use thiserror::Error;

/// Errors returned by engine operations.
#[derive(Debug, Error)]
pub enum Error {
    /// A referenced cell does not exist.
    #[error("Cell not found: {0}")]
    CellNotFound(String),

    /// The evaluation graph contains a dependency cycle.
    #[error("Evaluation cycle detected involving: {0}")]
    CycleDetected(String),

    /// A conservation constraint was violated.
    #[error("Conservation violation: {0}")]
    ConservationViolation(String),

    /// A training cell failed.
    #[error("Training error: {0}")]
    TrainingError(String),

    /// A simulation cell failed.
    #[error("Simulation error: {0}")]
    SimulationError(String),

    /// An A2A operation failed.
    #[error("A2A error: {0}")]
    A2AError(String),

    /// A formula failed.
    #[error("Formula error: {0}")]
    FormulaError(String),
}

/// Convenience result alias for crate operations.
pub type Result<T> = std::result::Result<T, Error>;
