package io.github.try2love.codexbridge;

import android.content.Context;
import android.media.AudioAttributes;
import android.media.MediaDataSource;
import android.media.MediaPlayer;
import android.media.PlaybackParams;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import android.speech.tts.Voice;
import org.json.JSONArray;
import org.json.JSONObject;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.util.Locale;
import java.util.Set;

/** One foreground phrase at a time. Both synthesis routes use the same transport controls. */
final class SystemReader {
    interface Result { void send(String id, String status, int position, int duration); }
    private final Context context;
    private final Result result;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable idle = this::close;
    private TextToSpeech engine;
    private String current, text, language, utterance, selectedLanguage;
    private MediaPlayer player;
    private MediaPlayer queued;
    private boolean queuedReady;
    private FileInputStream sample;
    private float rate;
    private String pack, following;
    private JSONArray upcoming;
    private static final java.util.concurrent.Executor RENDER = java.util.concurrent.Executors.newSingleThreadExecutor();
    private static final java.util.concurrent.Executor PREFETCH = java.util.concurrent.Executors.newSingleThreadExecutor();
    private static volatile boolean usedPack;

    static void trim(Context owner) {
        if (!usedPack) return;
        usedPack = false;
        Context app = owner.getApplicationContext();
        RENDER.execute(() -> {
            if (usedPack) return;
            try { VoiceModel.call(app, new JSONObject().put("op","standby")); }
            catch (Exception | LinkageError ignored) {}
        });
    }

    private double offset;
    private boolean timed, prepared, paused;
    private final Runnable tick = this::report;
    private int generation;
    private volatile long sequence;
    private boolean ready, warming;

    SystemReader(Context owner, Result result) {
        context = owner.getApplicationContext();
        this.result = result;
    }

    String command(String raw) {
        if (raw == null || raw.length() > 4096) return null;
        try {
            JSONObject args = new JSONObject(raw);
            String id = args.getString("id"), op = args.getString("op");
            if (!id.matches("[0-9]{1,20}")) return null;
            if ("prime".equals(op)) {
                String voice = args.getString("voice"), phrase = args.getString("text");
                if (current != null || !voice.startsWith("pack:user:") || phrase.length() > 280) return null;
                usedPack = true;
                long ticket = ++sequence;
                RENDER.execute(() -> {
                    if (ticket == sequence) prepare("prime", voice, phrase);
                });
                return "queued";
            }
            if ("cancel".equals(op)) {
                if (id.equals(current)) cancel();
                return "queued";
            }
            if (!"play".equals(op)) {
                if (!timed || !id.equals(current)) return null;
                if ("speed".equals(op)) {
                    double speed = args.getDouble("value");
                    if (!validRate(speed)) return null;
                    rate = (float)speed;
                } else if ("pause".equals(op) || "resume".equals(op)) {
                    paused = "pause".equals(op);
                } else if ("seek".equals(op)) {
                    double fraction = args.getDouble("value");
                    if (!validOffset(fraction)) return null;
                    offset = fraction;
                    if (prepared) seek();
                    return "queued";
                } else return null;
                if (prepared) applySpeed();
                return "queued";
            }
            String phrase = args.getString("text"), lang = args.getString("lang");
            double speed = args.getDouble("rate"), fraction = args.optDouble("offset", 0);
            if (!lang.matches("[a-zA-Z]{2,3}(-[a-zA-Z]{2,4})?")
                    || phrase.length() > 512 || phrase.trim().isEmpty() || !validRate(speed)
                    || !validOffset(fraction)) return null;
            String voice = args.optString("voice");
            // Only an exact continuation can claim the silent next player.
            boolean resume = current == null && queued != null && voice.equals(pack) && phrase.equals(following);
            cancel();
            if (!resume) dropQueued();
            main.removeCallbacks(idle);
            current = id;
            timed = args.optBoolean("clock", false);
            offset = fraction;
            paused = false;
            text = phrase;
            language = lang;
            rate = (float)speed;
            pack = voice;
            following = args.optString("next");
            upcoming = new JSONArray().put(args.optString("after"));
            JSONArray more = args.optJSONArray("upcoming");
            if (more != null) for (int i = 0; i < Math.min(4, more.length()); i++)
                upcoming.put(more.opt(i));
            if (resume) {
                player = queued;
                queued = null;
                if (queuedReady) playerReady();
            } else if (pack.startsWith("pack:")) {
                render(pack, phrase, false);
            } else if (engine == null) {
                int ticket = ++generation;
                engine = new TextToSpeech(context, status -> main.post(() -> {
                    if (ticket != generation || engine == null) return;
                    if (status != TextToSpeech.SUCCESS) {
                        if (pack.startsWith("pack:")) { engine.shutdown(); engine = null; return; }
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
                    if (current != null && !pack.startsWith("pack:")) speak(true);
                }));
            } else if (ready) speak(false);
            return timed ? "timed" : "queued";
        } catch (Exception invalid) {
            return null;
        }
    }

    private static boolean validRate(double value) {
        return Double.isFinite(value) && value >= .75 && value <= 2;
    }

    private static boolean validOffset(double value) {
        return Double.isFinite(value) && value >= 0 && value <= 1;
    }

    private static boolean local(Voice voice) {
        return voice != null && !voice.isNetworkConnectionRequired() && (voice.getFeatures() == null ||
            !voice.getFeatures().contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED));
    }

    // Called only by the library worker when the picker opens. A missing or
    // slow system engine must not block the downloaded voices.
    static JSONArray speakers(Context app) {
        JSONArray list = new JSONArray();
        CountDownLatch init = new CountDownLatch(1);
        TextToSpeech tts = null;
        try {
            tts = new TextToSpeech(app.getApplicationContext(), status -> init.countDown());
            Set<Voice> voices = init.await(1200, TimeUnit.MILLISECONDS) ? tts.getVoices() : null;
            if (voices != null) {
                for (Voice voice : voices) {
                    if (!local(voice)) continue;
                    String lang = voice.getLocale().getLanguage();
                    if (!"zh".equals(lang) && !"en".equals(lang)) continue;
                    String name = voice.getName();
                    if (name == null || name.length() > 100) continue;
                    list.put(new JSONObject().put("name", name).put("id", name)
                            .put("lang", voice.getLocale().toLanguageTag()));
                    if (list.length() == 80) break;
                }
            }
        } catch (InterruptedException interrupted) {
            Thread.currentThread().interrupt();
        } catch (Exception unavailable) {
            // Downloaded packs also work on phones without a TTS service.
        } finally {
            if (tts != null) tts.shutdown();
        }
        return list;
    }

    private Voice choose() {
        Locale target = Locale.forLanguageTag(language);
        Voice preferred = engine.getDefaultVoice();
        Set<Voice> voices = engine.getVoices();
        if (pack.startsWith("system:") && voices != null) for (Voice candidate : voices) {
            if (local(candidate) && pack.equals("system:" + candidate.getName())
                    && target.getLanguage().equals(candidate.getLocale().getLanguage())) return candidate;
        }
        if (local(preferred) && preferred.getLocale().getLanguage().equals(target.getLanguage())) return preferred;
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
            String selection = language + ':' + pack;
            boolean selected = selection.equals(selectedLanguage) && local(engine.getVoice());
            if (!selected) {
                Voice voice = choose();
                if (voice == null) failure = "noVoice";
                else selected = engine.setVoice(voice) == TextToSpeech.SUCCESS && local(engine.getVoice());
                selectedLanguage = selected ? selection : null;
            }
            if (selected && engine.setSpeechRate(1f) == TextToSpeech.SUCCESS) {
                synthesize(id);
                return;
            }
        } catch (IOException | RuntimeException ignored) {}
        String reason = failure;
        main.post(() -> progress(id, reason));
    }

    private void progress(String id, String status) {
        if (!id.equals(utterance)) return;
        utterance = null;
        if ("end".equals(status)) {
            FileInputStream input = sample;
            sample = null;
            preparePlayer(input, null, false);
            return;
        }
        releasePlayer();
        if (warming && text != null && ("error".equals(status) || "noVoice".equals(status))) {
            long ticket = sequence;
            main.postDelayed(() -> {
                if (current != null && sequence == ticket && ready) speak(false);
            }, 600);
            return;
        }
        complete(current, status);
    }

    // A TTS engine may accept a rate without applying it. Render one phrase at
    // normal speed and stretch the decoded audio, keeping the pitch unchanged.
    private void synthesize(String id) throws IOException {
        File file = File.createTempFile("reading-", ".wav", context.getCacheDir());
        try {
            sample = new FileInputStream(file);
            if (engine.synthesizeToFile(text, new Bundle(), file, id) != TextToSpeech.SUCCESS)
                throw new IOException();
        } finally {
            // Both readers hold descriptors. No named audio file is retained.
            if (!file.delete()) throw new IOException();
        }
    }

    private void render(String voice, String phrase, boolean ahead) {
        usedPack = true;
        long ticket = ++sequence;
        String id = current;
        JSONArray extra = ahead && voice.startsWith("pack:user:") ? upcoming : null;
        RENDER.execute(() -> {
            if (ticket != sequence) return;
            try {
                byte[] audio = VoiceModel.render(context, voice, phrase);
                if (ticket != sequence) return;
                if (audio == null || audio.length <= 44) throw new IOException();
                main.post(() -> {
                    if (ticket == sequence && id.equals(current)) preparePlayer(null, audio, ahead);
                });
                // Never put a ready player behind a later inference.
                if (extra != null) PREFETCH.execute(() -> {
                    for (int i = 0; ticket == sequence && i < extra.length(); i++) {
                        Object next = extra.opt(i);
                        if (!(next instanceof String)) break;
                        String value = (String) next;
                        if (value.isEmpty() || value.length() > 280 || !prepare("prepare", voice, value)) break;
                    }
                });
            } catch (Exception | LinkageError failure) {
                if (!ahead) main.post(() -> { if (ticket == sequence) complete(id,"noVoice"); });
            }
        });
    }

    private boolean prepare(String op, String voice, String phrase) {
        try { return "prepared".equals(VoiceModel.call(context, new JSONObject().put("op",op)
                .put("voice",voice).put("text",phrase)).optString("state")); }
        catch (Exception | LinkageError ignored) { return false; }
    }

    private static final class AudioSource extends MediaDataSource {
        private final byte[] bytes;
        AudioSource(byte[] bytes) { this.bytes = bytes; }
        @Override public long getSize() { return bytes.length; }
        @Override public int readAt(long position, byte[] out, int offset, int size) {
            if (size == 0) return 0;
            if (position < 0 || position >= bytes.length) return -1;
            int count = Math.min(bytes.length - (int)position, size);
            System.arraycopy(bytes, (int)position, out, offset, count);
            return count;
        }
        @Override public void close() {}
    }

    private void preparePlayer(FileInputStream input, byte[] wave, boolean ahead) {
        try (FileInputStream audioFile = input) {
            MediaPlayer audio = new MediaPlayer();
            if (ahead) {
                queued = audio;
                queuedReady = false;
            } else player = audio;
            audio.setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build());
            if (wave != null) audio.setDataSource(new AudioSource(wave));
            else audio.setDataSource(audioFile.getFD());
            audio.setOnErrorListener((p, what, extra) -> {
                if (p == queued) dropQueued();
                else if (p == player) complete(current, "error");
                return true;
            });
            audio.setOnCompletionListener(p -> { if (p == player) complete(current, "end"); });
            audio.setOnPreparedListener(p -> {
                if (p == queued) queuedReady = true;
                else if (p == player) playerReady();
            });
            audio.prepareAsync();
        } catch (IOException | RuntimeException failure) {
            if (ahead) dropQueued();
            else complete(current, "error");
        }
    }

    private void playerReady() {
        prepared = true;
        if (offset > 0) seek();
        else applySpeed();
        if (current != null && pack.startsWith("pack:") && !following.isEmpty()) render(pack, following, true);
    }

    private void dropQueued() {
        if (queued != null) queued.release();
        queued = null;
        queuedReady = false;
    }

    private void seek() {
        main.removeCallbacks(tick);
        try {
            if (player.isPlaying()) player.pause();
            prepared = false;
            double target = offset;
            player.setOnSeekCompleteListener(p -> {
                if (p != player) return;
                prepared = true;
                if (target != offset) seek();
                else applySpeed();
            });
            player.seekTo((long)((player.getDuration() - 1) * target), MediaPlayer.SEEK_CLOSEST);
        } catch (RuntimeException failure) { complete(current, "error"); }
    }

    private void applySpeed() {
        try {
            if (paused) {
                if (player.isPlaying()) player.pause();
            } else {
                // A nonzero speed also starts a prepared (or paused) player.
                player.setPlaybackParams(new PlaybackParams().setPitch(1f).setSpeed(rate));
                if (!player.isPlaying()) player.start();
            }
            report();
        } catch (RuntimeException failure) { complete(current, "error"); }
    }

    private void report() {
        main.removeCallbacks(tick);
        if (!timed || !prepared || current == null) return;
        try {
            result.send(current, "time", player.getCurrentPosition(), player.getDuration());
            if (!paused) main.postDelayed(tick, 200);
        } catch (RuntimeException failure) { complete(current, "error"); }
    }

    private void releasePlayer() {
        main.removeCallbacks(tick);
        prepared = false;
        if (player != null) {
            player.release();
            player = null;
        }
        if (sample != null) {
            try { sample.close(); } catch (IOException ignored) {}
            sample = null;
        }
    }

    private void complete(String id, String state) {
        if (id == null || !id.equals(current)) return;
        if (!"end".equals(state)) dropQueued();
        current = text = utterance = null;
        releasePlayer();
        main.postDelayed(idle, 15000);
        result.send(id, state, 0, 0);
    }

    private void cancel() {
        if (current == null) return;
        sequence++;
        dropQueued();
        current = text = utterance = null;
        releasePlayer();
        if (engine != null) try { engine.stop(); } catch (RuntimeException ignored) {}
        main.postDelayed(idle, 15000);
    }

    void close() {
        generation++;
        sequence++;
        cancel();
        dropQueued();
        pack = following = null;
        upcoming = null;
        main.removeCallbacks(idle);
        ready = false;
        selectedLanguage = null;
        if (engine != null) {
            try { engine.shutdown(); } catch (RuntimeException ignored) {}
            engine = null;
        }
    }
}
