# Rate conversion and clock synchronization

The render endpoint supplies the graph rate when present. Analysis follows the first capture port unless given `--analysis-rate HZ`. This option is local to the computation and works only with `--analyze`. With clock following disabled, equal rates use the direct path. Mixed rates support 8,000 through 192,000 Hz. The application keeps each Windows endpoint in its existing shared format.

[Converter](../src/resample.rs) and [input queues](../src/mix.rs). Every frame goes through sanitization before history or routing. At fixed rates, an integer phase accumulator emits exactly `floor(input_frames × target_rate / source_rate)` frames per continuous segment, independent of packet sizes. The low-pass uses a Blackman-windowed sinc at 91.5% of the lower Nyquist frequency. With fixed conversion, a short rational phase cycle gets one normalized row per phase. Longer cycles interpolate neighboring rows in a table of 256 intervals plus a guard row. The worker uses preallocated stereo history and reuses the converted frames for every bus. A reported gap clears the affected history and queue and counts queued frames discarded. Reopening a group recreates filters against the new formats.

The engine reports `rate` and `converter_delay_frames`. With following off and all rates equal, the added delay is zero. Otherwise the common delay in output frames is `ceil(32 × target_rate / min(target_rate, slowest_input_rate)) − 1`. Matching fixed lanes use a pure delay, preserving their samples. This aligns algorithmic latency for simultaneous starts. Endpoint start skew and physical oscillator drift need separate estimation and feedback. The measured period and buffer belong to the output device or the first capture endpoint. They are independent of the selected analysis rate. Mixed-rate capture counts sum the original frames across devices. Compare produced frames with each source after conversion.

## Rate conversion verification

Run `cargo test --release --locked --lib resample -- --nocapture` and `cargo test --release --locked --lib mixed_clocks`. The offline tests use generated numeric samples only. Eight rate pairs verified frame counts after every input for one second, including a 47,999 Hz clock and conversions between 8 and 48 kHz. The stereo cancellation case split 147 source frames into packets of 1 and 146 while the other port supplied 160. With a 34-frame delay at 48 kHz, opposite polarity 2 kHz inputs summed to an absolute residual below 0.00015 after startup. A second bus preserved the delayed reference. The [allocator test](../tests/rt_memory.rs) covered 1,000 iterations across direct-delay, exact-phase and interpolated-phase paths with zero observed heap operations.

| Source → target (Hz) | Test tone (Hz) | Reference | RMS error | Peak error |
|---|---:|---|---:|---:|
| 44100 → 48000 | 1000 | Delayed sine | 0.00000066 | 0.00000171 |
| 44100 → 48000 | 18000 | Delayed sine | 0.00008171 | 0.00012338 |
| 48000 → 44100 | 1000 | Delayed sine | 0.00000094 | 0.00000187 |
| 96000 → 48000 | 18000 | Delayed sine | 0.00005105 | 0.00007206 |
| 96000 → 48000 | 27000 | Silence | 0.00001997 | 0.00002822 |
| 192000 → 44100 | 50000 | Silence | 0.00000012 | 0.00000019 |
| 48000 → 16000 | 13000 | Silence | 0.00000065 | 0.00000092 |
| 47999 → 48000 | 1000 | Delayed sine | 0.00000078 | 0.00000179 |

The signal test uses 200 ms per tone, skips the initial filter transient, compares the left channel to the analytic reference and requires exact right-channel silence. These spot checks leave swept response, near-Nyquist rejection and physical jitter open.

For local WASAPI verification, explicitly select two silent 48 kHz virtual loopbacks through `RUSTMIXER_TEST_LOOPBACK_A` and `RUSTMIXER_TEST_LOOPBACK_B` in the test process. Run `cargo test --release --locked --all-features --test rt_memory local_converted_service_memory -- --ignored --exact --nocapture`. Three buses, two muted auxiliaries, 500 gain per input, analysis at 44.1 kHz, no playback or file capture. The release build ran for 30.01 s with 2,877,120 captured frames and 1,321,677 produced frames. The count matched the expected ratio for both inputs. The counter reported 31 frames of added delay (0.703 ms), zero heap operations during service, zero xruns, drops, gaps, timeouts or overruns. Service p99 was 176 µs and maximum 292 µs at a 10 ms device period. The [earlier three-bus check](engine.md#three-bus-verification) at the native rate had p99 26 µs and maximum 77 µs. Peak was zero in both runs. The conversion changes workload. These runs establish local service behavior and do not establish a matched-build regression result.

## Input clock observations

Use `rustmixer-engine clock PID PORT` during capture. The reply includes native and graph rates, native position delta, QPC delta in 100 ns units, estimated signed ppm relative to the nominal source rate, completed intervals, timing errors and queue fill. The request reads a [published meter](../src/clock.rs) without acquiring a lock on the service thread. The engine resets the meter when the stream group is rebuilt. The [IPC table](api.md#input-timing) describes the counters.

The first frame of each [WASAPI packet](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getbuffer) carries the device position and associated performance-counter time. Use successive non-overlapping windows of at least two seconds. The estimate in ppm is `1e6 × (delta_frames × 10000000 / (nominal_hz × delta_ticks) − 1)`. A positive value denotes a fast source relative to QPC. Compute the estimate in the control server. Keep arithmetic on the worker to bounded counters and comparisons. Ignore an invalid timestamp but still account for the packet length. A position jump, reported discontinuity, a reversed timestamp or a span beyond 12 seconds invalidates the previous estimate. Wait for fresh evidence after a reset. A timing reset alone leaves the audio intact.

The [three-bus script](../tools/mixer-session.ps1) accepts `-AnalysisRate 44100`. The following launch used two explicit silent virtual loopbacks at 48 kHz, two Slint clients on Main and Aux 2, and 19 absolute edits. Each input completed two windows. The last completed window per lane is shown below.

| Port | Native frames | QPC ticks (100 ns) | Observed ppm | Rejected | Resets | Queued after service | High before mix | Capacity |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 96,480 | 20,100,000 | 0.000 | 0 | 0 | 0 | 882 | 4,054 |
| 1 | 96,000 | 20,000,276 | −13.800 | 0 | 0 | 0 | 882 | 4,054 |

Both queues reached 882 graph frames (20 ms) before consumption in the host's 10 ms shared mode. The high-water mark describes a batch waiting for analysis. It does not measure added round-trip latency. The 5.988 s run produced 262,395 frames from 571,200 captured frames with zero gaps, timeouts, missed frames, drops or service overruns. Processing cost p99 was 181 µs and maximum 279 µs. Both clients reported applied revision 19. Peak was zero. The second estimate spans one short interval on a software endpoint and includes timestamp noise. It cannot establish a physical oscillator offset or an adaptive ratio.

A second [allocator check](../tests/rt_memory.rs) repeated the 30 s converted path with timing publication active. It reported zero heap operations, 2,879,040 captured frames and 1,322,559 produced frames. Service p99 was 171 µs and maximum 248 µs with no reported service loss. Offline tests recovered 0 and ±125 ppm from explicit positions, covered invalid timestamps, discontinuities, reversed time, oversized gaps, reset and a busy reader. These tests leave long-term physical skew open.

## Adaptive clock control

Enable `--sync-clocks` explicitly. In `--analyze` mode choose at least two inputs. Input 0 supplies the reference even at a different graph rate. A monitoring graph follows its explicitly chosen [render clock](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclock-getposition) in [device units per second](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclock-getfrequency). The render probe and engine share the same reader. The controller rejects late readings. Leave the flag off for nominal conversion and the equal-rate direct path.

The [controller](../src/clock_sync.rs) compares the native and reference speeds from overlapping intervals of 2–4 seconds. Both edges must match within 50 ms. Divide each position delta by the device frequency and elapsed QPC seconds to get normalized speed. The signed error in ppb is `1e9 × (1 − reference_speed / source_speed)`. Reject deviations from nominal above 0.5% and relative errors beyond ±2,000 ppm. The first usable interval seeds the filter. Later intervals contribute one quarter of the new error.

A persistent queue offset adds at most ±200 ppm. Measure the post-service queue against the first input in analysis or zero in playback. Use the edge closest to zero across the window, with zero correction when the range spans zero. Aim to drain the offset over 20 seconds. Limit total trim to ±1,000 ppm and movement to 100 ppm per second, counting at most 100 ms per update. A positive trim reduces output frames per input frame. Update the step with phase and history intact. Align all lanes to a common filter delay of at least 31 graph frames. At 48 kHz with equal rates this adds 0.646 ms. Hardware latency still needs calibration.

Out-of-range measurements, clock rebases and stale pairs invalidate the estimate. During `hold`, clear interval evidence, discard the previous target and ease back toward nominal as timestamps advance. Reacquisition needs a fresh pair. Full input starvation can still stall analysis. Clock correction cannot restore missing audio.

### Local verification

- Run `cargo test --release --locked --lib -- --nocapture`. Simulated device positions changed by +250, −250, +500 and 0 ppm in four 900 s phases. At graph rates of 44.1, 48 and 96 kHz the largest absolute errors were 195.574, 212.909 and 426.131 frames respectively. Final absolute error was below half a frame. This accelerates position arithmetic only.
- Three 40 s offline PCM cases exercised the actual queues, filters and renderer. For 47,988, 48,012 and 48,024 frames/s at a nominal 48 kHz, the peak queue differences were 41, 39 and 108 frames respectively. Zero missed or discarded frames. The internal 1 kHz test kept a peak between 0.249 and 0.251 after warm-up and adjacent changes below 0.034.
- On two silent 48 kHz virtual loopbacks, use [the session script](../tools/mixer-session.ps1) with `-AnalysisRate 44100 -SyncClocks`. Two Slint clients observed revision 19 on separate buses and the follower published two paired intervals. For a 30 s allocation check, assign the two IDs to `RUSTMIXER_TEST_LOOPBACK_A` and `RUSTMIXER_TEST_LOOPBACK_B` and run `cargo test --locked --release --all-features --test rt_memory local_follow_service_memory -- --ignored --exact --nocapture`. There were 14 pairs and zero observed heap operations. Service p99 / max were 139 / 207 µs versus 171 / 248 µs on the prior fixed conversion path. These are individual observations.
- For a same-binary comparison use [soak.ps1](../tools/soak.ps1) with the same two explicit silent 48 kHz virtual loopbacks, distinct case IDs, `-Seconds 16 -Interval 3` and one option per row. The graph used a 10 ms period. Both runs captured 1,534,080 frames, with five polls and zero loss or overruns. One earlier fixed launch lacked IPC access and was excluded.

| Mode | Output frames | Pairs at last poll | Queue high / capacity per input | Filter delay (frames) | Service p99 / max (µs) |
|---|---:|---:|---:|---:|---:|
| `-ObserveClocks` | 767,040 | 0 | 960 / 4,224 | 0 | 30 / 105 |
| `-SyncClocks` | 767,039 | 7 | 960 / 4,224 | 31 | 75 / 182 |

The five observed corrections ranged from −967 to +3,564 ppb. The [sample checker](../tools/clock-sample.ps1) recomputes the relative error from paired deltas. Polls can skip intervals. The one-frame output difference is consistent with a variable conversion ratio. No audio was played or saved.

[Task 03.02](issues/03.02.md) stays open for independent USB and onboard clock runs, physical path delay, long-term queue bounds, signal quality, recovery, resource and latency measurements.
