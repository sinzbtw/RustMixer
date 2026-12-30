**English** | [Русский](README.ru.md)

# RustMixer

**RustMixer is in early development.** RustMixer is a standalone, open-source audio mixer for Windows. Its Rust engine runs independently of the native Slint interface. The project aims to give you separate mixes for headphones, streams and recordings from microphones, apps and playback devices.

## What works today

The [standalone engine](docs/engine.md) can open selected WASAPI shared-mode streams, mix mono and stereo inputs, and apply gain changes while processing audio. A separate local client can inspect the engine, adjust its inputs and stop it. The engine keeps running when the client exits.

The Slint device monitor shows real Windows audio levels. RustMixer can use existing physical devices without installing a driver. The project's own virtual cables, full routing editor, DSP chain and installer are [planned work](docs/plan.md). There is no third-party mixer or cable requirement.

Windows 11 x64 is the primary development platform. Windows 10 compatibility is still being tested. The current measurements cover specific devices and workloads. See the [results and open hardware checks](docs/open.md).

## Build from source

Use an ordinary Windows account, PowerShell 7, stable Rust for MSVC, Visual Studio Build Tools with Desktop development with C++ and the Windows SDK. Cargo downloads dependencies on the first build.

```powershell
cargo build --release --locked --features slint-ui
./target/release/devices.exe
./target/release/slint-lab.exe
```

To build just the engine and the device list, run `cargo build --release --locked --bin rustmixer-engine --bin devices`. The engine runs without a desktop window.

## Try it without audible monitoring

Run `./target/release/devices.exe --ids` to list local endpoint identifiers. Choose the exact name or ID of an active **IN** device that you intend to capture. Keep hardware IDs out of public reports.

```powershell
$source = Read-Host 'Capture device name or ID'
./target/release/rustmixer-engine.exe --seconds 15 --capture $source 500 --analyze
```

This opens the selected input for 15 seconds and reports aggregate levels and timing. The analysis bus discards the audio after processing. It sends no sound to an output and saves no recording. Gain is a linear multiplier in thousandths, so 500 means half amplitude.

To test a playback endpoint separately, choose its **OUT** name or ID and send digital silence.

```powershell
$destination = Read-Host 'Playback device name or ID'
./target/release/rustmixer-engine.exe --seconds 5 --silence-to $destination
```

Add `--analysis-rate 44100` to `--analyze` to process the mix at 44.1 kHz. RustMixer converts differing input rates in memory and reports the filter delay in output frames. [Rate conversion and test results](docs/engine.md#nominal-rate-conversion).

For inputs with independent clocks, add `--sync-clocks` to `--analyze`. Input 0 sets the pace. Inspect each input with `rustmixer-engine clock PID PORT`. [Clock correction and current limits](docs/rate-conversion.md#adaptive-clock-control).

Add `--recover` at launch to allow up to ten seconds for the same endpoint IDs to return after a device interruption. The original duration includes recovery time. The engine counts the interruption and reloads the current gains.

If an endpoint is busy, select a free one or end the test. RustMixer keeps your system defaults intact. The separate `--monitor-to` option plays a live mix and requires an isolated route to prevent feedback. See [engine commands and limitations](docs/engine.md).

## Control a running engine

Start the analysis command above with a longer duration. In a second PowerShell window in the same Windows logon session, select the PID of your engine and attach the Slint client.

```powershell
Get-Process -Name rustmixer-engine | Select-Object Id, ProcessName
$engineId = Read-Host 'Engine PID'
./target/release/slint-lab.exe --engine $engineId
```

Select **Mixer** to adjust input gain, balance, polarity, Mute and Solo. Mute preserves the fader setting. **Matrix** controls the four stereo sends from each input to the selected bus. Each active send defaults to **Post-fader**. **Pre-fader** bypasses the gain slider even at zero. Mute silences both modes. The meters show input levels before the faders and the mixed bus peak. Both views share the running engine. Closing the window detaches the client. The engine continues until its time limit or an explicit stop command. Check the counters with `./target/release/rustmixer-engine.exe status $engineId`. [Strip controls and limitations](docs/engine.md#live-input-strips).

To build a second mix, add `--aux` to the analysis command. Repeat it for more stereo buses. Use the arrows above the meter to select **Main** or **Aux 1** in either view. Each auxiliary send starts muted. Set its gain and then unmute it. Solo affects only the selected bus. [Bus commands and verification](docs/engine.md#independent-stereo-buses).

Windows UI Automation identifies each strip by input and destination bus. Matrix controls also name the source and destination channels and the pre/post-fader position. [Control checks](docs/engine.md#accessible-routing-controls).

Use **+ Aux** to add a muted bus while the engine runs. Disconnect its bus sends in both directions before choosing **Remove** and **Confirm**. Main and the selected playback bus stay available. Removing a bus preserves the IDs of the others. [Live bus commands and checks](docs/engine.md#editing-buses-during-playback).

**Linked** means the bus still has a send. **Monitor** marks the playback destination. Choose **Cancel** to keep a bus after starting removal. Use Space on a focused button. Windows UI Automation exposes the bus name, availability and confirmation action in both Mixer and Matrix. [Interaction tests and memory cost](docs/engine.md#slint-access-checks).

Use **Bus gain** and **Mute** below the meter to control the selected output in either view. Muting a bus keeps its saved level and individual sends. [Output controls and CLI](docs/engine.md#bus-output-controls).

To feed one bus into another, select the destination above the meter. Choose a source under **Bus send** and click **Connect**. The send follows source gain and mute. Use **Disconnect** to fade it out. The engine rejects loops. [Bus routing and CLI](docs/engine.md#live-stereo-bus-sends).

## Use the Slint monitor

The input and output panels show Core Audio peak meters. The sliders set local alert thresholds. **Inspect** opens a summary window, **Theme** switches appearance, and **Tray** hides the windows. Click the tray icon to restore the monitor. The monitor refreshes the list when Windows reports a device change. Local thresholds follow the endpoint ID while the monitor is running. Run `./target/release/devices.exe --watch=30` for a 30-second notification log without device names or IDs.

## Verify a change

```powershell
cargo fmt --all --check
cargo clippy --release --locked --all-features --all-targets -- -D warnings
cargo test --release --locked --all-features
./tools/verify.ps1
```

GitHub Actions runs automated checks on standard hosted runners. We measure RustMixer on local Windows hardware with a fixed routing graph. The [performance protocol](docs/performance.md) sets targets for the whole application, including CPU, memory, GPU, round-trip latency, channel scaling and uninterrupted operation.

Across all RustMixer components, the Working Set target is 48 MB with a 64 MB maximum. The Private Working Set target is 24 MB with a 32 MB maximum. We measure Private Bytes separately. We track memory throughout development and focus on optimization after feature integration, preserving functionality, accessibility, interface quality, stability and architecture.

## Project resources

We use English for development, documentation and public discussions. We maintain both README versions together.

- [Project goal](docs/goal.md), [roadmap](docs/plan.md) and [issue index](docs/backlog.md)
- [Architecture](docs/architecture.md), [Slint decision](docs/adr/0001-slint.md) and [control API](docs/api.md)
- [Device lifecycle](docs/driver.md) and [driver signing research](docs/signing.md)
- [Performance budgets](docs/performance.md), [hardware experiments](docs/stage0.md) and [test plan](docs/testing.md)
- [Contributing](CONTRIBUTING.md), [code of conduct](CODE_OF_CONDUCT.md), [security policy](SECURITY.md) and [changelog](CHANGELOG.md)

Use [Discussions](https://github.com/sinzbtw/RustMixer/discussions) for setup questions and [Issues](https://github.com/sinzbtw/RustMixer/issues/new/choose) for bugs and feature requests. [Report a vulnerability privately](https://github.com/sinzbtw/RustMixer/security/advisories/new). Keep credentials, audio and personal device information out of public posts.

## Licensing

The engine and other original sources use the [MIT license](LICENSE). The Slint client and its combined executable use [GPL-3.0-only](LICENSE-GPL-3.0.txt). Dependencies retain their own licenses. The [licensing review](docs/licensing.md) tracks the remaining checks before a product release.
