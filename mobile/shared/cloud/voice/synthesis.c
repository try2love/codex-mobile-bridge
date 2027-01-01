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

int cmb_reader_phrase(const SherpaOnnxOfflineTts *reader, const char *text,
        int speaker, const float *reference, int length, int rate,
        const char *const *phones, const int32_t *counts,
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
        // In token mode this threshold counts phones, not Chinese characters.
        // Match the previous 15-character minimum without halving the steps.
        config.num_steps = 2;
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
        for (int i = 0; i < n; i++) {
            float value = audio->samples[i];
            if (!isfinite(value)) { n = 0; break; }
            if (value > 1) value = 1;
            if (value < -1) value = -1;
            samples[i] = (int16_t)(value * 32767);
        }
    }
    SherpaOnnxDestroyOfflineTtsGeneratedAudio(audio);
    return n;
}

void cmb_reader_destroy(const SherpaOnnxOfflineTts *reader) {
    SherpaOnnxDestroyOfflineTts(reader);
}
