// SPDX-License-Identifier: MIT
// One opt-in PortCls adapter instance owns a render/capture cable.
// No user pointers, custom IOCTLs, file I/O or installation policy here.
#define INITGUID
#include <portcls.h>
#include "format.h"

inline void* operator new(size_t, void* storage) noexcept { return storage; }

namespace {
constexpr ULONG Tag = 'xMsR';

struct Pair {
    LONG references = 1;
    KSPIN_LOCK lock{};
    rm::Cable cable{};

    void advance() {
        ULONG64 counter;
        cable.advance(KeQueryInterruptTimePrecise(&counter));
    }
    void retain() { InterlockedIncrement(&references); }
    void drop() {
        if (InterlockedDecrement(&references) == 0) ExFreePoolWithTag(this, Tag);
    }
};

template<class Object>
Object* create() {
    auto* bytes = ExAllocatePool2(POOL_FLAG_NON_PAGED, sizeof(Object), Tag);
    return bytes ? new(bytes) Object{} : nullptr;
}

template<class T, const GUID* Id>
class Unknown : public T {
    LONG refs = 1;
public:
    STDMETHODIMP QueryInterface(REFIID iid, void** out) override {
        *out = nullptr;
        if (iid != IID_IUnknown && iid != *Id &&
            !(iid == IID_IMiniport && Id != &IID_IMiniportWaveRTStream)) return STATUS_NOINTERFACE;
        *out = static_cast<T*>(this);
        AddRef();
        return STATUS_SUCCESS;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return InterlockedIncrement(&refs); }
    STDMETHODIMP_(ULONG) Release() override {
        const LONG remaining = InterlockedDecrement(&refs);
        if (!remaining) {
            delete this;
        }
        return remaining;
    }
    virtual ~Unknown() = default;
    static void operator delete(void* p) { ExFreePoolWithTag(p, Tag); }
};

class Stream final : public Unknown<IMiniportWaveRTStream, &IID_IMiniportWaveRTStream> {
    Pair* pair{};
    PPORTWAVERTSTREAM port{};
    rm::Cursor* cursor{};
    rm::Pcm selected{};
    bool recording{};
    PMDL pages{};
    volatile LONG reported{};
public:
    void attach(Pair* cable, PPORTWAVERTSTREAM owner, bool input, rm::Pcm layout) {
        selected = layout;
        recording = input;
        pair = cable;
        pair->retain();
        port = owner;
        port->AddRef();
        cursor = input ? &pair->cable.capture : &pair->cable.render;
    }
    ~Stream() override {
        if (!pair) return;
        if (pages) FreeAudioBuffer(pages, 0);
        KIRQL prior;
        KeAcquireSpinLock(&pair->lock, &prior);
        pair->cable.format.release(recording);
        KeReleaseSpinLock(&pair->lock, prior);
        port->Release();
        pair->drop();
    }
    STDMETHODIMP SetFormat(PKSDATAFORMAT format) override {
        // Reopening both pins is required before changing the common clock or stride.
        rm::Pcm candidate{};
        return rm::decode(format, candidate) && selected == candidate ? STATUS_SUCCESS : STATUS_NO_MATCH;
    }
    STDMETHODIMP SetState(KSSTATE state) override {
        if (state < KSSTATE_STOP || state > KSSTATE_RUN) return STATUS_INVALID_PARAMETER;
        KIRQL prior;
        KeAcquireSpinLock(&pair->lock, &prior);
        auto status = STATUS_SUCCESS;
        if (state == KSSTATE_RUN && (!pages || !cursor->data)) {
            status = STATUS_INVALID_DEVICE_STATE;
        } else {
            pair->advance();
            cursor->running = state == KSSTATE_RUN;
            if (state == KSSTATE_STOP) cursor->position = 0;
            InterlockedExchange(&reported, static_cast<LONG>(cursor->position * selected.bytes()));
        }
        KeReleaseSpinLock(&pair->lock, prior);
        return status;
    }
    STDMETHODIMP GetPosition(PKSAUDIO_POSITION position) override {
        // Control transitions may own the mapping. Never spin in the audio poll.
        KIRQL irql;
        KeRaiseIrql(DISPATCH_LEVEL, &irql);
        if (KeTryToAcquireSpinLockAtDpcLevel(&pair->lock)) {
            pair->advance();
            InterlockedExchange(&reported, static_cast<LONG>(cursor->position * selected.bytes()));
            KeReleaseSpinLockFromDpcLevel(&pair->lock);
        }
        KeLowerIrql(irql);
        const ULONG offset = static_cast<ULONG>(InterlockedCompareExchange(&reported, 0, 0));
        position->PlayOffset = position->WriteOffset = offset;
        return STATUS_SUCCESS;
    }
    STDMETHODIMP AllocateAudioBuffer(ULONG requested, PMDL* result, ULONG* size,
                                      ULONG* offset, MEMORY_CACHING_TYPE* cache) override {
        *result = nullptr;
        *size = *offset = 0;
        *cache = MmCached;
        if (pages || !selected.buffer(requested)) return STATUS_INVALID_PARAMETER;
        PHYSICAL_ADDRESS address{};
        address.QuadPart = MAXLONGLONG;
        PMDL mdl = port->AllocatePagesForMdl(address, requested);
        if (!mdl) return STATUS_INSUFFICIENT_RESOURCES;
        if (MmGetMdlByteCount(mdl) < requested) {
            port->FreePagesFromMdl(mdl);
            return STATUS_INSUFFICIENT_RESOURCES;
        }
        auto* data = static_cast<unsigned char*>(port->MapAllocatedPages(mdl, MmCached));
        if (!data) {
            port->FreePagesFromMdl(mdl);
            return STATUS_INSUFFICIENT_RESOURCES;
        }
        RtlZeroMemory(data, MmGetMdlByteCount(mdl));
        KIRQL prior;
        KeAcquireSpinLock(&pair->lock, &prior);
        // A second stream must never replace a live peer's mapping.
        if (cursor->data) {
            KeReleaseSpinLock(&pair->lock, prior);
            port->UnmapAllocatedPages(data, mdl);
            port->FreePagesFromMdl(mdl);
            return STATUS_DEVICE_BUSY;
        }
        pages = mdl;
        *cursor = {data, requested / selected.bytes(), 0, false};
        KeReleaseSpinLock(&pair->lock, prior);
        *result = mdl;
        *size = requested;
        return STATUS_SUCCESS;
    }
    STDMETHODIMP_(void) FreeAudioBuffer(PMDL mdl, ULONG) override {
        if (!mdl || pages != mdl) return;
        KIRQL prior;
        KeAcquireSpinLock(&pair->lock, &prior);
        auto* data = cursor->data;
        *cursor = {};
        pages = nullptr;
        InterlockedExchange(&reported, 0);
        KeReleaseSpinLock(&pair->lock, prior);
        port->UnmapAllocatedPages(data, mdl);
        port->FreePagesFromMdl(mdl);
    }
    STDMETHODIMP_(void) GetHWLatency(KSRTAUDIO_HWLATENCY* latency) override {
        *latency = {};
    }
    STDMETHODIMP GetPositionRegister(KSRTAUDIO_HWREGISTER*) override {return STATUS_NOT_SUPPORTED;}
    STDMETHODIMP GetClockRegister(KSRTAUDIO_HWREGISTER*) override {return STATUS_NOT_SUPPORTED;}
};


// Pin zero is the host on WaveRT and the external connector on Topology.
// Pin one is always the physical connection between these two filters.
struct Pins {
    KSDATARANGE_AUDIO host[rm::Profiles]{};
    PKSDATARANGE advertised[rm::Profiles]{};
    KSDATARANGE analog{};
    PKSDATARANGE data[2]{};
    PCPIN_DESCRIPTOR pins[2]{};
    PCCONNECTION_DESCRIPTOR link{};
    PCFILTER_DESCRIPTOR descriptor{};

    void configure(bool topology, bool capture, const rm::Agreement& format) {
        for (unsigned i = 0; i < format.count(); ++i) {
            const auto pcm = format.advertised(i);
            auto& range = host[i];
            rm::describe(range, pcm);
            advertised[i] = &range.DataRange;
        }
        analog = {sizeof(analog), 0, 0, 0, KSDATAFORMAT_TYPE_AUDIO,
            KSDATAFORMAT_SUBTYPE_ANALOG, KSDATAFORMAT_SPECIFIER_NONE};
        data[0] = &analog;
        data[1] = &analog;
        const bool forward = topology == capture;
        for (ULONG i = 0; i < 2; ++i) {
            auto& pin = pins[i];
            auto& desc = pin.KsPinDescriptor;
            desc.DataFlow = (forward == (i == 0)) ? KSPIN_DATAFLOW_IN : KSPIN_DATAFLOW_OUT;
            const bool isHost = !topology && i == 0;
            desc.DataRangesCount = isHost ? format.count() : 1u;
            desc.DataRanges = isHost ? advertised : &data[i];
            desc.Category = &KSCATEGORY_AUDIO;
            if (topology && i == 0) desc.Category = capture ? &KSNODETYPE_MICROPHONE : &KSNODETYPE_SPEAKER;
            if (topology || i == 1) desc.Communication = KSPIN_COMMUNICATION_NONE;
            else {
                desc.Communication = KSPIN_COMMUNICATION_SINK;
                pin.MaxGlobalInstanceCount = pin.MaxFilterInstanceCount = 1;
            }
        }
        link = {PCFILTER_NODE, forward ? 0u : 1u, PCFILTER_NODE, forward ? 1u : 0u};
        descriptor.PinSize = sizeof(PCPIN_DESCRIPTOR);
        descriptor.PinCount = RTL_NUMBER_OF(pins);
        descriptor.Pins = pins;
        descriptor.NodeSize = sizeof(PCNODE_DESCRIPTOR);
        descriptor.ConnectionCount = 1;
        descriptor.Connections = &link;
    }
};

template<class T, const GUID* Id>
class Filter : public Unknown<T, Id> {
    Pins pins{};
public:
    bool capture{};
    Pair* pair{};
    void configure(Pair* cable, bool input, bool topology) {
        pair = cable;
        pair->retain();
        capture = input;
        pins.configure(topology, input, pair->cable.format);
    }
    ~Filter() override { pair->drop(); }
    STDMETHODIMP GetDescription(PPCFILTER_DESCRIPTOR* result) override {
        *result = &pins.descriptor;
        return STATUS_SUCCESS;
    }
    STDMETHODIMP DataRangeIntersection(ULONG pin, PKSDATARANGE client, PKSDATARANGE match,
                                        ULONG size, void* result, PULONG needed) override {
        *needed = 0;
        if (pin != 0 || !match) return STATUS_NO_MATCH;
        unsigned index = 0;
        const auto& format = pair->cable.format;
        while (index < format.count() && match != pins.advertised[index]) ++index;
        if (index == format.count()) return STATUS_NO_MATCH;
        const auto pcm = format.advertised(index);
        if (!rm::contains(client, pcm)) return STATUS_NO_MATCH;
        KIRQL prior;
        KeAcquireSpinLock(&pair->lock, &prior);
        const bool compatible = pair->cable.format.compatible(pcm);
        KeReleaseSpinLock(&pair->lock, prior);
        if (!compatible) return STATUS_NO_MATCH;
        *needed = sizeof(KSDATAFORMAT_WAVEFORMATEX);
        if (!size) return STATUS_BUFFER_OVERFLOW;
        if (size < *needed) return STATUS_BUFFER_TOO_SMALL;
        if (!result) return STATUS_INVALID_PARAMETER;
        auto* f = static_cast<PKSDATAFORMAT_WAVEFORMATEX>(result);
        RtlZeroMemory(f, *needed);
        rm::makeFormat(*f, pins.host[index], pcm);
        return STATUS_SUCCESS;
    }
};

class Topology final : public Filter<IMiniportTopology, &IID_IMiniportTopology> {
public:
    STDMETHODIMP Init(PUNKNOWN, PRESOURCELIST, PPORTTOPOLOGY) override {return STATUS_SUCCESS;}
};

class Wave final : public Filter<IMiniportWaveRT, &IID_IMiniportWaveRT> {
public:
    STDMETHODIMP Init(PUNKNOWN, PRESOURCELIST, PPORTWAVERT) override {return STATUS_SUCCESS;}
    STDMETHODIMP GetDeviceDescription(PDEVICE_DESCRIPTION device) override {
        *device = {};
        device->Version = DEVICE_DESCRIPTION_VERSION;
        device->ScatterGather = TRUE;
        device->InterfaceType = Internal;
        device->MaximumLength = rm::MaxBuffer;
        return STATUS_SUCCESS;
    }
    STDMETHODIMP NewStream(PMINIPORTWAVERTSTREAM* result, PPORTWAVERTSTREAM owner,
                            ULONG pin, BOOLEAN input, PKSDATAFORMAT format) override {
        *result = nullptr;
        rm::Pcm layout{};
        if (pin != 0 || !owner || capture != !!input || !rm::decode(format, layout)) return STATUS_NO_MATCH;
        auto* stream = create<Stream>();
        if (!stream) return STATUS_INSUFFICIENT_RESOURCES;
        // Range enumeration is advisory. Two opens may race after intersection.
        KIRQL prior;
        KeAcquireSpinLock(&pair->lock, &prior);
        const bool claimed = pair->cable.format.claim(capture, layout);
        KeReleaseSpinLock(&pair->lock, prior);
        if (!claimed) {
            stream->Release();
            return STATUS_NO_MATCH;
        }
        stream->attach(pair, owner, capture, layout);
        *result = stream;
        return STATUS_SUCCESS;
    }
};

template<class T>
NTSTATUS installFilter(PDEVICE_OBJECT device, PIRP irp, PRESOURCELIST resources, Pair* pair,
                       bool input, PCWSTR name, REFCLSID id, PPORT* result) {
    auto* miniport = create<T>();
    if (!miniport) return STATUS_INSUFFICIENT_RESOURCES;
    miniport->configure(pair, input, id == CLSID_PortTopology);
    auto status = PcNewPort(result, id);
    if (NT_SUCCESS(status)) status = (*result)->Init(device, irp, miniport, nullptr, resources);
    if (NT_SUCCESS(status)) status = PcRegisterSubdevice(device, const_cast<PWSTR>(name), *result);
    miniport->Release();
    return status;
}

NTSTATUS endpoint(PDEVICE_OBJECT device, PIRP irp, PRESOURCELIST resources, Pair* pair, bool input) {
    PPORT topology = nullptr, wave = nullptr;
    auto status = installFilter<Topology>(device, irp, resources, pair, input,
        input ? L"TopologyCapture" : L"TopologyRender", CLSID_PortTopology, &topology);
    if (NT_SUCCESS(status)) status = installFilter<Wave>(device, irp, resources, pair, input,
        input ? L"WaveCapture" : L"WaveRender", CLSID_PortWaveRT, &wave);
    if (NT_SUCCESS(status)) {
        status = PcRegisterPhysicalConnection(device, input ? topology : wave, 1,
                                               input ? wave : topology, 1);
    }
    if (wave) wave->Release();
    if (topology) topology->Release();
    return status;
}

// Startup only. PortCls resolves this adapter's instance key. Read just one
// fixed-size value before registering either filter. Never touch the service key.
NTSTATUS loadProfile(PDEVICE_OBJECT device, rm::Agreement& format) {
    PREGISTRYKEY key = nullptr;
    auto status = PcNewRegistryKey(&key, nullptr, DeviceRegistryKey, KEY_QUERY_VALUE,
                                   device, nullptr, nullptr, 0, nullptr);
    if (!NT_SUCCESS(status)) return status;

    UNICODE_STRING name = RTL_CONSTANT_STRING(L"RustMixerPcm");
    rm::ProfileReply reply{};
    static_assert(FIELD_OFFSET(KEY_VALUE_PARTIAL_INFORMATION, Data) ==
                  FIELD_OFFSET(rm::ProfileReply, setting));
    ULONG bytes = 0;
    status = key->QueryValueKey(&name, KeyValuePartialInformation, &reply, sizeof(reply), &bytes);
    key->Release();
    if (status == STATUS_OBJECT_NAME_NOT_FOUND) return STATUS_SUCCESS;
    if (!NT_SUCCESS(status)) return status;
    if (!reply.apply(bytes, format)) return STATUS_INVALID_PARAMETER;
    return STATUS_SUCCESS;
}

NTSTATUS NTAPI start(PDEVICE_OBJECT device, PIRP irp, PRESOURCELIST resources) {
    auto* pair = create<Pair>();
    if (!pair) return STATUS_INSUFFICIENT_RESOURCES;
    KeInitializeSpinLock(&pair->lock);
    auto status = loadProfile(device, pair->cable.format);
    if (NT_SUCCESS(status)) status = endpoint(device, irp, resources, pair, false);
    if (NT_SUCCESS(status)) status = endpoint(device, irp, resources, pair, true);
    pair->drop();
    return status;
}

NTSTATUS NTAPI add(PDRIVER_OBJECT driver, PDEVICE_OBJECT device) {
    return PcAddAdapterDevice(driver, device, start, 4, PORT_CLASS_DEVICE_EXTENSION_SIZE);
}
} // namespace

extern "C" DRIVER_INITIALIZE DriverEntry;
extern "C" NTSTATUS DriverEntry(PDRIVER_OBJECT driver, PUNICODE_STRING registry) {
    return PcInitializeAdapterDriver(driver, registry, add);
}
