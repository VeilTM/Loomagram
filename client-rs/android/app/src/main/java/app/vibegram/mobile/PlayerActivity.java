package app.vibegram.mobile;

import android.app.Activity;
import android.graphics.Color;
import android.media.MediaPlayer;
import android.net.Uri;
import android.os.Bundle;
import android.view.GestureDetector;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.ProgressBar;
import android.widget.TextView;
import android.widget.VideoView;

/** Ролики внутри приложения: свайп вверх и вниз листает, касание ставит паузу. */
public class PlayerActivity extends Activity {
    private String[] urls;
    private String[] titles;
    private int index;
    private boolean muted;
    private VideoView video;
    private TextView title;
    private TextView sound;
    private View wait;
    private MediaPlayer player;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        urls = getIntent().getStringArrayExtra("urls");
        titles = getIntent().getStringArrayExtra("titles");
        if (urls == null || titles == null || urls.length == 0 || urls.length != titles.length) {
            finish();
            return;
        }
        index = Math.max(0, Math.min(getIntent().getIntExtra("index", 0), urls.length - 1));
        if (state != null) index = Math.min(state.getInt("index", index), urls.length - 1);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        root.setFitsSystemWindows(true);
        video = new VideoView(this);
        root.addView(video, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT, Gravity.CENTER));
        wait = new ProgressBar(this);
        root.addView(wait, new FrameLayout.LayoutParams(dp(40), dp(40), Gravity.CENTER));
        title = label(Gravity.BOTTOM | Gravity.START);
        root.addView(title);
        sound = label(Gravity.TOP | Gravity.END);
        sound.setText("Выключить звук");
        sound.setOnClickListener(view -> {
            muted = !muted;
            sound.setText(muted ? "Включить звук" : "Выключить звук");
            loudness();
        });
        root.addView(sound);
        TextView close = label(Gravity.TOP | Gravity.START);
        close.setText("Закрыть");
        close.setOnClickListener(view -> finish());
        root.addView(close);
        setContentView(root);

        GestureDetector gestures = new GestureDetector(this, new GestureDetector.SimpleOnGestureListener() {
            @Override
            public boolean onDown(MotionEvent event) {
                return true;
            }

            @Override
            public boolean onSingleTapUp(MotionEvent event) {
                if (video.isPlaying()) video.pause();
                else video.start();
                return true;
            }

            @Override
            public boolean onFling(MotionEvent from, MotionEvent to, float x, float y) {
                if (Math.abs(y) < Math.abs(x)) return false;
                turn(y < 0 ? 1 : -1);
                return true;
            }
        });
        root.setOnTouchListener((view, event) -> gestures.onTouchEvent(event));
        video.setOnPreparedListener(ready -> {
            player = ready;
            ready.setLooping(true);
            loudness();
            wait.setVisibility(View.GONE);
            video.start();
        });
        video.setOnErrorListener((broken, what, extra) -> {
            player = null;
            wait.setVisibility(View.GONE);
            title.setText("Этот ролик не получилось воспроизвести");
            return true;
        });
        show();
    }

    private TextView label(int gravity) {
        TextView view = new TextView(this);
        view.setTextColor(Color.WHITE);
        view.setTextSize(15);
        view.setMaxLines(3);
        view.setBackgroundColor(0x99000000);
        view.setPadding(dp(12), dp(12), dp(12), dp(12));
        FrameLayout.LayoutParams place = new FrameLayout.LayoutParams(FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, gravity);
        place.setMargins(dp(12), dp(12), dp(12), dp(12));
        view.setLayoutParams(place);
        return view;
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private void loudness() {
        try {
            if (player != null) player.setVolume(muted ? 0 : 1, muted ? 0 : 1);
        } catch (IllegalStateException ignored) {
            // ролик уже сменился
        }
    }

    private void turn(int step) {
        int next = index + step;
        if (next < 0 || next >= urls.length) return;
        index = next;
        show();
    }

    private void show() {
        player = null;
        wait.setVisibility(View.VISIBLE);
        title.setText(titles[index]);
        title.setVisibility(titles[index].isEmpty() ? View.GONE : View.VISIBLE);
        video.setVideoURI(Uri.parse(urls[index]));
    }

    @Override
    protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putInt("index", index);
    }

    @Override
    protected void onPause() {
        super.onPause();
        if (video != null) video.pause();
    }

    @Override
    protected void onDestroy() {
        if (video != null) video.stopPlayback();
        super.onDestroy();
    }
}
