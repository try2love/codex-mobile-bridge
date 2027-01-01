package io.github.try2love.codexbridge;

import android.app.*;
import android.content.Context;
import android.content.Intent;
import android.os.IBinder;
import org.json.JSONObject;

/** Covers only a user-confirmed transfer. Independent of task notification settings. */
public final class VoiceDownloadService extends Service {
    private static final String CHANNEL = "reader-pack";
    private static final int ID = -17024;
    private static volatile String current;

    static synchronized void begin(Context app, String token) {
        current = token;
        try { app.startForegroundService(new Intent(app, VoiceDownloadService.class)); }
        catch (RuntimeException denied) { current = null; } // The transfer can still run in the foreground.
    }

    static synchronized void end(Context app, String token) {
        if (!token.equals(current)) return;
        current = null;
        app.stopService(new Intent(app, VoiceDownloadService.class));
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        String title = MobileStrings.text(this, "正在下载朗读音色");
        NotificationManager manager = getSystemService(NotificationManager.class);
        NotificationChannel channel = new NotificationChannel(CHANNEL, title, NotificationManager.IMPORTANCE_LOW);
        channel.setShowBadge(false);
        channel.setSound(null, null);
        manager.createNotificationChannel(channel);
        PendingIntent open = PendingIntent.getActivity(this, ID, new Intent(this, MainActivity.class),
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        Notification.Builder builder = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(getResources().getIdentifier("ic_notification", "drawable", getPackageName()))
                .setOngoing(true).setOnlyAlertOnce(true).setContentTitle(title).setContentIntent(open);
        try { startForeground(ID, builder.setProgress(0,0,true).build()); }
        catch (RuntimeException denied) { stopSelf(startId); return START_NOT_STICKY; }
        String token = current;
        if (token == null) stopSelf(startId);
        else new Thread(() -> {
            int previous = -1;
            try {
                while (token.equals(current)) {
                    Thread.sleep(1500);
                    if (!token.equals(current)) return;
                    JSONObject info = VoiceModel.call(this, new JSONObject().put("op","progress"));
                    long total = info.optLong("total");
                    if (total <= 0) continue;
                    int percent = (int)Math.min(100, info.optLong("received") * 100 / total);
                    if (percent != previous && token.equals(current)) {
                        manager.notify(ID, builder.setProgress(100,percent,false).build());
                        previous = percent;
                    }
                }
            } catch (Exception | LinkageError ignored) {}
        }, "voice-progress").start();
        return START_NOT_STICKY;
    }

    @Override public void onTimeout(int startId, int type) { stopSelf(startId); }
    @Override public IBinder onBind(Intent intent) { return null; }
}
