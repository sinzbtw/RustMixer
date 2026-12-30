# System devices and distribution costs

## Local WaveRT build

[Task 02.02](issues/02.02.md) uses our own [PortCls adapter](../driver/adapter.cpp). One explicitly provisioned adapter represents a cable. Its WaveRT render and capture miniports share a clock and two independent cyclic buffers. Each direction has its own topology filter and bridge connection. In automatic mode the first advertised profile is stereo 16-bit PCM at 48 kHz. The two pins must agree on their rate, channel count and packed sample width. The cyclic mappings use PortCls pages. The position callback advances both directions together and returns the last published offset on contention. A stopped sender supplies digital silence. The transport counts missed frames on long gaps and bounds copies by the shorter ring and 10 ms. Normal mix buses have no path to instantiate this adapter.

Run `./driver/build.ps1` in PowerShell 7 on a local x64 build machine with MSVC, Windows SDK 10.0.26100.0 and the pinned Microsoft WDK x64 NuGet package. Use `-Restore` to fetch the pinned archive from NuGet after reviewing the [WDK terms](https://www.nuget.org/packages/Microsoft.Windows.WDK.x64). The script verifies the package digest and NuGet signatures before extraction. Headers, objects and the unsigned development image remain under the ignored build tree. The adapter uses ExAllocatePool2, so this build targets Windows 10 version 2004 or later. Toolchain licensing is separate from the MIT source license. [WaveRT stream contract](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/wavert-miniport-driver).

The [host test](../driver/test_transport.cpp) uses synthetic patterns only. It checks byte identity across unequal rings, cursor wrap, repeated and backward timestamps, fractional clock increments, silence, idle periods, scheduling gaps, guard bytes and independent instances. The local x64 build passed the host checks. PE inspection found a native AMD64 subsystem, NX, dynamic base, integrity checking and PortCls imports. The image is unsigned. No driver was loaded or installed.

### PCM agreement and offline verification

In automatic mode both WaveRT host pins advertise 36 discrete PCM profiles. The [shared format code](../driver/format.h) describes and parses the same Windows structures in host tests and the adapter. The [transport](../driver/transport.h) derives the cursor stride, byte rate, mapping size and transfer bound from the agreed profile.

| Property | Supported choices |
|---|---|
| Sample rate (Hz) | 44,100, 48,000, 88,200, 96,000, 176,400, 192,000 |
| Channel layout | Mono (front center) or stereo (front left and right) |
| Sample width | Signed integer PCM, packed 16, 24 or 32 bits, all bits valid |
| Cyclic mapping | Whole frames, one frame through 100 ms, up to 153,600 bytes per end |
| Clock | Integer 100 ns ticks, fractional frame carry, common to both directions |

The [data intersection handler](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/portcls/nf-portcls-iminiport-datarangeintersection) checks the advertised range, client bounds and current cable agreement before returning a size or an answer. The adapter validates PCM and extensible PCM, including sample size, block alignment, byte rate, extended length, valid bits and speaker mask. The first successful stream open reserves its direction and format under the pair lock. A conflicting format or repeated open fails before the mapping can be replaced. A peer cannot switch the clock by closing and reopening one direction. In automatic mode the next open may choose a different layout after both streams close. The transport copies complete frames without resampling, format conversion or heap work in the position callback.

Local x64 release build with warnings as errors. The shared host test checked all 36 distinct profiles, PCM and extensible headers, short buffers, invalid fields, wildcard ranges, pin contention in both opening orders and reopening. For each profile it checked every copied byte through independent 83-frame and 71-frame wraps at 1,000 clock updates of 100 µs each. Frame counts matched exactly after 100 ms with no lost frames. The next 100 ms scheduling gap exercised the loss counter, silence and boundary sentinels. The native unsigned image linked and passed the build script's header and import checks. This evidence covers offline code and a local build. Windows format discovery, concurrent kernel opens, real DMA mapping, worst-case position callback time and playback in independent applications still require an authorized lab. Explicit profile selection and persistence in the provisioning UI, wider speaker layouts and floating point remain open.

### Per-cable PCM selection

[Adapter startup](../driver/adapter.cpp) opens the current instance's [DeviceRegistryKey](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/portcls/nf-portcls-pcnewregistrykey) with query access before registering either endpoint. It requests a single optional value named `RustMixerPcm` via [QueryValueKey](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/portcls/nf-portcls-iregistrykey-queryvaluekey). The read runs once per adapter start, outside stream setup and position callbacks. The adapter has no setting writer.

| Offset in REG_BINARY | Little-endian u32 |
|---:|---|
| 0 | Schema version 1 |
| 4 | Sample rate in Hz |
| 8 | Channels |
| 12 | Valid bits per packed integer sample |

An absent value selects automatic negotiation. A present value must be exactly 16 bytes with a supported combination. An invalid value or query failure stops startup before either filter is published. Both directions advertise the same single selection and enforce it on open even after the peer closes. Stream opens leave the saved selection alone. A future authorized provisioning manager will own changes and rollback across adapter restarts.

Run `./driver/build.ps1` with the pinned local toolchain. The [host test](../driver/test_transport.cpp) applies the same [reply parser](../driver/format.h) to all 36 profiles and 2 opening orders. All 72 cases passed. Each rejected the other 35 layouts, reopened after release and restored the same record into a fresh instance while another cable used a different rate or layout. The test rejected every truncated reply, an oversized reply, incorrect type and payload size, unsupported versions, rates, channel counts and widths. The x64 build produced a 17,408-byte unsigned image. Import verification includes `PcNewRegistryKey`.

Windows key lookup, persistent writes, service restart, device enumeration and application negotiation still require an authorized lab. The offline test uses in-memory responses. The local build leaves the registry and device inventory untouched.

The current build does not include an INF, publication manager or signed catalog. Open checks include DMA buffer lifecycle, stable provisioned identity, property support, notification timing, live format negotiation, Windows endpoint enumeration, independent-application audio, resource attribution, security and installation tests. Record endpoint and driver overhead relative to the same user-mode graph on an authorized isolated rig. [Remaining gates](signing.md).

## Decision D0

The full RustMixer product requires our own driver. The zero-cost signing question gates only delivery of our package and dependent checks. See [zero-cost options](signing.md).

A new kernel package for standard Windows 10/11 x64 needs a Microsoft path. Partner Center requires an associated current EV certificate even for WHCP. Microsoft describes attestation as a test path. Plan for WHCP and HLK for retail distribution via Windows Update. [Certificate requirements](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-reqs), [signing options](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/driver-signing-offerings).

SSL.com lists an indicative USD 349 per year for EV. Account separately for key storage, shipping, taxes, HLK equipment and validation labor. This is a certificate price example. Total costs depend on country, organization and rig. Each new submission needs a valid registration. SignPath Foundation accepts applications for free user-mode binary signing. This alone grants no manufacturer account or Microsoft submission rights. [Price](https://www.ssl.com/products/software-integrity/code-signing/ev/), [foundation terms](https://signpath.org/).

| Candidate | Practical documentation findings |
|---|---|
| [SYSVAD](https://learn.microsoft.com/en-us/samples/microsoft/windows-driver-samples/sysvad-virtual-audio-device-driver-sample/) | WDK sample, [license](https://github.com/microsoft/Windows-driver-samples/blob/main/LICENSE). Study INF, PortCls, WaveRT, clock/position and power. The sample's test generator is unsuitable for a cable. |
| [Virtual Audio Driver](https://github.com/VirtualDrivers/Virtual-Audio-Driver) | MIT. The beta requires test mode. |
| [Echoline](https://github.com/1elevenop/Echoline) | GPLv3, dynamic pairs. The author reports no Microsoft signature. |
| [Scream](https://github.com/duncanthrax/scream) | Network sender. Older cross-signing has Secure Boot limitations. Does not provide a generic pair. |
| [ACX](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/acx-audio-class-extensions-overview) | KMDF also requires signing. An APO processes an existing endpoint's stream. |

No verified channel demonstrates a free independent submission for a new package. Continue local unsigned builds. Recheck before committing to distribution. Options include a sponsoring organization with valid EV and build responsibility or independent user installation of a compatible, already signed device. The first requires an agreement. The second forfeits guaranteed independent distribution. Changing a signed package's INF requires signing the catalog again. Before integration verify source and binary provenance, distribution rights, CAT, chain, HVCI, Secure Boot, upgrade and removal in a clean VM. Do not install drivers on the user's machine for research.

### Candidate with a published signing claim

The [Synchronous Audio Router 0.14.0 release](https://github.com/eiz/SynchronousAudioRouter/releases/tag/v0.14.0) reports Windows Hardware Compatibility Program signing, Secure Boot operation and Windows 10 2004 as the minimum. The new Rust kernel component uses MIT. The [host documentation](https://github.com/eiz/SynchronousAudioRouter#usage) describes a dependency on a physical ASIO driver. Ports disconnect when the host stops. User-mode code uses GPLv3+ with some GPLv2+ files. SAR is a research example. RustMixer follows an independent path with its own driver sources.

Before deciding, check the specific release catalog and signing chain in a lab, Secure Boot with Memory Integrity, standard-user operation, the physical ASIO prerequisite, IDs after host restart and USB devices without ASIO. Release notes cannot verify a binary. Signing covers the unchanged SAR package. A fork or our own driver needs a separate submission. With a zero budget the baseline architecture stays independent even without SAR.

## Device identity in Windows

AudioEndpointBuilder responds to KSCATEGORY_AUDIO registration, examines topology and creates software endpoints for available bridge pins. KS reference strings and external pin numbers matter during migration. Changes can create a new endpoint and lose settings. Two identical friendly names do not prove duplication. Check retained disabled instances and PnP instance changes after reinstall separately. Treat the MMDevice ID as opaque and enumerate again on invalidation. [Algorithm](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/audio-endpoint-builder-algorithm), [migration](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/operating-system-upgrades), [IDs](https://learn.microsoft.com/en-us/windows/win32/coreaudio/endpoint-id-strings).

## Lifecycle contract

- Publish zero ports by default. Distinguish internal bus UUID, cable UUID, direction, PnP instance, pin and current MMDevice ID. An explicit Publish action records intent with an immutable UUID. Names remain editable.
- One installation owner serializes reconciliation of desired and observed state. Repeating an operation with the same key is idempotent. On partial failure keep a journal and reconcile actual state before retry. Rename and upgrade preserve reference strings and pin assignments. Removal requires matching product, owner, UUID and instance. On ambiguity show diagnostics only. Never edit MMDevices in the registry.
- Compare one adapter with dynamic subdevice registration against separate PnP instances from one package. Test removal of an open port using drain, notification and retry after release. Offer profile retention on reinstall. System ID persistence after full removal is not guaranteed.
- On an isolated Windows 10/11 rig, record active/unplugged/disabled/not present states, IDs, default roles and ownership before and after create ×2, rename, upgrade, rollback, removal while streaming, reboot and reinstall. Require zero new devices for 100 internal buses, exactly one pair per cable and zero project devices after removal. Compare unrelated endpoints, defaults and settings. The report contains the local inventory. The upgrade matrix remains open.
