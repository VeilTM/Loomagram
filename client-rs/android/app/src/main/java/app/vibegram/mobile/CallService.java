package app.vibegram.mobile;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;

import androidx.core.app.NotificationCompat;

/**
 * Живёт, пока идёт звонок. Без неё Android через несколько секунд после сворачивания
 * закрывает соединения приложения и отбирает микрофон.
 */
public class CallService extends Service {
    private static final String CHANNEL = "call";
    private static final int ID = 1;

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(CHANNEL, "Идущий звонок", NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE);
        Notification notification = new NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_phone_call)
            .setContentTitle("Идёт звонок")
            .setContentText("Нажмите, чтобы вернуться")
            .setContentIntent(open)
            .setOngoing(true)
            .build();
        try {
            if (Build.VERSION.SDK_INT < 30) {
                startForeground(ID, notification);
                return START_NOT_STICKY;
            }
            // тип службы можно заявить только тот, на который человек уже дал разрешение
            int types = 0;
            if (granted(Manifest.permission.RECORD_AUDIO)) types |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
            if (intent != null && intent.getBooleanExtra("camera", false) && granted(Manifest.permission.CAMERA)) {
                types |= ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA;
            }
            if (types == 0) stopSelf();
            else startForeground(ID, notification, types);
        } catch (RuntimeException error) {
            stopSelf(); // система не разрешила: звонок будет жить, только пока приложение на экране
        }
        return START_NOT_STICKY;
    }

    private boolean granted(String permission) {
        return checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
    }

    @Override
    public void onTaskRemoved(Intent intent) {
        stopSelf();
    }
}
