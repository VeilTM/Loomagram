package app.vibegram.mobile;

import android.app.ActivityManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.ServiceInfo;
import android.net.ConnectivityManager;
import android.net.Network;
import android.os.Build;
import android.os.IBinder;

import androidx.core.app.NotificationCompat;
import androidx.core.app.NotificationManagerCompat;

import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;

/**
 * Держит с сервером одно тихое соединение и показывает уведомления, пока приложение закрыто.
 * Живёт в своём процессе: интерфейс, закрываясь, завершает свой целиком.
 */
public class PushService extends Service {
    private static final String QUIET = "background";
    private static final String CHANNEL = "messages";
    private static final int ID = 2;

    private volatile Thread worker;
    private volatile HttpURLConnection link;
    private ConnectivityManager.NetworkCallback network;

    static SharedPreferences saved(Context context) {
        return context.getSharedPreferences("push", MODE_PRIVATE);
    }

    static Intent intent(Context context) {
        return new Intent(context, PushService.class);
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        network = new ConnectivityManager.NetworkCallback() {
            @Override
            public void onAvailable(Network now) {
                // сеть сменилась: старое соединение уже мертво, ждать его незачем
                Thread current = worker;
                HttpURLConnection old = link;
                if (old != null) new Thread(old::disconnect).start();
                if (current != null) current.interrupt();
            }
        };
        getSystemService(ConnectivityManager.class).registerDefaultNetworkCallback(network);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String url = intent == null ? null : intent.getStringExtra("url");
        if (url != null) saved(this).edit().putString("url", url).putString("token", intent.getStringExtra("token")).apply();
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(QUIET, "Фоновая связь", NotificationManager.IMPORTANCE_MIN));
        manager.createNotificationChannel(new NotificationChannel(CHANNEL, "Сообщения и звонки", NotificationManager.IMPORTANCE_HIGH));
        Notification note = new NotificationCompat.Builder(this, QUIET)
            .setSmallIcon(android.R.drawable.stat_notify_chat)
            .setContentTitle("Loomagram на связи")
            .setContentText("Чтобы приходили уведомления. Выключается в настройках приложения")
            .setContentIntent(open("/", 0))
            .setPriority(NotificationCompat.PRIORITY_MIN)
            .setOngoing(true)
            .build();
        try {
            if (Build.VERSION.SDK_INT >= 34) startForeground(ID, note, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
            else startForeground(ID, note);
        } catch (RuntimeException error) {
            stopSelf(); // система не разрешила: уведомления придут, когда приложение откроют
            return START_NOT_STICKY;
        }
        // новый вход: слушать надо уже под другим именем
        HttpURLConnection old = link;
        if (url != null && old != null) new Thread(old::disconnect).start();
        if (worker == null) {
            worker = new Thread(this::listen, "push");
            worker.start();
        }
        return START_STICKY;
    }

    private void listen() {
        long wait = 5;
        while (worker == Thread.currentThread()) {
            String url = saved(this).getString("url", "");
            String token = saved(this).getString("token", "");
            if (url.isEmpty() || token == null || token.isEmpty()) break;
            try {
                HttpURLConnection connection = (HttpURLConnection) new URL(url + "/api/push/stream").openConnection();
                link = connection;
                connection.setRequestProperty("Authorization", "Bearer " + token);
                connection.setInstanceFollowRedirects(false);
                connection.setConnectTimeout(20000);
                connection.setReadTimeout(170000); // сервер подаёт голос раз в 80 секунд
                int code = connection.getResponseCode();
                if (code == 401) {
                    if (token.equals(saved(this).getString("token", ""))) break; // вышли из аккаунта
                    continue;
                }
                if (code == 200) {
                    BufferedReader lines = new BufferedReader(new InputStreamReader(connection.getInputStream(), StandardCharsets.UTF_8));
                    for (String line; (line = lines.readLine()) != null; ) {
                        wait = 5;
                        if (!line.isEmpty()) show(new JSONObject(line));
                    }
                }
            } catch (Exception ignored) {
                // связь пропала: попробуем ещё
            } finally {
                HttpURLConnection connection = link;
                link = null;
                if (connection != null) connection.disconnect();
            }
            try {
                Thread.sleep(wait * 1000);
                wait = Math.min(wait * 2, 300);
            } catch (InterruptedException back) {
                wait = 5; // сеть вернулась
            }
        }
        if (worker == Thread.currentThread()) {
            worker = null;
            stopSelf();
        }
    }

    private void show(JSONObject note) {
        if (watching()) return;
        String tag = note.optString("tag");
        Notification built = new NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_notify_chat)
            .setContentTitle(note.optString("title", "Loomagram"))
            .setContentText(note.optString("body"))
            .setStyle(new NotificationCompat.BigTextStyle().bigText(note.optString("body")))
            .setCategory(tag.startsWith("call-") ? NotificationCompat.CATEGORY_CALL : NotificationCompat.CATEGORY_MESSAGE)
            .setContentIntent(open(note.optString("url", "/"), tag.hashCode()))
            .setAutoCancel(true)
            .build();
        try {
            NotificationManagerCompat.from(this).notify(tag, ID + 1, built);
        } catch (SecurityException ignored) {
            // человек не разрешил уведомления
        }
    }

    /** Приложение сейчас на экране: человек всё видит и так. */
    private boolean watching() {
        java.util.List<ActivityManager.RunningAppProcessInfo> running = getSystemService(ActivityManager.class).getRunningAppProcesses();
        if (running == null) return false;
        for (ActivityManager.RunningAppProcessInfo process : running) {
            if (process.processName.equals(getPackageName())) return process.importance == ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND;
        }
        return false;
    }

    private PendingIntent open(String url, int code) {
        Intent intent = new Intent(this, MainActivity.class).putExtra("open", url).setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        return PendingIntent.getActivity(this, code, intent, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    @Override
    public void onDestroy() {
        getSystemService(ConnectivityManager.class).unregisterNetworkCallback(network);
        Thread old = worker;
        worker = null;
        HttpURLConnection connection = link;
        if (connection != null) new Thread(connection::disconnect).start();
        if (old != null) old.interrupt();
        super.onDestroy();
    }

    /** После перезагрузки телефона уведомления должны приходить сразу, а не после первого открытия. */
    public static class Boot extends android.content.BroadcastReceiver {
        @Override
        public void onReceive(Context context, Intent intent) {
            String action = String.valueOf(intent.getAction());
            boolean started = action.equals(Intent.ACTION_BOOT_COMPLETED) || action.equals(Intent.ACTION_MY_PACKAGE_REPLACED);
            if (!started || saved(context).getString("token", "").isEmpty()) return;
            try {
                context.startForegroundService(PushService.intent(context));
            } catch (RuntimeException ignored) {
                // система не дала запуститься из фона
            }
        }
    }

    /** Выключили в настройках или вышли из аккаунта: забываем ключ входа. */
    public static class Forget extends android.content.BroadcastReceiver {
        @Override
        public void onReceive(Context context, Intent intent) {
            saved(context).edit().clear().apply();
            context.stopService(PushService.intent(context));
        }
    }
}
