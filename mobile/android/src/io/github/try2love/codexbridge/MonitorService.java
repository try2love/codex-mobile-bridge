package io.github.try2love.codexbridge;

import android.app.*;
import android.content.*;
import android.content.pm.ServiceInfo;
import android.net.*;
import android.os.*;

/** Owns the user-selected foreground service; inbox state belongs to the receiver. */
public final class MonitorService extends Service {
  static volatile boolean visible;
  private static volatile MonitorService service;
  private static final int ONGOING = -17021;
  private final Handler main = new Handler(Looper.getMainLooper());
  private NotificationReceiver receiver;
  private ConnectivityManager network;
  private volatile boolean foreground;
  private String foregroundText;
  private boolean destroyed;

  static boolean backgroundRunning() { MonitorService current = service; return current != null && current.foreground; }

  static java.util.Map<String,NotificationReceiver.Status> connectionStates() {
    MonitorService current=service;
    return current==null||current.receiver==null?java.util.Collections.emptyMap():current.receiver.connectionStates();
  }

  static void setVisible(boolean value) {
    if(value&&!visible&&!backgroundRunning())CloudNotificationSources.retry();
    visible = value;
    ComputerNotifications.stale();
    refresh();
  }

  static void bindingsChanged() { ComputerNotifications.clear(); refresh(); }
  static void retrySources() { CloudNotificationSources.retry();refresh(); }
  static void refreshAppUpdates() {
    MonitorService current=service;
    if(current!=null)current.main.post(()->{if(!current.destroyed){current.configure();current.receiver.reconnect();}});
  }

  static void refresh() {
    MonitorService current = service;
    if (current != null) current.main.post(() -> {
      if (!current.destroyed) { current.configure(); current.receiver.refresh(); }
    });
  }

  static boolean startBackground(Context context) {
    // A saved opt-in can outlive the OS permission. Starting a foreground
    // service commits us to promoting it even while the Activity is bound.
    if (!backgroundEnabled(context)) return true;
    try {
      context.startForegroundService(new Intent(context, MonitorService.class));
      return true;
    } catch (RuntimeException denied) {
      context.getSharedPreferences("bridge", 0).edit().putBoolean("backgroundNotifications", false).apply();
      refresh();
      return false;
    }
  }

  private static boolean backgroundEnabled(Context context) {
    SharedPreferences prefs = context.getSharedPreferences("bridge", 0);
    return prefs.getBoolean("backgroundNotifications", false)
        && (prefs.getBoolean("alerts", false) || prefs.getBoolean(AppUpdateNotifications.ENABLED, true))
        && ((NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE)).areNotificationsEnabled();
  }

  private final CloudNetworkRecovery cloudNetwork = new CloudNetworkRecovery();
  private final Runnable recoverNetwork = () -> {
    if (destroyed || !cloudNetwork.consume()) return;
    CloudDiagnostics.record("network.recover","start",0);
    CloudNative.networkChanged();
    // Existing local notification grants reconnect over HTTPS and reauthorize
    // there. A directory refresh must not retire them during a network outage.
    if (CloudNotificationSources.all().isEmpty()) { CloudNotificationSources.retry();configure(); }
    receiver.reconnect();
    CloudDiagnostics.record("network.recover","dispatched",0);
  };
  private void scheduleNetworkRecovery() {
    main.removeCallbacks(recoverNetwork);main.postDelayed(recoverNetwork,200);
  }
  private final ConnectivityManager.NetworkCallback networkCallback = new ConnectivityManager.NetworkCallback() {
    @Override public void onAvailable(Network value) {
      CloudDiagnostics.record("network.available","callback",0);
      main.post(() -> { if (!destroyed && cloudNetwork.available(value.toString())) scheduleNetworkRecovery(); });
    }
    @Override public void onLost(Network value) {
      CloudDiagnostics.record("network.lost","callback",0);
      main.post(() -> { if (!destroyed && cloudNetwork.lost(value.toString())) { main.removeCallbacks(recoverNetwork);receiver.reconnect(); } });
    }
    @Override public void onCapabilitiesChanged(Network value,NetworkCapabilities capabilities) {
      boolean validated=capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED);
      int transports=(capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)?1:0)
          |(capabilities.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)?2:0)
          |(capabilities.hasTransport(NetworkCapabilities.TRANSPORT_VPN)?4:0)
          |(capabilities.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)?8:0);
      CloudDiagnostics.record("network.capabilities","validated="+validated+",transports="+transports,0);
      main.post(() -> { if (!destroyed && cloudNetwork.capabilities(value.toString(),validated,transports)) scheduleNetworkRecovery(); });
    }
  };

  @Override public void onCreate() {
    super.onCreate();
    DirectTransport.initialize(this);
    CloudDiagnostics.initialize(this);
    receiver = new NotificationReceiver(this, () -> main.post(() -> {
      if (!destroyed && foreground) promote();
    }));
    service = this;
    network = (ConnectivityManager) getSystemService(CONNECTIVITY_SERVICE);
    network.registerDefaultNetworkCallback(networkCallback);
    configure();
  }

  @Override public int onStartCommand(Intent intent, int flags, int startId) {
    SharedPreferences prefs = getSharedPreferences("bridge", 0);
    if (intent != null && "pause".equals(intent.getAction()))
      prefs.edit().putBoolean("backgroundNotifications", false).apply();
    if (backgroundEnabled(this)) {
      try { promote(); }
      catch (RuntimeException denied) { prefs.edit().putBoolean("backgroundNotifications", false).apply(); }
    }
    configure();
    if (!foreground) stopSelf(startId);
    return foreground ? START_STICKY : START_NOT_STICKY;
  }

  private void configure() {
    boolean background = backgroundEnabled(this);
    if (!background) {
      if (foreground) { stopForeground(STOP_FOREGROUND_REMOVE); foreground = false; stopSelf(); }
    }
    receiver.configure(visible || foreground, background);
    CloudNotificationSources.configure(this,visible||foreground,()->{if(!destroyed){configure();receiver.refresh();}});
  }

  private void promote() {
    NotificationReceiver.Status status = receiver.status();
    String text = L(statusText(status));
    if (foreground && text.equals(foregroundText)) return;
    String channel = "background-monitor";
    NotificationManager manager = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
    if (manager.getNotificationChannel(channel) == null) {
      NotificationChannel value = new NotificationChannel(channel, L("后台通知"), NotificationManager.IMPORTANCE_LOW);
      value.setSound(null, null);
      value.setShowBadge(false);
      manager.createNotificationChannel(value);
    }
    PendingIntent open = PendingIntent.getActivity(this, ONGOING,
        new Intent(this, MainActivity.class), PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    PendingIntent pause = PendingIntent.getService(this, ONGOING,
        new Intent(this, MonitorService.class).setAction("pause"), PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    Notification notification = new Notification.Builder(this, channel)
        .setSmallIcon(getResources().getIdentifier("ic_notification", "drawable", getPackageName()))
        .setContentTitle(L("后台通知运行中")).setContentText(text)
        .setOngoing(true).setOnlyAlertOnce(true).setVisibility(Notification.VISIBILITY_PUBLIC)
        .setContentIntent(open)
        .addAction(new Notification.Action.Builder(null, L("暂停后台通知"), pause).build()).build();
    if (foreground) manager.notify(ONGOING, notification);
    else if (Build.VERSION.SDK_INT >= 34) startForeground(ONGOING, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
    else startForeground(ONGOING, notification);
    foreground = true;
    foregroundText = text;
  }

  private static String statusText(NotificationReceiver.Status status) {
    switch (status) {
      case RECEIVING: return "正在接收提醒";
      case RETRYING: return "正在重试";
      default: return "请重新登录";
    }
  }

  private String L(String value) { return MobileStrings.text(this, value); }

  @Override public IBinder onBind(Intent intent) { return new Binder(); }

  @Override public void onDestroy() {
    destroyed = true;
    main.removeCallbacks(recoverNetwork);
    if (service == this) service = null;
    network.unregisterNetworkCallback(networkCallback);
    receiver.close();
    CloudNotificationSources.configure(this,false,()->{});
    super.onDestroy();
  }
}
