// SPDX-License-Identifier: MIT
// Synthetic byte patterns for the host test only. No playback or device access.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <mmreg.h>
#include <initguid.h>
#include <ks.h>
#include <ksmedia.h>
#include "format.h"
#include <cassert>
#include <cstddef>

constexpr unsigned DefaultStride = rm::DefaultPcm.bytes();

static void testWireFormat(rm::Pcm pcm) {
    KSDATARANGE_AUDIO range{};
    rm::describe(range, pcm);
    assert(rm::contains(&range.DataRange, pcm));
    assert(!rm::contains(nullptr, pcm));
    auto client = range;
    client.DataRange.SubFormat = KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    assert(!rm::contains(&client.DataRange, pcm));
    client.DataRange.SubFormat = {};
    client.DataRange.SampleSize = 0;
    assert(rm::contains(&client.DataRange, pcm));
    client = range;
    client.DataRange.FormatSize = sizeof(KSDATARANGE_AUDIO) - 1;
    assert(!rm::contains(&client.DataRange, pcm));
    client = range;
    client.MaximumChannels = pcm.channels - 1;
    assert(!rm::contains(&client.DataRange, pcm));
    client = range;
    client.MinimumSampleFrequency = pcm.rate + 1;
    assert(!rm::contains(&client.DataRange, pcm));
    client = range;
    client.MaximumBitsPerSample = pcm.bits - 1;
    assert(!rm::contains(&client.DataRange, pcm));

    KSDATAFORMAT_WAVEFORMATEX wave{};
    rm::makeFormat(wave, range, pcm);
    rm::Pcm decoded{};
    assert(rm::decode(&wave.DataFormat, decoded) && decoded == pcm);
    assert(!rm::decode(nullptr, decoded));
    --wave.WaveFormatEx.nBlockAlign;
    assert(!rm::decode(&wave.DataFormat, decoded));
    ++wave.WaveFormatEx.nBlockAlign;
    ++wave.DataFormat.SampleSize;
    assert(!rm::decode(&wave.DataFormat, decoded));
    --wave.DataFormat.SampleSize;
    --wave.WaveFormatEx.nAvgBytesPerSec;
    assert(!rm::decode(&wave.DataFormat, decoded));
    ++wave.WaveFormatEx.nAvgBytesPerSec;
    wave.DataFormat.FormatSize = sizeof(KSDATAFORMAT) + sizeof(WAVEFORMATEX) - 1;
    assert(!rm::decode(&wave.DataFormat, decoded));

    struct Extended {
        KSDATAFORMAT header;
        WAVEFORMATEXTENSIBLE payload;
    } ext{};
    static_assert(offsetof(Extended, payload) == sizeof(KSDATAFORMAT));
    ext.header = wave.DataFormat;
    ext.header.FormatSize = sizeof(KSDATAFORMAT) + sizeof(WAVEFORMATEXTENSIBLE);
    ext.payload.Format = wave.WaveFormatEx;
    ext.payload.Format.wFormatTag = WAVE_FORMAT_EXTENSIBLE;
    ext.payload.Format.cbSize = sizeof(WAVEFORMATEXTENSIBLE) - sizeof(WAVEFORMATEX);
    ext.payload.Samples.wValidBitsPerSample = static_cast<WORD>(pcm.bits);
    ext.payload.dwChannelMask = pcm.channels == 1 ? KSAUDIO_SPEAKER_MONO : KSAUDIO_SPEAKER_STEREO;
    ext.payload.SubFormat = KSDATAFORMAT_SUBTYPE_PCM;
    assert(rm::decode(&ext.header, decoded) && decoded == pcm);
    --ext.header.FormatSize;
    assert(!rm::decode(&ext.header, decoded));
    ++ext.header.FormatSize;
    ext.payload.dwChannelMask = 0;
    assert(!rm::decode(&ext.header, decoded));
    ext.payload.dwChannelMask = pcm.channels == 1 ? KSAUDIO_SPEAKER_MONO : KSAUDIO_SPEAKER_STEREO;
    --ext.payload.Samples.wValidBitsPerSample;
    assert(!rm::decode(&ext.header, decoded));
    ++ext.payload.Samples.wValidBitsPerSample;
    ext.payload.SubFormat = KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    assert(!rm::decode(&ext.header, decoded));
}

static void testDeviceProfiles() {
    rm::Agreement automatic{};
    assert(automatic.count() == rm::Profiles);
    for (unsigned i = 0; i < rm::Profiles; ++i) {
        const auto chosen = rm::profile(i);
        const rm::ProfileSetting record{1, chosen.rate, chosen.channels, chosen.bits};
        const rm::ProfileReply reply{0, REG_BINARY, sizeof(record), record};
        for (unsigned size = 0; size < sizeof(reply); ++size) {
            assert(!reply.apply(size, automatic));
        }
        assert(!reply.apply(sizeof(reply) + 1, automatic));
        auto corrupt = reply;
        corrupt.type = REG_DWORD;
        assert(!corrupt.apply(sizeof(reply), automatic));
        corrupt.type = REG_BINARY;
        corrupt.length = sizeof(record) - 1;
        assert(!corrupt.apply(sizeof(reply), automatic));
        corrupt.length = sizeof(record) + 1;
        assert(!corrupt.apply(sizeof(reply), automatic));
        assert(automatic.advertised(i) == chosen);
        constexpr bool orders[] = {false, true};
        for (bool first : orders) {
            rm::Agreement fixed{};
            assert(reply.apply(sizeof(reply), fixed));
            rm::Agreement restarted{};
            assert(reply.apply(sizeof(reply), restarted));
            assert(restarted.count() == 1 && restarted.advertised(0) == chosen);
            assert(fixed.count() == 1 && fixed.advertised(0) == chosen);
            assert(!fixed.advertised(1).valid() && !fixed.advertised(~0u).valid());
            for (unsigned j = 0; j < rm::Profiles; ++j) {
                const auto other = rm::profile(j);
                if (j == i) continue;
                assert(!fixed.compatible(other) && !fixed.claim(first, other));
            }
            assert(fixed.claim(first, chosen) && fixed.claim(!first, chosen));
            assert(!fixed.select(record));
            fixed.release(!first);
            fixed.release(first);
            assert(fixed.pcm == chosen && fixed.count() == 1);
            const auto different = rm::profile((i + 1) % rm::Profiles);
            assert(!fixed.claim(!first, different));
            assert(automatic.claim(first, different));
            assert(!automatic.select(record));
            assert(fixed.claim(!first, chosen));
            automatic.release(first);
            assert(automatic.count() == rm::Profiles);
        }
    }
    constexpr rm::ProfileSetting invalid[] = {
        {0, 48000, 2, 16}, {2, 48000, 2, 16}, {1, 0, 2, 16},
        {1, 48000, 3, 16}, {1, 48000, 1, 8}, {1, ~0u, 2, 24}
    };
    for (auto bad : invalid) {
        const rm::ProfileReply reply{0, REG_BINARY, sizeof(bad), bad};
        assert(!reply.apply(sizeof(reply), automatic));
        assert(automatic.count() == rm::Profiles);
    }
}

static void testProfiles() {
    static_assert(rm::profile(0) == rm::DefaultPcm);
    static_assert(!rm::profile(rm::Profiles).valid());
    static_assert(!rm::profile(~0u).valid());
    static_assert(rm::MaxBuffer == 153600);
    rm::Agreement pins{};
    for (unsigned i = 0; i < rm::Profiles; ++i) {
        const auto pcm = rm::profile(i);
        testWireFormat(pcm);
        const auto stride = pcm.bytes();
        for (unsigned j = 0; j < i; ++j) assert(!(rm::profile(j) == pcm));
        assert(pcm.accepts(stride, pcm.perSecond()));
        assert(!pcm.accepts(stride + 1, pcm.perSecond()));
        assert(!pcm.accepts(stride, pcm.perSecond() - 1));
        assert(pcm.buffer(stride) && pcm.buffer(pcm.perSecond() / 10));
        assert(!pcm.buffer(0) && !pcm.buffer(stride + 1));
        assert(!pcm.buffer(pcm.perSecond() / 10 + stride));
        assert(!pcm.buffer(~0u));
        const bool first = (i & 1) != 0;
        const auto different = rm::profile((i + 1) % rm::Profiles);
        assert(pins.claim(first, pcm));
        assert(!pins.claim(first, pcm));
        assert(!pins.claim(!first, different));
        assert(pins.claim(!first, pcm));
        pins.release(first);
        assert(!pins.claim(first, different));
        assert(pins.pcm == pcm);
        pins.release(!first);
        assert(!pins.ends);

        // Independent read and write wraps at irregular times. The byte after
        // each active mapping must remain unchanged, including packed 24-bit.
        rm::Cable cable{};
        assert(cable.format.claim(true, pcm) && cable.format.claim(false, pcm));
        unsigned char from[83 * 8 + 2]{}, to[71 * 8 + 2]{};
        for (unsigned j = 0; j < 83 * stride; ++j)
            from[j + 1] = static_cast<unsigned char>(1 + j % 251);
        to[0] = to[1 + 71 * stride] = 0xe4;
        cable.render = {from + 1, 83, 0, true};
        cable.capture = {to + 1, 71, 0, true};
        unsigned expected = 0;
        for (unsigned tick = 1; tick <= 1000; ++tick) {
            cable.advance(tick * 1000);
            const unsigned produced = (tick * pcm.rate) / 10000;
            while (expected < produced) {
                for (unsigned b = 0; b < stride; ++b)
                    assert(to[1 + (expected % 71) * stride + b] == from[1 + (expected % 83) * stride + b]);
                ++expected;
            }
            assert(cable.render.position == expected % 83 && cable.capture.position == expected % 71);
        }
        assert(expected == pcm.rate / 10 && !cable.lost && !cable.fraction);
        cable.render.running = false;
        cable.advance(2000000);
        assert(cable.lost == pcm.rate / 10 - 71);
        for (unsigned j = 0; j < 71 * stride; ++j) assert(to[1 + j] == 0);
        assert(to[0] == 0xe4 && to[1 + 71 * stride] == 0xe4);
    }
    const rm::Pcm invalid[] = {{0, 1, 16}, {47999, 2, 16}, {48000, 0, 16},
        {44100, 3, 16}, {96000, 2, 20}, {192000, 2, 64}, {~0u, ~0u, ~0u}};
    for (auto pcm : invalid) {
        assert(!pins.claim(true, pcm));
        assert(!pcm.buffer(0) && !pcm.buffer(~0u));
        assert(!pcm.accepts(0, 0));
        assert(!pins.ends);
    }
}

int main() {
    testDeviceProfiles();
    testProfiles();
    unsigned char in[480 * DefaultStride], out[256 * DefaultStride]{};
    for (unsigned i = 0; i < sizeof(in); ++i) in[i] = static_cast<unsigned char>(1 + i % 251);
    rm::Cable pair{};
    pair.render = {in, 480, 0, true};
    pair.capture = {out, 256, 0, true};
    pair.advance(10000);
    for (unsigned i = 0; i < 48 * DefaultStride; ++i) assert(in[i] == out[i]);
    pair.advance(10000);
    assert(pair.render.position == 48 && pair.capture.position == 48);
    for (unsigned i = 1; i <= 90000; ++i) pair.advance(10000 + i);
    assert(pair.render.position == 0 && pair.capture.position == 224);
    for (unsigned i = 0; i < sizeof(out); ++i)
        assert(out[i] == in[(i < 224 * DefaultStride ? 256 * DefaultStride : 0) + i]);
    pair.render.running = false;
    pair.advance(200000);
    for (auto b : out) assert(!b);
    assert(pair.render.position == 0 && pair.capture.position == 192);
    // Only the newest 256 frames fit in the capture mapping.
    assert(pair.lost == 224);
    pair.capture.running = false;
    pair.advance(10000000);
    assert(pair.capture.position == 192 && pair.lost == 224);
    pair.render.running = pair.capture.running = true;
    pair.advance(11000000);
    assert(pair.lost == 224 + 4800 - 256 && pair.render.position == 0 && pair.capture.position == 128);
    // A short render mapping must not be replayed to fill a longer capture ring.
    rm::Cable shortRing{};
    unsigned char wrapped[DefaultStride * 3 + 2]{};
    unsigned char captured[DefaultStride * 8 + 2]{};
    for (auto& b : wrapped) b = 0x28;
    for (auto& b : captured) b = 0xf0;
    shortRing.render = {wrapped + 1, 3, 0, true};
    shortRing.capture = {captured + 1, 8, 0, true};
    shortRing.advance(10000);
    assert(shortRing.lost == 45 && shortRing.capture.position == 0);
    assert(captured[0] == 0xf0 && captured[sizeof(captured) - 1] == 0xf0);
    for (unsigned i = 0; i < 8 * DefaultStride; ++i)
        assert(captured[i + 1] == (i < 5 * DefaultStride ? 0 : 0x28));
    shortRing.advance(1);
    assert(shortRing.lost == 45);
    rm::Cable independent{};
    independent.advance(11000000);
    assert(independent.lost == 0 && independent.render.position == 0);
}
