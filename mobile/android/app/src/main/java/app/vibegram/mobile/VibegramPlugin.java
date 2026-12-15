package app.vibegram.mobile;

import android.Manifest;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.MediaStore;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import androidx.core.app.NotificationCompat;
import androidx.core.app.NotificationManagerCompat;

import com.getcapacitor.JSObject;
import com.getcapacitor.PermissionState;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.CapacitorPlugin;
import com.getcapacitor.annotation.Permission;
import com.getcapacitor.annotation.PermissionCallback;

import java.io.File;
import java.io.FileOutputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** То, чего нет у WebView: хранение ключей переписки, «Загрузки», уведомления, буфер обмена. */
@CapacitorPlugin(name = "Vibegram", permissions = {
    @Permission(alias = "notifications", strings = { Manifest.permission.POST_NOTIFICATIONS })
})
public class VibegramPlugin extends Plugin {
    private static final String ALIAS = "vibegram-keys";
    private static final String CHANNEL = "messages";

    private SharedPreferences prefs() {
        return getContext().getSharedPreferences("vibegram", Context.MODE_PRIVATE);
    }

    private SecretKey masterKey() throws Exception {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (store.containsAlias(ALIAS)) return (SecretKey) store.getKey(ALIAS, null);
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        generator.init(new KeyGenParameterSpec.Builder(ALIAS,
            KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build());
        return generator.generateKey();
    }

    @PluginMethod
    public void secureSave(PluginCall call) {
        try {
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, masterKey());
            byte[] sealed = cipher.doFinal(call.getString("value", "").getBytes(StandardCharsets.UTF_8));
            prefs().edit()
                .putString("iv", Base64.encodeToString(cipher.getIV(), Base64.NO_WRAP))
                .putString("data", Base64.encodeToString(sealed, Base64.NO_WRAP))
                .commit();
            call.resolve();
        } catch (Exception error) {
            call.reject("Не удалось сохранить ключи переписки", error);
        }
    }

    @PluginMethod
    public void secureLoad(PluginCall call) {
        try {
            JSObject reply = new JSObject();
            String data = prefs().getString("data", null);
            if (data != null) {
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.DECRYPT_MODE, masterKey(),
                    new GCMParameterSpec(128, Base64.decode(prefs().getString("iv", ""), Base64.NO_WRAP)));
                reply.put("value", new String(cipher.doFinal(Base64.decode(data, Base64.NO_WRAP)), StandardCharsets.UTF_8));
            }
            call.resolve(reply);
        } catch (Exception error) {
            call.reject("Не удалось прочитать ключи переписки на этом телефоне", error);
        }
    }

    @PluginMethod
    public void copy(PluginCall call) {
        ClipboardManager board = (ClipboardManager) getContext().getSystemService(Context.CLIPBOARD_SERVICE);
        board.setPrimaryClip(ClipData.newPlainText("Loomagram", call.getString("text", "")));
        call.resolve();
    }

    @PluginMethod
    public void saveFile(PluginCall call) {
        // имя приходит из переписки: только имя, без папок
        String name = call.getString("name", "file").replaceAll("[\\\\/:*?\"<>|\\x00-\\x1f]", "_");
        try {
            byte[] bytes = Base64.decode(call.getString("data", ""), Base64.DEFAULT);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                ContentValues values = new ContentValues();
                values.put(MediaStore.Downloads.DISPLAY_NAME, name);
                values.put(MediaStore.Downloads.MIME_TYPE, call.getString("mime", "application/octet-stream"));
                ContentResolver resolver = getContext().getContentResolver();
                Uri uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values);
                try (OutputStream out = resolver.openOutputStream(uri)) {
                    out.write(bytes);
                }
            } else {
                // до Android 10 общие «Загрузки» требуют отдельного разрешения: кладём в папку приложения
                File dir = getContext().getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS);
                try (OutputStream out = new FileOutputStream(new File(dir, name))) {
                    out.write(bytes);
                }
            }
            call.resolve();
        } catch (Exception error) {
            call.reject("Не удалось сохранить файл", error);
        }
    }

    @PluginMethod
    public void askNotifications(PluginCall call) {
        if (Build.VERSION.SDK_INT < 33 || getPermissionState("notifications") == PermissionState.GRANTED) {
            answer(call);
        } else {
            requestPermissionForAlias("notifications", call, "answer");
        }
    }

    @PermissionCallback
    private void answer(PluginCall call) {
        JSObject reply = new JSObject();
        reply.put("granted", NotificationManagerCompat.from(getContext()).areNotificationsEnabled());
        call.resolve(reply);
    }

    @PluginMethod
    public void notify(PluginCall call) {
        Context context = getContext();
        if (Build.VERSION.SDK_INT >= 26) {
            context.getSystemService(NotificationManager.class).createNotificationChannel(
                new NotificationChannel(CHANNEL, "Сообщения и звонки", NotificationManager.IMPORTANCE_HIGH));
        }
        PendingIntent open = PendingIntent.getActivity(context, 0,
            new Intent(context, MainActivity.class).setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE);
        try {
            NotificationManagerCompat.from(context).notify(call.getString("tag", "").hashCode(),
                new NotificationCompat.Builder(context, CHANNEL)
                    .setSmallIcon(android.R.drawable.stat_notify_chat)
                    .setContentTitle(call.getString("title", "Loomagram"))
                    .setContentText(call.getString("body", ""))
                    .setContentIntent(open)
                    .setAutoCancel(true)
                    .build());
        } catch (SecurityException ignored) {
            // пользователь запретил уведомления
        }
        call.resolve();
    }
}
