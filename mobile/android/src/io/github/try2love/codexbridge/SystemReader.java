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
    private String current, text, language;
    private float rate;
    private int generation;
    private boolean ready;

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
                        @Override public void onStart(String id) {}
                        @Override public void onDone(String id) { main.post(() -> complete(id, "end")); }
                        @Override public void onError(String id) { main.post(() -> complete(id, "error")); }
                        @Override public void onStop(String id, boolean interrupted) {
                            main.post(() -> complete(id, "interrupted"));
                        }
                    });
                    if (current != null) speak();
                }));
            } else if (ready) speak();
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

    private void speak() {
        String id = current;
        try {
            Voice choice = choose();
            if (choice != null && engine.setVoice(choice) == TextToSpeech.SUCCESS && local(engine.getVoice())
                    && engine.setSpeechRate(rate) == TextToSpeech.SUCCESS
                    && engine.speak(text, TextToSpeech.QUEUE_FLUSH, null, id) == TextToSpeech.SUCCESS) {
                text = null;
                return;
            }
        } catch (RuntimeException ignored) {}
        main.post(() -> complete(id, "error"));
    }

    private void complete(String id, String state) {
        if (id == null || !id.equals(current)) return;
        current = text = null;
        main.postDelayed(idle, 15000);
        result.send(id, state);
    }

    private void cancel() {
        if (current == null) return;
        current = text = null;
        if (engine != null) try { engine.stop(); } catch (RuntimeException ignored) {}
        main.postDelayed(idle, 15000);
    }

    void close() {
        generation++;
        cancel();
        main.removeCallbacks(idle);
        ready = false;
        if (engine != null) {
            try { engine.shutdown(); } catch (RuntimeException ignored) {}
            engine = null;
        }
    }
}
