// Keep the vendor ABI on the C side. Paths come only from the verified
// catalog. No model, path or callback is supplied by a WebView.
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <sherpa-onnx/c-api/c-api.h>

const SherpaOnnxOfflineTts *cmb_reader_create(int kind, const char *model,
        const char *tokens, const char *lexicon, const char *voices,
        const char *rules, const char *decoder, const char *vocoder) {
    SherpaOnnxOfflineTtsConfig config = {0};
    config.model.provider = "cpu";
    config.model.num_threads = 2;
    config.max_num_sentences = 1;
    config.silence_scale = 1;
    config.rule_fsts = rules;
    switch (kind) {
    case 1:
        config.model.vits.model = model;
        config.model.vits.tokens = tokens;
        config.model.vits.lexicon = lexicon;
        config.model.vits.noise_scale = .667f;
        config.model.vits.noise_scale_w = .8f;
        config.model.vits.length_scale = 1;
        break;
    case 2:
        config.model.kokoro.model = model;
        config.model.kokoro.tokens = tokens;
        config.model.kokoro.lexicon = lexicon;
        config.model.kokoro.voices = voices;
        config.model.kokoro.length_scale = 1;
        break;
    case 3:
        config.model.zipvoice.encoder = model;
        config.model.zipvoice.decoder = decoder;
        config.model.zipvoice.vocoder = vocoder;
        config.model.zipvoice.tokens = tokens;
        break;
    default:
        return NULL;
    }
    return SherpaOnnxCreateOfflineTts(&config);
}

// Estimate upper harmonics from waveform differences. Cap individual
// 20 ms frames so isolated sibilants cannot set the tone of a whole phrase.
static float brightness(const float *x, int n, int rate) {
    const int width = rate / 50;
    if (width < 2 || n < width) return 0;
    double weight = 0, total = 0;
    for (int end = width; end <= n; end += width) {
        float power = 0, detail = 0;
        for (int i = end - width + 1; i < end; ++i) {
            float delta = x[i] - x[i-1];
            power += x[i] * x[i];
            detail += delta * delta;
        }
        if (power > 0) {
            total += power * fminf(.4f, sqrtf(detail / power) * (rate / 24000.f));
            weight += power;
        }
    }
    return weight > 0 ? (float)(total / weight) : 0;
}

// Keep one gain for the whole take, including both sides of a language
// change. Limit first-difference emphasis on bright signals.
static int reference_pcm(const float *audio, int n, int16_t *samples,
        int rate, float target) {
    double power = 0, detail = 0;
    float previous = 0;
    for (int i = 0; i < n; ++i) {
        float x = audio[i], delta = x - previous;
        power += (double)x * x;
        detail += (double)delta * delta;
        previous = x;
    }
    if (!isfinite(power) || power <= 0) return 0;
    // At 24 kHz, cap the first-difference boost and leave bright voices alone.
    double lift = fmin(.5, fmax(0, 3 * (.49 - sqrt(detail / power))));
    double adjusted = power + lift * ((1 + lift) * detail + (double)previous * previous);
    float gain = (float)fmin(2.4, fmax(.64, .14 * sqrt(n / adjusted)));
    // A broad boost around 2.7 kHz restores definition without lifting
    // the entire treble range. Back off when the result is already bright.
    float tone = target > .16f ? brightness(audio, n, rate) : 0;
    float ceiling = fminf(.8f, 8 * (target - .16f));
    float mix = fmaxf(0, fminf(ceiling, .4f + 4 * (target - tone)));
    float w = 6.2831853f * 2700 / rate, a = sinf(w) / (2 * .9f);
    float b = a / (1 + a), c = 2 * cosf(w) / (1 + a), d = (a - 1) / (1 + a);
    float older = 0, y1 = 0, y2 = 0;
    // Approximate the change in level from the band gain before limiting.
    gain /= sqrtf(1 + mix * (2 + mix) * tone * tone);
    previous = 0;
    for (int i = 0; i < n; ++i) {
        float x = audio[i];
        float band = b * (x - older) + c * y1 + d * y2;
        float value = gain * (x + (float)lift * (x - previous) + mix * band);
        older = previous;
        y2 = y1;
        y1 = band;
        previous = x;
        if (!isfinite(value)) return 0;
        // A soft knee leaves headroom for consonant peaks before PCM conversion.
        float excess = fabsf(value) - .77f;
        if (excess > 0) value = copysignf(.77f + excess / (1 + excess / .19f), value);
        samples[i] = (int16_t)(value * 32767);
    }
    return n;
}

int cmb_reader_phrase(const SherpaOnnxOfflineTts *reader, const char *text,
        int speaker, const float *reference, int length, int rate,
        const char *const *phones, const int32_t *counts, int steps,
        int16_t *samples, int capacity, int *sample_rate) {
    if (!reader || speaker < 0 || (speaker && speaker >= SherpaOnnxOfflineTtsNumSpeakers(reader)))
        return 0;
    SherpaOnnxGenerationConfig config = {0};
    config.speed = 1;
    config.silence_scale = 1;
    config.sid = speaker;
    if (length > 0) {
        config.reference_audio = reference;
        config.reference_audio_len = length;
        config.reference_sample_rate = rate;
        // The API still requires a nonempty caption. In token mode the two
        // sequences contain the actual reference and target pronunciations.
        config.reference_text = text;
        config.tokens = phones;
        config.tokens_lens = counts;
        config.tokens_num_sentences = 2;
        config.num_steps = steps;
        // In token mode this threshold counts phones, not Chinese characters.
        config.extra = "{\"min_words_in_sentence\":30,\"guidance_scale\":2.0}";
    }
    const SherpaOnnxGeneratedAudio *audio =
        SherpaOnnxOfflineTtsGenerateWithConfig(reader, text, &config, NULL, NULL);
    if (!audio) return 0;
    int n = 0;
    if (audio->samples && audio->n > 0 && audio->n <= capacity &&
            audio->sample_rate >= 16000 && audio->sample_rate <= 48000) {
        *sample_rate = audio->sample_rate;
        n = audio->n;
        if (length > 0) {
            n = reference_pcm(audio->samples, n, samples, *sample_rate,
                    brightness(reference, length, rate));
        } else {
            for (int i = 0; i < n; i++) {
                float value = audio->samples[i];
                if (!isfinite(value)) { n = 0; break; }
                if (value > 1) value = 1;
                if (value < -1) value = -1;
                samples[i] = (int16_t)(value * 32767);
            }
        }
    }
    SherpaOnnxDestroyOfflineTtsGeneratedAudio(audio);
    return n;
}

void cmb_reader_destroy(const SherpaOnnxOfflineTts *reader) {
    SherpaOnnxDestroyOfflineTts(reader);
}
