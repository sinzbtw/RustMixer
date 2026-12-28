# RustMixer changelog

## Unreleased · stage 1

- Clarified the roles of Issues, Discussions and private vulnerability reporting. Published the [code of conduct](CODE_OF_CONDUCT.md).
- Grouped Cargo and GitHub Actions updates by ecosystem and purpose. Enabled CodeQL for Rust, Python and workflows, and protected main history.

- Added standalone WASAPI shared mode, mono/stereo processing, mixing with independent gains and local IPC. Added diagnostics for busy devices and service overhead.
- Fixed tail loss when packets reach the analysis bus out of order.
- Confirmed Rust + Slint. Strip lists are virtualized and meter polling stops in the tray.
- Moved our driver to a parallel workstream. Outstanding gates are tracked separately.

## Stage 0 · research

- Windows endpoint lifecycle contract, signing checks and a native UI lab.
- Two Windows meter prototypes sharing a Core Audio model.
- Shared format and period queries, threshold indicators and tray mode.
- Verifiable summation plan with cycle detection and graph-size cost measurements.
- Independent RustMixer budgets, six UI measurements and local test scripts.
- Separate reports for available hardware experiments and blockers.
