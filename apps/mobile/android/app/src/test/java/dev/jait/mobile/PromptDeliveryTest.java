package dev.jait.mobile;

import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;

import android.app.KeyguardManager;
import android.app.NotificationManager;
import android.os.Looper;
import android.view.View;
import android.view.inspector.WindowInspector;
import java.util.ArrayList;
import java.util.concurrent.atomic.AtomicReference;
import com.google.firebase.messaging.RemoteMessage;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;
import org.robolectric.shadows.ShadowSettings;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public class PromptDeliveryTest {
    private final JaitMessagingService service = Robolectric.buildService(JaitMessagingService.class).create().get();

    private void deliver(String kind, boolean clear) throws Exception {
        JSONObject item = new JSONObject().put("kind", kind).put("key", kind + ":test")
            .put("requestId", "test").put("body", "Run the project tests?");
        if ("question".equals(kind)) item.put("detail", new JSONObject(AgentPromptViewTest.REQUEST));
        else item.put("actions", new org.json.JSONArray("[{\"kind\":\"approve\",\"id\":\"approve\"},{\"kind\":\"reject\",\"id\":\"reject\"}]"));
        RemoteMessage message = new RemoteMessage.Builder("phone")
            .addData("type", clear ? "attention.cleared" : "attention.raised")
            .addData("requestId", "test").addData("item", item.toString()).build();
        FutureTask<Void> task = new FutureTask<>(() -> { service.onMessageReceived(message); return null; });
        new Thread(task).start();
        task.get(5, TimeUnit.SECONDS);
        shadowOf(Looper.getMainLooper()).idle();
    }

    private void checkWindow(String kind) throws Exception {
        ShadowSettings.setCanDrawOverlays(true);
        assertTrue(AgentDeviceState.isActive(service));
        deliver(kind, false);
        assertEquals(1, WindowInspector.getGlobalWindowViews().size());
        deliver(kind, true);
        assertTrue(WindowInspector.getGlobalWindowViews().isEmpty());
    }

    @Test public void questionAppearsAndClears() throws Exception { checkWindow("question"); }
    @Test public void approvalAppearsAndClears() throws Exception { checkWindow("consent"); }

    @Test public void laterKeepsNotification() throws Exception {
        ShadowSettings.setCanDrawOverlays(true);
        deliver("consent", false);
        View window = WindowInspector.getGlobalWindowViews().get(0);
        button(window, "Later").performClick();
        shadowOf(Looper.getMainLooper()).idle();
        assertTrue(WindowInspector.getGlobalWindowViews().isEmpty());
        assertEquals(1, service.getSystemService(NotificationManager.class).getActiveNotifications().length);
    }

    private static View button(View root, String text) {
        ArrayList<View> matches = new ArrayList<>();
        root.findViewsWithText(matches, text, View.FIND_VIEWS_WITH_TEXT);
        assertEquals(1, matches.size());
        return matches.get(0);
    }

    @Test public void approvalRequiresAnExplicitOfferedChoice() throws Exception {
        AtomicReference<String> result = new AtomicReference<>();
        AgentPromptView prompt = new AgentPromptView(service, (answers, cancelled) -> assertTrue(cancelled));
        JSONObject item = new JSONObject().put("actions", new org.json.JSONArray()
            .put(new JSONObject().put("kind", "approve-all")));
        assertNull(prompt.buildApproval(item, result::set));
        item.getJSONArray("actions").put(new JSONObject().put("kind", "approve"))
            .put(new JSONObject().put("kind", "reject"));
        View card = prompt.buildApproval(item, result::set);
        button(card, "Later").performClick();
        assertNull(result.get());
        button(card, "Reject").performClick();
        assertEquals("reject", result.get());
        button(card, "Approve").performClick();
        assertEquals("approve", result.get());
    }

    @Test public void noOverlayPermissionKeepsApprovalNotification() throws Exception {
        ShadowSettings.setCanDrawOverlays(false);
        deliver("consent", false);
        assertTrue(WindowInspector.getGlobalWindowViews().isEmpty());
        assertEquals(1, service.getSystemService(NotificationManager.class).getActiveNotifications().length);
    }

    @Test public void lockedPhoneOnlyNotifies() throws Exception {
        ShadowSettings.setCanDrawOverlays(true);
        shadowOf(service.getSystemService(KeyguardManager.class)).setKeyguardLocked(true);
        deliver("consent", false);
        assertTrue(WindowInspector.getGlobalWindowViews().isEmpty());
        assertEquals(1, service.getSystemService(NotificationManager.class).getActiveNotifications().length);
    }
}
