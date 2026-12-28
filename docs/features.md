# RustMixer feature matrix

These features support recording, communication, gaming, live streaming and studio work. Users build a graph of physical and virtual inputs, buses and outputs. P0–P3 sets development order. Check implementation against the [plan](plan.md).

| Feature | Use case | Decision | Priority | Complexity | Improvement or rationale |
|---|---|---|---|---|---|
| Physical inputs and outputs | Monitor on different devices | Yes | P0 | High | Independent clocks and recovery by ID |
| RustMixer virtual ports and cables | Microphone and playback for any app | Yes | P1 | Critical | Requested ports only, signing gate |
| Routing matrix | Separate OBS, chat and monitor mixes | Yes | P0 | High | Per-edge levels and a common graph for three editors |
| Reference device selection | Synchronization | Revise | P0 | High | Explicit master, drift estimate and fallback source |
| Gain, mute, solo, pan, mono, phase | Signal control | Yes | P0 | Medium | Ramps and pre/post peak and RMS |
| EQ, gate, compressor, limiter | Voice and music | Yes | P1 | High | Reordering and zero-work bypass |
| Tone and intelligibility | Quick tone changes | Yes | P2 | Medium | Presets with precise parameter controls |
| FX send/return, delay, reverb | Shared effects | Yes | P2 | High | Return buses with cycle detection |
| Insert, ASIO patch, multichannel | DAWs and outboard processing | Subject to tests | P2 | High | Measure shared/exclusive, then ASIO |
| KS, MME | Legacy devices | Defer | P3 | High | Require reproducible failure of the main path |
| App mixer | Independent game and chat control | Yes | P1 | High | Sessions, rules and process loopback |
| Macros, local API | PTT, scenes, external commands | Yes | P1 | Medium | Declarative local schema, CLI and MIDI |
| MIDI, Stream Deck, WebSocket | Controllers | Investigate | P2 | Medium | Opt-in adapters and local access |
| Network audio | Audio over LAN | Yes | P2 | High | Check the specification, jitter and loss |
| Text commands over LAN | Remote control | Exclude from the first release | P3 | High | Local automation requires no network access |
| Recorder and player | Recording and playback | Yes | P2 | Medium | Multitrack WAV/FLAC and soundboard |
| Saved settings | Fast scenario switching | Yes | P1 | Medium | Independent profile and layout versions |
| XML scene import | Migrate older scenes | Investigate | P3 | Medium | Preview recognized fields only |
| Fixed grid | Control layout | Exclude | P3 | Low | Conflicts with compact and multi-monitor layouts |
| Tray and engine restart | Background use | Yes | P1 | Medium | Independent UI restart and xrun diagnostics |
| VST3, de-esser, noise suppression | DSP extensions | Yes | P2 | High | Plugin isolation and latency budgets |
| FLAC, WAV, multitrack recorder | Editing and archiving | Yes | P2 | Medium | Bounded disk queues |
| Stereo width, filters, expander, delay | Signal adjustment and alignment | Yes | P1 | High | Latency reporting and automatic bypass |
