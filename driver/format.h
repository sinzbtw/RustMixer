// SPDX-License-Identifier: MIT
#pragma once
#include "transport.h"

// Include after the SDK or WDK kernel streaming declarations. Host tests and
// the miniport exercise the same packed PCM parser and reply layout.
namespace rm {
// Fixed buffer for a KeyValuePartialInformation query. The binary payload
// starts at byte 12. Check the outer byte count before reading any header.
struct ProfileReply {
    unsigned titleIndex;
    unsigned type;
    unsigned length;
    ProfileSetting setting;

    bool apply(unsigned bytes, Agreement& format) const {
        return bytes == sizeof(ProfileReply) && type == REG_BINARY && length == sizeof(setting) &&
               format.select(setting);
    }
};
static_assert(sizeof(ProfileReply) == 28);

inline bool decode(PKSDATAFORMAT data, Pcm& pcm) {
    if (!data || data->FormatSize < sizeof(KSDATAFORMAT) + sizeof(WAVEFORMATEX) ||
        data->MajorFormat != KSDATAFORMAT_TYPE_AUDIO ||
        data->SubFormat != KSDATAFORMAT_SUBTYPE_PCM ||
        data->Specifier != KSDATAFORMAT_SPECIFIER_WAVEFORMATEX) return false;
    const auto& f = reinterpret_cast<PKSDATAFORMAT_WAVEFORMATEX>(data)->WaveFormatEx;
    pcm = {f.nSamplesPerSec, f.nChannels, f.wBitsPerSample};
    if (!pcm.accepts(f.nBlockAlign, f.nAvgBytesPerSec) ||
        (data->SampleSize && data->SampleSize != pcm.bytes())) return false;
    if (f.wFormatTag == WAVE_FORMAT_PCM) return f.cbSize == 0;
    if (f.wFormatTag != WAVE_FORMAT_EXTENSIBLE ||
        f.cbSize != sizeof(WAVEFORMATEXTENSIBLE) - sizeof(WAVEFORMATEX) ||
        data->FormatSize < sizeof(KSDATAFORMAT) + sizeof(WAVEFORMATEXTENSIBLE))
        return false;
    const auto& ext = reinterpret_cast<const WAVEFORMATEXTENSIBLE&>(f);
    return ext.SubFormat == KSDATAFORMAT_SUBTYPE_PCM && ext.Samples.wValidBitsPerSample == pcm.bits &&
        ext.dwChannelMask == static_cast<DWORD>(pcm.channels == 1 ? KSAUDIO_SPEAKER_MONO : KSAUDIO_SPEAKER_STEREO);
}

inline void describe(KSDATARANGE_AUDIO& range, Pcm pcm) {
    range.DataRange = {sizeof(range), 0, pcm.bytes(), 0, KSDATAFORMAT_TYPE_AUDIO,
        KSDATAFORMAT_SUBTYPE_PCM, KSDATAFORMAT_SPECIFIER_WAVEFORMATEX};
    range.MaximumChannels = pcm.channels;
    range.MinimumBitsPerSample = range.MaximumBitsPerSample = pcm.bits;
    range.MinimumSampleFrequency = range.MaximumSampleFrequency = pcm.rate;
}

inline bool contains(PKSDATARANGE client, Pcm pcm) {
    if (!client || client->FormatSize < sizeof(KSDATARANGE_AUDIO) || !pcm.valid()) return false;
    constexpr GUID wildcard{};
    if ((client->MajorFormat != KSDATAFORMAT_TYPE_AUDIO && client->MajorFormat != wildcard) ||
        (client->SubFormat != KSDATAFORMAT_SUBTYPE_PCM && client->SubFormat != wildcard) ||
        (client->Specifier != KSDATAFORMAT_SPECIFIER_WAVEFORMATEX && client->Specifier != wildcard))
        return false;
    const auto range = reinterpret_cast<PKSDATARANGE_AUDIO>(client);
    return range->MaximumChannels >= pcm.channels && range->MinimumBitsPerSample <= pcm.bits &&
        range->MaximumBitsPerSample >= pcm.bits && range->MinimumSampleFrequency <= pcm.rate &&
        range->MaximumSampleFrequency >= pcm.rate &&
        (!client->SampleSize || client->SampleSize == pcm.bytes());
}

inline void makeFormat(KSDATAFORMAT_WAVEFORMATEX& result, const KSDATARANGE_AUDIO& range, Pcm pcm) {
    result.DataFormat = range.DataRange;
    result.DataFormat.FormatSize = sizeof(result);
    result.WaveFormatEx = {WAVE_FORMAT_PCM, static_cast<WORD>(pcm.channels), pcm.rate,
        pcm.perSecond(), static_cast<WORD>(pcm.bytes()), static_cast<WORD>(pcm.bits), 0};
}
} // namespace rm
