# Lab contracts and control API design

## Current entry points

- periods takes 1–300 seconds, default 10. It opens shared loopback on the default console render endpoint, reads packet size and flags and immediately releases the packet. It measures the time between wakes that deliver at least one packet. At least two such events are required. PCM is never read or copied. An inactive source can cause timeouts.

- devices lists active capture/render ports, peak meter availability and the shared format via IAudioClient3. Names can contain personal information. Output is local.
- win32-lab and slint-lab accept --seconds=N, --tray and --inspector. Timed runs report time to the first ready call, poll count, p95 intervals in µs, readings above −60 dB, peak WS and final PrivateUsage in bytes. Zero polls means no p95 sample.
- graph-cost benchmarks numerical arrays. Plan::compile takes input count, bus count, block length and directed sends. Indices start at zero with inputs first. Plan::process takes exactly inputs × frames f32 samples and returns a buses × frames slice valid until the next call. Invalid lengths fail before state changes.

With `--analyze`, use `--analysis-rate HZ` once to choose the analysis rate from 8,000 through 192,000 Hz. The default follows the first input. Monitoring follows the selected render endpoint. Capture counters count native input frames. Output frame counts, gain ramps and filter delay use the bus rate. [Timing and limits](rate-conversion.md).

## Stage 1 local IPC

The server opens a local RustMixer.v1.PID named pipe with a DACL for the current logon SID and PIPE_REJECT_REMOTE_CLIENTS. It requests the first instance. The client compares the PID with the pipe owner and opens without permitting impersonation. One request per connection. Exchanges have a bounded timeout. Never send PCM, configurations, credentials or personal information.

Each message contains 16 bytes. Four ASCII bytes RM01 precede three little-endian u32 words. Status uses 0/0/0, gain uses 1/port/permille in 0–1000 and stop uses 2/0/0. Additional opcodes are listed below. Reject unknown versions, incorrect lengths, invalid gains and indices. The local UTF-8 reply is limited to 4096 bytes. Setting levels is idempotent by value. The revision and applied counters differ until processing catches up. Snapshot fields are read individually. [Example](engine.md).

## Stereo strip extensions

Requests keep the existing message length and little-endian word order. Legacy status reports the gain after mute and solo gating. The gain command updates the stored fader even while muted. Mixer clients request the extended reply. No control selects a new endpoint, enables output or starts recording.

| Kind | Port | Value |
|---|---|---|
| 3 | 0 | 0 requests a mixer snapshot |
| 4 | Input | Fader in 0–1000 |
| 5–7 | Input | Mute, solo, invert respectively. Each accepts 0 or 1 |
| 8–11 | Input | LL, RL, LR, RR sends in output-row order. Each accepts 0 or 1 |
| 12 | Input | Balance plus 1000, from 0 through 2000 inclusive |
| 13–16 | Input | LL, RL, LR, RR taps. Each accepts 0 for post-fader or 1 for pre-fader |

The extended reply reports saved gains and appends `strips=[word:peak, ...]` in input order. Both fields are hexadecimal u32. The strip word encodes gain in bits 0–9, mute/solo/invert in 10–12, route bits XOR 9 in 13–16 and signed two's-complement balance in 17–27. Bits 28–31 select pre-fader taps for LL, RL, LR and RR respectively. A zero mask preserves post-fader behavior. Clients that enforce the former reserved-bit check need an update before reading pre-fader snapshots. The peak uses finite nonnegative f32 bits. Reject out-of-range fields, inconsistent counts or mismatched gain values. [CLI and behavior](engine.md#live-input-strips).

Ports are zero-based within the running engine. Use `mixer PID` to read all strip flags. The extended replies preserve the fader while muted or excluded by solo. Controls carry absolute values. Changing one route preserves the other sends. Use `tap PID PORT ll|rl|lr|rr pre|post` to select a tap independently of the route state. Status and gain keep their existing wire shape. Revisions acknowledge targets, and the DSP smooths the change separately. Peak samples are instantaneous and independent of control revisions. The IPC payload contains no device names or PCM.

## Destination selection

Bus zero is Main. At launch each `--aux` adds a muted stereo destination. IDs are zero-based and stable for that engine instance. The CLI accepts `--bus N` before a mixer query or strip command. Status, stop and startup reject that prefix. Bus selection belongs to the request. Two clients can work on different rows without changing each other's destination.

- Kind 17 takes the bus ID in word two and zero in word three.
- Kinds 19 and 20 edit the output after summation. Word two is the destination ID. Word three is the absolute level in 0–1000 for kind 19 or mute in 0–1 for kind 20. Reject other payloads, missing destinations and edits on a silence-only worker. Return the selected extended row. [Master controls](engine.md#bus-output-controls).
- Kinds 21, 22 and 23 read, connect and disconnect one stereo bus send. Word two selects the destination and word three selects the source. The CLI takes the source first in `bus-send PID SOURCE DEST on|off|show`. A successful reply prefixes the extended destination row with `feed=SOURCE:1 ` for a connected send or `feed=SOURCE:0 ` otherwise. Check the echoed source and destination. Reading one connection keeps the reply size independent of bus count.
- The flag describes the accepted target. The applied revision reports adoption at a service boundary. A disconnected send can still be fading down. Reject a conflicting topology edit during a fade with `routing transition`. Return `routing cycle` on feedback. Both errors preserve the revision and active paths. See [live stereo bus sends](engine.md#live-stereo-bus-sends).
- In an extended reply, optional decimal `master=WORD` immediately precedes the strip list. Bits 0–9 store the level in 0–1000. Bit 10 stores mute. All higher bits are reserved and must be zero. Absence means unmuted at 1000. The legacy status vector keeps its original per-send semantics. Read `mixer PID` for output state.
- For edits, add 0x100 to a kind from 4 through 16. Word two selects the bus. In word three, bits 16–31 encode the input index and 0–15 carry the original value. Reject an unknown bus, port, field or value before incrementing the shared revision.
- Kind 24 creates a muted internal bus with both payload words zero. Kind 25 removes the ID in word two and requires zero in word three. The CLI exposes `bus-add PID` and `bus-remove PID ID`. The add reply selects the new bus. Removal returns Main. Reject Main, the configured playback bus, unknown IDs, buses with incoming or outgoing links and sessions with no inputs. Retry `routing transition` after the previous topology change settles. Re-read the mixer after a timeout because an add may have succeeded.
- Kind 26 reads the accepted bus graph. Supply the mixer revision and a zero-based record offset. A page starts with `graph=REV:OFFSET:BUSES:SENDS`. Space-separated records list ascending stable decimal IDs starting at Main (0), followed by directed `SOURCE>DESTINATION` sends. Each page carries the next min(183, remaining) records, within 4,096 bytes. Advance the offset by the records received. The offset must be smaller than the total. A revision mismatch returns `routing transition`. Discard the partial graph and retry from a fresh mixer snapshot. The reply describes accepted sends through a fade. Consult the applied revision for audio adoption. Reads never edit the graph.
- Each extended reply describes one stereo destination. When several exist, `bus=N buses=COUNT` follows the closing gain bracket before the strips. Missing fields mean Main only. The count describes active buses. IDs remain stable and can exceed the count after deletion. The output peak follows that destination. Input peaks and transport counters belong to the group. The accepted and applied sequence numbers span every destination.
- For sparse IDs, ` nav=PREV:NEXT:BACK:AHEAD:FIRST` follows the count before any master field. PREV and NEXT are adjacent destination IDs. BACK and AHEAD are neighbors of the queried source, skipping the destination. FIRST is the lowest source ID other than the destination and serves as the cursor on a row query. A missing neighbor is −1. With dense IDs, compute the same neighbors from the count. This keeps each reply independent of graph size. Discard stale replies after a row switch. See [live layout checks](engine.md#live-layout-checks).
- An extended auxiliary row may include `hold=monitor` or `hold=send` immediately before the optional master field, after any navigation field. The former protects the playback destination. The latter covers either end of any inter-bus connection, even on a muted row. The [client](engine.md#slint-access-checks) cancels any pending confirmation and exposes the reason to UI Automation. During disconnect the accepted link can disappear before the audio ramp ends. The engine checks the active graph again on removal. Retry a transition only after it settles.
- At unity with the output unmuted, a single-bus process preserves the existing reply format. The status command still reports Main. The mixer query includes any non-default master. A control reply acknowledges a stored value. The applied revision advances at an audio service boundary and its ramp can still be running.

## Input timing

Request 18 uses the original header and three words `18 / port / 0`. Run `rustmixer-engine clock PID PORT` with a zero-based input index. An invalid port or nonzero third word fails. Reads leave mixer revisions and audio state unchanged. A busy writer can cause a `clock busy` reply. Retry on the next poll.

| Fields | Meaning |
|---|---|
| input, rate, mix | Port, native Hz and graph Hz. Zero rates mean unavailable |
| frames, ticks_100ns, ppm | Latest completed interval in source frames, paired counter ticks and signed parts per million relative to nominal. Pending estimates return zero deltas and `ppm=pending` |
| windows, rejected, resets | Completed estimates, unusable time pairs and clock rebases in this stream group |
| sync | `fixed`, `master`, `waiting`, `tracking`, `limited`, `hold`. A follower at its correction limit reports `limited` |
| relative_ppb, trim_ppb, pairs | Latest relative rate error and applied correction in parts per billion, then number of valid paired intervals |
| src_frames, src_ticks | Native source frames and elapsed QPC ticks in the latest paired interval |
| master_delta, master_hz, master_ticks | Reference position change, units per second and elapsed QPC ticks |
| start_skew, end_skew | Source time minus reference time at each edge. All QPC and skew fields use 100 ns units |
| queued, high, capacity | Residual queue after service, pre-render high water and bounded capacity, all in graph frames |

The control server reads one bounded snapshot per lane. Separate requests sample independent intervals. Compare the [clock evidence](rate-conversion.md#input-clock-observations) with the engine's loss counters.

## Full IPC design

Use a local named pipe per session with an explicit owner SID DACL and reject remote clients. Verify caller and server identity before exchanging data. Use a little-endian header with version, type, length and request ID. Check the provisional 64 KiB frame cap before allocation. Page larger snapshots with one shared revision. Reject incompatible major versions during the handshake. Bound queue depth and command rate per client. Keep parsing outside RT.

| Operation | Input | Conditions and response |
|---|---|---|
| Hello | major, minor, capabilities | Capability intersection and engine epoch |
| Snapshot | epoch, cursor | Node, port and connection IDs plus the next page |
| Apply | epoch, revision, request ID, change array | Validate the entire transaction. Return Accepted with a plan number, Applied only after switching. On conflict return the current revision |
| Subscribe | Selected IDs, maximum frequency | Latest snapshot and sequence number. Slow readers skip older values |
| Diagnostics | Interval and permitted metrics | Counters without PCM, device names, paths, PIDs, network addresses or profile names |

Failure codes include InvalidLength, InvalidField, UnknownPort, Feedback, Busy, StaleRevision and Forbidden. Reusing a request ID with the same body in a session returns the cached result. Reject different payloads with the same ID. Reconcile a snapshot first after restart or replay-window expiry. Driver IPC is separate and accepts no arbitrary paths, commands or memory addresses. Network access, user scripts and WebSocket require a separate protocol design. Stage 1 implements the limited RM01 contract. Transactions, replay protection and subscriptions require a separate version.
