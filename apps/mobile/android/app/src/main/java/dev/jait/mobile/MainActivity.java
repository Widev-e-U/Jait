package dev.jait.mobile;

import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.ViewGroup;
import android.webkit.WebView;
import com.getcapacitor.BridgeActivity;
import com.getcapacitor.WebViewListener;

public class MainActivity extends BridgeActivity {
    private static final long SPLASH_MIN_VISIBLE_MS = 1100L;

    private JaitSplashView splashView;
    private WebViewListener splashWebViewListener;
    private RendererRecovery recovery;
    private long splashShownAt;
    private boolean webViewFinishedLoading;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        registerPlugin(AppUpdaterPlugin.class);
        registerPlugin(AgentOverlayPlugin.class);
        registerPlugin(DeviceCalendarPlugin.class);
        registerPlugin(PermissionsPlugin.class);
        registerPlugin(MeetingRecorderPlugin.class);
        registerSplashDismissal();
        recovery = new RendererRecovery(this, savedInstanceState);
        bridgeBuilder.addWebViewListener(recovery);
        super.onCreate(savedInstanceState);
        // Capacitor displays its fallback when the WebView cannot be created.
        if (getBridge() == null) {
            return;
        }
        showAnimatedSplash();
        if (webViewFinishedLoading) {
            hideAnimatedSplash();
        }
    }

    @Override
    public void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        recovery.save(state);
    }

    @Override
    public void onDestroy() {
        // Capacitor iterates its live listener list when dispatching page events.
        removeSplashListener();
        recovery.dispose();
        super.onDestroy();
    }

    private void showAnimatedSplash() {
        splashShownAt = SystemClock.uptimeMillis();
        splashView = new JaitSplashView(this);
        getWindow().addContentView(
            splashView,
            new ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        );
        splashView.startIntro();
    }

    private void registerSplashDismissal() {
        splashWebViewListener = new WebViewListener() {
            @Override
            public void onPageLoaded(WebView webView) {
                webViewFinishedLoading = true;
                hideAnimatedSplash();
            }

            @Override
            public void onReceivedError(WebView webView) {
                webViewFinishedLoading = true;
                hideAnimatedSplash();
            }

            @Override
            public void onReceivedHttpError(WebView webView) {
                webViewFinishedLoading = true;
                hideAnimatedSplash();
            }
        };
        bridgeBuilder.addWebViewListener(splashWebViewListener);
    }

    private void hideAnimatedSplash() {
        final JaitSplashView view = splashView;
        if (view == null) return;
        splashView = null;

        long elapsed = SystemClock.uptimeMillis() - splashShownAt;
        long remaining = Math.max(0L, SPLASH_MIN_VISIBLE_MS - elapsed);
        view.postDelayed(new Runnable() {
            @Override
            public void run() {
                view.animate()
                    .alpha(0f)
                    .setDuration(220L)
                    .setListener(new AnimatorListenerAdapter() {
                        @Override
                        public void onAnimationEnd(Animator animation) {
                            ViewGroup parent = (ViewGroup) view.getParent();
                            if (parent != null) {
                                parent.removeView(view);
                            }
                        }
                    })
                    .start();
            }
        }, remaining);
    }

    private void removeSplashListener() {
        if (splashWebViewListener == null || getBridge() == null) return;
        getBridge().removeWebViewListener(splashWebViewListener);
        splashWebViewListener = null;
    }
}
