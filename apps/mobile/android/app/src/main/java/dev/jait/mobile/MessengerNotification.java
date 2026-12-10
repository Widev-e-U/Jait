package dev.jait.mobile;

import android.app.Notification;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import androidx.core.app.NotificationCompat;
import androidx.core.app.Person;
import androidx.core.content.pm.ShortcutInfoCompat;
import androidx.core.content.pm.ShortcutManagerCompat;
import androidx.core.graphics.drawable.IconCompat;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;

/** Messenger metadata for the unread events retained by ChatNotifications. */
final class MessengerNotification {
    private static final String EXTRA = "jait.messenger";
    private final Bundle state;
    private final Bundle events;

    private MessengerNotification(Bundle state) {
        this.state = new Bundle(state);
        Bundle savedEvents = state.getBundle("events");
        events = savedEvents == null ? new Bundle() : new Bundle(savedEvents);
        this.state.putBundle("events", events);
    }

    static boolean isMessage(String cardId, String link) {
        return cardId.startsWith("matrix-room:") && link != null && link.startsWith("/messenger?") && !link.contains("\\");
    }

    static MessengerNotification restore(Notification notification) {
        Bundle state = notification.extras.getBundle(EXTRA);
        return state == null ? null : new MessengerNotification(state);
    }

    static MessengerNotification start(Notification previous, String cardId, String link, String scope, String title) {
        MessengerNotification conversation = previous == null ? null : restore(previous);
        if (conversation == null || !link.equals(conversation.state.getString("link"))
            || !normalizeScope(scope).equals(conversation.state.getString("scope"))) {
            conversation = new MessengerNotification(new Bundle());
            conversation.state.putString("cardId", cardId);
            conversation.state.putString("link", link);
            conversation.state.putString("scope", normalizeScope(scope));
        }
        conversation.state.putString("title", title == null || title.trim().isEmpty() ? "Messenger" : title);
        return conversation;
    }

    private static String normalizeScope(String scope) {
        return scope == null ? "" : scope.replaceAll("/+$", "");
    }

    void append(String id, String groupSender, String groupSenderId, long timestamp) {
        Bundle event = new Bundle();
        boolean group = groupSender != null && !groupSender.isEmpty();
        if (group) {
            event.putString("sender", groupSender);
            if (groupSenderId != null && !groupSenderId.isEmpty()) event.putString("senderId", groupSenderId);
        }
        // A notification can arrive before the bridge has identified the direct peer.
        state.putBoolean("group", group);
        event.putLong("time", timestamp > 0 ? timestamp : System.currentTimeMillis());
        events.putBundle(id, event);
    }

    void remove(String id) {
        events.remove(id);
    }

    void setAvatar(String eventId, Bitmap bitmap) {
        bitmap = prepareAvatar(bitmap);
        Bundle event = events.getBundle(eventId);
        if (event != null) event.putParcelable("avatar", bitmap);
        if (!state.getBoolean("group")) state.putParcelable("avatar", bitmap);
    }

    private static Bitmap prepareAvatar(Bitmap bitmap) {
        bitmap = NotificationAvatar.circle(bitmap);
        int largest = Math.max(bitmap.getWidth(), bitmap.getHeight());
        if (largest > 128) {
            bitmap = Bitmap.createScaledBitmap(bitmap, Math.max(1, bitmap.getWidth() * 128 / largest),
                Math.max(1, bitmap.getHeight() * 128 / largest), true);
        }
        return bitmap;
    }

    boolean hasImage(String eventId) {
        Bundle event = events.getBundle(eventId);
        return event != null && event.containsKey("image");
    }

    void setImage(String eventId, Uri uri) {
        Bundle event = events.getBundle(eventId);
        Bundle updated = event == null ? new Bundle() : new Bundle(event);
        updated.putParcelable("image", uri);
        events.putBundle(eventId, updated);
    }

    void apply(Context context, NotificationCompat.Builder builder, List<String> ids, List<String> lines,
               boolean updateShortcut) {
        String title = state.getString("title", "Messenger");
        boolean group = state.getBoolean("group");
        Bitmap peerAvatar = state.getParcelable("avatar");
        IconCompat peerIcon = IconCompat.createWithBitmap(
            peerAvatar == null ? NotificationAvatar.fallback(title) : peerAvatar);
        Person peer = new Person.Builder().setName(title).setIcon(peerIcon).build();
        NotificationCompat.MessagingStyle style = new NotificationCompat.MessagingStyle(
            new Person.Builder().setName("You").build());
        if (group) style.setConversationTitle(title);
        style.setGroupConversation(group);
        String latestId = ids.get(ids.size() - 1);
        Person latestSender = peer;
        Bitmap latestSenderAvatar = null;
        Map<String, Bitmap> senderAvatars = new HashMap<>();
        if (group) {
            // Android uses the first Person in each consecutive run of messages from a sender.
            for (String id : ids) {
                Bundle event = events.getBundle(id);
                if (event == null) continue;
                String senderId = event.getString("senderId");
                Bitmap photo = event.getParcelable("avatar");
                if (senderId != null && photo != null) senderAvatars.put(senderId, photo);
            }
        }
        for (int i = 0; i < ids.size(); i++) {
            String id = ids.get(i);
            Bundle event = events.getBundle(id);
            String sender = event == null ? null : event.getString("sender");
            Person person = peer;
            String text = lines.get(i);
            if (sender != null) {
                String prefix = sender + ": ";
                if (text.startsWith(prefix)) text = text.substring(prefix.length());
            }
            if (group && sender != null) {
                String senderId = event.getString("senderId");
                Person.Builder personBuilder = new Person.Builder().setName(sender).setKey(senderId);
                Bitmap senderAvatar = senderId == null ? event.getParcelable("avatar") : senderAvatars.get(senderId);
                if (senderAvatar != null) personBuilder.setIcon(IconCompat.createWithBitmap(senderAvatar));
                if (id.equals(latestId)) latestSenderAvatar = senderAvatar;
                person = personBuilder.build();
            }
            if (id.equals(latestId)) latestSender = person;
            long timestamp = event == null ? 0 : event.getLong("time");
            Uri image = event == null ? null : event.getParcelable("image");
            if (image != null) {
                style.addMessage(new NotificationCompat.MessagingStyle.Message("Photo", timestamp, person)
                    .setData("image/jpeg", image));
            }
            if (image == null || (!text.isEmpty() && !"Photo".equals(text))) style.addMessage(text, timestamp, person);
        }
        builder.setStyle(style).setLargeIcon(latestSenderAvatar)
            .setGroup(null).setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_ALL);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            String cardId = state.getString("cardId");
            String scope = state.getString("scope");
            String shortcutId = "messenger-" + UUID.nameUUIDFromBytes((scope + "\n" + cardId).getBytes(StandardCharsets.UTF_8));
            if (updateShortcut || !state.getBoolean("shortcutPublished")) {
                Intent intent = NotificationNavigation.intent(context, cardId, state.getString("link"), scope)
                    .setAction(Intent.ACTION_VIEW);
                IconCompat senderIcon = latestSender.getIcon();
                if (senderIcon == null) {
                    senderIcon = IconCompat.createWithBitmap(NotificationAvatar.fallback(latestSender.getName().toString()));
                }
                ShortcutInfoCompat shortcut = new ShortcutInfoCompat.Builder(context, shortcutId)
                    .setShortLabel(title).setIcon(senderIcon).setLongLived(true)
                    .setPerson(latestSender).setIntent(intent).build();
                try {
                    state.putBoolean("shortcutPublished", ShortcutManagerCompat.pushDynamicShortcut(context, shortcut));
                } catch (IllegalStateException | SecurityException ignored) {
                    state.putBoolean("shortcutPublished", false);
                }
            }
            if (state.getBoolean("shortcutPublished")) builder.setShortcutId(shortcutId);
        }
        Bundle extras = new Bundle();
        extras.putBundle(EXTRA, state);
        builder.addExtras(extras);
    }
}
