package dev.jait.mobile;

import android.app.Activity;
import android.app.AlertDialog;
import android.os.Bundle;
import android.os.SystemClock;
import android.util.Log;
import android.view.ViewGroup;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebView;
import com.getcapacitor.WebViewListener;

final class RendererRecovery extends WebViewListener {
    private static final String LAST_RETRY = "dev.jait.mobile.rendererRetry";
    private static final long RETRY_WINDOW_MS = 30_000L;
    private final Activity activity;
    private long lastRetry;
    private boolean handled;
    private AlertDialog dialog;

    RendererRecovery(Activity activity, Bundle state) {
        this.activity = activity;
        lastRetry = state == null ? -1 : state.getLong(LAST_RETRY, -1);
    }

    void save(Bundle state) {
        state.putLong(LAST_RETRY, lastRetry);
    }

    void dispose() {
        if (dialog != null) dialog.dismiss();
    }

    @Override
    public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
        if (handled) return true;
        handled = true;
        Log.w("Jait", detail.didCrash() ? "WebView renderer crashed" : "WebView renderer killed");
        // BridgeActivity destroys the old WebView on window detach.
        if (view.getParent() instanceof ViewGroup parent) parent.removeView(view);
        if (activity.isFinishing() || activity.isDestroyed()) return true;
        long elapsed = SystemClock.elapsedRealtime() - lastRetry;
        if (lastRetry < 0 || elapsed >= RETRY_WINDOW_MS || elapsed < 0) {
            retry();
        } else {
            dialog = new AlertDialog.Builder(activity)
                .setMessage(R.string.renderer_stopped)
                .setPositiveButton(R.string.retry_renderer, (d, which) -> retry())
                .setNegativeButton(android.R.string.cancel, (d, which) -> activity.finish())
                .setCancelable(false)
                .show();
        }
        return true;
    }

    private void retry() {
        lastRetry = SystemClock.elapsedRealtime();
        activity.recreate();
    }
}
