use spreadsheet_engine::cell::{CellId, ValueCell};
use spreadsheet_engine::formula::{FormulaCell, FormulaOp};
use spreadsheet_engine::training::TrainingCell;
use spreadsheet_engine::{Cell, CellValue, Engine, Grid};

fn id(col: u32) -> CellId {
    CellId::new(0, col)
}

fn run(op: FormulaOp, numbers: &[f64]) -> CellValue {
    let values: Vec<CellValue> = numbers.iter().map(|&n| CellValue::Number(n)).collect();
    FormulaCell::new(op, vec![]).evaluate(&values)
}

#[test]
fn training_advances_with_each_tick() {
    let mut grid = Grid::new();
    grid.insert(id(0), Cell::Training(TrainingCell::new("m", 100)));
    let mut engine = Engine::new(grid);
    engine.run_ticks(4).unwrap();
    assert_eq!(engine.value(&id(0)), Some(&CellValue::Number(0.5)));
}

#[test]
fn a_missing_cell_is_not_a_cycle() {
    let mut grid = Grid::new();
    grid.insert(id(0), Cell::Value(ValueCell::from(1)));
    grid.add_dependency(id(0), id(9));
    assert!(Engine::new(grid).tick().is_ok());
}

#[test]
fn formula_inputs_are_read_without_declaring_them_again() {
    let mut grid = Grid::new();
    let sum = FormulaCell::new(FormulaOp::Sum, vec![id(1), id(2)]);
    grid.insert(id(0), Cell::Formula(sum));
    grid.insert(id(1), Cell::Value(ValueCell::from(3)));
    grid.insert(id(2), Cell::Value(ValueCell::from(4)));
    let mut engine = Engine::new(grid);
    engine.tick().unwrap();
    assert_eq!(engine.value(&id(0)), Some(&CellValue::Number(7.0)));
}

#[test]
fn impossible_formulas_are_errors() {
    assert!(run(FormulaOp::Div, &[10.0, 0.0]).is_error());
    assert!(run(FormulaOp::Max, &[]).is_error());
    assert!(run(FormulaOp::Conserve, &[1.0]).is_error());
    assert!(run(FormulaOp::Sum, &[1.0, f64::NAN]).is_error());
    let tiny = FormulaOp::Evolve {
        generations: 2,
        population_size: 1,
        mutation_rate: 0.1,
    };
    assert!(run(tiny, &[1.0]).is_error());
}

#[test]
fn negative_values_are_told_apart() {
    assert_eq!(
        run(FormulaOp::Entropy, &[-1.0, -2.0]),
        CellValue::Number(1.0)
    );
}

#[test]
fn a_grid_saves_and_loads() {
    let mut grid = Grid::new();
    grid.insert(id(0), Cell::Value(ValueCell::from(1)));
    let text = serde_json::to_string(&grid).unwrap();
    let back: Grid = serde_json::from_str(&text).unwrap();
    assert_eq!(back.len(), 1);
}

#[test]
fn the_cycle_check_sees_formula_inputs() {
    let mut grid = Grid::new();
    let sum = FormulaCell::new(FormulaOp::Sum, vec![id(1)]);
    grid.insert(id(0), Cell::Formula(sum));
    grid.insert(id(1), Cell::Value(ValueCell::from(1)));
    // 1 reading 0 would close the loop, as `tick` would find.
    assert!(grid.would_create_cycle(id(1), id(0)));
    assert!(!grid.would_create_cycle(id(0), id(1)));
}

#[test]
fn a_fresh_training_cell_loads_again() {
    let mut grid = Grid::new();
    grid.insert(id(0), Cell::Training(TrainingCell::new("m", 3)));
    let text = serde_json::to_string(&grid).unwrap();
    assert!(serde_json::from_str::<Grid>(&text).is_ok());
}
