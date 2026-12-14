package app.vibegram.mobile;

import android.os.Bundle;
import androidx.activity.OnBackPressedCallback;
import com.getcapacitor.BridgeActivity;

public class MainActivity extends BridgeActivity {
    @Override
    public void onCreate(Bundle savedInstanceState) {
        registerPlugin(VibegramPlugin.class);
        super.onCreate(savedInstanceState);
        // «Назад» сначала закрывает окна и чат; если закрывать нечего, приложение уходит в фон и живёт дальше.
        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override
            public void handleOnBackPressed() {
                getBridge().getWebView().evaluateJavascript("Boolean(window.vgBack && window.vgBack())",
                    handled -> { if (!"true".equals(handled)) moveTaskToBack(true); });
            }
        });
    }
}