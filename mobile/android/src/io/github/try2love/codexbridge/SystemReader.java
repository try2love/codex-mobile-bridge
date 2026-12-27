package io.github.try2love.codexbridge;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import android.speech.tts.Voice;
import org.json.JSONObject;
import java.util.Locale;
import java.util.Set;

/** One foreground phrase at a time, using an already installed local system voice. */
final class SystemReader {
    interface Result { void send(String id, String status); }
    private final Context context;
    private final Result result;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable idle = this::close;
    private TextToSpeech engine;
    private String current, text, language, utterance, selectedLanguage;
    private float rate;
    private int generation;
    private long sequence;
    private boolean ready, warming;

    SystemReader(Context owner, Result result) {
        context = owner.getApplicationContext();
        this.result = result;
    }

    boolean command(String raw) {
        if (raw == null || raw.length() > 4096) return false;
        try {
            JSONObject args = new JSONObject(raw);
            String id = args.getString("id");
            if (!id.matches("[0-9]{1,20}")) return false;
            if ("cancel".equals(args.getString("op"))) {
                if (id.equals(current)) cancel();
                return true;
            }
            String phrase = args.getString("text"), lang = args.getString("lang");
            double speed = args.getDouble("rate");
            if (!"play".equals(args.getString("op")) || !lang.matches("[a-zA-Z]{2,3}(-[a-zA-Z]{2,4})?")
                    || phrase.length() > 512 || phrase.trim().isEmpty() || !Double.isFinite(speed)
                    || speed < .75 || speed > 2) return false;
            cancel();
            main.removeCallbacks(idle);
            current = id;
            text = phrase;
            language = lang;
            rate = (float)speed;
            if (engine == null) {
                int ticket = ++generation;
                engine = new TextToSpeech(context, status -> main.post(() -> {
                    if (ticket != generation || engine == null) return;
                    if (status != TextToSpeech.SUCCESS) {
                        complete(current, "error");
                        close();
                        return;
                    }
                    ready = true;
                    engine.setOnUtteranceProgressListener(new UtteranceProgressListener() {
                        @Override public void onStart(String id) {
                            main.post(() -> { if (id.equals(utterance)) text = null; });
                        }
                        @Override public void onDone(String id) { main.post(() -> progress(id, "end")); }
                        @Override public void onError(String id) { main.post(() -> progress(id, "error")); }
                        @Override public void onStop(String id, boolean interrupted) {
                            main.post(() -> progress(id, "interrupted"));
                        }
                    });
                    if (current != null) speak(true);
                }));
            } else if (ready) speak(false);
            return true;
        } catch (Exception invalid) {
            return false;
        }
    }

    private static boolean local(Voice voice) {
        return voice != null && !voice.isNetworkConnectionRequired() && (voice.getFeatures() == null ||
            !voice.getFeatures().contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED));
    }

    private Voice choose() {
        Locale target = Locale.forLanguageTag(language);
        Voice preferred = engine.getDefaultVoice();
        if (local(preferred) && preferred.getLocale().getLanguage().equals(target.getLanguage())) return preferred;
        Set<Voice> voices = engine.getVoices();
        Voice selected = null;
        if (voices != null) for (Voice candidate : voices) {
            if (!local(candidate) || !candidate.getLocale().getLanguage().equals(target.getLanguage())) continue;
            if (target.equals(candidate.getLocale())) return candidate;
            if (selected == null || candidate.getQuality() > selected.getQuality()) selected = candidate;
        }
        return selected != null ? selected : local(preferred) ? preferred : null;
    }

    // A cold engine may connect before the local voice is ready. Only retry before
    // the first start callback. A new utterance id rejects any late callbacks.
    private void speak(boolean first) {
        warming = first;
        String id = utterance = Long.toString(++sequence);
        String failure = "error";
        try {
            boolean selected = language.equals(selectedLanguage) && local(engine.getVoice());
            if (!selected) {
                Voice voice = choose();
                if (voice == null) failure = "noVoice";
                else selected = engine.setVoice(voice) == TextToSpeech.SUCCESS && local(engine.getVoice());
                selectedLanguage = selected ? language : null;
            }
            if (selected && engine.setSpeechRate(rate) == TextToSpeech.SUCCESS
                    && engine.speak(text, TextToSpeech.QUEUE_FLUSH, null, id) == TextToSpeech.SUCCESS) return;
        } catch (RuntimeException ignored) {}
        String reason = failure;
        main.post(() -> progress(id, reason));
    }

    private void progress(String id, String status) {
        if (!id.equals(utterance)) return;
        utterance = null;
        if (warming && text != null && ("error".equals(status) || "noVoice".equals(status))) {
            long ticket = sequence;
            main.postDelayed(() -> {
                if (current != null && sequence == ticket && ready) speak(false);
            }, 600);
            return;
        }
        complete(current, status);
    }

    private void complete(String id, String state) {
        if (id == null || !id.equals(current)) return;
        current = text = utterance = null;
        main.postDelayed(idle, 15000);
        result.send(id, state);
    }

    private void cancel() {
        if (current == null) return;
        current = text = utterance = null;
        if (engine != null) try { engine.stop(); } catch (RuntimeException ignored) {}
        main.postDelayed(idle, 15000);
    }

    void close() {
        generation++;
        cancel();
        main.removeCallbacks(idle);
        ready = false;
        selectedLanguage = null;
        if (engine != null) {
            try { engine.shutdown(); } catch (RuntimeException ignored) {}
            engine = null;
        }
    }
}
