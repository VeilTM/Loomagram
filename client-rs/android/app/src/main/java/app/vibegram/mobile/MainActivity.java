package app.vibegram.mobile;

import android.Manifest;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.ImageFormat;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.media.Image;
import android.media.ImageReader;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.Handler;
import android.os.HandlerThread;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.KeyEvent;
import android.view.Surface;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;

import androidx.activity.OnBackPressedCallback;
import androidx.core.app.NotificationCompat;
import androidx.core.app.NotificationManagerCompat;
import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowInsetsCompat;

import com.google.androidgamesdk.GameActivity;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/**
 * То, чего нет в Rust: экранная клавиатура, камера, выбор и сохранение файлов, буфер обмена, уведомления.
 * Сам интерфейс целиком рисует библиотека loomagram_app.
 */
public class MainActivity extends GameActivity {
    static {
        System.loadLibrary("loomagram_app");
    }

    private static final int PICK = 1;
    private static final int PERMISSIONS = 2;
    private static final String CHANNEL = "messages";
    /** Запас перед набранным текстом: без него клавиатуре нечего стирать. */
    private static final String PAD = "        ";

    private static native void nativeEdit(int deleted, String inserted);
    private static native void nativeBack();
    private static native void nativeFile(String path);
    private static native void nativeOpen(String url);
    private static native void nativeFrame(byte[] i420, int width, int height, int rotation);

    private EditText input;
    private String typed = PAD;
    private boolean resetting;
    private boolean cameraWanted;
    private CameraDevice camera;
    private ImageReader reader;
    private HandlerThread cameraThread;

    private static void noHighlight(View view) {
        view.setDefaultFocusHighlightEnabled(false);
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) noHighlight(group.getChildAt(i));
        }
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        input = new EditText(this);
        input.setAlpha(0f);
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        input.setImeOptions(EditorInfo.IME_ACTION_SEND | EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN);
        resetInput();
        input.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            public void onTextChanged(CharSequence s, int start, int before, int count) {}
            public void afterTextChanged(Editable s) {
                if (resetting) return;
                String now = s.toString();
                int same = 0;
                while (same < now.length() && same < typed.length() && now.charAt(same) == typed.charAt(same)) same++;
                if (same > 0 && Character.isHighSurrogate(typed.charAt(same - 1))) same--;
                nativeEdit(typed.codePointCount(same, typed.length()), now.substring(same));
                typed = now;
                if (now.length() < 2 || now.length() > 2000) resetInput();
            }
        });
        input.setOnEditorActionListener((view, action, event) -> {
            nativeEdit(0, "\n");
            resetInput();
            return true;
        });
        addContentView(input, new ViewGroup.LayoutParams(1, 1));
        // после системной клавиши Android кладёт на сфокусированный вид белёсую подсветку поверх всего интерфейса
        noHighlight(getWindow().getDecorView());

        // интерфейс не должен залезать под шторку, кнопки системы и клавиатуру
        View content = findViewById(android.R.id.content);
        ViewCompat.setOnApplyWindowInsetsListener(content, (view, insets) -> {
            Insets bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout());
            Insets keys = insets.getInsets(WindowInsetsCompat.Type.ime());
            view.setPadding(bars.left, bars.top, bars.right, Math.max(bars.bottom, keys.bottom));
            return insets;
        });

        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override
            public void handleOnBackPressed() {
                nativeBack();
            }
        });
        if (state == null) opened(getIntent());
    }

    /** Нажали на уведомление: внутри адрес поста, страницы или чата. */
    private void opened(Intent intent) {
        String url = intent == null ? null : intent.getStringExtra("open");
        if (url != null && url.startsWith("/?")) nativeOpen(url);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        opened(intent);
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (event.getKeyCode() == KeyEvent.KEYCODE_BACK) {
            if (event.getAction() == KeyEvent.ACTION_UP) nativeBack();
            return true;
        }
        if (input != null && input.hasFocus()) return input.dispatchKeyEvent(event);
        return super.dispatchKeyEvent(event);
    }

    private void resetInput() {
        resetting = true;
        input.setText(PAD);
        input.setSelection(PAD.length());
        typed = PAD;
        resetting = false;
    }

    // ---------- вызывается из Rust ----------

    public void keyboard(boolean show) {
        runOnUiThread(() -> {
            InputMethodManager manager = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            if (show) {
                // GameActivity возвращает фокус слою отрисовки; забираем его себе, иначе клавиатура пишет мимо
                if (mSurfaceView != null) {
                    mSurfaceView.setFocusable(false);
                    mSurfaceView.setFocusableInTouchMode(false);
                }
                if (!input.hasFocus()) {
                    resetInput();
                    input.requestFocus();
                    manager.restartInput(input);
                }
                manager.showSoftInput(input, 0);
            } else {
                manager.hideSoftInputFromWindow(input.getWindowToken(), 0);
            }
        });
    }

    /** Служба на время звонка: с ней звонок не обрывается, когда приложение свёрнуто. */
    public void callService(boolean active, boolean camera) {
        runOnUiThread(() -> {
            Intent service = new Intent(this, CallService.class).putExtra("camera", camera);
            try {
                if (active) startService(service);
                else stopService(service);
            } catch (RuntimeException ignored) {
                // из фона службу не запустить
            }
        });
    }

    /** Уведомления при закрытом приложении. Пустой адрес — выключить и забыть вход. */
    public void pushService(String url, String token) {
        runOnUiThread(() -> {
            try {
                if (url.isEmpty()) {
                    sendBroadcast(new Intent(this, PushService.Forget.class));
                    return;
                }
                startForegroundService(PushService.intent(this).putExtra("url", url).putExtra("token", token));
                android.os.PowerManager power = getSystemService(android.os.PowerManager.class);
                android.content.SharedPreferences asked = getSharedPreferences("main", MODE_PRIVATE);
                if (power.isIgnoringBatteryOptimizations(getPackageName()) || asked.getBoolean("battery", false)) return;
                // спрашиваем один раз: без этого Android усыпляет связь через несколько минут после гашения экрана
                asked.edit().putBoolean("battery", true).apply();
                startActivity(new Intent(android.provider.Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:" + getPackageName())));
            } catch (RuntimeException ignored) {
                // служба не запустилась: уведомления покажет само приложение, пока открыто
            }
        });
    }

    public void share(String text) {
        runOnUiThread(() -> startActivity(Intent.createChooser(new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text), null)));
    }

    /** Адреса и подписи роликов построчно. */
    public void play(String urls, String titles, String index) {
        runOnUiThread(() -> startActivity(new Intent(this, PlayerActivity.class)
            .putExtra("urls", urls.split("\n", -1)).putExtra("titles", titles.split("\n", -1)).putExtra("index", Integer.parseInt(index))));
    }

    public void background() {
        runOnUiThread(() -> moveTaskToBack(true));
    }

    public void copy(String text) {
        runOnUiThread(() -> ((ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE))
            .setPrimaryClip(ClipData.newPlainText("Loomagram", text)));
    }

    public void openUrl(String url) {
        if (!url.startsWith("https://")) return;
        runOnUiThread(() -> {
            try {
                startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
            } catch (Exception ignored) {
                // открыть нечем
            }
        });
    }

    public void notifyUser(String title, String body) {
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(CHANNEL, "Сообщения и звонки", NotificationManager.IMPORTANCE_HIGH));
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE);
        NotificationCompat.Builder builder = new NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_notify_chat)
            .setContentTitle(title)
            .setContentText(body)
            .setContentIntent(open)
            .setAutoCancel(true);
        try {
            NotificationManagerCompat.from(this).notify(title.hashCode(), builder.build());
        } catch (SecurityException ignored) {
            // человек не разрешил уведомления
        }
    }

    public void askPermissions(boolean withCamera) {
        List<String> wanted = new ArrayList<>(Arrays.asList(Manifest.permission.RECORD_AUDIO));
        if (Build.VERSION.SDK_INT >= 33) wanted.add(Manifest.permission.POST_NOTIFICATIONS);
        if (withCamera) wanted.add(Manifest.permission.CAMERA);
        wanted.removeIf(p -> checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED);
        if (!wanted.isEmpty()) runOnUiThread(() -> requestPermissions(wanted.toArray(new String[0]), PERMISSIONS));
    }

    public void pickFile() {
        runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
            startActivityForResult(intent, PICK);
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != PICK || result != RESULT_OK || data == null || data.getData() == null) return;
        Uri uri = data.getData();
        new Thread(() -> {
            String name = "file";
            try (Cursor cursor = getContentResolver().query(uri, new String[] { OpenableColumns.DISPLAY_NAME }, null, null, null)) {
                if (cursor != null && cursor.moveToFirst() && cursor.getString(0) != null) name = cursor.getString(0);
            }
            File dir = new File(getCacheDir(), "picked");
            dir.mkdirs();
            File file = new File(dir, new File(name).getName());
            try (InputStream in = getContentResolver().openInputStream(uri); OutputStream out = new FileOutputStream(file)) {
                byte[] buffer = new byte[65536];
                long total = 0;
                for (int n; (n = in.read(buffer)) > 0; total += n) {
                    if (total > 200L * 1024 * 1024) return; // больше сервер всё равно не примет
                    out.write(buffer, 0, n);
                }
                nativeFile(file.getAbsolutePath());
            } catch (Exception ignored) {
                // файл не прочитался
            }
        }).start();
    }

    public boolean saveFile(String name, byte[] data) {
        String safe = new File(name).getName();
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                ContentValues values = new ContentValues();
                values.put(MediaStore.Downloads.DISPLAY_NAME, safe);
                Uri uri = getContentResolver().insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values);
                try (OutputStream out = getContentResolver().openOutputStream(uri)) {
                    out.write(data);
                }
            } else {
                try (OutputStream out = new FileOutputStream(new File(getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), safe))) {
                    out.write(data);
                }
            }
            return true;
        } catch (Exception error) {
            return false;
        }
    }

    // ---------- камера ----------

    public void startCamera() {
        runOnUiThread(() -> {
            cameraWanted = true;
            openCamera();
        });
    }

    public void stopCamera() {
        runOnUiThread(() -> {
            cameraWanted = false;
            closeCamera();
        });
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (cameraWanted && camera == null) openCamera();
    }

    private void openCamera() {
        if (camera != null || checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) return;
        closeCamera();
        CameraManager manager = (CameraManager) getSystemService(Context.CAMERA_SERVICE);
        try {
            String[] ids = manager.getCameraIdList();
            if (ids.length == 0) return;
            String chosen = ids[0];
            for (String id : ids) {
                Integer facing = manager.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING);
                if (facing != null && facing == CameraCharacteristics.LENS_FACING_FRONT) {
                    chosen = id;
                    break;
                }
            }
            CameraCharacteristics info = manager.getCameraCharacteristics(chosen);
            boolean front = Integer.valueOf(CameraCharacteristics.LENS_FACING_FRONT).equals(info.get(CameraCharacteristics.LENS_FACING));
            Integer orientation = info.get(CameraCharacteristics.SENSOR_ORIENTATION);
            int sensor = orientation == null ? 0 : orientation;

            cameraThread = new HandlerThread("camera");
            cameraThread.start();
            Handler handler = new Handler(cameraThread.getLooper());
            reader = ImageReader.newInstance(640, 480, ImageFormat.YUV_420_888, 2);
            reader.setOnImageAvailableListener(source -> {
                try (Image image = source.acquireLatestImage()) {
                    if (image == null) return;
                    int turned = getWindowManager().getDefaultDisplay().getRotation();
                    int device = turned == Surface.ROTATION_90 ? 90 : turned == Surface.ROTATION_180 ? 180 : turned == Surface.ROTATION_270 ? 270 : 0;
                    int rotation = front ? (sensor + device) % 360 : (sensor - device + 360) % 360;
                    nativeFrame(toI420(image), image.getWidth(), image.getHeight(), rotation);
                }
            }, handler);
            manager.openCamera(chosen, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice device) {
                    if (!cameraWanted || reader == null) {
                        device.close();
                        return;
                    }
                    camera = device;
                    try {
                        CaptureRequest.Builder request = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
                        request.addTarget(reader.getSurface());
                        device.createCaptureSession(Arrays.asList(reader.getSurface()), new CameraCaptureSession.StateCallback() {
                            @Override
                            public void onConfigured(CameraCaptureSession session) {
                                try {
                                    session.setRepeatingRequest(request.build(), null, handler);
                                } catch (Exception ignored) {
                                    // камеру уже закрыли
                                }
                            }

                            @Override
                            public void onConfigureFailed(CameraCaptureSession session) {}
                        }, handler);
                    } catch (Exception ignored) {
                        // камеру уже закрыли
                    }
                }

                @Override
                public void onDisconnected(CameraDevice device) {
                    device.close();
                }

                @Override
                public void onError(CameraDevice device, int error) {
                    device.close();
                }
            }, new Handler(getMainLooper()));
        } catch (Exception error) {
            closeCamera();
        }
    }

    private void closeCamera() {
        if (camera != null) camera.close();
        camera = null;
        if (reader != null) reader.close();
        reader = null;
        if (cameraThread != null) cameraThread.quitSafely();
        cameraThread = null;
    }

    /** Плоскости камеры с их шагами -> плотный I420. */
    private static byte[] toI420(Image image) {
        int width = image.getWidth();
        int height = image.getHeight();
        byte[] out = new byte[width * height * 3 / 2];
        int at = 0;
        Image.Plane[] planes = image.getPlanes();
        for (int i = 0; i < 3; i++) {
            ByteBuffer buffer = planes[i].getBuffer();
            int row = planes[i].getRowStride();
            int step = planes[i].getPixelStride();
            int w = i == 0 ? width : width / 2;
            int h = i == 0 ? height : height / 2;
            for (int y = 0; y < h; y++) {
                for (int x = 0; x < w; x++) out[at++] = buffer.get(y * row + x * step);
            }
        }
        return out;
    }
}
