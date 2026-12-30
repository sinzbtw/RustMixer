# Stage 0. Completion record for available experiments

**Transition decision.** [Rust + Slint](adr/0001-slint.md) selected. Track [rig limitations and mandatory checks](open.md) separately. Development on 01.01–01.03 is authorized. Completing the available lab cycle leaves deferred acceptance checks open.

| Task | Experiment and result | Limit |
|---|---|---|
| 00.01 | Defined [RustMixer budgets](performance.md) and saved component results | 3 × 300 s series, stress tests, physical RTT and ETW are part of engine testing |
| 00.02 | Decision confirmed and protocols archived. Measurements below concern Slint optimization | Manual UX, DPI, GPU and extended scaling belong to stage 4 |
| 00.03 | Reviewed [WHCP requirements and OSS programs](signing.md) and [licenses](licensing.md) | Guaranteed cost of 0 RUB unconfirmed. Own package required. Expenditure 0 RUB |
| 00.04 | Three Windows 11 snapshots with unchanged PnP and separate processes. Compared exact opaque IDs by direction, state and three default roles. Zero repeated keys or changes | PnP and Windows 10 require a separate rig |
| 00.05 | Opening USB and onboard audio in shared mode twice returned AUDCLNT_E_DEVICE_IN_USE (0x8889000A). Repeated on an available virtual output pair | Independent oscillators and ppm correction need free physical outputs |
| 00.06 | Physical USB input. 60 s, 48 kHz, stereo f32, WASAPI shared without recording or output | Physical outputs busy. Other rates, device replacement, actual latency and load tests remain open |

## Windows identifier stability

| Direction | ACTIVE | DISABLED | NOTPRESENT | UNPLUGGED |
|---|---:|---:|---:|---:|
| Capture | 10 | 1 | 11 | 2 |
| Render | 12 | 2 | 4 | 1 |

43 entries. `devices --snapshot` calls EnumAudioEndpoints with four flags and GetDefaultAudioEndpoint for three roles. The [comparison script](../tools/snapshot.ps1) keys by direction and case-sensitive MMDevice string. Runs include diagnostic process restarts and active streams. See the [device identity contract](driver.md). This does not establish stability after driver reinstallation on the working PC. Keep raw IDs in local measurements and exclude them from public reports.

## Separate WASAPI events

The actual USB Microphone input opened for 60 s. Device period 10,000 µs, buffer 1,056 frames, 6,001 packets, 2,880,480 frames. Zero post-start discontinuities, frame-position losses, clock errors or timeouts. Event spacing p50/p95/p99/max 9,998/10,773/10,899/11,187 µs. Event service 6/7/8/105 µs respectively. Timing covers event handling through packet release. Input peak rounded to 0. Buffer delivery and sync verified. Microphone excitation and audibility remain unverified. [Log](results/usb-capture-stage0.txt).

The output pair used event callback and SILENT. Shared IAudioClient::Initialize returned a [device busy error](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclient-initialize) before Start. The exclusive-stream owner is unknown. Format and sharing settings stayed intact.

Two virtual outputs allowed testing IAudioClock timestamp processing. Drift estimation needs extended runs on independent physical clocks.

## Slint optimization and measurements

Moved panels to ListView with separate models. Lists create only visible rows. Retain numerical levels and refresh changed visible rows. Rebuild the summary on changes to available-device or threshold-exceedance counts. Create Inspector on demand. Poll Core Audio every 30 ms during activity and every 90 ms after 20 quiet polls. After silence the first display can lag up to 90 ms and miss short peaks. Stage 1 must accumulate peaks in the engine independently of rendering and send interval maxima. The visible summary still reads all meters. When all windows are minimized, skip visual computation and check visibility every 250 ms. Stop polling in the tray. A shell handler requests restore.

Both series measure **Slint only**. Same PC, release, renderer, 22 devices and window settings. Each case has 2 s warmup, 18 s sampling, exit around 25 s and 9–14 samples per interval. Numbers after slashes refer to the optimized build. CPU is system-wide and memory is in MiB.

| Mode | Mean CPU, % | WS | Private WS | Private Bytes | Ready, ms |
|---|---|---|---|---|---|
| Main window | 0.1735 / 0.1589 | 35.38 / 24.68 | 6.23 / 6.02 | 6.97 / 6.76 | 116 / 67 |
| Two windows | 0.0877 / 0.1085 | 25.06 / 24.87 | 6.38 / 6.18 | 7.13 / 6.91 | 82 / 87 |
| Tray | 0 / 0 | 25.70 / 25.58 | 6.01 / 5.85 | 6.76 / 6.60 | 104 / 66 |

[Before and after CSVs](results/) use slint-prev and slint-opt. Polling p95 for one and two windows was 30.822 and 30.702 ms before, 30.707 and 30.700 ms after. The tray registered one startup poll and Shell accepted the icon. The window had 820 active readings before the change. Signal was unaligned between runs with one run per case. Mean CPU with the inspector rose by 0.0208 percentage points and needs repeating. WS variation cannot be attributed solely to code changes. The samples cover the UI process only. Remeasure hiding with process release, engine total, GPU and p99 frame time. §19 budgets stand.

### English UI and localization checks

The release build with Slint `@tr` messages used the software renderer and enumerated 22 endpoints. Run `./tools/ui.ps1 -Seconds 15 -Run en-ui` on the local Windows rig. The executable measured 14,055,424 bytes. The [resource report](performance.md#automated-process-report) weights each sample by elapsed time. These are single short runs of the monitor process alone.

| Mode | Samples | Time (s) | CPU (%) | WS (MiB) | Private WS (MiB) | Private Bytes (MiB) |
|---|---:|---:|---:|---:|---:|---:|
| [Main window](results/slint-tr-window.csv) | 7 | 16.08 | 0.02431 | 24.73 | 5.95 | 6.72 |
| [Inspector](results/slint-tr-inspector.csv) | 12 | 16.22 | 0.01606 | 24.98 | 6.21 | 6.96 |
| [Tray](results/slint-tr-tray.csv) | 12 | 16.24 | 0 | 25.65 | 5.89 | 6.66 |

The monitor means are below the current WS and Private WS targets. Whole-product acceptance requires peaks across all components. The small samples and uncontrolled meter activity limit comparisons with previous runs. Check retained resources after hiding the last window and repeat with the engine under the full protocol.

## Reproduction

- Capture two states with `./tools/snapshot.ps1 -Case a`, restart, then `./tools/snapshot.ps1 -Case b -Compare a`. Use fresh names.
- `./target/release/devices.exe --ids` shows IDs locally. `./target/release/io-probe.exe capture 60 "<name or ID>"` opens only the specified input. Replace capture with `silence` for only the selected output or `loopback` for statistics from that render stream. Retain only counters and aggregate peak.
- Run `./target/release/clocks.exe 3600 "<USB output>" "<onboard output>"` on a free rig. Read rates and periods from stream descriptors. Local short checks of virtual ports are separate from hardware acceptance.
- Build release with Cargo.lock and run `./tools/ui.ps1 -Run slint-repeat -Seconds 60`. Subsequent testing applies solely to the selected Slint stack.
