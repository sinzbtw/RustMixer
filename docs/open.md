# Outstanding checks and external conditions

The [plan](plan.md) tracks parallel engine, driver, routing and mixer work. Full acceptance includes all outstanding requirements here. Record the evidence from an unsuccessful attempt and identify what needs to change before retrying. Continue other tasks in the meantime.

| Work | Current constraint | Resume when |
|---|---|---|
| [01.03 Endurance](issues/01.03.md) | The third attempt stopped with 31 polls in 931.38 s, 44,703,360 frames, zero reported xruns and gaps, and an empty final report. Both process handles were gone. An interrupted run cannot establish continuity | First demonstrate that the pinned worker and sampler survive a detached controller and preserve their exit status. Investigate the cause before another full run. Continue engine, routing, Slint and driver work in parallel |
| [02.01 Distribution](issues/02.01.md) | Signing and authorized installation require external evidence. Local code, builds, offline transport tests, UI and routing proceed | A verified free signing route or an authorized isolated test environment becomes available for the relevant check |

| Task | Blocker | Required evidence |
|---|---|---|
| [00.01 RustMixer budgets](issues/00.01.md) | Short engine and window runs available. Physical RTT requires an isolated rig | [Baseline graph](performance.md), 3 × 300 s per mode, system overhead, 100 lab impulses, 1/24/72 h and channel scaling |
| [00.03 Signing](issues/00.03.md) | No verified free publisher with HDC and test lab | Verifiable right to distribute and recertify our own package at zero cost, external collaboration permissions, signing and rig. Gates driver distribution and system port acceptance |
| [00.04 PnP](issues/00.04.md) | Re-enumeration tested. Installation transactions need permission and two clean OS images | Windows 10/11 before and after install, upgrade, rollback, reinstall, removal and restart. Default roles, owners and unrelated instances |
| [00.05 Clocks](issues/00.05.md) | Both physical outputs busy. The virtual path cannot demonstrate independence | One hour on two free physical clocks with and without queue-fill control, ppm, artifacts and drop statistics |
| [00.06 Shared](issues/00.06.md) | The 48 kHz input is near the floor. One format available. USB and onboard outputs busy | Authorized 44.1/48/96 rig, active source, removal and return, physical render, sleep, restart, ETW and hour-long measurements |
| [01.02 Physical mix](issues/01.02.md) | Separate measurements without audible monitoring are permitted | Rig with isolated output and agreed wiring. Verify amplitude, two sources, end-to-end latency and stability |
| [03.01 Bus topology](issues/03.01.md) | [Internal bus changes](engine.md#live-layout-checks) preserve unmodified IDs. Main, the playback bus and linked rows require protection. Two short [resource traces](engine.md#layout-cost) cover the headless process | Measure multiple independent playback destinations, long transitions with active sources, screen cost and multichannel layouts |
| [03.02 Clock drift](issues/03.02.md) | [Bounded tracking](rate-conversion.md#adaptive-clock-control) works on simulated skew and silent virtual inputs. Hardware offset, saturation and stalled inputs remain open | Compare fixed and adaptive operation for one hour each on independent physical clocks. Inspect queue growth, lock loss, spectrum and accumulated latency |
| [04.01 Slint](issues/04.01.md) | [Windows UI Automation](engine.md#slint-access-checks) works on bus controls. One scale and a limited set of sources tested | Extend the [accessibility measurements](engine.md#accessibility-cost) to every component. Keep accessible controls during post-integration optimization. Check physical workloads, GPU, p99 Present and input, HiDPI and tab order. Separate license audit before distribution |

See [engine status](engine.md) for stage 1 questions and subsequent tests. Complete licensing and compatibility checks before distribution. Public release requires separate consent.
