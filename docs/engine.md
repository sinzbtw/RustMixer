# Stage 1. RustMixer engine

Tasks [01.01](issues/01.01.md), [01.02](issues/01.02.md) and [01.03](issues/01.03.md) are in progress. The rustmixer-engine process owns the audio graph and MMDevice. Its main thread serves commands. The worker uses COM STA, event callbacks and MMCSS Audio during processing. Before Start choose exact IDs or unique friendly names. The engine checks direction, duplicate IDs, feedback from its own output via loopback, format and rate. Windows retains control of defaults.

## Launch contract

- Specify --seconds 1…259200. For each source supply --capture or --loopback, a selector and a gain in thousandths from 0 to 1000. Each input receives a separate port in argument order. A linear ramp lasts 5 ms.
- --analyze sends the processed mix to the meters. --silence-to takes one destination, continuously submits WASAPI SILENT and prohibits capture ports. Listening requires explicit --monitor-to with a destination ID. Live monitoring was not performed on the working setup.
- Shared event-driven mode converts each source to the common f32 mix rate. Duplicate mono to both sides. Preserve stereo separation and clamp the final stereo output to [−1,1]. Counters distinguish clipping, driver discontinuities, timeouts, losses, empty render, p99 and maximum service time per event. Microsecond p99 saturates at 4096. Read status from atomic counters. PCM stays in memory.
- Prepare the dynamic SendLevel matrix, plan, bounded queues and scratch space before start. The summing kernel handles up to 128 frames per block and tails of any length, preserving frame count and rate. This is the internal computation quantum. The device keeps the current Windows period. A worker serves one Windows event group. The wait API supports up to 64 handles. A multi-group plan for different clock domains remains mandatory.
- WASAPI output takes as many frames as render space permits. Internal analysis uses the intersection of the queues. A starved input limits output to the common portion. Extended loss of a source still needs independent recovery. Overflow detection and counters remain.

## Nominal rate conversion

When rates differ, the engine converts captured frames before the input queues. It aligns filter delay on all lanes. Set `--analysis-rate HZ` with `--analyze` for a specific analysis rate. Monitoring follows the chosen render device. The [converter measurements](rate-conversion.md) include frame counts, signal response, CPU service times and the limits of fixed-ratio conversion. [Per-input clock estimates and queue counters](rate-conversion.md#input-clock-observations) are available through the local CLI. For independent inputs, enable [bounded adaptive conversion](rate-conversion.md#adaptive-clock-control) with `--sync-clocks`.

## Reconnection

Add `--recover` to any engine scenario to opt into stream-group recovery. Each endpoint must be available initially. Resolve a name once, then retain the exact ID and direction. A new device with the old name gets no access to that route. After device or audio-service loss, release old streams, leave MMCSS and retry enumeration after 100, 200, 400 and then 800 ms. The retry window is bounded by ten seconds and the overall run time. Check stop every 20 ms during backoff. Access denial, incompatible format or invalid routing terminates the run.

Reopen the entire synchronous group. The new mixer starts with empty queues and reads current IPC levels again. Preserve revision, PID, cumulative frames and counters. An interruption increments discontinuities, the current peak resets during downtime and the final report includes reopen_attempts. Physical device loss requires separate continuity testing.

The local integration test `local_reopen_after_invalidation` opens one explicitly selected WASAPI loopback and injects AUDCLNT_E_DEVICE_INVALIDATED at service entry. Without the option the engine returned an error after one start. With the option it reopened the same ports and delivered 234,240 frames at 48 kHz over 5 s with one retry, one expected interruption, zero timeouts and zero losses. Service p99 was 23 µs, maximum 160 µs. Windows device state stayed intact. Physical reconnection and wake remain [planned tests](issues/01.02.md).

## Device list changes

Slint and `devices --watch=10` subscribe through IMMNotificationClient. The callback sets atomic flags. Windows role changes are tracked separately. For topology, state, format or name changes the visible UI coalesces events over 175 ms and enumerates again. On failure keep the old list and retry in 2 s. Tray mode defers refresh until restore. Store the local threshold by opaque ID until exit. Changing the default role does not retarget the stream.

On the local rig, registration, re-enumeration and unsubscribe worked over 10 s with 22 active endpoints. A control refresh preserved in-memory thresholds for all 22. Zero batches of changes arrived during observation. A separate COM test triggers 100 state notifications and one format notification to check coalescing and independence from role changes. Actual removal, sleep and stream resumption require separate checks.

## Control from another process

Start the standalone instance in the first terminal. In a second terminal in the same session use its PID after verifying the process name. Clients exit after receiving a response. Level 0 fades to silence and 1000 is unity. The server acknowledges a revision. The applied field identifies the latest command accepted at an RT processing boundary. Peak in status is the latest value. The final report gives the run maximum.

```powershell
$engineId = (Get-Process -Name rustmixer-engine -ErrorAction Stop).Id
./target/release/rustmixer-engine.exe status $engineId
./target/release/rustmixer-engine.exe gain $engineId 0 500
./target/release/rustmixer-engine.exe stop $engineId
```

### Applying fader changes

The IPC thread marks a gain update in progress before writing a port and publishes an even sequence afterwards. At each service boundary the engine makes at most one copy into preallocated storage. If a writer overlaps that copy, the running mix keeps the previous levels until a later event. A reopened group reads the current set again. The applied counter acknowledges the accepted ramp targets. At 48 kHz a transition takes 240 frames. The IPC counters keep their original 32-bit format.

Tests cover a suspended writer, coalesced commands, reopening and 100,000 interleaved updates. The two-loopback allocator check at 48 kHz produced 1,439,520 frames in 30 s with zero observed allocator calls, losses, timeouts or deadline misses. Processing p99 was 21 µs and maximum 87 µs. The source peak was zero. A separate single-port recovery test with one injected failure produced 235,200 frames, one retry and the expected gap.

## Live input strips

Open the Slint client with `--engine` and the verified PID. The input number follows startup order. CLI indices are zero-based. Use analysis mode to inspect the bus without audible playback. Every strip controls a real mono or stereo FIFO in the engine. The input meters read pre-fader sample peaks. The stereo meter reads the mixed bus before hard clipping. A meter shows the most recent service result. A transient shorter than the display interval can be missed.

The mixer and matrix share one revision. Gain spans 0–1000 per thousand. Mute takes priority over Solo and keeps the stored gain editable. Multiple soloed inputs can play together. Clearing the last solo restores the other inputs. Invert reverses polarity. Balance attenuates the opposite input side by up to 100%. For each send the first letter is the source side, the second the destination. The initial routes are LL and RR. Sends sum without automatic normalization. Sending both sides to one output can clip. A mono source feeds both input lanes.

```powershell
$engine = './target/release/rustmixer-engine.exe'
& $engine mixer $engineId
& $engine mute $engineId 0 on
& $engine balance $engineId 0 -350
& $engine route $engineId 0 rl on
& $engine tap $engineId 0 rl pre
& $engine tap $engineId 0 rl post
& $engine route $engineId 0 rl off
& $engine balance $engineId 0 0
& $engine mute $engineId 0 off
```

Each active cell in **Matrix** has a tap selector. Post-fader is the default. Pre-fader takes that source at unity before the input gain, even at a zero fader setting. Both positions respect mute, solo exclusion, balance and polarity. Mute silences both positions after the ramp. Switching a send off retains the tap for its next activation. Neither tap changes the input meter. The legacy status field describes the gated fader. Use the extended mixer reply to inspect a pre-fader send.

Each accepted edit changes a single field. At the next service boundary the engine derives the solo set and applies one validated revision. The four sends ramp over 5 ms without rebuilding the plan, allocating scratch or reopening a stream. A reopened stream group receives the current settings. The state belongs to the engine process for its lifetime. Persisted profiles, simultaneous playback to multiple endpoints, multichannel layouts beyond stereo and the node editor remain open.

### Independent stereo buses

Bus 0 is Main. Append one `--aux` per additional stereo mix at launch. Each input starts with the configured gain and a direct stereo send to Main. Auxiliary sends start muted, including their pre-fader paths. Each destination has its own gain, balance, polarity, mute, solo set, tap positions, crosspoints and peak. The input meter is shared. Arrows beside the meter change the destination for both Mixer and Matrix. A new client opens Main unless given `--bus=N`.

For example, start analysis with two additional buses. Select a local capture endpoint explicitly and use the printed process ID in the second shell.

```powershell
$engine = './target/release/rustmixer-engine.exe'
& $engine --seconds 120 --capture $source 500 --analyze --aux --aux
```

```powershell
$engine = './target/release/rustmixer-engine.exe'
& $engine --bus 2 gain $engineId 0 325
& $engine --bus 2 mute $engineId 0 off
& $engine --bus 2 mixer $engineId
./target/release/slint-lab.exe --engine $engineId --bus=2
```

The audio thread dequeues each input once per block. Each bus reads those frames with its own gain ramps. A single prepared summing plan and scratch area serve all buses sequentially. Silent destinations skip the kernel. The engine samples the bus-major control vector once per service pass and keeps the previous revision if an edit overlaps the copy. A rejected index cannot edit another bus. The meters hold the maximum absolute sample before clamping for the most recent render, and the clipping counter covers all destinations.

The library can return every stereo pair interleaved by frame with `render_all`. The current Windows host can send one selected bus to one explicitly chosen output using `--monitor-to` with `--monitor-bus N`. The default playback bus is Main. The parser rejects missing buses and combinations with analysis or silence. The engine applies connection changes at audio service boundaries. [Live bus edits](#editing-buses-during-playback) preserve the selected output ID. Independent Windows sinks, device hotplug, arbitrary speaker layouts and long-term clock qualification remain open.

### Strip verification

Local release build on Windows 11 x64. Synthetic mono and stereo unit tests send distinct left and right values through the real matrix. They cover all 16 crosspoint masks, 1,000 live revisions at three balance positions, concurrent solo, mute priority, a fader change under mute, polarity, ramp continuity across calls and atomic rejection of invalid input. The signed balance encoding round-trips all 2,001 positions. The [instrumented mixer test](../tests/rt_memory.rs) changed controls on 4,096 iterations with zero observed GlobalAlloc operations. The fixed two-output send table stays allocated throughout. These edits exercise the stereo plan. The [live routing checks](#live-routing-checks) cover edge changes between existing buses. Live port replacement and simultaneous render devices still need separate measurements.

Two existing software loopbacks at 48 kHz in local analysis mode produced 1,439,040 frames over 30 s. The WASAPI loop made zero observed Rust heap calls. Processing p99 was 31 µs, max 109 µs at a 10 ms period. Zero timeouts, gaps, losses and overruns. Compared with the previous [30 s control](#memory-and-endurance), p99 rose by 1 µs and the maximum fell by 20 µs. Both are individual observations under silence. They lack a matched active-source series and physical round-trip measurement.

## Engine memory when opening devices

The Slint client requests peak meters on all active ports for display. The engine and single-stream diagnostics resolve routes without activating meters on unrelated ports. Selected routes retain ID, direction and format checks and WASAPI activation.

Local A/B on Windows 11 x64. A was the previous release build with meters. B enumerated without meters. Order A/B/B/A/A/B. Each series ran the headless engine on the same two 48 kHz loopbacks, gain 0.5 each, zero input signal. Duration 24 s, warmup 3 s, sampling 14 s with `./tools/measure.ps1 -ProcessIds $engineId -Seconds 14 -Case routes01`. A separate RustMixer test instance ran concurrently. PID selection isolates one instance's costs.

| Build | Samples | Mean / max CPU, % of system | WS, MiB | Private WS, MiB | Private Bytes, MiB |
|---|---:|---:|---:|---:|---:|
| A | 33 | 0.0317 / 0.1895 | 12.6250 | 1.7682 | 2.3776 |
| B | 33 | 0.0231 / 0.1924 | 12.5352 | 1.7070 | 2.3138 |

Mean WS differed by 92 KiB and Private WS by about 63 KiB. Each run processed 1,151,520–1,152,000 frames with zero xruns or discontinuities. Memory figures are means. Small sample counts and shared background load limit CPU conclusions. The [system budget](performance.md) still needs full runs with active signal, UI and audio service costs.

## Memory and endurance

`cargo test --release --locked --test rt_memory` adds a counter to the test process only. First verify the hook with an explicit allocation and free. After queue setup run 4,096 iterations with 1/127/128/129/480-frame blocks, mono and stereo packets, pauses, gain changes, ring overflows and drains. The measured section recorded zero allocator operations.

For local tests set two approved output IDs in the process environment variables `RUSTMIXER_TEST_LOOPBACK_A` and `RUSTMIXER_TEST_LOOPBACK_B`. Run `cargo test --release --locked --test rt_memory -- --ignored --nocapture` interactively. The engine analyzes two loopback streams without recording or playback. The test requires explicit opt-in.

Repeated after adding automatic cleanup of the observer on errors. At 48 kHz over 30 s we received 6,000 packets, 2,880,000 input and 1,440,000 output frames, 5,999 events. Mix peak 0.005928. Service p99 24 µs and maximum 118 µs with a 10 ms period. The service thread recorded zero Rust GlobalAlloc operations, timeouts, discontinuities or period violations between loop entry and exit. Windows internal allocations and lock waits need separate tracing.

After adding reopening, another 30 s with two inputs in analysis mode produced 1,439,520 frames with peak 0, p99 31 µs and maximum 90 µs. Zero test allocator allocations or frees, timeouts, xruns, gaps and reopens.

The first long run stopped without a final report. The last of 27 samples at 811.56 s showed 38,949,120 frames with zero xruns and gaps. The [script](../tools/soak.ps1) pins the binary SHA-256, polls the same instance over IPC, checks elapsed time and validates final counters. A 12 s control series yielded 576,000 frames, three successful polls and zero xruns and gaps. The hour-long check requires a complete uninterrupted run.

A second attempt retained 78 polls through 2,344 s. The last snapshot reported 112,505,760 frames and zero xruns or discontinuities. The final report was empty. The cause of interruption is unknown. Both partial traces remain outside the endurance results.

The [offline check](../tools/check-soak.ps1) now reconciles final frame counts and checks the event count, recovery attempts, losses, peak processing cost and p99 against the period. At the 4,096 µs histogram ceiling, only a maximum within half the period can prove the p99 bound from those counters. The [CLI tests](../tools/cli-test.ps1) exercise the boundary and reject incomplete, inconsistent or over-budget reports using synthetic data.

A 30 s control run used two software loopbacks at 48 kHz with 0.5 gain per source and a 10 ms period. The engine produced 1,438,560 frames over 30,044 ms. Five successful polls, zero stalls, timeouts, xruns, discontinuities or service overruns. Processing p99 was 30 µs and maximum 129 µs. Peak was zero. This verifies the reporting path and service timing under silence. The [full workload](performance.md) and hour-long run remain open.

The third incomplete run saved 31 polls through 931.38 s with 44,703,360 frames, zero reported xruns and zero gaps. Neither the engine nor its supervisor survived to provide a final report. The interruption remains [under investigation](open.md). None of the partial logs satisfies the one-hour requirement.

## Results

Windows 11 x64, shared 48 kHz, two channels. Tested physical capture and outputs separately without audible monitoring.

1. A real USB capture stream ran standalone for 15 s. It delivered 720,480 frames in 1,501 packets with no drops or discontinuities, p99 17 µs, maximum 50 µs. Signal near the floor. In a separate interactive session a short-lived client read status, changed port 0 gain from 500 to 125, observed applied=1 after 350 ms and stopped the process. The frame count grew by 20,640 between reads. An isolated context returned Access denied. Testing another SID remains open.
2. On two existing 48 kHz software endpoints in loopback analysis mode the first 5 s run missed 480 frames at a boundary. The first stream's early arrival consumed the next block before the second stream delivered its part. Compute available analysis data as the minimum fill across all inputs. Added a regression test in src/mix.rs and kept the buffer size unchanged.
3. Repeat release run of 74 s, 14,799 packets and 7,103,520 frames received, 3,551,520 stereo frames processed. One input retained 480 frames at stop. Mix peak 0.005926132. Counters showed no misses, discontinuities, drops, non-finite values or clipping. Service p99 22 µs, maximum 130 µs at a 10,000 µs period. p99 cost was 0.22% of period. This does not measure comparable physical latency.
4. Local counters over 60 s of that run, 40 samples. CPU mean / p95 / max 0.04 / 0.10 / 0.19% of the system. Average WS 12.72 MiB, Private WS 1.77 MiB, Private Bytes 2.38 MiB. Sampled IODataBytesPersec 0. [Raw data](results/engine-v1-sync.csv). Only the RustMixer engine process was active. Windows audio service, third-party driver, GPU and ETW costs still need attribution.
5. USB and onboard outputs were busy. No automatic reassignment. Physical latency, audible mixing of hardware sources, hour-long soak and [RustMixer budget compliance](performance.md) remain unverified. Independent oscillator drift, rate conversion, complete hotplug lifecycle, profiles and secure IPC for all clients remain planned work.

## Measurement limitations

### Live stereo mixer verification

Local release build. [Two-port session](../tools/mixer-session.ps1) on two explicitly selected 48 kHz software loopbacks, analysis mode only. Launch the release engine and Slint build via `./tools/mixer-session.ps1 -Loopback $ids -Run local-strips-01` after selecting the two local IDs in `$ids`. Use a new case name per run. The original control script sent 11 absolute edits, checked both wire layouts and required an applied revision in the native client's trace. The script checked frame progress after the Slint client exits. The run confirmed revision 11 in 44 client updates, restored the first fader at 750 after unmute, retained 500 on the other and processed 276,960 frames in 5.809 s. No xruns, gaps or service overruns. At a 10 ms period, service p99 was 29 µs and maximum 51 µs. Peak was zero.

The 15-edit version also set and restored two tap selectors, including the high bit of the second stereo output row. On two silent software loopbacks, the release engine applied revision 15 and the client reported 42 matching samples. The run produced 277,440 frames in 5.816 s. Service p99 was 24 µs and maximum 94 µs at a 10 ms period. Peak was zero. No xruns, gaps, timeouts, losses or overruns were reported. Signal verification uses the offline mixer test in [mix.rs](../src/mix.rs) with distinct left and right samples, all 16 tap combinations, mute and solo gates, balance, inversion and a two-frame transition at zero gain. The [allocator test](../tests/rt_memory.rs) includes tap edits over 4,096 iterations. Nonzero hardware playback remains open.

A separate run on the same type of bench processed 8,671,200 frames in 180.702 s. Two concurrent Slint PID clients received revisions 4 and 7 after external control messages. Their individual traces contained 553 and 17 reports of revision 4, then 551 and 81 reports of revision 7 respectively. Status advanced after the second client closed. The stored gain of input 0 changed from 500 to 875 while muted and survived unmute. Engine p99 25 µs, maximum 170 µs. The signal was silent. There were zero xruns, gaps, timeouts, dropped packets or service calls over period. This covers model delivery from a common server under silence. It leaves visual confirmation of mouse interaction, accessibility, peak behavior under nonzero input and timing of presentation open.

[Current process counters](results/stage1-mixer-strips.csv) and [earlier remote controls](results/stage1-slint-remote.csv) on this PC. One release window and engine, two inputs, analysis, 48 kHz. The client polled every 80 ms with local IPC tracing. Values are duration-weighted means from the [offline report](performance.md#automated-process-report). Memory units are MiB. Private Bytes is commit. Private WS is resident private memory.

| Run | Samples | Time (s) | CPU (%) | WS | Private WS | Private Bytes |
|---|---:|---:|---:|---:|---:|---:|
| Earlier client | 40 | 60.55 | 0.19357 | 34.49 | 5.78 | 7.12 |
| Stereo mixer | 41 | 61.17 | 0.17245 | 35.28 | 6.65 | 7.95 |

WS increased by 0.79 MiB, Private WS by 0.87 MiB and private commit by 0.83 MiB in these short observations. The WS maximum reached 35.32 MiB. This peak is within the current WS target for the two processes sampled. Investigate retained strip delegates, renderer mappings and per-poll allocations. The extended window run delivered 908 updates, p99 worker-to-model 27.566 ms. The engine produced 3,541,920 frames with no reported losses. Full verification still needs active signals, driver and service attribution, GPU, ETW, multiple displays and the full repeat protocol.

### Three-bus verification

Run the [session script](../tools/mixer-session.ps1) as above with two explicit loopbacks. It now creates two auxiliary destinations, starts Slint clients on buses 0 and 2, checks stored states on all three buses, and queries the engine after both windows exit. On two silent 48 kHz software loopbacks, both clients saw applied revision 19 (33 Main and 34 Aux 2 samples). Aux 1 stayed muted. Aux 2 restored gain 325 with Solo and an RR pre-fader tap. Main retained 750 and 500. The engine processed 286,080 frames in 6.009 s with zero reported losses, timeouts or overruns. At a 10 ms period the service p99 was 40 µs and maximum 87 µs.

The separate 30 s release test `local_aux_service_memory` in [rt_memory.rs](../tests/rt_memory.rs) used two selected loopbacks with both auxiliaries muted. It observed zero allocator operations during the instrumented service interval, 1,439,040 frames, zero losses, p99 26 µs and maximum 77 µs. The offline allocator test edits three buses over 4,096 iterations. [Signal tests](../src/mix.rs) exercise 1, 7, 128 and 129 frame tails, gain ramps, polarity, cancellation, solo isolation, silent lanes after reuse and stereo output selection. A separate single-frame case routes 128 ports across 129 stereo buses. This verifies addressing and signal values. Sustained scaling, resource attribution, nonzero physical output and switching the displayed bus with a pointer or keyboard remain open.

### Bus output controls

Each stereo bus starts with its master at unity. Use **Bus gain** and **Mute** under the meter in the strip or matrix view. Both controls follow the destination selected in that window. To set Aux 2 to 62% while muted, start with two auxiliary destinations and use the running engine PID.

```powershell
& $engine bus-mute $engineId 2 on
& $engine bus-gain $engineId 2 620
& $engine --bus 2 mixer $engineId
& $engine bus-mute $engineId 2 off
```

The [engine](../src/engine.rs) copies sends and stereo output controls together into preallocated storage. A concurrent write defers adoption until a complete revision is available. The [mixer](../src/mix.rs) sums sends, applies one smoothed gain to both channels, meters, then clamps each side. This includes pre-fader sends. A mute ramps to silence in 5 ms and preserves the fader. A stored level change while muted takes effect on unmute. Ramps advance on silent buses and survive edits to other destinations. The engine keeps input metering and other mixes active. The [IPC fields](api.md#destination-selection) carry stored targets.

The [session script](../tools/mixer-session.ps1) checked revision 22 before inter-bus routing. The [updated script](#live-routing-checks) also verifies connection state. Use two silent virtual loopbacks at 48 kHz and `-AnalysisRate 44100 -SyncClocks`. Two Slint clients both observed applied revision 22. The final trace included 29 matching snapshots per client. Main stayed at 100%, Aux 1 stayed at unity with muted sends and Aux 2 reported 62%. The script changed Aux 2 gain while muted, checked the saved value, unmuted the bus and verified all three destinations after both clients exited. The engine produced 265,923 frames over 6.059 s. Service p99 / max were 197 / 306 µs at a 10 ms period with zero xruns, discontinuities or service overruns. This exercises CLI edits, IPC and Slint state delivery under silence. Pointer, keyboard, accessibility and physical output checks remain open.

The 30 s [local allocation test](../tests/rt_memory.rs) `local_follow_service_memory` used the same input rates, internal rate and three buses. It observed zero heap operations, 1,322,118 graph frames, 14 valid clock pairs and zero drops. Service p99 / max changed from 139 / 207 µs to 141 / 348 µs in this short comparison. The offline allocator test includes changing masters across 4,096 iterations. Numeric DSP tests cover output isolation, mute ramps with simultaneous send edits, saved level restoration, pre-fader sends, overload attenuation before clipping and rejection of invalid edits.

### Live stereo bus sends

Select the receiving bus above the meter. In **Bus send**, select the source with the arrows, check the direction and press **Connect**. Press **Disconnect** to fade that send out. The strip and matrix views and other windows attached to that PID share the same directed edges. In a session started with two auxiliaries, connect Main to Aux 2, inspect it, then remove the send with these commands.

```powershell
& $engine bus-send $engineId 0 2 on
& $engine bus-send $engineId 0 2 show
& $engine bus-send $engineId 0 2 off
```

A destination sums its direct sends with incoming stereo buses. Each internal connection takes the source after its level and mute at unity, before output clipping. Input solo gates the direct sends on that destination. The destination master controls the whole sum. A direct route plus an indirect copy can raise the peak. Check levels before enabling monitoring. Internal sends create no Windows devices.

The [controller](../src/patch.rs) checks the entire candidate graph using the [same dependency order](../src/graph.rs) as the offline compiler. It rejects unknown buses, self-sends and indirect cycles without changing the revision or audible path. An edit that matches the accepted state is idempotent. One connection fades at a time. Wait for the 5 ms fade and the next service boundary before a different topology edit. During removal, the old source runs before the destination through the last fade frame. This prevents transient loops on reversal. Strip edits continue during the fade.

The controller prepares one stereo block per distinct source with downstream buses, shared across all its sends. The service swaps plans at a validated revision and advances the fade across partial blocks. For each quantum the [mixer](../src/mix.rs) reads each port once, processes buses in dependency order, keeps the unclamped signal for downstream buses and clips selected output samples. Downstream buses receive the same block. A later controller edit reclaims the old allocation. Reopening a stream group restores accepted connections before starting it.

### Live routing checks

Run `cargo test --locked --release --lib feed_wire`, `cargo test --locked --release --lib stereo_chain` and `cargo test --locked --release --lib reverse_order_chain`. The [signal and control tests](../src/control.rs) check rejection, idempotence, a pending edit across recovery, saved gain, unequal packets, a reversed three-bus chain, summed destination levels and silence after removal. A second offline case builds a chain from bus 127 down to 1 with one stereo input, then switches its final edge to Main 1,000 times. All 240,000 transition frames met the adjacent-sample limit of 0.5/240 plus rounding tolerance. The queues drained with no missing, discarded or clipped frames.

Local Windows 11 x64 release observations with two explicitly selected silent virtual stereo loopbacks. No monitoring, recording or system changes.

- [Two-window session](../tools/mixer-session.ps1) with `-Loopback $ids -Run live-routing -AnalysisRate 44100 -SyncClocks`. Two 48 kHz sources, three stereo buses and two Slint clients. The Aux 2 client reported 11 connected observations at revision 23 and 18 disconnected at revision 24. The controller rejected Aux 2 → Main while Main → Aux 2 was active. The original link and revision 23 survived rejection. After removing the edge both clients observed revision 24. The engine produced 266,805 frames over 6.088 s. Processing p99 / maximum were 165 / 220 µs at a 10 ms period. Zero reported gaps, losses or service overruns.
- [Allocator and IPC test](../tests/rt_memory.rs) at 48 kHz with three buses. Set `RUSTMIXER_TEST_LOOPBACK_A` and `RUSTMIXER_TEST_LOOPBACK_B` to the two explicit virtual render IDs. Run `cargo test --locked --release --all-features --test rt_memory local_live_bus_patches -- --ignored --exact --nocapture`. The test alternated Main → Aux 2 on and off 1,000 times through the local server. Each command had its own applied revision. Three attempts arrived during a fade and succeeded on retry. The service produced 1,359,360 frames over 28.36 s including 1,358,880 frames during edits. It recorded zero observed Rust heap operations, gaps, losses, timeouts and over-period events. Processing p99 / maximum were 47 / 121 µs at a 10 ms period.

The live workload was silent. Offline PCM establishes channel values and transition bounds. The hardware workload, full resource comparison, device hot insertion, multichannel layouts, node editing, UI gesture timing and concurrent hardware sinks remain open. One-hour stability and round-trip delay need dedicated measurements.

### Editing buses during playback

In Mixer or Matrix choose **+ Aux** to create a stereo bus. Its input sends start muted at unity. Select an auxiliary, choose **Remove** and confirm with **Confirm**. Disconnect every incoming and outgoing bus send first and wait for the fade to finish. Main and the selected playback bus stay pinned. A silence-only session rejects layout commands.

```powershell
& $engine bus-add $engineId
& $engine --bus $newBus mixer $engineId
& $engine bus-remove $engineId $newBus
```

Set `$engineId` to the running engine PID. Before the second command, set `$newBus` to the `bus` value from the first reply. IDs increase for the life of the service. Removing Aux 1 leaves Aux 2 at ID 2. The next insert receives a fresh ID. Stale reads and writes fail. A window on a removed bus returns to Main on its next successful refresh. A surviving view follows its original destination. [IPC details](api.md#stage-1-local-ipc)

The controller builds a new dependency order, remaps links and prepares muted rows and targets. At a service boundary the audio worker carries the current send and master ramps into the staged rows and swaps storage. Input queues, converters and clock histories stay in place. A later edit reclaims retired storage on the controller. When a fader command arrives after staging, a later pass reads its target from the new layout. Reopening the stream restores the latest layout and routes by ID.

#### Live layout checks

- The offline mixer test deletes a middle row with a queued stereo frame and a master ramp in progress. It checks the remaining samples, the feed from bus 0 to bus 3, a simultaneous fader edit, the monitor ID, a new muted row, stale commands and recovery. A second test rejects deletion during a send transition and while a link exists.
- On Windows 11 x64, two explicitly selected silent virtual stereo loopbacks ran in analysis at 48 kHz with a 10 ms service period. Set `RUSTMIXER_TEST_LOOPBACK_A` and `RUSTMIXER_TEST_LOOPBACK_B` to their render IDs. Run `cargo test --locked --release --all-features --test rt_memory local_live_bus_resize -- --exact --ignored --nocapture`. The server accepted 500 insertions and 500 removals in alternation, each with a separate applied revision. The graph advanced 1,354,560 frames during the edit window. The 28.28 s run produced 1,355,040 frames with zero observed heap operations on the service thread, zero lost frames, gaps, timeouts and overruns. Processing p99 was 50 µs and the maximum was 174 µs.
- Two release Slint clients opened on Aux 1 and Aux 3. The CLI changed Aux 3 to 620, deleted Aux 1, created Aux 4 and connected Main to Aux 3. The first client returned to Main and offered Aux 2 as a source. The other retained Aux 3 at 620 and observed the send at applied revision 5. Over 8.11 s the same analysis process produced 386,880 frames with zero xruns or discontinuities. This checks live client state. Pointer, keyboard, layout and accessibility checks remain open.

#### Layout cost

Use the headless release build and two loopbacks from the [bus send cost check](#bus-send-cost). The fixed run started with IDs 0, 1, 2. The sparse run started identically, then added 3, removed 1, added 4 and removed 3. Both ended with three buses, both inputs at 500 and unmuted on all three, with no inter-bus sends. Wait three seconds after setup and sample the engine PID for 17 seconds. CPU means use elapsed-time weighting. Service timing includes setup.

| Layout | Samples / s | Mean CPU % | Max CPU % | Peak WS MiB | Peak Private WS MiB | Peak Private Bytes MiB | Service p99 / max µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| [Fixed](results/stage3-live-bus-fixed.csv) | 9 / 17.45 | 0.02986 | 0.09489 | 12.60938 | 1.71484 | 2.30859 | 48 / 102 |
| [Sparse](results/stage3-live-bus-sparse.csv) | 13 / 17.45 | 0.05224 | 0.19349 | 12.60547 | 1.70703 | 2.30859 | 47 / 83 |

Against the previous [three-bus build B](results/stage3-bus-send-b.csv), the fixed run used 8,192 more bytes of peak WS. The sparse run used 4,096 more bytes than B. Both traces recorded zero sampled process I/O and zero losses or period overruns. The fixed run's first counter took 6.70 s. These short, single measurements cover the engine alone. Idle UI cost, system and driver attribution, 128-frame latency, simultaneous physical outputs, scaling and endurance still need separate evidence under the [performance protocol](performance.md).

### Bus send cost

A short headless check on Windows 11 x64 used the same two silent 48 kHz virtual stereo loopbacks and three active stereo sums. Build both revisions with `cargo build --release --locked --no-default-features --bin rustmixer-engine`. Use `--analyze --aux --aux` and `--loopback` twice at gain 500. Unmute both inputs on both auxiliary buses. A used the previous revision `d561f46`. B used this change with the same graph. C used the same build as B with Main feeding Aux 2. Each ran once in A/B/C order. Wait three seconds after applying controls. Use [measure.ps1](../tools/measure.ps1) with the engine PID and `-Seconds 17`, then stop that test engine. Sampling covered the engine alone. Service counters span its full lifetime, including setup of the sends.

| Trace | Samples / s | Mean CPU % | Max CPU % | Peak WS MiB | Peak Private WS MiB | Peak Private Bytes MiB | Service p99 / max µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| [A](results/stage3-bus-send-a.csv) | 9 / 18.07 | 0.05047 | 0.19552 | 13.22656 | 1.74609 | 2.34766 | 73 / 140 |
| [B](results/stage3-bus-send-b.csv) | 13 / 17.42 | 0.03738 | 0.09692 | 12.60156 | 1.71094 | 2.31641 | 54 / 120 |
| [C](results/stage3-bus-send-c.csv) | 13 / 17.45 | 0.06715 | 0.29035 | 12.61719 | 1.72656 | 2.32812 | 63 / 143 |

From B to C the peak WS and Private WS each grew by 16,384 bytes. Mean process CPU increased by 0.02977 percentage points. The service reported zero losses and overruns. All three traces had zero measured process I/O in the sample windows. A had a delayed first counter reading. The [resource report](../tools/resource_report.py) flags insufficient duration and sample count in each run. This comparison leaves the complete process group, attributable service and driver costs, GPU, latency and endurance open. Use the [full procedure](performance.md) for acceptance.

### Three-bus resource check

A [short local trace](results/stage3-stereo-buses.csv) used the release engine, two explicitly selected silent 48 kHz loopbacks at 500 each, `--analyze --aux --aux` and one visible Slint client attached to Aux 2 with IPC timing enabled. Unmute both inputs on both auxiliaries before measuring. After about four seconds, use [measure.ps1](../tools/measure.ps1) with the two process IDs for 60 seconds. Process names and aggregate counters are the only identifiers in the report. The [report tool](../tools/resource_report.py) computes duration-weighted means.

| Window workload | Seconds | Samples | CPU % | WS MiB | Private WS MiB | Private Bytes MiB |
|---|---:|---:|---:|---:|---:|---:|
| [Earlier stereo strips](results/stage1-mixer-strips.csv) | 61.17 | 41 | 0.17245 | 35.28383 | 6.64648 | 7.95321 |
| Three active buses | 61.33 | 41 | 0.18471 | 35.46613 | 6.71006 | 8.02675 |

The difference was +0.01226 percentage points CPU, +0.18230 MiB WS, +0.06358 MiB Private WS and +0.07354 MiB of private commit. The graph and build both changed. This is an observation for development. Acceptance requires the same graph on both builds. Combined peak WS was 35.49219 MiB, within the current target for this subset. Peak Private WS was 6.73438 MiB. Peak Private Bytes was 8.07031 MiB. The client alone used 22.89 MiB mean WS. Renderer mappings and retained UI resources still need attribution.

The Aux 2 trace included 994 reports at applied revision 4. The engine processed 3,869,760 frames over 80.669 s with zero reported gaps, dropped frames or overruns. At a 10 ms period p99 was 52 µs and maximum 174 µs. Trace writes and named pipe traffic contribute to process I/O. ETW disk activity, GPU load, service and driver overhead, active audio, the full warmup and three 300 s repeats remain open.

### Slint access checks

Build on the desktop host with `cargo build --locked --release --all-features --bin slint-lab --bin rustmixer-engine`. In PowerShell 7, let `$ids` contain two distinct, explicitly selected virtual render IDs. The [local interaction test](../tools/mixer-access.ps1) opens both loopbacks in analysis mode at 48 kHz. It targets the new window by handle and PID. Leave the window visible and its controls idle until the test exits.

```powershell
./tools/mixer-access.ps1 -Loopback $ids -Run layout-access-01
```

On one Windows 11 x64 desktop the original process exposed zero descendant buttons to Windows UI Automation. With the Slint accessibility feature enabled a connected three-bus window exposed 18. The test uses the provider's button names, enabled flags and bounding rectangles. It delivers pointer events to the button centers in client coordinates, sets focus before sending Space, invokes Cancel and uses the toggle pattern to return to Mixer. The desktop cursor stays in place.

- In Mixer the pointer added Aux 3. The test verified two muted sends, armed removal with Space and invoked Cancel. A concurrent Main → Aux 3 CLI send disabled the armed action. After disconnect, the UI required a fresh confirmation. Selection moved through Aux 2 back to Aux 3. The pointer armed removal and Space confirmed it.
- In Matrix, Space added Aux 4. The test went back to Aux 2, skipped retired ID 3 and selected Aux 4. It exercised pointer cancellation and confirmed by pointer after arming with Space. It checked both view headings and six accepted and applied revisions.
- The initial six-revision run produced 335,520 frames over 7.024 s with seven Main snapshots at revision 6. Service cost p99 / max was 35 / 81 µs at 10 ms. Xruns, discontinuities, gaps, timeouts, missed frames, drops and over-period events were zero.
- The [two-window regression](../tools/mixer-session.ps1) using the same pair with `-AnalysisRate 44100 -SyncClocks` applied revision 24 in 6.111 s with 18 Main and 18 Aux 2 updates and zero xruns or discontinuities. A separate 48 kHz run accepted and applied revision 24 with 290,400 frames in 6.091 s, 51 µs p99 and 158 µs maximum service time. The over-period count was zero.

### Accessible routing controls

The English client exposes the destination in each output name and the input and destination on each strip. A matrix route includes its source and destination channels in words. Its tap also identifies the current fader position. The visible labels stay compact.

The extended UI Automation test used two silent stereo loopbacks at 48 kHz. With the mixer connected, a CLI client set Aux 1 to 62%. The pointer selected Aux 1. The CLI changed Main to 75% and Aux 1 to 51%. Muting the Aux 1 output through its named control retained 51%. Space selected Main and the UI and IPC both showed 75%. The test checked distinct strip names, a disabled tap on a disconnected route, all four tap directions across two inputs and both cross-channel sends. It decoded the applied matrix words independently.

The engine processed 478,560 frames with four Main snapshots at applied revision 16. Service p99 / maximum was 47 / 120 µs at a 10 ms period. Zero reported xruns, discontinuities, gaps, timeouts, missed frames, drops or over-period events. This short analysis run covers interleaved controller changes. Simultaneous gestures, physical controls and assistive reader behavior need separate tests.

Controller tests also check removal of a monitored row after a middle ID disappears, both ends of a link and attempts during a pending graph or disconnect ramp. Live playback protection needs an authorized isolated route. Manual keyboard traversal, physical input, touch, Narrator and multiple DPI configurations remain open. The input here is directed window-event injection and UI Automation under silent load.

#### Accessibility cost

Run the [process sampler](../tools/measure.ps1) on both engine and client PIDs with `-ProcessIds $idsToMeasure -Seconds 17 -Case $case`. Build only the baseline Slint client from `999757a` with `--features slint-ui --release --locked`. Use the same engine, two silent 48 kHz stereo virtual loopbacks with gain 500 on each input, three internal buses and a visible release client on Main with `--trace-ipc`. The two auxiliaries stay muted. Sample after the window has been open for about five seconds. Use [resource_report.py](../tools/resource_report.py) to weight CPU by elapsed time. WS, private WS and private bytes below are the maximum concurrent sums of those two processes in MiB.

| Run | Samples / seconds | CPU mean / max (%) | WS | Private WS | Private bytes | Service p99 / max µs |
|---|---:|---:|---:|---:|---:|---:|
| [Previous client](results/stage4-access-base.csv) | 9 / 18.05 | 0.18768 / 0.48796 | 36.4453 | 6.7891 | 8.1250 | 31 / 130 |
| [Updated client](results/stage4-access-built.csv) | 13 / 17.43 | 0.15692 / 0.38774 | 37.2148 | 7.0313 | 8.4492 | 33 / 133 |
| [Updated after UIA query](results/stage4-access-provider.csv) | 13 / 17.44 | 0.14184 / 0.57949 | 38.7969 | 7.4727 | 8.9648 | 41 / 105 |

The provider run requested the button tree after the window opened. The UI executable grew from 14,660,608 to 15,418,368 bytes. Summed WS rose by 806,912 bytes with the updated client and a further 1,658,880 bytes after the query. In the last run the UI alone peaked at 26.18 MiB WS. Total WS reached 40,681,472 bytes with 7,835,648 bytes Private WS and 9,400,320 bytes Private Bytes at peak. Both resident values are within the [current targets](performance.md) for the sampled components. Investigate resident code, font caches and accessible node lifetime separately on the same graph. Preserve accessible controls while reducing memory.

Each mode ran once in table order. The first baseline counter took 7.28 s. The short traces cannot resolve changes in CPU or establish [acceptance](performance.md). GPU, system attribution, reader overhead, physical audio, visible frame times, end-to-end input latency, repeated long samples and scaling remain open. All three engines reported zero xruns, discontinuities and over-period events.

### Slint client and continuity

Launch the engine in analysis mode and run `./target/release/slint-lab.exe --engine $engineId` in a second terminal in the same logon session. Port order matches launch order. Gain is linear in thousandths. Mute and Solo preserve the fader value. The window shows the selected bus peak, accepted and applied revisions and counters. Losing the process disables editing. Reconnect queries the PID again. Input levels are not persisted. Without --engine the client diagnoses endpoints with local thresholds.

A worker thread reads the data. The command queue holds eight entries and the reply channel holds one snapshot. Reject wrong lengths, unknown versions, NaN, invalid counts or array sizes. Only changed fields update the model. Poll every 80 ms. When a query or command reply enters the queue, the worker invokes a Slint callback via a weak handle. The UI reads the ready snapshot immediately. Only a poll reply clears the pending poll flag. Channel capacity bounds pending notifications. Minimized windows stop polling while RT continues. The renderer performs no pipe I/O.

The first local [10-launch test](../tools/client-soak.ps1) used one real software loopback at 48 kHz with no acoustic output. Nine windows closed normally. The last test client alone was forcibly terminated. Frame counts rose on all ten connections. 228 snapshots over 22.652 s. Tested an unknown version and a reader holding the connection for 700 ms without reading. Engine total 1,085,760 frames, xruns=0, discontinuities=0, zero timeouts, p99 26 µs and max 154 µs. This test had zero signal. Packet delivery and counters confirm processing continuity. Separate conditions are required to test another SID and acoustic continuity.

In the second run the engine analyzed two local streams at gain 0.5. A connected Slint window ran concurrently. Initial count 40,320 frames, last UI value 3,775,680, independent status after UI exit 3,783,360, final timer count 4,128,000. Over 86 s received 17,200 packets and 8,256,000 frames with peak 0.0024127944. Zero xruns, drops, discontinuities and clipping. Service p99 24 µs and max 159 µs.

[Combined resource measurement](results/stage1-slint-remote.csv), 60 s, 40 samples, Windows 11 x64, same workload class. Observed I/O includes the local pipe and instrumentation. It cannot isolate disk activity.

| Component | CPU mean / p95 / max, % | WS | Private WS | Private Bytes |
|---|---:|---:|---:|---:|
| RustMixer Engine | 0.03 / 0.19 / 0.19 | 12.62 | 1.77 | 2.36 |
| Slint client | 0.16 / 0.29 / 0.48 | 21.87 | 4.01 | 4.75 |
| All RustMixer processes | 0.19 / 0.39 / 0.67 | 34.49 | 5.78 | 7.12 |

Memory in MiB. These means describe the observed processes. Shared pages may count more than once. Check peak totals under the [acceptance protocol](performance.md). Full system usage including the audio service and our driver remains open.

### Slint response time

The local [restart test](../tools/client-soak.ps1) uses `--trace-ipc` to time the IPC worker's request through the window model update. Ten launches yielded 239 snapshots. Median 12.844 ms, p95 25.426 ms, p99 27.870 ms and maximum 36.062 ms. The engine continued after a forced exit of the final test window. In 22.687 s it handled 1,088,160 frames at 48 kHz, peak 0 and zero xruns and gaps. Service p99 was 23 µs, max 155 µs. Another test engine ran under its own PID. Measurement starts after handing off to the worker and ends before Present. Physical input-to-display response needs a separate trace.

The release build with translation markers completed three additional client launches over one software loopback at 48 kHz. Two clients exited normally. The test harness terminated the third. The engine processed 379,200 frames in 7.933 s with zero xruns, discontinuities, timeouts or service overruns. Across 71 model updates the IPC median was 15.231 ms, p95 26.559 ms and p99 27.177 ms. Peak was zero. This checks client lifecycle and counter progress under silence. A nonzero source and physical latency measurements remain open.

Packet processing time cannot establish physical latency without physical loopback. The load figures describe one engine scenario. Measure total CPU, Private WS and all other costs together for engine, UI, helpers and attributable driver overhead under the [common protocol](performance.md). Virtual endpoints tested compatibility with the system audio service locally. RustMixer enumerates endpoints through the Windows API independently of the manufacturer.
