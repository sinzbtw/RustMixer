# Lab contracts and control API design

## Current entry points

- periods takes 1–300 seconds, default 10. It opens shared loopback on the default console render endpoint, reads packet size and flags and immediately releases the packet. It measures the time between wakes that deliver at least one packet. At least two such events are required. PCM is never read or copied. An inactive source can cause timeouts.

- devices lists active capture/render ports, peak meter availability and the shared format via IAudioClient3. Names can contain personal information. Output is local.
- win32-lab and slint-lab accept --seconds=N, --tray and --inspector. Timed runs report time to the first ready call, poll count, p95 intervals in µs, readings above −60 dB, peak WS and final PrivateUsage in bytes. Zero polls means no p95 sample.
- graph-cost benchmarks numerical arrays. Plan::compile takes input count, bus count, block length and directed sends. Indices start at zero with inputs first. Plan::process takes exactly inputs × frames f32 samples and returns a buses × frames slice valid until the next call. Invalid lengths fail before state changes.

## Stage 1 local IPC

The server opens a local RustMixer.v1.PID named pipe with a DACL for the current logon SID and PIPE_REJECT_REMOTE_CLIENTS. It requests the first instance. The client compares the PID with the pipe owner and opens without permitting impersonation. One request per connection. Exchanges have a bounded timeout. Never send PCM, configurations, credentials or personal information.

Each message contains 16 bytes. Four ASCII bytes RM01 precede three little-endian u32 words. Status uses 0/0/0, gain uses 1/port/permille in 0–1000 and stop uses 2/0/0. Reject unknown versions, incorrect lengths, invalid gains and indices. The local UTF-8 reply is limited to 4096 bytes. Setting levels is idempotent by value. The revision and applied counters differ until processing catches up. Snapshot fields are read individually. [Example](engine.md).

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
