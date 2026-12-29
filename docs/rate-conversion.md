# Nominal rate conversion

The render endpoint supplies the graph rate when present. Analysis follows the first capture port unless given `--analysis-rate HZ`. This option is local to the computation and works only with `--analyze`. A group with equal rates takes the original direct path. Mixed rates support 8,000 through 192,000 Hz. The application keeps each Windows endpoint in its existing shared format.

[Converter](../src/resample.rs) and [input queues](../src/mix.rs). Every frame goes through sanitization before history or routing. An integer phase accumulator emits exactly `floor(input_frames × target_rate / source_rate)` frames per continuous segment, independent of packet sizes. The low-pass uses a Blackman-windowed sinc at 91.5% of the lower Nyquist frequency. A short rational phase cycle gets one normalized row per phase. Longer cycles interpolate neighboring rows in a table of 256 intervals plus a guard row. The worker uses preallocated stereo history and reuses the converted frames for every bus. A reported gap clears the affected history and queue and counts queued frames discarded. Reopening a group recreates filters against the new formats.

The engine reports `rate` and `converter_delay_frames`. For an equal-rate group the added delay is zero. Otherwise the common delay in output frames is `ceil(32 × target_rate / min(target_rate, slowest_input_rate)) − 1`. Matching lanes use a pure delay, preserving their samples. This aligns algorithmic latency for simultaneous starts. Endpoint start skew and physical oscillator drift need separate estimation and feedback. The measured period and buffer belong to the output device or the first capture endpoint. They are independent of the selected analysis rate. Mixed-rate capture counts sum the original frames across devices. Compare produced frames with each source after conversion.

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

[Task 03.02](issues/03.02.md) stays open for measured clock drift, adaptive ratio control, timing from device positions, phase discontinuity recovery, queue bounds under skew, long-run latency, hardware spectrum and resource budgets.
