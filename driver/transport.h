// SPDX-License-Identifier: MIT
#pragma once

// One instance per explicitly provisioned cable. PortCls owns the cyclic buffers.
// The caller serializes buffer lifetime, state changes and cursor queries.
namespace rm {
// Keep the default stereo cable first in the published order.
constexpr unsigned Rates[] = {48000, 44100, 96000, 88200, 192000, 176400};
constexpr unsigned Widths[] = {16, 24, 32};
constexpr unsigned WidthCount = sizeof(Widths) / sizeof(*Widths);
constexpr unsigned RateCount = sizeof(Rates) / sizeof(*Rates);

// Normalized packed PCM. A pair never converts between clocks or sample layouts.
struct Pcm {
    unsigned rate;
    unsigned channels;
    unsigned bits;

    constexpr bool operator==(Pcm other) const {
        return rate == other.rate && channels == other.channels && bits == other.bits;
    }
    constexpr bool valid() const {
        if (channels != 1 && channels != 2) return false;
        bool knownRate = false;
        for (auto frequency : Rates) knownRate |= rate == frequency;
        for (auto width : Widths) if (bits == width) return knownRate;
        return false;
    }
    constexpr unsigned bytes() const { return channels * (bits / 8); }
    constexpr unsigned perSecond() const { return rate * bytes(); }
    constexpr bool accepts(unsigned alignment, unsigned average) const {
        return valid() && bytes() == alignment && perSecond() == average;
    }
    constexpr bool buffer(unsigned size) const {
        return valid() && size >= bytes() && size <= perSecond() / 10 && size % bytes() == 0;
    }
};

constexpr Pcm DefaultPcm{48000, 2, 16};
constexpr unsigned MaxBuffer = Pcm{192000, 2, 32}.perSecond() / 10;
constexpr unsigned Profiles = RateCount * WidthCount * 2;
constexpr Pcm profile(unsigned index) {
    if (index >= Profiles) return {};
    return {Rates[index / (WidthCount * 2)], 2 - index % 2, Widths[(index / 2) % WidthCount]};
}

// Versioned per-device payload. Store PCM fields explicitly so a future change
// in the published range order cannot retarget an existing cable.
struct ProfileSetting {
    unsigned version;
    unsigned rate;
    unsigned channels;
    unsigned bits;
};
static_assert(sizeof(ProfileSetting) == 16);

struct Agreement {
    Pcm pcm = DefaultPcm;
    unsigned ends{};
    bool pinned{};

    // Start only, before publishing either pin. Closing both ends leaves the
    // device policy intact. An absent setting preserves first-open selection.
    bool select(ProfileSetting setting) {
        const Pcm candidate{setting.rate, setting.channels, setting.bits};
        if (pinned || ends || setting.version != 1 || !candidate.valid()) return false;
        pcm = candidate;
        pinned = true;
        return true;
    }
    unsigned count() const { return pinned ? 1u : Profiles; }
    Pcm advertised(unsigned index) const {
        if (index >= count()) return {};
        return pinned ? pcm : profile(index);
    }
    bool compatible(Pcm candidate) const {
        return candidate.valid() && ((!pinned && !ends) || pcm == candidate);
    }
    bool claim(bool input, Pcm candidate) {
        const unsigned bit = input ? 2u : 1u;
        if ((ends & bit) || !compatible(candidate)) return false;
        if (!ends && !pinned) pcm = candidate;
        ends |= bit;
        return true;
    }
    void release(bool input) {
        ends &= ~(input ? 2u : 1u);
    }
};

struct Cursor {
    unsigned char* data{};
    unsigned frames{};
    unsigned position{};
    bool running{};

    void step() {
        if (++position == frames) position = 0;
    }
    void skip(unsigned long long count) {
        position = (position + count % frames) % frames;
    }
};

struct Cable {
    Agreement format{};
    Cursor render{};
    Cursor capture{};
    unsigned long long last{};
    unsigned long long lost{};
    unsigned fraction{};

    // Time in 100 ns ticks. Both directions progress on one shared clock.
    void advance(unsigned long long now) {
        if (now <= last) return;
        const auto delta = now - last;
        last = now;
        if (!render.running && !capture.running) {
            fraction = 0;
            return;
        }
        // Split whole seconds from the subsecond product. Even the largest
        // possible time gap fits in 64 bits. Preserve fractions at 44.1 kHz.
        constexpr unsigned long long ticks = 10000000;
        const auto rate = format.pcm.rate;
        const unsigned frameBytes = format.pcm.bytes();
        const auto tail = (delta % ticks) * rate + fraction;
        auto frames = delta / ticks * rate + tail / ticks;
        fraction = static_cast<unsigned>(tail % ticks);
        unsigned limit = rate / 100;
        if (render.running && render.frames < limit) limit = render.frames;
        if (capture.running && capture.frames < limit) limit = capture.frames;
        if (frames > limit) {
            const auto excess = frames - limit;
            lost += excess;
            if (render.running) render.skip(excess);
            if (capture.running) {
                // Never expose stale audio after a scheduling gap.
                for (unsigned i = 0; i < capture.frames * frameBytes; ++i)
                    capture.data[i] = 0;
                capture.skip(excess);
            }
            frames = limit;
        }
        if (!capture.running) {
            render.skip(frames);
            return;
        }
        for (unsigned i = 0; i < frames; ++i) {
            auto* dst = capture.data + capture.position * frameBytes;
            const auto* src = render.running ? render.data + render.position * frameBytes : nullptr;
            for (unsigned j = 0; j < frameBytes; ++j) dst[j] = src ? src[j] : 0;
            if (render.running) render.step();
            capture.step();
        }
    }
};
} // namespace rm
