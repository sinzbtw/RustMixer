# RustMixer architecture

[Rust + Slint](adr/0001-slint.md) is approved. [Stage 1](engine.md) is underway. Our driver has a separate delivery path with [release conditions](signing.md).

## State ownership

```mermaid
flowchart LR
    UI[Desktop UI + Workspace] -->|local IPC| API[Control API]
    CLI[CLI] --> API
    Macro[Macro Engine] --> API
    API --> Profiles[Profile Manager]
    API --> R[Routing Engine]
    Devices[Device Manager] --> R
    R -->|compiled plan| Audio[Audio Engine + DSP]
    Audio -->|level snapshot| API
    Devices <-->|WASAPI| OS[System endpoints]
    Driver[Opt-in RustMixer driver] -.-> OS
    Audio <-->|SPSC| Files[Recording + Soundboard]
    Audio <-->|SPSC| LAN[Network Audio]
```

1. One background process per interactive user session owns the audio engine, routing, DSP and device manager. The control API and macros run outside the audio threads. Installation and driver operations have distinct lifecycles and privileges. Without active sources, threads wait for events.
2. The desktop UI is a separate client. On restart it receives the profile revision, graph snapshot and change subscription. It draws visible meters and drops stale frames. Closing the last window releases the renderer. A minimal tray handler remains. Macros, mixing and recording run independently of windows.
3. Profile Manager owns channel UUIDs, formats, levels, DSP, session rules, cables, routes and macros. Workspace Manager owns coordinates, monitors, tabs, themes, dimensions, visibility and undo/redo. Both formats require versioning, size and reference checks, migration on a copy, a temporary file on the same volume, atomic replacement and a last known good copy. A damaged layout must preserve audio. Importing a profile cannot implicitly install devices or run actions.
4. Recorder and Soundboard use bounded queues between RT and disk workers. Report the exact interval lost on overflow. Network Audio opens sockets only on explicit start. Each chain's plugins run in an isolated restricted process with a deadline, shared buffers and crash bypass. LAN transport needs an explicit trust and security decision.

## Graph and clocks

Strips and buses own ports with explicit channel maps. Store gain, pre/post taps, smoothing and latency compensation per edge. The node editor, matrix and buttons update one model. Grouping and hiding leave the graph intact. Explicit layout transforms handle mono, stereo and surround, including the LFE policy. Validate formats, cycles and available memory before publishing a plan. Keep the previous version running on error.

The control thread prepares only subgraphs reachable from active sinks, execution order, scratch sizes and longest-path delay. At a block boundary, RT takes one prepared descriptor from a bounded SPSC queue and returns the old one for reclamation outside RT. Defer switching if the return queue is full. Never drop the last Arc in a callback. Ramp continuous values and coalesce repeated changes to one parameter. Reserve a priority path for mandatory mute and PTT-release events. Export independent counters and a generation-stamped snapshot. Log and format errors outside RT.

Choose a master clock per active domain. Drive rendering from device events without a cross-device barrier. For other clocks, preallocate a ring, estimate the position slope against QPC, filter drift and smoothly steer ASRC from occupancy. Count gaps separately from drift. On underrun, substitute silence locally and increment a counter. On overrun count lost frames. When invalidated, isolate the affected port, recheck its format, reconnect by ID and fade in. Require ETW evidence before setting CPU affinity or raising MMCSS class.

The [Plan experiment](../src/graph.rs) handles mono f32, arbitrary bus numbering, topological order, validation and summation with an individual gain per send. Processing reuses allocated storage. Validation also checks disabled loops. The experiment allocates buffers for all declared nodes. The engine still needs pruning, plan lifetime management, switching and clock handling.

## Technology choices

Rust expresses block ownership, keeps COM on its owning thread and isolates unsafe code in adapters. Watch Drop and implicit allocations. In stage 1 extract a platform-neutral graph crate and build Win32 separately. Start with a small windows-rs COM layer and windows-sys for the GDI experiment. For the WDK consider C++ at the PortCls boundary with a versioned C ABI, plain data and no exceptions crossing it. Duplicating control and DSP in kernel mode makes recovery and verification costly.

| Technology | Decision and reason to revisit |
|---|---|
| [WASAPI](https://learn.microsoft.com/en-us/windows/win32/coreaudio/wasapi) Shared | Primary event-driven path. Read the format from GetMixFormat and periods from IAudioClient3. Check minimum usable period, silence and discontinuity on each device. |
| [Exclusive](https://learn.microsoft.com/en-us/windows/win32/coreaudio/exclusive-mode-streams) | Explicit opt-in. Measure blocking of other sessions, fallback under the agreed policy and format changes. |
| [WDM/WaveRT](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/introducing-the-wavert-port-driver) | The Windows driver model and port driver are a possible system component foundation. WASAPI already operates above them. |
| [Kernel Streaming](https://learn.microsoft.com/en-us/windows-hardware/drivers/stream/kernel-streaming) | Pin and format access adds recovery and compatibility costs. A dedicated path needs a measured advantage on target hardware. |
| [MME](https://learn.microsoft.com/en-us/windows/win32/multimedia/waveform-audio) | Test legacy cards through shared mode first. Add waveIn/out only for a verified gap. |
| [ASIO](https://www.steinberg.net/developers/) | Direct vendor-driver access helps DAWs. Check the actual SDK version and GPLv3 or separate agreement before integration. The GPL route requires a compatible host and source distribution. |
| [Sessions](https://learn.microsoft.com/en-us/windows/win32/coreaudio/audio-sessions) | ISimpleAudioVolume controls session volume. Reconcile enumeration and events on process restart. A universal public API to move arbitrary sessions forcibly remains unconfirmed. |
| [Process loopback](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/) | Probe API availability and OS version. The sample lists build 20348+. Test process trees, protected streams and duplicate playback during monitoring. |
| [VST3](https://github.com/steinbergmedia/vst3sdk/blob/master/LICENSE.txt) | Current SDK uses MIT. Check the pinned tag, trademarks and each dependency before delivery. Plugins have independent licenses. |
| VBAN | Check the free base specification, attribution, PCM formats and extension restrictions. Opt in on a trusted LAN only. |

## Standalone operation

RustMixer plans session control, app selection, ASIO and dynamic publication of its own ports. System ports require a signed project package.

See the [licensing report](licensing.md) for licensing and delivery terms. No external mixer or virtual cable is required.
