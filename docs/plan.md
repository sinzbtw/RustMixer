# Development order and acceptance criteria

The stages below organize the full scope. Start each component as soon as its actual inputs are available. The dependency column names integration needs. The exit criteria apply when accepting that stage. A missing certificate, rig or endurance report leaves the corresponding check open while independent implementation continues. Apply the [RustMixer criteria](performance.md) throughout.

Each of the [29 tasks](backlog.md) includes checks and labels. Numbering follows §24. Every stage needs a release-mode run, a record of changes, comparison with the previous result and documentation updates. Zero expenditure and local development apply throughout. Keep experiments labeled as such until the criteria pass.

| Stage | Current work and integration needs | Exit criteria |
|---|---|---|
| 0. Available research complete | Specification | [Report](stage0.md) consolidates the research and experiments. Hardware and external requirements are [tracked separately](open.md) |
| 1. Foundation | Stage 0 and owner authorization. In progress | Real microphone plus a second source to headphones, separate headless process, invalidation recovery, local IPC, one hour without skips and measured round trip |
| 2. System devices | In progress. Build our own driver alongside stage 1. [Signing](signing.md) gates delivery and dependent tests | A signed pair works in any application without third-party dependencies. Clean install, repeat install, upgrade, reboot, rollback and uninstall preserve other devices. Interim user-mode work leaves this task open |
| 3. Routing | In progress. Stereo buses and [nominal conversion](engine.md#nominal-rate-conversion) use live input IDs. [Clock following](rate-conversion.md#adaptive-clock-control) is opt-in. Verify independent hardware clocks. Use [cycle-checked stereo sends](engine.md#live-stereo-bus-sends). [Live bus insertion and removal](engine.md#live-layout-checks) work on internal stereo rows. Verify virtual ports and simultaneous hardware outputs | Common matrix and graph, multiple formats, independent rates and feedback protection. Click-free plan changes, one hour without queue drift and measured p99 |
| 4. Workspace | In progress. [Rust + Slint](adr/0001-slint.md) consumes the live IPC model. Integrate routing edits with 3 | Edit, save and restore layouts and handle abnormal exit. Check §15–18 mechanisms, UIA, all themes, multiple screens and tray while the independent mix runs |
| 5. Processing | Develop DSP independently. Integrate graph buffers and editors as ready | DSP reference tests, measured bypass, group delay and dynamics. Test third-party host crashes and hangs |
| 6. Automation | Use local commands first. Integrate the shared graph and virtual ports as available | PTT and profile with windows closed, session handling, ACLs and API fuzzing with resource limits |
| 7. Extensions | Develop modules independently. Integrate buses and features as ready | Verify separate tracks, import, lossy networks and a private report. Inactive modules release resources |
| 8. Stabilization | Starts with 1. Full acceptance after 1–7 including 2 | 72 h, §22 hardware and applications, [RustMixer performance acceptance](performance.md) on the full graph, reproducible delivery with signature and rollback checks. Public release requires authorization |

## Risk register

| Risk | Likelihood / impact | Detection and response |
|---|---|---|
| No zero-cost signing for our package | High / blocks 2 | Obtain provider confirmation instead of inferring eligibility from prices. Check programs and partners, keep the user-mode path and clearly identify missing system microphone support |
| Installation changes a Windows role | Medium / critical | Compare defaults before and after. Publish only on explicit request. Stop rollout on differences |
| USB and onboard clock drift | High / high | Compare [bounded correction](rate-conversion.md#adaptive-clock-control) on and off. Track queues, gaps, spectrum and latency for one hour per mode |
| UI delays RT | Medium / critical | Block the UI thread and terminate its process during capture. Use only snapshots and bounded IPC |
| Long tail at small buffers | High / high | Measure lateness, xruns and DPCs separately. Identify the driver or long callback |
| Plugin hangs or corrupts memory | High / critical | Separate process, deadline, bypass and stop repeating failed loads |
| Profile causes feedback | Medium / high | Validate cycles, mark loopback and physical returns, provide emergency mute |
| Configuration or audio disclosure | Medium / high | Session IPC, minimal reports, ACLs, no arbitrary commands, network off |
| Hidden windows and plugins retain growing memory | High / high | Measure the whole group, run 100 open cycles, stop invisible subscriptions and unload the UI |
| SDK or dependency terms change | Medium / high | Lockfile, SBOM, license and terms review before accepting upgrades, isolate optional hosts |
| Hidden regression | High / high | Repeat the saved RustMixer graph on the same PC. Record SHA and period. Include all processes and the driver |

## Next experiments

Carry 01.01–01.03 forward while implementing [the Windows driver](issues/02.02.md), [real-time routing](issues/03.01.md) and [the mixer](issues/04.01.md). Exercise routing with current hardware and internal buses. Verify the driver with local builds and offline checks. Require separate permission for lab installation and system changes. Track signing in [02.01](issues/02.01.md) alongside development.

Measure [aggregate memory](performance.md) at each stage and record target misses. Schedule the main memory optimization work after feature implementation and integration. Keep the full feature set, accessibility, UI quality, stability and architecture intact.

Finish one verifiable change at a time. Record evidence in its Issue and close only after checking every criterion. Keep unfinished acceptance items open. Start the 1/24/72 h tests on pinned builds as background work. Preserve partial observations. Repeat a failed run when there is a concrete change in implementation, instrumentation or bench conditions. After equivalent retries without new evidence, record the obstacle, last result and resumption trigger in the [register](open.md) and switch to an independent task. Keep the complete feature set and final performance limits.
