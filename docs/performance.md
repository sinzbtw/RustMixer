# RustMixer performance

## Acceptance protocol

Include the entire signal path, background modules, graph, Slint, services, extension hosts and incremental Windows Audio and RustMixer driver costs. Record PIDs, OS and driver versions, build SHA, sample rate, quantum, channels, active routes, DSP and display configuration. Measure incremental system costs relative to bench idle. Leave unknown costs open.

**Baseline workload.** Release x64, Windows 11, 48 kHz, f32 stereo, two active sources with combined gain 1, two active sends to a shared stereo bus and one output. Run separate series headless, in the tray, with visible meters and with a second window. Each input must show a nonzero peak and continuously rising counts. Repeat with DSP and our virtual endpoint pair. Separate capture, analysis and digital silence tests cover individual segments. End-to-end trials require an authorized isolated rig. CI without a physical route cannot close hardware acceptance.

Warm up for 30 s and run at least 3 × 300 s per mode. Record mean, p50, p95, p99, maximum, duration and sample count per run. Report CPU as a percentage of system capacity. Sum process counters within each interval before calculating statistics. For GPU measure busy time of each engine across all PIDs. Record memory in bytes, MiB and decimal MB separately. Check every run independently after warmup.

| Resource | Acceptance threshold | Verification |
|---|---|---|
| CPU | Mean ≤1% background and ≤3.3% with the mixer visible | Include audio, UI, hosts and driver, show spikes and DPC/ISR |
| Working Set (WS) | Target ≤48 MB, maximum ≤64 MB | Peak summed resident pages per run, with a separate shared-page estimate |
| Private Working Set (Private WS) | Target ≤24 MB, maximum ≤32 MB | Peak summed private resident pages per run |
| Private Bytes | Report separately | Record private commit including nonresident pages |
| GPU | Background mean ≤0.1%, zero Presents from hidden windows. Visible mixer mean ≤1% | ETW by PID, p99 frame time ≤2 display intervals and p99 control response ≤50 ms |
| Disk and network | Zero background disk I/O bytes after warmup and zero packets with networking off | ETW FileIO, DiskIO and TCP/IP. Measure requested recording and transmission separately |
| RT | p99 processing ≤50% of period, maximum strictly below one period | T = 1000 × frames / Hz ms. At 128/48000 require p99 ≤1.333… ms. Zero heap operations, lock waits and file operations in processing |
| Round trip | Electrical RTT p99 ≤10 ms at 48 kHz and 128 frames. Added RustMixer p99 vs direct path ≤T for each format | 100 impulses in a designated test on an isolated bench. Use the same interface, format and buffer in a direct loop. Publish both series with p50/p95/p99/max, jitter and p99 difference. At 480 frames added time ≤10 ms |
| Stability | Zero xruns, underruns, overruns, timeouts, post-start gaps, deadline violations, hangs or crashes over 1, 24 and 72 h | Frame progress on every active port, per-direction counters, window restart cycles and handle/memory growth checks. Measure faults and recovery separately |
| Scaling | 2/8/32/128 strips × 2 active buses at 128/48k. Each must meet p99 ≤T/2, max <T and zero losses | Also 8×8, 32×8, 128×8, sparse/dense and DSP bypass/active. Record CPU, memory and active edge count. Find maximum sustainable load independently without a fixed strip limit |

**Memory accounting.** Use decimal MB (1 MB = 1,000,000 bytes). In each mode sum each counter across all RustMixer components at the same instant, including attributable service and driver costs. Take the peak of each series independently. Peaks of different processes may occur at different times. Summed WS includes shared mappings and can count shared pages more than once. Keep the three counters separate. Document the coverage of each sample and any missing costs.

Record target misses and their size during development. At acceptance a peak above either maximum fails the run. A peak above target within the maximum calls for a recorded finding and the usual regression checks. Focus memory optimization after implementing and integrating features. Preserve functionality, accessibility, UI quality, stability and architecture.

**Regressions.** Save the first full RustMixer series per profile with SHA and configuration. After changes rerun A/B against the preceding accepted build on the same machine, alternating order. A median increase over 5% beyond noise requires investigation. A new xrun, exceeded limit or unexplained regression blocks acceptance. Do not hide regressions by increasing buffers, disabling routes or degrading quality. Check deterministic invariants on hosted CI and run full measurements locally.

## Automated process report

`python tools/resource_report.py window docs/results/stage1-slint-remote.csv` computes means weighted by interval duration and nearest-rank percentiles. Use `background` without a window. The `--check` flag enforces the selected processes' resource budgets. For three local runs of the visible mixer use:

```powershell
python tools/resource_report.py --check window measurements/window-01.csv measurements/window-02.csv measurements/window-03.csv
```

Exit code 0 means the selected checks passed. Code 1 indicates CPU or memory above a maximum, insufficient repeats, duration or samples. Code 2 indicates invalid data. Each run needs ≥300 s and ≥100 samples. Reject inconsistent totals, negative or nonnumeric values, a changed process set and incomplete intervals. Process I/O counters combine disk and IPC. ETW, system overhead and hardware verification remain mandatory. CSV memory columns use MiB (1,048,576 bytes). The report shows peak bytes, both decimal thresholds, the excess over target in bytes and the status of each resident metric. Only peaks above a maximum trigger a memory failure with `--check`. Private Bytes has no threshold.

## Available data

Windows 11 x64 component checks measured [engine and window](engine.md) totals of 0.19% CPU, 34.49 MiB WS, 5.78 MiB Private WS and 7.12 MiB Private Bytes over 60 s. These means describe the measured processes only. The full protocol needs all processes, system overhead, GPU, disk, network, physical RTT and the required repeats. [Task status](issues/00.01.md). The [results](results/) contain anonymized samples. Handle decimal commas in CSVs.

The [three short accessibility traces](engine.md#accessibility-cost) cover the engine and a visible Slint window. After a Windows UI Automation query, the measured processes peaked at 40,681,472 bytes WS and 7,835,648 bytes Private WS. Peak Private Bytes was 9,400,320 bytes. Both resident peaks are within target for this subset. These traces lack full coverage, duration and repeats.

### WASAPI event interval on a real output

Ran `./target/release/periods.exe 60` in shared event loopback on the current eConsole output. The stream ran independently of the UI. Buffer allocation was 1,056 frames at 48 kHz. Over 60 s, 6,000 packets carried 2,880,000 frames, averaging 480 frames per packet. No SILENT flags, gaps after the first packet, timestamp errors or 100 ms waits. The client released every packet without reading through the PCM pointer.

Across 5,802 wake intervals delivering at least one packet, median 10.071 ms, p95 10.729 ms, p99 19.976 ms and maximum 20.803 ms. A short 10 s series produced 999 packets, 943 intervals, p95 19.233 ms and maximum 20.696 ms. The measuring tool ran at normal priority. Drain the queue fully on every event. These figures describe reader scheduling. Physical ADC → DAC latency, RT guarantees and two independent clock domains require separate checks.

### Experimental graph cost

Release, 128 frames, two buses, 500 warmup and 10,000 measured blocks, QPC via Instant. Constant numerical inputs in an offline test with no playback. Timing includes size validation, copying, bus clearing and summation. Maximum is the longest observed call.

| Inputs | Active connections | Mean, µs | p95 | p99 | Max |
|---:|---:|---:|---:|---:|---:|
| 2 | 4 | 0.134 | 0.2 | 0.2 | 8.6 |
| 8 | 16 | 0.427 | 0.6 | 0.7 | 110.2 |
| 32 | 64 | 1.540 | 2.3 | 2.5 | 22.9 |
| 128 | 256 | 6.083 | 8.3 | 9.6 | 113.8 |

All 40,000 calls fit within 128/48000 s. This estimates the summing kernel in a hot-cache loop. Actual WASAPI waits, interrupts, rate conversion and physical round trip need a dedicated rig. The [UI results](ui.md) include the whole meter process with COM and no engine. Total cost for the complete mixer remains unknown.

### Graph budgets at 48 kHz

Run `./target/release/graph-cost.exe --check` locally. Exit 1 means at least one case exceeded the p99 limit or missed a deadline. At 128 frames and 48 kHz each case has 500 warmup blocks and 10,000 measured calls. Each input routes to two buses in sparse mode and all buses in dense mode. Verify the expected value on every output. Omit the flag on CI to check arithmetic while reporting shared runner timings separately.

Local release run with a background analyzer active. Times in µs. Strips correspond to mono inputs. The p99 limit is 1,333.33 µs and the block deadline is 2,666.67 µs.

| Inputs × buses | Active edges | p99 | Maximum |
|---|---:|---:|---:|
| 2 × 2 | 4 | 0,3 | 182,4 |
| 8 × 2 | 16 | 1,1 | 17,2 |
| 32 × 2 | 64 | 3,2 | 59,8 |
| 128 × 2 | 256 | 32,3 | 2248,2 |
| 8 × 8 | 16 / 64 | 0,7 / 3,1 | 26,1 / 67,9 |
| 32 × 8 | 64 / 256 | 3,5 / 17,0 | 42,7 / 290,9 |
| 128 × 8 | 256 / 1024 | 17,8 / 67,4 | 169,9 / 484,7 |

Across 100,000 calls there were zero missed deadlines. One call on the 128 × 2 graph took 84.3% of the period. System stability still needs repeat runs, preemption tracing, actual inputs and driver, DSP cost, total memory and endurance tests. The denser graph processed more sends, so repeat the series to check its lower observed maximum.

## Reproduction

1. Record OS and UBR, CPU model and logical cores, RAM, GPU and driver, power plan, DPI, refresh rate and build checksum. Document devices, USB ports, drivers, roles, clock master, period, channels, format, rate, matrix, gain and every active DSP. Save the layout and parameters first. Measure total idle before launch. Build outside the measurement window.
2. Warm up RustMixer and verify input/output activity. With the client attached run `./tools/measure.ps1 -ProcessNames rustmixer-engine,slint-lab -Seconds 300 -Case live-window-01` and `./tools/summary.ps1 -File measurements/live-window-01.csv`. Identify all processes per series. Without a window measure the standalone engine and active services. Supplement counters with ETW as above.
3. For release UI run `./tools/ui.ps1 -Run first -Seconds 60` in PowerShell. Keep the window unchanged during each segment. The script runs six launches in sequence, two per mode. Data stays in measurements. Recalculate with `./tools/summary.ps1 -File measurements/first-win32-lab-window.csv`. Use unique names. The script needs an interactive user with CIM access. Polling takes one second plus query time. Check actual samples, console ticks and active_readings. Avoid mixing old and new timers within a run.
4. Record a separate short WPR trace with CPU Usage (Precise), GPU Activity, Audio Glitches, DPC/ISR, Disk/File I/O and Networking. Inspect PID, thread, stack, audio engine and driver in WPA. Run a control without ETW. Sum only attributable costs. Avoid charging all audiodg to one process. Keep traces local because they can contain paths and process names.
5. Planned runs cover idle, 1→1, 5+3→5+3, 32/128 strips, active DSP, independent USB clocks, two windows, tray, closed UI, loopback, cable, recorder, network, gaming, sleep and 72 h. Record p50/p95/p99/max, drift, drops, peak memory, handle trend, RTT, installer and installed tree size. Vary one Cargo profile parameter at a time (opt-level 2/3/s, thin/fat LTO, codegen-units). Check machine code and size, p99, startup and xruns. Current size comparisons use release with symbols stripped.
