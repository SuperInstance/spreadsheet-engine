# Changelog
All notable changes will be documented here.

## [0.2.0]
### Fixed
- Training and simulation cells never advanced: each tick ran a copy.
- `would_create_cycle` did not see formula inputs.
- A dependency on a missing cell was reported as a cycle.
- Formula inputs that were not also declared as dependencies were silently skipped.
- A `Grid` could not be written as JSON.
- Bad formula input (division by zero, empty input, errors or NaN among inputs, odd pairs or triplets) gave a number or was skipped; it is now `CellValue::Error`.
- `EVOLVE` panicked with a population below 2. Its size is now limited.
- `ENTROPY` counted all negative values as one.
### Changed
- `Engine::health` and `ConservationMonitor::health`/`record` return `Option`: no agents means no reading. The last 10,000 readings are kept.

## [0.1.0]
### Added
- Initial release
