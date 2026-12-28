package dev.jait.mobile;

import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Intent;
import android.graphics.Color;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import androidx.core.app.NotificationCompat;
import androidx.core.app.RemoteInput;
import com.google.firebase.messaging.FirebaseMessagingService;
import com.google.firebase.messaging.RemoteMessage;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

public class JaitMessagingService extends FirebaseMessagingService {
    // Firebase invokes delivery on a worker. Queue raises and clears together so
    // windows are created and removed in order on the Android UI thread.
    private final Handler ui = new Handler(Looper.getMainLooper());

    private void onUiThread(Runnable action) {
        if (Looper.myLooper() == ui.getLooper()) action.run();
        else ui.post(action);
    }

    @Override
    public void onNewToken(String token) {
        super.onNewToken(token);
        registerToken(token);
    }

    private void registerToken(String token) {
        new Thread(() -> {
            try {
                android.content.SharedPreferences prefs = getSharedPreferences("jait-push", MODE_PRIVATE);
                String gatewayUrl = prefs.getString("gatewayUrl", "");
                String authToken = prefs.getString("authToken", "");
                String deviceId = prefs.getString("deviceId", "");
                if (gatewayUrl.isEmpty() || authToken.isEmpty() || deviceId.isEmpty()) return;
                JSONObject payload = new JSONObject();
                payload.put("id", deviceId);
                payload.put("name", "Jait Android");
                payload.put("platform", "mobile");
                payload.put("pushToken", token);
                payload.put("capabilities", new org.json.JSONArray().put("notifications").put("agent-question-overlay"));
                HttpURLConnection connection = (HttpURLConnection) new URL(gatewayUrl + "/api/mobile/devices/register").openConnection();
                connection.setRequestMethod("POST");
                connection.setRequestProperty("Authorization", "Bearer " + authToken);
                connection.setRequestProperty("Content-Type", "application/json");
                connection.setDoOutput(true);
                byte[] body = payload.toString().getBytes(StandardCharsets.UTF_8);
                try (OutputStream output = connection.getOutputStream()) { output.write(body); }
                connection.getResponseCode();
                connection.disconnect();
            } catch (Exception ignored) {
            }
        }, "jait-push-refresh").start();
    }

    @Override
    public void onMessageReceived(RemoteMessage message) {
        String type = message.getData().get("type");
        if ("chat.notification-read".equals(type)) {
            String id = message.getData().get("id");
            ChatNotifications.clear(this, message.getData().get("replaceId"), id);
            if (id != null && (id.startsWith("question:") || id.startsWith("consent:"))) {
                String requestId = id.substring(id.indexOf(':') + 1);
                ((NotificationManager) getSystemService(NOTIFICATION_SERVICE))
                    .cancel(AgentPromptActivity.notificationId(requestId));
                WearBridge.relayDismiss(this, requestId);
            }
            return;
        }
        if ("chat.completed".equals(type)) {
            String id = message.getData().get("id");
            if (id != null) {
                String replaceId = message.getData().get("replaceId");
                String cardId = replaceId == null || replaceId.isEmpty() ? id : replaceId;
                String roomId = message.getData().get("roomId");
                String eventId = message.getData().get("eventId");
                String groupSender = message.getData().get("groupSender");
                ChatNotifications.show(this, id,
                    message.getData().get("title"), message.getData().get("body"),
                    replaceId, message.getData().get("link"),
                    NotificationNavigation.scope(this), message.getData().getOrDefault("sessionId", ""), true, null,
                    groupSender, message.getData().get("groupSenderId"), notificationTimestamp(message.getData().get("timestamp")),
                    "true".equals(message.getData().get("synchronized")),
                    message.getData().get("agentId"), message.getData().get("agentName"),
                    message.getData().get("agentAvatar"));
                NotificationImage.fetchAvatarNow(this, cardId, id, roomId, eventId);
                if ("true".equals(message.getData().get("imageAvailable"))) {
                    NotificationImage.fetchNow(this, cardId, id, roomId, eventId);
                }
            }
            return;
        }
        if ("alarm.schedule".equals(type)) {
            scheduleAlarm(message);
            return;
        }
        if ("attention.cleared".equals(type)) {
            String requestId = message.getData().get("requestId");
            onUiThread(() -> clearAttention(requestId));
            return;
        }
        if (!"attention.raised".equals(type)) return;
        String rawItem = message.getData().get("item");
        if (rawItem == null) return;
        try {
            JSONObject item = new JSONObject(rawItem);
            onUiThread(() -> showAttention(item));
        } catch (JSONException ignored) {
        }
    }

    private static long notificationTimestamp(String raw) {
        if (raw == null) return 0;
        try { return Long.parseLong(raw); }
        catch (NumberFormatException ignored) { return 0; }
    }

    /**
     * Answered on another device — drop this phone's card and the watch mirror. The device that
     * actually answered is excluded server-side, so this only ever arrives as news.
     */
    private void clearAttention(String requestId) {
        if (requestId == null || requestId.isEmpty()) return;
        ((NotificationManager) getSystemService(NOTIFICATION_SERVICE))
            .cancel(AgentPromptActivity.notificationId(requestId));
        WearBridge.relayDismiss(this, requestId);
        Intent dismissIntent = new Intent(AgentPromptActivity.ACTION_DISMISS);
        dismissIntent.setPackage(getPackageName());
        dismissIntent.putExtra(AgentPromptActivity.EXTRA_REQUEST_ID, requestId);
        sendBroadcast(dismissIntent);
    }

    private void showAttention(JSONObject item) {
        String requestId = item.optString("requestId", "");
        if (requestId.isEmpty() || ChatNotifications.wasCleared(this, item.optString("key"))) return;

        WearBridge.relayAttention(this, item);

        JSONObject detail = item.optJSONObject("detail");
        if (AttentionApi.KIND_QUESTION.equals(item.optString("kind"))
            && detail != null
            && detail.optJSONArray("questions") != null) {
            showQuestion(detail, item);
            return;
        }
        showAttentionNotification(item, requestId, null, false, false);
        if (AttentionApi.KIND_CONSENT.equals(item.optString("kind"))
            && AgentOverlayWindow.canShow(this) && AgentDeviceState.isActive(this)) {
            AgentOverlayWindow.showApproval(getApplicationContext(), requestId, item);
        }
    }

    private void scheduleAlarm(RemoteMessage message) {
        try {
            String alarmId = message.getData().get("id");
            long at = Long.parseLong(message.getData().get("at"));
            android.app.AlarmManager manager = (android.app.AlarmManager) getSystemService(ALARM_SERVICE);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && !manager.canScheduleExactAlarms()) return;
            Intent intent = new Intent(this, AgentOverlayPlugin.AlarmReceiver.class);
            intent.putExtra("id", alarmId);
            intent.putExtra("title", message.getData().get("title"));
            intent.putExtra("body", message.getData().get("body"));
            PendingIntent pendingIntent = PendingIntent.getBroadcast(this, alarmId.hashCode(), intent, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
            manager.setAlarmClock(new android.app.AlarmManager.AlarmClockInfo(at, pendingIntent), pendingIntent);
        } catch (Exception ignored) {
        }
    }

    private void showQuestion(JSONObject request, JSONObject item) {
        String requestId = request.optString("id");
        if (requestId.isEmpty()) return;

        AgentDeviceState.Snapshot deviceState = AgentDeviceState.read(this);
        boolean overlayAvailable = AgentOverlayWindow.canShow(this);
        AgentQuestionPresentation.Mode mode = AgentQuestionPresentation.modeFor(
            deviceState.interactive,
            deviceState.locked,
            overlayAvailable
        );
        boolean launchActivityFallback = mode == AgentQuestionPresentation.Mode.DIRECT_ACTIVITY;
        boolean allowFullScreenIntent = launchActivityFallback;
        if (mode == AgentQuestionPresentation.Mode.SYSTEM_OVERLAY) {
            boolean overlayShown = AgentOverlayWindow.show(getApplicationContext(), request);
            launchActivityFallback = !overlayShown && AgentDeviceState.isActive(this);
            allowFullScreenIntent = launchActivityFallback;
        }

        Intent intent = new Intent(this, AgentPromptActivity.class);
        intent.putExtra(AgentPromptActivity.EXTRA_REQUEST, request.toString());
        intent.putExtra(AgentPromptActivity.EXTRA_DIRECT_SUBMIT, true);
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);

        showAttentionNotification(
            item,
            requestId,
            intent,
            allowFullScreenIntent,
            mode == AgentQuestionPresentation.Mode.NOTIFICATION_ONLY
        );

        if (launchActivityFallback) {
            try {
                startActivity(intent);
            } catch (RuntimeException ignored) {
            }
        }
    }

    /**
     * Posts the phone's card for an attention item.
     *
     * <p>The card is {@code localOnly}: the watch runs its own Jait app and posts a native card
     * with the same actions, so letting this one bridge across would show the user the same
     * request twice on the same wrist.
     *
     * @param promptIntent activity to open on tap, or null to just open the app
     */
    private void showAttentionNotification(
        JSONObject item,
        String requestId,
        Intent promptIntent,
        boolean allowFullScreenIntent,
        boolean quiet
    ) {
        QuestionNotifications.ensureChannel(this);
        int notificationId = AgentPromptActivity.notificationId(requestId);
        String rawLink = item.optString("link", "");
        String link = rawLink.startsWith("/") && !rawLink.startsWith("//") && !rawLink.contains("\\")
            ? rawLink
            : "/chat?sessionId=" + android.net.Uri.encode(item.optString("sessionId", ""));
        String id = item.optString("key");
        String scope = NotificationNavigation.scope(this);
        Intent chatIntent = NotificationNavigation.intent(this, id, link, scope).putExtra("notificationId", id);
        Intent dismissed = new Intent(this, ChatNotificationDismissReceiver.class)
            .setData(android.net.Uri.parse("jait-notification://dismiss/" + android.net.Uri.encode(id)))
            .putExtra("notificationId", id).putExtra("scope", scope);
        Intent contentIntent = chatIntent;
        PendingIntent pendingIntent = PendingIntent.getActivity(
            this, notificationId, contentIntent,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );

        String body = item.optString("body", "Jait needs your input to continue.");
        JSONObject detail = item.optJSONObject("detail");
        JSONObject agentNotif = detail == null ? null : detail.optJSONObject("agentNotification");
        String agentId = firstNonEmpty(item.optString("agentId", ""), agentNotif == null ? "" : agentNotif.optString("agentId", ""));
        String agentName = firstNonEmpty(item.optString("agentName", ""), agentNotif == null ? "" : agentNotif.optString("agentName", ""));
        String agentAvatar = firstNonEmpty(item.optString("agentAvatar", ""), agentNotif == null ? "" : agentNotif.optString("agentAvatar", ""));
        NotificationCompat.Builder notification = new NotificationCompat.Builder(this, QuestionNotifications.CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_jait_notification)
            .setColor(Color.rgb(59, 130, 246))
            .setContentTitle(AgentQuestionPresentation.titleFor(item.optString("title")))
            .setContentText(body)
            .setStyle(new NotificationCompat.BigTextStyle().bigText(body))
            .setCategory(quiet ? NotificationCompat.CATEGORY_MESSAGE : NotificationCompat.CATEGORY_ALARM)
            .setPriority(NotificationCompat.PRIORITY_MAX)
            .setDefaults(NotificationCompat.DEFAULT_SOUND | NotificationCompat.DEFAULT_VIBRATE)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setContentIntent(pendingIntent)
            .setDeleteIntent(PendingIntent.getBroadcast(this, 0, dismissed,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .setLocalOnly(true)
            .setTimeoutAfter(300_000L);
        if (AgentConversationNotification.isAgent(agentName, agentAvatar)) {
            AgentConversationNotification.applySingle(
                this, notification, id.isEmpty() ? requestId : id, link, scope,
                agentId, agentName, agentAvatar, body, System.currentTimeMillis()
            );
        }
        if (allowFullScreenIntent) {
            PendingIntent prompt = PendingIntent.getActivity(this, notificationId, promptIntent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
            notification.setFullScreenIntent(prompt, true);
        }
        addAttentionActions(notification, item, requestId);


        ((NotificationManager) getSystemService(NOTIFICATION_SERVICE))
            .notify(notificationId, notification.build());
    }

    private static String firstNonEmpty(String primary, String fallback) {
        if (primary != null && !primary.trim().isEmpty()) return primary.trim();
        return fallback == null ? "" : fallback.trim();
    }

    /**
     * Turns the item's actions into notification buttons. Android shows at most three, which is
     * exactly the cap the gateway already applies when it builds the list.
     */
    private void addAttentionActions(
        NotificationCompat.Builder notification,
        JSONObject item,
        String requestId
    ) {
        JSONArray actions = item.optJSONArray("actions");
        if (actions == null) return;
        String kind = item.optString("kind");
        for (int index = 0; index < Math.min(actions.length(), 3); index++) {
            JSONObject action = actions.optJSONObject(index);
            if (action == null) continue;
            String actionId = action.optString("id", "");
            String actionKind = action.optString("kind", "");
            String label = action.optString("label", actionId);
            if (actionId.isEmpty() || label.isEmpty()) continue;

            Intent intent = new Intent(this, AttentionActionReceiver.class);
            intent.setAction(AttentionActionReceiver.ACTION_RESOLVE);
            intent.setPackage(getPackageName());
            intent.putExtra(AttentionActionReceiver.EXTRA_KIND, kind);
            intent.putExtra(AttentionActionReceiver.EXTRA_REQUEST_ID, requestId);
            intent.putExtra(AttentionActionReceiver.EXTRA_ACTION_KIND, actionKind);
            intent.putExtra(AttentionActionReceiver.EXTRA_ACTION_ID, actionId);
            // Inline reply needs a mutable PendingIntent so the system can attach the typed text.
            boolean isReply = AttentionApi.ACTION_REPLY.equals(actionKind);
            PendingIntent pendingIntent = PendingIntent.getBroadcast(
                this,
                (requestId + ":" + actionId).hashCode(),
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT
                    | (isReply ? PendingIntent.FLAG_MUTABLE : PendingIntent.FLAG_IMMUTABLE)
            );

            NotificationCompat.Action.Builder builder = new NotificationCompat.Action.Builder(
                R.drawable.ic_jait_notification, label, pendingIntent
            );
            if (isReply) {
                builder.addRemoteInput(
                    new RemoteInput.Builder(AttentionActionReceiver.KEY_REPLY)
                        .setLabel(label)
                        .build()
                );
            }
            notification.addAction(builder.build());
        }
    }

    private Intent launchIntent() {
        Intent intent = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (intent == null) intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        return intent;
    }
}
