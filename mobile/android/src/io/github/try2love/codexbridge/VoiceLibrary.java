package io.github.try2love.codexbridge;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.OutputStream;
import java.io.InputStream;
import java.util.UUID;
import java.util.function.BooleanSupplier;
import org.json.JSONArray;
import org.json.JSONObject;

/** Document selection stays native. The web document receives only library metadata. */
final class VoiceLibrary {
    interface Events { void send(String id, String kind, String data); }
    static final int PICK = 48;
    private final MainActivity owner;
    private final BooleanSupplier current;
    private final Events events;
    private String action;
    private JSONObject awaiting;
    private Runnable resume;
    private String transfer;
    private boolean waiting;

    VoiceLibrary(MainActivity owner, BooleanSupplier current, Events events) {
        this.owner = owner;
        this.current = current;
        this.events = events;
    }

    boolean command(String value, boolean tapped) {
        if (value == null || value.length() > 525000 || !current.getAsBoolean()) return false;
        if (value.startsWith("pack:") && value.length() > 38 && value.charAt(37) == ':')
            return step(value.substring(5,37),value.substring(38));
        if (value.length() > 4096) return false;
        try {
            JSONObject args = new JSONObject(value);
            String id = args.getString("id"), op = args.getString("op");
            if (!id.matches("[0-9a-f]{32}")) return false;
            if (op.equals("cancel")) { cancel(id); return true; }
            return (op.equals("library") || tapped) && start(args);
        } catch (Exception invalid) { return false; }
    }

    private boolean start(JSONObject item) {
        String id = item.optString("id");
        String op = item.optString("op");
        if ("library".equals(op)) {
            submit(id, item, null);
            return true;
        }
        if (action != null) return false;
        String message;
        switch (op) {
            case "acquire": message = "将音色下载到本机？优先通过网关获取，必要时手机会直接下载基础包。"; break;
            case "erase": message = "从本机删除这个音色或基础包？"; break;
            case "import": message = "选择语音包或有权使用的音色文件。文件只在本机处理。"; break;
            case "export": message = "将音色导出为 ZIP 文件？"; break;
            default: return false;
        }
        action = id;
        new AlertDialog.Builder(owner)
            .setMessage(owner.L(message))
            .setPositiveButton(android.R.string.ok, (dialog, which) -> {
                if (!id.equals(action) || !current.getAsBoolean()) { cancel(id); return; }
                if (!op.equals("import") && !op.equals("export")) { submit(id, item, null); return; }
                awaiting = item;
                Intent intent = op.equals("export")
                        ? new Intent(Intent.ACTION_CREATE_DOCUMENT).setType("application/zip")
                            .putExtra(Intent.EXTRA_TITLE, "voice.zip")
                        : new Intent(Intent.ACTION_OPEN_DOCUMENT).setType("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                intent.addCategory(Intent.CATEGORY_OPENABLE);
                try { owner.startActivityForResult(intent, PICK); }
                catch (RuntimeException e) { finish(id, "error"); }
            })
            .setNegativeButton(android.R.string.cancel, (dialog, which) -> finish(id, "cancelled"))
            .setOnCancelListener(dialog -> finish(id, "cancelled")).show();
        return true;
    }

    void picked(int result, Intent data) {
        JSONObject item = awaiting;
        if (item == null) return;
        awaiting = null;
        String id = item.optString("id");
        Intent selection = result == Activity.RESULT_OK ? data : null;
        resume = () -> {
            ClipData clip = selection == null ? null : selection.getClipData();
            if (clip != null && clip.getItemCount() > 1) {
                if (clip.getItemCount() != 2 || !"import".equals(item.optString("op"))) finish(id, "pair");
                else if (clip.getItemAt(0).getUri() == null || clip.getItemAt(1).getUri() == null) finish(id, "pair");
                else submit(id, item, clip.getItemAt(0).getUri(), clip.getItemAt(1).getUri());
                return;
            }
            Uri uri = selection == null ? null : selection.getData();
            if (uri == null && clip != null && clip.getItemCount() == 1) uri = clip.getItemAt(0).getUri();
            if (uri == null || !"content".equals(uri.getScheme())) finish(id, "cancelled");
            else submit(id, item, uri);
        };
        resume();
    }

    void resume() {
        // The next step uses a foreground-only WebView prompt. A notification
        // shade can obscure the window without pausing the Activity.
        if (resume != null && current.getAsBoolean() && owner.hasWindowFocus()) {
            Runnable task = resume;
            resume = null;
            task.run();
        }
    }

    void cancel(String id) {
        if (id != null && !id.equals(action)) return;
        if (transfer != null) discard(transfer);
        transfer = null;
        waiting = false;
        awaiting = null;
        action = null;
        resume = null;
    }

    private void finish(String id, String state) {
        if (!id.equals(action)) return;
        cancel(id);
        events.send(id, "result", "{\"state\":\""+state+"\"}");
    }

    private void discard(String token) {
        Context app = owner.getApplicationContext();
        new Thread(() -> {
            try { VoiceModel.call(app, new JSONObject().put("op","discard").put("token",token)); }
            catch (Exception | LinkageError ignored) {}
        }, "voice-discard").start();
    }

    boolean step(String id, String payload) {
        if (!id.equals(action) || !waiting || transfer == null || !current.getAsBoolean()) return false;
        try {
            waiting = false;
            submit(id, new JSONObject().put("op","step").put("payload",payload), null);
            return true;
        } catch (Exception invalid) { finish(id, "error"); return false; }
    }

    private static void copy(InputStream in, OutputStream out, int remaining) throws java.io.IOException {
        byte[] bytes = new byte[65536];
        for (int count; (count = in.read(bytes)) > 0;) {
            if ((remaining -= count) < 0) throw new java.io.IOException();
            out.write(bytes, 0, count);
        }
    }

    private static void copySelected(Context app, Uri uri, File target, boolean pair) throws java.io.IOException {
        if (!target.createNewFile()) throw new java.io.IOException();
        try (InputStream in = app.getContentResolver().openInputStream(uri);
             FileOutputStream out = new FileOutputStream(target)) {
            copy(in, out, (pair ? 4 : 180) * 1024 * 1024);
        }
    }

    private void submit(String id, JSONObject item, Uri uri) {
        submit(id,item,uri,null);
    }

    private static void external(Context app, Uri uri) throws java.io.IOException {
        if (uri == null || !"content".equals(uri.getScheme())) throw new java.io.IOException();
        android.content.pm.ProviderInfo provider =
            app.getPackageManager().resolveContentProvider(uri.getAuthority(), 0);
        if (provider == null || provider.applicationInfo.uid == android.os.Process.myUid())
            throw new java.io.IOException();
    }

    private static String label(Context app, Uri uri) throws java.io.IOException {
        try (Cursor c = app.getContentResolver().query(uri,new String[]{OpenableColumns.DISPLAY_NAME},null,null,null)) {
            if (c == null || !c.moveToFirst() || c.isNull(0)) throw new java.io.IOException();
            return c.getString(0);
        }
    }

    private void submit(String id, JSONObject item, Uri uri, Uri companion) {
        Context app = owner.getApplicationContext();
        String op = item.optString("op");
        boolean begin = "acquire".equals(op);
        boolean inspect = "import".equals(op);
        boolean export = "export".equals(op);
        if (begin || inspect || export) transfer = UUID.randomUUID().toString().replace("-", "");
        String session = op.equals("library") ? null : transfer;
        boolean background = begin && item.has("background");
        if (background) VoiceDownloadService.begin(app,session);
        new Thread(() -> {
            String result;
            File input = null, other = null;
            try {
                JSONObject command = new JSONObject().put("op", begin ? "begin" : inspect ? "inspect" : op);
                if (session != null) command.put("token",session);
                if ("step".equals(op)) command.put("payload",item.getString("payload"));
                if (export || "erase".equals(op)) command.put("item", item.getString("item"));
                if (begin) command.put("base", item.getString("base"));
                if (background) command.put("background",item.getString("background"));
                if (uri != null) {
                    external(app,uri);
                    String token = session;
                    File home = VoiceModel.home(app);
                    if (!home.isDirectory() && !home.mkdirs()) throw new java.io.IOException();
                    input = new File(home,(export ? "outbox-" : "inbox-")+token);
                    if (companion != null) {
                        external(app,companion);
                        command.put("pair",new JSONArray().put(label(app,uri)).put(label(app,companion)));
                        other = new File(home,"inbox-"+token+"-pair");
                    }
                    if (!export) {
                        copySelected(app,uri,input,companion != null);
                        if (other != null) copySelected(app,companion,other,true);
                    }
                }
                JSONObject response = VoiceModel.call(app, command);
                if (op.equals("library") && item.optBoolean("system")) response.put("system", SystemReader.speakers(app));
                if (export && "exported".equals(response.optString("state"))) {
                    try (InputStream in = new FileInputStream(input);
                         OutputStream out = app.getContentResolver().openOutputStream(uri)) {
                        copy(in, out, 180 * 1024 * 1024);
                    }
                }
                result = response.toString();
            } catch (Exception | LinkageError failure) {
                result = "{\"state\":\"error\"}";
            } finally {
                if (background) VoiceDownloadService.end(app,session);
                if (input != null) input.delete();
                if (other != null) other.delete();
            }
            String response = result;
            owner.runOnUiThread(() -> {
                if (op.equals("library")) { events.send(id, "result", response); return; }
                if (!id.equals(action) || session != null && !session.equals(transfer)) {
                    if (session != null) discard(session);
                    return;
                }
                resume = () -> {
                    String state = "";
                    try { state = new JSONObject(response).optString("state"); } catch (Exception ignored) {}
                    waiting = session != null && (state.equals("transfer") || state.equals("details"));
                    if (!waiting) { transfer = null; cancel(id); }
                    events.send(id, waiting ? "next" : "result", response);
                };
                resume();
            });
        }, "voice-library").start();
    }
}
