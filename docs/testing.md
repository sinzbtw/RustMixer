# Reproducibility checks

## On every change

Before opening a PR, read the [contributor instructions](../CONTRIBUTING.md), [code of conduct](../CODE_OF_CONDUCT.md) and [vulnerability reporting policy](../SECURITY.md).

Windows x64, MSVC, Windows SDK, stable Rust with rustfmt and Clippy, PowerShell 7. Build with the locked Cargo.lock. Release checks for the lab require both UI features via --all-features. Run local commands from the project root.

```powershell
cargo fmt --all --check
cargo clippy --release --locked --all-features --all-targets -- -D warnings
cargo test --locked --all-features --release
cargo build --locked --all-features --release
./target/release/graph-cost.exe
./target/release/devices.exe
```

On CI without audio service skip hardware scenarios only, explicitly marking their status. Zero devices should produce an empty list. Repeat the smoke test in a normal session with audio service available. Check commands in the [guide](../README.md) and the [UI matrix](ui.md). On a Russian locale compare recomputed engine-v1-sync.csv with [engine results](engine.md). The graph test was numerical. Its block values apply to unit and benchmark workloads only.

## Resources

Run `python tools/test_resource_report.py` to test calculations against synthetic counter readings in CI. Gather real runs locally using the [RustMixer protocol](performance.md#automated-process-report).

## Local WASAPI service

Choose two authorized render IDs following the [engine protocol](engine.md#memory-and-endurance). Run `cargo test --release --locked --test rt_memory -- --ignored --nocapture --test-threads=1` for both hardware scenarios. Both analyze the streams. Recovery injects an error in the test process after Start. Live devices remain selected as before.

## Requirements for subsequent levels

| Component | Method | Pass criterion |
|---|---|---|
| Graph | Generate permuted DAGs and compare with an f64 reference. Include empty, huge, cyclic, duplicate and invalid edges and damaged parameters | Stable order, correct summation, reject before application and retain the old plan |
| RT | Count per-thread alloc/dealloc in a test build, trace waits and block client reads | Zero RT allocations or blocking after warmup |
| DSP | Local test only with impulse, step, band and fixed-seed noise. Frequency response, THD+N, clip, peak, RMS and parameter changes | Within each block's tolerance, finite values and consistent latency |
| Configuration | Test each schema version, circular references, corrupt files, crashes during writes and low disk space | Last known good state available, imported commands never run |
| IPC | Fuzz lengths, enums, nesting, NaN, versions, transaction overlap and reply order | No panics, leaks, memory growth, unauthorized connections or partial changes |
| Audio I/O | Windows 10 22H2 and 11, onboard audio, USB mic plus independently clocked interface, Bluetooth A2DP/HFP and ASIO. Removal, sleep, hibernation and format changes | Unaffected paths remain stable with correct counters and roles |
| Compatibility | Discord, OBS, browser, game and DAW simultaneously. Add and restart an app, check per-process rules and protected content | No duplicate monitoring or changes to user defaults |
| Driver | Isolated WDK/HLK, Verifier, IOCTL fuzzing, power and PnP, upgrades and cleanup | Pass the [load and lifecycle checks](driver.md) |
| Continuous operation | 1, 24 and 72 h, UI disconnect, overload, full disk and ring, handle/GDI/COM leaks | Attach xrun logs, memory graphs, latency and recovery for every failure |

Future scenarios serve as acceptance criteria. Report only tests actually passed. For regressions include build variant and date, reproduction procedure, expectation and observed value.
