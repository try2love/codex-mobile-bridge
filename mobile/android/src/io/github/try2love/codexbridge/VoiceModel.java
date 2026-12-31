package io.github.try2love.codexbridge;

import android.content.Context;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import org.json.JSONObject;

/** No page-supplied path, URL, PCM or account is passed to the offline engine. */
final class VoiceModel {
    private static native byte[] invoke(byte[] command, byte[] root);

    static File home(Context app) { return new File(app.getNoBackupFilesDir(), "voice-v1"); }

    static JSONObject call(Context app, JSONObject request) throws Exception {
        CloudNative.loadTransport(app);
        File home = home(app);
        byte[] input = request.toString().getBytes(StandardCharsets.UTF_8);
        try {
            byte[] raw = invoke(input, home.getAbsolutePath().getBytes(StandardCharsets.UTF_8));
            return new JSONObject(new String(raw, StandardCharsets.UTF_8));
        } finally { Arrays.fill(input, (byte)0); }
    }
}
