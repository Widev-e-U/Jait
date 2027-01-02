package dev.jait.mobile;

import static org.junit.Assert.*;
import android.app.Activity;
import android.app.AlertDialog;
import android.os.Bundle;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebView;
import android.widget.FrameLayout;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;
import org.robolectric.shadows.ShadowAlertDialog;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public class RendererRecoveryTest {
    public static class Host extends Activity {
        int retries;
        @Override public void recreate() { retries++; }
    }

    private final Host host = Robolectric.buildActivity(Host.class).setup().get();
    private final WebView view = new WebView(host);

    private RenderProcessGoneDetail loss(boolean crash) {
        return new RenderProcessGoneDetail() {
            @Override public boolean didCrash() { return crash; }
            @Override public int rendererPriorityAtExit() { return 0; }
        };
    }

    @Test public void crashDetachesAndRecreatesOnce() {
        new FrameLayout(host).addView(view);
        RendererRecovery recovery = new RendererRecovery(host, null);
        assertTrue(recovery.onRenderProcessGone(view, loss(true)));
        assertNull(view.getParent());
        assertTrue(recovery.onRenderProcessGone(view, loss(true)));
        assertEquals(1, host.retries);
    }

    @Test public void repeatedKillWaitsForRetry() {
        RendererRecovery first = new RendererRecovery(host, null);
        assertTrue(first.onRenderProcessGone(view, loss(false)));
        Bundle saved = new Bundle();
        first.save(saved);
        RendererRecovery next = new RendererRecovery(host, saved);
        assertTrue(next.onRenderProcessGone(new WebView(host), loss(false)));
        assertEquals(1, host.retries);
        AlertDialog dialog = ShadowAlertDialog.getLatestAlertDialog();
        assertTrue(dialog.isShowing());
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).performClick();
        org.robolectric.Shadows.shadowOf(host.getMainLooper()).idle();
        assertEquals(2, host.retries);
    }

    @Test public void finishingDoesNotReopen() {
        host.finish();
        assertTrue(new RendererRecovery(host, null).onRenderProcessGone(view, loss(false)));
        assertEquals(0, host.retries);
    }
}
