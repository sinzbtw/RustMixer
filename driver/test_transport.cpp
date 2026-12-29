// SPDX-License-Identifier: MIT
// Synthetic byte patterns for the host test only. No playback or device access.
#include "transport.h"
#include <cassert>

int main() {
    unsigned char in[480 * rm::FrameBytes], out[256 * rm::FrameBytes]{};
    for (unsigned i = 0; i < sizeof(in); ++i) in[i] = static_cast<unsigned char>(1 + i % 251);
    rm::Cable pair{};
    pair.render = {in, 480, 0, true};
    pair.capture = {out, 256, 0, true};
    pair.advance(10000);
    for (unsigned i = 0; i < 48 * rm::FrameBytes; ++i) assert(in[i] == out[i]);
    pair.advance(10000);
    assert(pair.render.position == 48 && pair.capture.position == 48);
    for (unsigned i = 1; i <= 90000; ++i) pair.advance(10000 + i);
    assert(pair.render.position == 0 && pair.capture.position == 224);
    for (unsigned i = 0; i < sizeof(out); ++i)
        assert(out[i] == in[(i < 224 * rm::FrameBytes ? 256 * rm::FrameBytes : 0) + i]);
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
    unsigned char wrapped[rm::FrameBytes * 3 + 2]{};
    unsigned char captured[rm::FrameBytes * 8 + 2]{};
    for (auto& b : wrapped) b = 0x28;
    for (auto& b : captured) b = 0xf0;
    shortRing.render = {wrapped + 1, 3, 0, true};
    shortRing.capture = {captured + 1, 8, 0, true};
    shortRing.advance(10000);
    assert(shortRing.lost == 45 && shortRing.capture.position == 0);
    assert(captured[0] == 0xf0 && captured[sizeof(captured) - 1] == 0xf0);
    for (unsigned i = 0; i < 8 * rm::FrameBytes; ++i)
        assert(captured[i + 1] == (i < 5 * rm::FrameBytes ? 0 : 0x28));
    shortRing.advance(1);
    assert(shortRing.lost == 45);
    rm::Cable independent{};
    independent.advance(11000000);
    assert(independent.lost == 0 && independent.render.position == 0);
}
