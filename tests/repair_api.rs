use spreadsheet_engine::{Engine, Grid};

#[test]
fn a_grid_without_agents_has_no_health() {
    let mut engine = Engine::new(Grid::new());
    engine.tick().unwrap();
    assert_eq!(engine.health(), None);
    assert!(!engine.conservation.is_healthy(&engine.grid));
}
