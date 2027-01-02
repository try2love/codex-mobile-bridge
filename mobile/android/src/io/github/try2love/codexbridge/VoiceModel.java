package io.github.try2love.codexbridge;

import android.content.Context;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import org.json.JSONObject;

/** No page-supplied path, URL, PCM or account is passed to the offline engine. */
final class VoiceModel {
    private static native byte[] invoke(byte[] command, byte[] root, boolean audio);

    static File home(Context app) { return new File(app.getNoBackupFilesDir(), "voice-v1"); }

    static JSONObject call(Context app, JSONObject request) throws Exception {
        return new JSONObject(new String(run(app, request, false), StandardCharsets.UTF_8));
    }

    static byte[] render(Context app, String voice, String phrase) throws Exception {
        return run(app, new JSONObject().put("op","pronounce").put("voice",voice)
            .put("text",phrase).put("speed",1).put("pitch",1), true);
    }

    private static byte[] run(Context app, JSONObject request, boolean audio) throws Exception {
        CloudNative.loadTransport(app);
        File home = home(app);
        byte[] input = request.toString().getBytes(StandardCharsets.UTF_8);
        try {
            return invoke(input, home.getAbsolutePath().getBytes(StandardCharsets.UTF_8), audio);
        } finally { Arrays.fill(input, (byte)0); }
    }
}
