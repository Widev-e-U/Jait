package dev.jait.mobile;

import static org.junit.Assert.*;

import android.app.Notification;
import android.app.NotificationManager;
import android.content.Context;
import android.content.pm.ShortcutInfo;
import android.content.pm.ShortcutManager;
import android.graphics.Bitmap;
import android.service.notification.StatusBarNotification;
import androidx.core.app.NotificationCompat;
import com.google.firebase.messaging.RemoteMessage;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public class AgentConversationNotificationTest {
    private static final String SCOPE = "https://gateway.test";
    private Context context;
    private NotificationManager manager;

    @Before
    public void setup() {
        context = RuntimeEnvironment.getApplication();
        manager = context.getSystemService(NotificationManager.class);
        manager.cancelAll();
        context.getSharedPreferences("jait-chat-completions", 0).edit().clear().commit();
        context.getSharedPreferences("jait-notification-navigation", 0).edit().clear().commit();
        NotificationNavigation.resumed = false;
        NotificationNavigation.visibleSession = "";
    }

    @Test
    public void agentChatPushReplacesAppLogoViaConversationShortcutWithTextOnly() {
        String body = "Hey Jakob, the Rust gateway sprint is resumed under the new memory limits.";
        var service = Robolectric.buildService(JaitMessagingService.class).create();
        try {
            service.get().onMessageReceived(new RemoteMessage.Builder("test")
                .addData("type", "chat.completed")
                .addData("id", "user-notification:1")
                .addData("title", "Captain Standup")
                .addData("body", body)
                .addData("link", "/chat?sessionId=captain")
                .addData("synchronized", "true")
                .addData("agentId", "agent-captain")
                .addData("agentName", "Captain Standup")
                .addData("agentAvatar", "Nova")
                .build());

            Notification notification = singleCard();
            String shortcutId = notification.getShortcutId();
            assertNotNull("Conversation shortcut is required so Android replaces the Jait logo", shortcutId);
            assertNull("Avatar must not be duplicated on the right as largeIcon on API 30+", notification.getLargeIcon());
            assertNull(notification.getGroup());

            NotificationCompat.MessagingStyle style = NotificationCompat.MessagingStyle
                .extractMessagingStyleFromNotification(notification);
            assertNotNull(style);
            assertFalse(style.isGroupConversation());
            assertNull(style.getConversationTitle());
            List<NotificationCompat.MessagingStyle.Message> messages = style.getMessages();
            assertEquals(1, messages.size());
            assertEquals(body, messages.get(0).getText().toString());
            assertEquals("Captain Standup", messages.get(0).getPerson().getName().toString());
            assertNotNull(messages.get(0).getPerson().getIcon());

            ShortcutInfo shortcut = context.getSystemService(ShortcutManager.class).getDynamicShortcuts().stream()
                .filter(candidate -> shortcutId.equals(candidate.getId()))
                .findFirst()
                .orElseThrow();
            assertEquals("Captain Standup", shortcut.getShortLabel().toString());
            assertEquals("/chat?sessionId=captain", NotificationNavigation.capture(context, shortcut.getIntent()).optString("link"));
        } finally {
            service.destroy();
        }
    }

    @Test
    public void agentQuestionPushUsesAvatarShortcutDropsQuestionTitleAndKeepsActions() throws Exception {
        String body = "Hey Jakob — Sir Push-a-Lot here. Can you raise memory.high to 10 GiB?";
        JSONObject item = new JSONObject()
            .put("key", "question:q-42")
            .put("kind", "question")
            .put("requestId", "q-42")
            .put("sessionId", "thread-42")
            .put("title", "Sir Push-a-Lot · Sir Push-a-Lot — two decisions to unblock the Rust gateway")
            .put("body", body)
            .put("link", "/threads?threadId=thread-42")
            .put("agentId", "agent-sir")
            .put("agentName", "Sir Push-a-Lot")
            .put("agentAvatar", "Pixel")
            .put("actions", new JSONArray()
                .put(new JSONObject().put("id", "q1:Yes").put("label", "Yes").put("kind", "select")));

        var service = Robolectric.buildService(JaitMessagingService.class).create();
        try {
            service.get().onMessageReceived(new RemoteMessage.Builder("test")
                .addData("type", "attention.raised")
                .addData("key", "question:q-42")
                .addData("item", item.toString())
                .build());

            Notification notification = singleCard();
            String shortcutId = notification.getShortcutId();
            assertNotNull(shortcutId);
            assertNull(notification.getLargeIcon());
            assertEquals(NotificationCompat.CATEGORY_MESSAGE, notification.category);

            NotificationCompat.MessagingStyle style = NotificationCompat.MessagingStyle
                .extractMessagingStyleFromNotification(notification);
            assertNotNull(style);
            assertFalse(style.isGroupConversation());
            assertNull(style.getConversationTitle());
            assertEquals(1, style.getMessages().size());
            assertEquals(body, style.getMessages().get(0).getText().toString());
            assertEquals("Sir Push-a-Lot", style.getMessages().get(0).getPerson().getName().toString());
            assertNotNull(style.getMessages().get(0).getPerson().getIcon());
            assertEquals(1, NotificationCompat.getActionCount(notification));
            assertEquals("Yes", NotificationCompat.getAction(notification, 0).getTitle().toString());
        } finally {
            service.destroy();
        }
    }

    @Test
    public void legacyAttentionPayloadWithNestedAgentNotificationStillUsesConversationAvatar() throws Exception {
        String body = "Need your go-ahead before pushing.";
        JSONObject item = new JSONObject()
            .put("key", "question:q-legacy")
            .put("kind", "question")
            .put("requestId", "q-legacy")
            .put("sessionId", "thread-legacy")
            .put("title", "Lady Merge-a-Lot · Legacy title")
            .put("body", body)
            .put("detail", new JSONObject().put("agentNotification", new JSONObject()
                .put("agentId", "agent-lady")
                .put("agentName", "Lady Merge-a-Lot")
                .put("agentAvatar", "Orbit")));

        var service = Robolectric.buildService(JaitMessagingService.class).create();
        try {
            service.get().onMessageReceived(new RemoteMessage.Builder("test")
                .addData("type", "attention.raised")
                .addData("key", "question:q-legacy")
                .addData("item", item.toString())
                .build());

            Notification notification = singleCard();
            assertNotNull(notification.getShortcutId());
            assertNull(notification.getLargeIcon());
            NotificationCompat.MessagingStyle style = NotificationCompat.MessagingStyle
                .extractMessagingStyleFromNotification(notification);
            assertNotNull(style);
            assertEquals("Lady Merge-a-Lot", style.getMessages().get(0).getPerson().getName().toString());
            assertEquals(body, style.getMessages().get(0).getText().toString());
        } finally {
            service.destroy();
        }
    }

    @Test
    public void nonAgentAttentionKeepsBigTextPresentation() throws Exception {
        JSONObject item = new JSONObject()
            .put("key", "consent:c-1")
            .put("kind", "consent")
            .put("requestId", "c-1")
            .put("sessionId", "session-1")
            .put("title", "Approval needed")
            .put("body", "Run npm test");

        var service = Robolectric.buildService(JaitMessagingService.class).create();
        try {
            service.get().onMessageReceived(new RemoteMessage.Builder("test")
                .addData("type", "attention.raised")
                .addData("key", "consent:c-1")
                .addData("item", item.toString())
                .build());

            Notification notification = singleCard();
            assertNull(notification.getShortcutId());
            assertNull(NotificationCompat.MessagingStyle.extractMessagingStyleFromNotification(notification));
            assertEquals("Approval needed", notification.extras.getCharSequence(Notification.EXTRA_TITLE).toString());
            assertEquals("Run npm test", notification.extras.getCharSequence(Notification.EXTRA_BIG_TEXT).toString());
        } finally {
            service.destroy();
        }
    }

    @Test
    public void attachAvatarAndPartialClearPreserveConversationWithoutRightSideLargeIcon() {
        ChatNotifications.show(context, "msg-1", "Sir Push-a-Lot", "First update", "chat:sir",
            "/chat?sessionId=sir", SCOPE, "sir", true, null, null, null, 1000, false,
            "agent-sir", "Sir Push-a-Lot", "Nova");
        ChatNotifications.show(context, "msg-2", "Sir Push-a-Lot", "Second update", "chat:sir",
            "/chat?sessionId=sir", SCOPE, "sir", true, null, null, null, 2000, false,
            "agent-sir", "Sir Push-a-Lot", "Nova");
        ChatNotifications.attachAvatar(context, "chat:sir", "msg-2", Bitmap.createBitmap(16, 16, Bitmap.Config.ARGB_8888));

        Notification afterAttach = singleCard();
        assertNotNull(afterAttach.getShortcutId());
        assertNull(afterAttach.getLargeIcon());
        assertEquals(2, NotificationCompat.MessagingStyle.extractMessagingStyleFromNotification(afterAttach).getMessages().size());

        ChatNotifications.clear(context, "chat:sir", "msg-1");
        Notification afterClear = singleCard();
        assertNotNull(afterClear.getShortcutId());
        assertNull(afterClear.getLargeIcon());
        NotificationCompat.MessagingStyle style = NotificationCompat.MessagingStyle
            .extractMessagingStyleFromNotification(afterClear);
        assertEquals(1, style.getMessages().size());
        assertEquals("Second update", style.getMessages().get(0).getText().toString());
    }

    private Notification singleCard() {
        StatusBarNotification[] active = manager.getActiveNotifications();
        assertEquals(1, active.length);
        return active[0].getNotification();
    }
}
