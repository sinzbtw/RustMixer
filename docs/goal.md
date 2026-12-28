# RustMixer project goal

Build an independent, free audio platform for everyday use on Windows 11 and compatible Windows 10 systems. Owner decisions, the [architecture](architecture.md), [feature matrix](features.md) and [project rules](../AGENTS.md) define the full scope. Every item in the [plan](plan.md) and [backlog](backlog.md) contributes to acceptance of the complete product. The goal is active.

## Required capabilities

- Dynamic hardware and virtual devices, strips, groups, buses, cables and multichannel routes without artificial limits. A signed RustMixer driver and Windows endpoint lifecycle management without duplicates or mandatory third-party products.
- An independent Rust engine, processing across multiple clock domains, synchronization and fault recovery. A shared model for the routing matrix, classic mixer and visual node editor.
- Rust + Slint with keyboard access, themes, scaling, module movement between monitors, profiles, a workspace editor, background operation and live UI changes without stopping audio.
- The full DSP suite, isolated VST3 processing, application sessions, profiles and rules, macros, MIDI, shortcuts and a local API. Recording, soundboard, LAN audio, logging and diagnostics.
- Reproducible local checks for individual components and the whole system, [RustMixer performance criteria](performance.md) at every stage and continuous runs of 1, 24 and 72 hours. Installation, updates, removal, standard secure signing, license checks and delivery tests. Public release requires approval.
- Standard free CI, open source, compatible free distribution, independence from third-party mixers, no telemetry, paid features or mandatory network connection.

Measure all components and system overhead. The baseline graph must keep CPU at or below 1% in the background and 3.3% with the window open, WS and Private WS each at or below 16 MB, and GPU at or below 0.1% and 1% respectively, with zero losses. At 128 frames and 48 kHz, p99 RTT must be ≤10 ms. For every format, added latency over the direct loop must be ≤1 period, p99 processing ≤50% of the period and maximum <100%. Test scaling through 128 strips and beyond. Compare RustMixer revisions on an unchanged graph. Keep external comparative research in private archives.

Acceptance requires working code, hardware measurements and evidence in the linked GitHub Issues. Record any significant external constraint in the [risk register](open.md) with steps to verify it, then continue independent work. Each intermediate milestone establishes readiness only for that part.
