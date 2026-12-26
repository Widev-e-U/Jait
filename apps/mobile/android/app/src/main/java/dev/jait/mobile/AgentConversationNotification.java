package dev.jait.mobile;

import android.app.Notification;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.Build;
import android.os.Bundle;
import androidx.core.app.NotificationCompat;
import androidx.core.app.Person;
import androidx.core.content.pm.ShortcutInfoCompat;
import androidx.core.content.pm.ShortcutManagerCompat;
import androidx.core.graphics.drawable.IconCompat;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Locale;
import java.util.UUID;

/**
 * Conversation-style notification metadata for saved agents.
 *
 * <p>Android 11+ and Samsung One UI only replace the app logo on the left with a sender image
 * when a notification uses {@link NotificationCompat.MessagingStyle} linked to a long-lived
 * {@link ShortcutInfoCompat} and {@link Person}. Using a 1:1 conversation style also keeps the
 * card focused on the agent's message text without an extra notification title.
 */
final class AgentConversationNotification {
    private static final String EXTRA = "jait.agent";
    private final Bundle state;
    private final Bundle events;

    private AgentConversationNotification(Bundle state) {
        this.state = new Bundle(state);
        Bundle savedEvents = state.getBundle("events");
        events = savedEvents == null ? new Bundle() : new Bundle(savedEvents);
        this.state.putBundle("events", events);
    }

    static boolean isAgent(String agentName, String agentAvatar) {
        return !trimmed(agentName).isEmpty() || !trimmed(agentAvatar).isEmpty();
    }

    static AgentConversationNotification restore(Notification notification) {
        if (notification == null || notification.extras == null) return null;
        Bundle state = notification.extras.getBundle(EXTRA);
        return state == null ? null : new AgentConversationNotification(state);
    }

    static AgentConversationNotification start(
        Notification previous,
        String cardId,
        String link,
        String scope,
        String agentId,
        String agentName,
        String agentAvatar,
        String fallbackTitle
    ) {
        AgentConversationNotification conversation = previous == null ? null : restore(previous);
        String resolvedName = resolveSenderName(agentName, fallbackTitle);
        String resolvedKey = resolveAgentKey(agentId, resolvedName, cardId);
        String normalizedScope = normalizeScope(scope);
        if (conversation == null
            || !resolvedKey.equals(conversation.state.getString("agentKey"))
            || !normalizedScope.equals(conversation.state.getString("scope"))) {
            conversation = new AgentConversationNotification(new Bundle());
            conversation.state.putString("cardId", cardId);
            conversation.state.putString("agentKey", resolvedKey);
            conversation.state.putString("scope", normalizedScope);
        }
        conversation.state.putString("link", link == null || link.isEmpty() ? "/chat" : link);
        conversation.state.putString("name", resolvedName);
        String normalizedAvatar = normalizeAvatarKey(agentAvatar);
        if (!normalizedAvatar.isEmpty()) {
            conversation.state.putString("avatarKey", normalizedAvatar);
        }
        return conversation;
    }

    void append(String id, long timestamp) {
        Bundle event = new Bundle();
        event.putLong("time", timestamp > 0 ? timestamp : System.currentTimeMillis());
        events.putBundle(id, event);
    }

    void remove(String id) {
        events.remove(id);
    }

    void setAvatar(Bitmap bitmap) {
        if (bitmap == null) return;
        state.putParcelable("avatar", prepareAvatar(bitmap));
    }

    void apply(
        Context context,
        NotificationCompat.Builder builder,
        List<String> ids,
        List<String> lines,
        boolean updateShortcut
    ) {
        String senderName = resolveSenderName(state.getString("name"), null);
        String agentKey = resolveAgentKey(state.getString("agentKey"), senderName, state.getString("cardId"));
        Bitmap avatar = state.getParcelable("avatar");
        if (avatar == null) {
            avatar = loadAvatar(context, state.getString("avatarKey"), senderName);
        }
        IconCompat avatarIcon = IconCompat.createWithBitmap(avatar);
        Person agent = new Person.Builder()
            .setName(senderName)
            .setKey("agent:" + agentKey)
            .setIcon(avatarIcon)
            .build();
        NotificationCompat.MessagingStyle style = new NotificationCompat.MessagingStyle(
            new Person.Builder().setName("You").build());
        style.setGroupConversation(false);
        for (int i = 0; i < ids.size(); i++) {
            Bundle event = events.getBundle(ids.get(i));
            long timestamp = event == null ? System.currentTimeMillis() : event.getLong("time");
            String text = lines.get(i);
            if (text == null) text = "";
            style.addMessage(text, timestamp, agent);
        }
        boolean shortcutPublished = publishShortcut(
            context,
            state.getString("cardId", agentKey),
            state.getString("link", "/chat"),
            state.getString("scope", ""),
            agentKey,
            senderName,
            agent,
            avatarIcon,
            updateShortcut || !state.getBoolean("shortcutPublished")
        );
        state.putBoolean("shortcutPublished", shortcutPublished);
        applyStyleAndIcon(builder, style, shortcutPublished, shortcutId(state.getString("scope", ""), agentKey), avatar);
        Bundle extras = new Bundle();
        extras.putBundle(EXTRA, state);
        builder.addExtras(extras);
    }

    static void applySingle(
        Context context,
        NotificationCompat.Builder builder,
        String cardId,
        String link,
        String scope,
        String agentId,
        String agentName,
        String agentAvatar,
        String body,
        long timestamp
    ) {
        String senderName = resolveSenderName(agentName, null);
        String agentKey = resolveAgentKey(agentId, senderName, cardId);
        Bitmap avatar = loadAvatar(context, agentAvatar, senderName);
        IconCompat avatarIcon = IconCompat.createWithBitmap(avatar);
        Person agent = new Person.Builder()
            .setName(senderName)
            .setKey("agent:" + agentKey)
            .setIcon(avatarIcon)
            .build();
        NotificationCompat.MessagingStyle style = new NotificationCompat.MessagingStyle(
            new Person.Builder().setName("You").build());
        style.setGroupConversation(false);
        style.addMessage(body == null ? "" : body, timestamp > 0 ? timestamp : System.currentTimeMillis(), agent);
        String normalizedScope = normalizeScope(scope);
        boolean shortcutPublished = publishShortcut(
            context, cardId, link == null || link.isEmpty() ? "/chat" : link,
            normalizedScope, agentKey, senderName, agent, avatarIcon, true
        );
        builder.setContentTitle(senderName).setContentText(body == null ? "" : body);
        applyStyleAndIcon(builder, style, shortcutPublished, shortcutId(normalizedScope, agentKey), avatar);
    }

    private static void applyStyleAndIcon(
        NotificationCompat.Builder builder,
        NotificationCompat.MessagingStyle style,
        boolean shortcutPublished,
        String shortcutId,
        Bitmap avatar
    ) {
        builder.setStyle(style)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setGroup(null)
            .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_ALL);
        if (shortcutPublished && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            builder.setShortcutId(shortcutId);
            // Clear largeIcon so Android/One UI does not render a second avatar on the right.
            builder.setLargeIcon((Bitmap) null);
        } else {
            builder.setLargeIcon(avatar);
        }
    }

    private static boolean publishShortcut(
        Context context,
        String cardId,
        String link,
        String scope,
        String agentKey,
        String senderName,
        Person agent,
        IconCompat avatarIcon,
        boolean shouldPush
    ) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return false;
        if (!shouldPush) return true;
        String id = shortcutId(scope, agentKey);
        Intent intent = NotificationNavigation.intent(context, cardId, link, scope)
            .setAction(Intent.ACTION_VIEW);
        ShortcutInfoCompat shortcut = new ShortcutInfoCompat.Builder(context, id)
            .setShortLabel(senderName)
            .setIcon(avatarIcon)
            .setLongLived(true)
            .setPerson(agent)
            .setIntent(intent)
            .build();
        try {
            return ShortcutManagerCompat.pushDynamicShortcut(context, shortcut);
        } catch (IllegalStateException | SecurityException ignored) {
            return false;
        }
    }

    static Bitmap loadAvatar(Context context, String agentAvatar, String fallbackName) {
        String key = normalizeAvatarKey(agentAvatar);
        if (!key.isEmpty()) {
            String asset = "agent-avatars/" + key + ".png";
            try (InputStream stream = context.getAssets().open(asset)) {
                Bitmap decoded = BitmapFactory.decodeStream(stream);
                if (decoded != null) return prepareAvatar(decoded);
            } catch (IOException ignored) {
                // Fall back to initials below if the asset is unavailable.
            }
        }
        return NotificationAvatar.fallback(fallbackName);
    }

    private static Bitmap prepareAvatar(Bitmap bitmap) {
        Bitmap circular = NotificationAvatar.circle(bitmap);
        if (circular == null) return null;
        int largest = Math.max(circular.getWidth(), circular.getHeight());
        if (largest > 128) {
            return Bitmap.createScaledBitmap(
                circular,
                Math.max(1, circular.getWidth() * 128 / largest),
                Math.max(1, circular.getHeight() * 128 / largest),
                true
            );
        }
        return circular;
    }

    private static String normalizeAvatarKey(String raw) {
        String value = trimmed(raw);
        if (value.isEmpty()) return "";
        switch (value) {
            case "🦊": return "nova";
            case "🦉": return "atlas";
            case "🐼": return "pixel";
            case "🦁": return "orbit";
            case "🐻": return "echo";
            case "🦋": return "sage";
            case "🌿": return "bolt";
            case "⭐": return "muse";
            case "🎨": return "scout";
            case "🧭": return "cosmo";
            default:
                return value.matches("[A-Za-z]{3,5}") ? value.toLowerCase(Locale.ROOT) : "";
        }
    }

    private static String resolveSenderName(String agentName, String fallbackTitle) {
        String name = trimmed(agentName);
        if (!name.isEmpty()) return name;
        String fallback = trimmed(fallbackTitle);
        int sep = fallback.indexOf(" · ");
        if (sep > 0) fallback = fallback.substring(0, sep).trim();
        return fallback.isEmpty() ? "Agent" : fallback;
    }

    private static String resolveAgentKey(String agentId, String senderName, String cardId) {
        String id = trimmed(agentId);
        if (!id.isEmpty()) return id;
        String name = trimmed(senderName);
        if (!name.isEmpty()) return name;
        String card = trimmed(cardId);
        return card.isEmpty() ? "agent" : card;
    }

    private static String shortcutId(String scope, String agentKey) {
        return "agent-" + UUID.nameUUIDFromBytes((normalizeScope(scope) + "\n" + agentKey).getBytes(StandardCharsets.UTF_8));
    }

    private static String normalizeScope(String scope) {
        return scope == null ? "" : scope.replaceAll("/+$", "");
    }

    private static String trimmed(String value) {
        return value == null ? "" : value.trim();
    }
}
