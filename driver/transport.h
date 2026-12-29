// SPDX-License-Identifier: MIT
#pragma once

// One instance per explicitly provisioned cable. PortCls owns the cyclic buffers.
// The caller serializes buffer lifetime, state changes and cursor queries.
namespace rm {
constexpr unsigned Rate = 48000;
constexpr unsigned FrameBytes = 4;
constexpr unsigned MaxBuffer = Rate * FrameBytes / 10;
constexpr unsigned MaxBurst = Rate / 100; // bound work in a position query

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
        // 48 frames per millisecond. Split before multiplying to avoid overflow.
        const unsigned tail = static_cast<unsigned>(delta % 10000) * 48 + fraction;
        auto frames = delta / 10000 * 48 + tail / 10000;
        fraction = tail % 10000;
        unsigned limit = MaxBurst;
        if (render.running && render.frames < limit) limit = render.frames;
        if (capture.running && capture.frames < limit) limit = capture.frames;
        if (frames > limit) {
            const auto excess = frames - limit;
            lost += excess;
            if (render.running) render.skip(excess);
            if (capture.running) {
                // Never expose stale audio after a scheduling gap.
                for (unsigned i = 0; i < capture.frames * FrameBytes; ++i)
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
            auto* dst = capture.data + capture.position * FrameBytes;
            const auto* src = render.running ? render.data + render.position * FrameBytes : nullptr;
            for (unsigned j = 0; j < FrameBytes; ++j) dst[j] = src ? src[j] : 0;
            if (render.running) render.step();
            capture.step();
        }
    }
};
} // namespace rm
