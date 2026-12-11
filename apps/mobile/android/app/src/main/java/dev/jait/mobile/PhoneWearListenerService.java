package dev.jait.mobile;

import android.app.NotificationManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import com.google.android.gms.wearable.MessageEvent;
import com.google.android.gms.wearable.WearableListenerService;
import java.io.BufferedReader;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.Date;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.TimeZone;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Handles watch answers and serves authenticated, read-only chat snapshots to paired watches.
 * Gateway credentials stay on the phone and are never sent over the Wearable Data Layer.
 */
public class PhoneWearListenerService extends WearableListenerService {
    private static final String ANSWER_PATH = "/jait/answer";
    private static final String SNAPSHOT_REQUEST_PATH = "/jait/snapshot/request";
    private static final int SNAPSHOT_THREAD_LIMIT = 50;
    private static final int DISPLAY_THREAD_LIMIT = 6;
    private static final int MESSAGE_LIMIT = 8;
    /** Mirrors the chat panel: Recent never carries more than this many rows. */
    private static final int RECENT_LIMIT = 10;
    /** Home Projects/Personal sections (Dec 8 design): metadata-only caps. */
    private static final int PROJECT_LIMIT = 6;
    private static final int PROJECT_SESSION_LIMIT = 4;
    private static final int PERSONAL_LIMIT = 6;
    private static final int RECENT_MESSAGE_CHARS = 2000;

    @Override
    public void onMessageReceived(MessageEvent event) {
        if (SNAPSHOT_REQUEST_PATH.equals(event.getPath())) {
            String sourceNodeId = event.getSourceNodeId();
            new Thread(
                () -> WearBridge.relaySnapshot(this, sourceNodeId, fetchSnapshot(this)),
                "jait-watch-snapshot-fetch"
            ).start();
            return;
        }
        if (!ANSWER_PATH.equals(event.getPath())) return;
        handleAnswer(event);
    }

    private void handleAnswer(MessageEvent event) {
        try {
            JSONObject payload = new JSONObject(new String(event.getData(), StandardCharsets.UTF_8));
            String requestId = payload.optString("requestId", "");
            if (requestId.isEmpty()) return;
            boolean cancelled = payload.optBoolean("cancelled", false);
            JSONObject result = cancelled ? null : payload.optJSONObject("result");
            String sourceNodeId = event.getSourceNodeId();
            String attemptId = payload.optString("attemptId", "");
            AgentQuestionApi.submit(this, requestId, result, cancelled, (accepted, error) -> {
                try {
                    JSONObject acknowledgement = new JSONObject();
                    acknowledgement.put("requestId", requestId);
                    acknowledgement.put("attemptId", attemptId);
                    acknowledgement.put("accepted", accepted);
                    acknowledgement.put("cancelled", cancelled);
                    acknowledgement.put("error", error);
                    com.google.android.gms.wearable.Wearable.getMessageClient(this).sendMessage(
                        sourceNodeId, "/jait/answer/result", acknowledgement.toString().getBytes(StandardCharsets.UTF_8));
                } catch (JSONException ignored) { }
                if (!accepted) return;
                ((NotificationManager) getSystemService(NOTIFICATION_SERVICE))
                    .cancel(AgentPromptActivity.notificationId(requestId));
                Intent dismissIntent = new Intent(AgentPromptActivity.ACTION_DISMISS);
                dismissIntent.setPackage(getPackageName());
                dismissIntent.putExtra(AgentPromptActivity.EXTRA_REQUEST_ID, requestId);
                sendBroadcast(dismissIntent);
            });
        } catch (JSONException ignored) {
        }
    }

    /**
     * Proactively pushes a fresh snapshot to every reachable watch — called whenever the phone
     * relays an attention item so watch metrics match the alert the user just saw.
     */
    static void pushSnapshot(Context context) {
        Context appContext = context.getApplicationContext();
        new Thread(
            () -> WearBridge.relaySnapshotToAll(appContext, fetchSnapshot(appContext)),
            "jait-watch-snapshot-push"
        ).start();
    }

    private static JSONObject fetchSnapshot(Context context) {
        JSONObject snapshot = new JSONObject();
        try {
            SharedPreferences preferences =
                context.getSharedPreferences("jait-push", Context.MODE_PRIVATE);
            String gatewayUrl = preferences.getString("gatewayUrl", "");
            String authToken = preferences.getString("authToken", "");
            if (gatewayUrl == null || gatewayUrl.isEmpty() || authToken == null || authToken.isEmpty()) {
                return errorSnapshot("Open Jait on your phone to connect");
            }

            String baseUrl = gatewayUrl.endsWith("/")
                ? gatewayUrl.substring(0, gatewayUrl.length() - 1)
                : gatewayUrl;
            JSONObject response = getJson(
                baseUrl + "/api/threads?limit=" + SNAPSHOT_THREAD_LIMIT,
                authToken
            );
            JSONArray threads = response.optJSONArray("threads");
            if (threads == null) threads = new JSONArray();

            // Recent mirrors the web chat panel, so it needs the same inputs the
            // panel merges: active sessions, saved agents (chatSessionId +
            // avatar + liveState) and team rooms. Each is fail-soft — a missed
            // read leaves Recent shorter, never breaks the thread snapshot.
            JSONArray sessions = fetchJsonArray(baseUrl + "/api/sessions?status=active&limit=" + RECENT_LIMIT, authToken, "sessions");
            JSONArray agents = fetchJsonArray(baseUrl + "/api/persona-agents", authToken, "agents");
            JSONArray rooms = fetchJsonArray(baseUrl + "/api/team-rooms", authToken, "rooms");
            Map<String, JSONObject> agentsById = new HashMap<>();
            for (int agentIndex = 0; agentIndex < agents.length(); agentIndex++) {
                JSONObject agent = agents.optJSONObject(agentIndex);
                if (agent != null) agentsById.put(agent.optString("id", ""), agent);
            }

            int activeThreads = 0;
            int updatedToday = 0;
            String today = utcDay(System.currentTimeMillis());
            JSONArray displayThreads = new JSONArray();
            for (int index = 0; index < threads.length(); index++) {
                JSONObject thread = threads.optJSONObject(index);
                if (thread == null) continue;
                String status = thread.optString("status", "idle");
                if ("running".equals(status)) activeThreads++;
                if (thread.optString("updatedAt", "").startsWith(today)) updatedToday++;
                if (displayThreads.length() >= DISPLAY_THREAD_LIMIT) continue;

                JSONObject displayThread = new JSONObject();
                String threadId = thread.optString("id", "");
                displayThread.put("id", threadId);
                displayThread.put("title", thread.optString("title", "Untitled chat"));
                displayThread.put("status", status);
                displayThread.put("providerId", thread.optString("providerId", "jait"));
                JSONObject threadAgent = agentsById.get(thread.optString("personaAgentId", ""));
                if (threadAgent != null) {
                    displayThread.put("agentId", threadAgent.optString("id", ""));
                    displayThread.put("agentName", threadAgent.optString("name", ""));
                    displayThread.put("avatar", threadAgent.optString("avatar", ""));
                }
                displayThread.put("updatedAt", thread.optString("updatedAt", ""));
                displayThread.put("messages", fetchMessages(baseUrl, authToken, threadId));
                displayThreads.put(displayThread);
            }

            snapshot.put("connected", true);
            snapshot.put("syncedAt", System.currentTimeMillis());
            snapshot.put("totalThreads", threads.length());
            snapshot.put("activeThreads", activeThreads);
            snapshot.put("updatedToday", updatedToday);
            snapshot.put("threads", displayThreads);
            JSONArray recent = buildRecentEntries(sessions, agents, rooms, threads);
            attachRecentMessages(baseUrl, authToken, recent);
            snapshot.put("recent", recent);
            // Projects and Personal chats for the home list (Dec 8 design),
            // fail-soft like Recent. Metadata only: transcripts for these rows
            // reuse the Recent messages on matching ids (fetch-on-open is a
            // follow-up), which keeps the snapshot small and fast to build.
            JSONArray projectRecords = fetchJsonArray(
                baseUrl + "/api/projects?status=active&limit=" + PROJECT_LIMIT, authToken, "projects");
            snapshot.put("projects", buildProjectGroups(projectRecords, agents, threads));
            JSONArray personalSessions = fetchJsonArray(
                baseUrl + "/api/sessions?status=active&personal=true&limit=10", authToken, "sessions");
            snapshot.put("personal", buildPersonalEntries(personalSessions, agents, threads));
            return snapshot;
        } catch (Exception error) {
            return errorSnapshot("Phone could not reach Jait");
        }
    }

    /**
     * Recent rows mirroring the web chat panel (useRecentChats + the App
     * recentChats merge): agents with running/blocked delivery threads are
     * promoted first by latest thread activity, then sessions and team rooms
     * interleaved by recency, deduped by id and capped at RECENT_LIMIT.
     * Pure over already-fetched gateway arrays so it can be unit-tested
     * without any network access.
     */
    static JSONArray buildRecentEntries(
        JSONArray sessions,
        JSONArray agents,
        JSONArray rooms,
        JSONArray threads
    ) throws JSONException {
        Map<String, JSONObject> agentsById = new HashMap<>();
        Map<String, JSONObject> agentsBySession = new HashMap<>();
        Map<String, List<JSONObject>> childrenByParent = new HashMap<>();
        if (agents != null) {
            for (int index = 0; index < agents.length(); index++) {
                JSONObject agent = agents.optJSONObject(index);
                if (agent == null) continue;
                String agentId = agent.optString("id", "");
                agentsById.put(agentId, agent);
                String chatSessionId = agent.optString("chatSessionId", "");
                if (!chatSessionId.isEmpty()) agentsBySession.put(chatSessionId, agent);
                String parentId = agent.optString("reportsToId", "");
                if (!parentId.isEmpty() && !parentId.equals(agentId)) {
                    childrenByParent.computeIfAbsent(parentId, key -> new ArrayList<>()).add(agent);
                }
            }
        }

        // Latest running/blocked delivery-thread activity per agent.
        Map<String, JSONObject> activityByAgent = new HashMap<>();
        if (threads != null) {
            for (int index = 0; index < threads.length(); index++) {
                JSONObject thread = threads.optJSONObject(index);
                if (thread == null) continue;
                String agentId = thread.optString("personaAgentId", "");
                String status = thread.optString("status", "");
                if (agentId.isEmpty() || (!"running".equals(status) && !"blocked".equals(status))) continue;
                String updatedAt = thread.optString("updatedAt", "");
                JSONObject current = activityByAgent.get(agentId);
                boolean running = (current != null && current.optBoolean("running", false)) || "running".equals(status);
                if (current == null || updatedAt.compareTo(current.optString("updatedAt", "")) > 0) {
                    JSONObject activity = new JSONObject();
                    activity.put("updatedAt", updatedAt);
                    activity.put("running", running);
                    activityByAgent.put(agentId, activity);
                } else if (running) {
                    current.put("running", true);
                }
            }
        }

        Map<String, JSONObject> sessionsById = new HashMap<>();
        List<JSONObject> sessionRows = new ArrayList<>();
        if (sessions != null) {
            for (int index = 0; index < sessions.length(); index++) {
                JSONObject session = sessions.optJSONObject(index);
                if (session == null || session.optString("id", "").isEmpty()) continue;
                if ("archived".equals(session.optString("status", ""))) continue;
                sessionsById.put(session.optString("id", ""), session);
                sessionRows.add(session);
            }
        }

        // Promoted rows: a working agent's chat ahead of the recency rows.
        List<JSONObject> promoted = new ArrayList<>();
        for (JSONObject agent : agentsById.values()) {
            String chatSessionId = agent.optString("chatSessionId", "");
            JSONObject activity = activityByAgent.get(agent.optString("id", ""));
            if (chatSessionId.isEmpty() || activity == null) continue;
            JSONObject session = sessionsById.get(chatSessionId);
            String activityAt = activity.optString("updatedAt", "");
            String shownAt = session != null && !session.optString("lastActiveAt", "").isEmpty()
                ? session.optString("lastActiveAt", "")
                : activityAt;
            JSONObject entry = agentRecentEntry(agent, activity, loopStatus(session));
            entry.put("id", chatSessionId);
            entry.put("updatedAt", shownAt);
            entry.put("activityAt", activityAt);
            promoted.add(entry);
        }
        promoted.sort(Comparator
            .comparing((JSONObject entry) -> entry.optString("activityAt", ""), Comparator.reverseOrder())
            .thenComparing(entry -> entry.optString("title", "")));

        // Regular rows: sessions and team rooms interleaved by recency.
        List<JSONObject> regular = new ArrayList<>();
        for (JSONObject session : sessionRows) {
            JSONObject agent = agentsBySession.get(session.optString("id", ""));
            JSONObject activity = agent == null ? null : activityByAgent.get(agent.optString("id", ""));
            regular.add(sessionRecentEntry(session, agent, activity));
        }
        if (rooms != null) {
            for (int index = 0; index < rooms.length(); index++) {
                JSONObject room = rooms.optJSONObject(index);
                if (room == null || room.optString("id", "").isEmpty()) continue;
                if (sessionsById.containsKey(room.optString("id", ""))) continue;
                regular.add(roomRecentEntry(room, agentsById, childrenByParent, activityByAgent));
            }
        }
        regular.sort(Comparator
            .comparing((JSONObject entry) -> entry.optString("updatedAt", ""), Comparator.reverseOrder())
            .thenComparing(entry -> entry.optString("id", "")));

        JSONArray recent = new JSONArray();
        Set<String> seen = new HashSet<>();
        for (JSONObject entry : promoted) {
            if (recent.length() >= RECENT_LIMIT) break;
            if (seen.add(entry.optString("id", ""))) recent.put(entry);
        }
        for (JSONObject entry : regular) {
            if (recent.length() >= RECENT_LIMIT) break;
            if (seen.add(entry.optString("id", ""))) recent.put(entry);
        }
        return recent;
    }

    /**
     * Projects for the watch home list: folder title plus each project's
     * newest chats as Recent-style entries, capped per project. Pure over
     * already-fetched gateway arrays so it can be unit-tested.
     */
    static JSONArray buildProjectGroups(
        JSONArray projects,
        JSONArray agents,
        JSONArray threads
    ) throws JSONException {
        JSONArray groups = new JSONArray();
        if (projects == null) return groups;
        Map<String, JSONObject> agentsBySession = agentsBySession(agents);
        Map<String, JSONObject> activityByAgent = activityByAgent(threads);
        for (int index = 0; index < projects.length() && groups.length() < PROJECT_LIMIT; index++) {
            JSONObject project = projects.optJSONObject(index);
            if (project == null) continue;
            JSONArray entries = buildSessionEntries(
                project.optJSONArray("sessions"), agentsBySession, activityByAgent, PROJECT_SESSION_LIMIT);
            if (entries.length() == 0) continue;
            String title = project.optString("title", "");
            if (title.isEmpty() || "null".equals(title)) {
                String rootPath = project.optString("rootPath", "");
                while (rootPath.endsWith("/")) rootPath = rootPath.substring(0, rootPath.length() - 1);
                int slash = rootPath.lastIndexOf('/');
                title = slash >= 0 ? rootPath.substring(slash + 1) : rootPath;
            }
            JSONObject group = new JSONObject();
            group.put("id", project.optString("id", ""));
            group.put("title", title.isEmpty() || "null".equals(title) ? "Untitled project" : title);
            group.put("sessions", entries);
            groups.put(group);
        }
        return groups;
    }

    /** Personal (project-less) chats for the watch home list, newest first. */
    static JSONArray buildPersonalEntries(
        JSONArray sessions,
        JSONArray agents,
        JSONArray threads
    ) throws JSONException {
        JSONArray personal = new JSONArray();
        if (sessions == null) return personal;
        for (int index = 0; index < sessions.length(); index++) {
            JSONObject session = sessions.optJSONObject(index);
            if (session == null || !session.optString("projectId", "").isEmpty()) continue;
            personal.put(session);
        }
        return buildSessionEntries(personal, agentsBySession(agents), activityByAgent(threads), PERSONAL_LIMIT);
    }

    private static JSONArray buildSessionEntries(
        JSONArray sessions,
        Map<String, JSONObject> agentsBySession,
        Map<String, JSONObject> activityByAgent,
        int limit
    ) throws JSONException {
        List<JSONObject> rows = new ArrayList<>();
        if (sessions != null) {
            for (int index = 0; index < sessions.length(); index++) {
                JSONObject session = sessions.optJSONObject(index);
                if (session == null || session.optString("id", "").isEmpty()) continue;
                if ("archived".equals(session.optString("status", ""))) continue;
                JSONObject agent = agentsBySession.get(session.optString("id", ""));
                JSONObject activity = agent == null ? null : activityByAgent.get(agent.optString("id", ""));
                rows.add(sessionRecentEntry(session, agent, activity));
            }
        }
        rows.sort(Comparator
            .comparing((JSONObject entry) -> entry.optString("updatedAt", ""), Comparator.reverseOrder())
            .thenComparing(entry -> entry.optString("title", "")));
        JSONArray entries = new JSONArray();
        for (JSONObject row : rows) {
            if (entries.length() >= limit) break;
            entries.put(row);
        }
        return entries;
    }

    private static Map<String, JSONObject> agentsBySession(JSONArray agents) {
        Map<String, JSONObject> bySession = new HashMap<>();
        if (agents != null) {
            for (int index = 0; index < agents.length(); index++) {
                JSONObject agent = agents.optJSONObject(index);
                if (agent == null) continue;
                String chatSessionId = agent.optString("chatSessionId", "");
                if (!chatSessionId.isEmpty()) bySession.put(chatSessionId, agent);
            }
        }
        return bySession;
    }

    private static Map<String, JSONObject> activityByAgent(JSONArray threads) throws JSONException {
        Map<String, JSONObject> activityByAgent = new HashMap<>();
        if (threads != null) {
            for (int index = 0; index < threads.length(); index++) {
                JSONObject thread = threads.optJSONObject(index);
                if (thread == null) continue;
                String agentId = thread.optString("personaAgentId", "");
                String status = thread.optString("status", "");
                if (agentId.isEmpty() || (!"running".equals(status) && !"blocked".equals(status))) continue;
                String updatedAt = thread.optString("updatedAt", "");
                JSONObject current = activityByAgent.get(agentId);
                boolean running = (current != null && current.optBoolean("running", false)) || "running".equals(status);
                if (current == null || updatedAt.compareTo(current.optString("updatedAt", "")) > 0) {
                    JSONObject activity = new JSONObject();
                    activity.put("updatedAt", updatedAt);
                    activity.put("running", running);
                    activityByAgent.put(agentId, activity);
                } else if (running) {
                    current.put("running", true);
                }
            }
        }
        return activityByAgent;
    }

    private static JSONObject agentRecentEntry(JSONObject agent, JSONObject activity, String loopStatus) throws JSONException {
        JSONObject entry = new JSONObject();
        entry.put("kind", "agent");
        entry.put("title", agent.optString("name", ""));
        entry.put("agentId", agent.optString("id", ""));
        entry.put("agentName", agent.optString("name", ""));
        entry.put("avatar", agent.optString("avatar", ""));
        entry.put("providerId", agent.optString("providerId", ""));
        entry.put("model", agent.optString("model", ""));
        String status = recentStatus(agent, activity, loopStatus);
        entry.put("status", status);
        entry.put("running", "running".equals(status));
        return entry;
    }

    private static JSONObject sessionRecentEntry(
        JSONObject session,
        JSONObject agent,
        JSONObject activity
    ) throws JSONException {
        String loopStatus = loopStatus(session);
        JSONObject entry;
        if (agent != null) {
            entry = agentRecentEntry(agent, activity, loopStatus);
        } else {
            entry = new JSONObject();
            entry.put("kind", "chat");
            entry.put("title", session.optString("name", ""));
            entry.put("avatar", "");
            String status = "running".equals(loopStatus) ? "running"
                : "waiting".equals(loopStatus) ? "waiting" : "idle";
            entry.put("status", status);
            entry.put("running", "running".equals(status));
        }
        if (entry.optString("title", "").isEmpty()) entry.put("title", "Untitled session");
        entry.put("id", session.optString("id", ""));
        entry.put("updatedAt", session.optString("lastActiveAt", ""));
        entry.put("activityAt", activity == null ? "" : activity.optString("updatedAt", ""));
        return entry;
    }

    private static JSONObject roomRecentEntry(
        JSONObject room,
        Map<String, JSONObject> agentsById,
        Map<String, List<JSONObject>> childrenByParent,
        Map<String, JSONObject> activityByAgent
    ) throws JSONException {
        List<JSONObject> members = new ArrayList<>();
        JSONArray memberIds = room.optJSONArray("memberIds");
        if (memberIds != null && memberIds.length() > 0) {
            for (int index = 0; index < memberIds.length(); index++) {
                JSONObject member = agentsById.get(memberIds.optString(index, ""));
                if (member != null) members.add(member);
            }
        } else {
            // Legacy hierarchy room: the root agent plus its reports subtree.
            Set<String> visited = new HashSet<>();
            List<JSONObject> queue = new ArrayList<>();
            JSONObject root = agentsById.get(room.optString("rootAgentId", ""));
            if (root != null) queue.add(root);
            while (!queue.isEmpty()) {
                JSONObject current = queue.remove(0);
                String currentId = current.optString("id", "");
                if (!visited.add(currentId)) continue;
                members.add(current);
                List<JSONObject> children = childrenByParent.get(currentId);
                if (children != null) queue.addAll(children);
            }
        }
        JSONArray memberAvatars = new JSONArray();
        boolean running = false;
        boolean blocked = false;
        for (JSONObject member : members) {
            if (memberAvatars.length() < 6) memberAvatars.put(member.optString("avatar", ""));
            JSONObject activity = activityByAgent.get(member.optString("id", ""));
            if (activity != null && activity.optBoolean("running", false)) running = true;
            if (activity != null && !activity.optBoolean("running", false)) blocked = true;
            if ("running".equals(member.optString("liveState", ""))) running = true;
        }
        JSONObject entry = new JSONObject();
        entry.put("kind", "room");
        entry.put("title", room.optString("name", ""));
        entry.put("id", room.optString("id", ""));
        entry.put("updatedAt", room.optString("lastActiveAt", ""));
        entry.put("activityAt", "");
        entry.put("memberAvatars", memberAvatars);
        entry.put("avatar", "");
        entry.put("status", running ? "running" : blocked ? "blocked" : "idle");
        entry.put("running", running);
        return entry;
    }

    private static String recentStatus(JSONObject agent, JSONObject activity, String loopStatus) {
        String liveState = agent == null ? "" : agent.optString("liveState", "");
        if ("running".equals(liveState) || "running".equals(loopStatus)
            || (activity != null && activity.optBoolean("running", false))) {
            return "running";
        }
        if (activity != null) return "blocked";
        if ("waiting".equals(loopStatus)) return "waiting";
        if (!liveState.isEmpty() && !"idle".equals(liveState)) return liveState;
        return "idle";
    }

    private static String loopStatus(JSONObject session) {
        if (session == null) return "";
        try {
            JSONObject metadata = new JSONObject(session.optString("metadata", ""));
            JSONObject loop = metadata.optJSONObject("loop");
            return loop == null ? "" : loop.optString("status", "");
        } catch (JSONException ignored) {
            return "";
        }
    }

    private static JSONArray fetchJsonArray(String url, String authToken, String key) {
        try {
            JSONArray values = getJson(url, authToken).optJSONArray(key);
            return values == null ? new JSONArray() : values;
        } catch (Exception ignored) {
            return new JSONArray();
        }
    }

    private static void attachRecentMessages(String baseUrl, String authToken, JSONArray recent) {
        for (int index = 0; index < recent.length(); index++) {
            JSONObject entry = recent.optJSONObject(index);
            if (entry == null) continue;
            String id = entry.optString("id", "");
            JSONArray messages = "room".equals(entry.optString("kind", ""))
                ? fetchRoomMessages(baseUrl, authToken, id)
                : fetchSessionMessages(baseUrl, authToken, id);
            try {
                entry.put("messages", messages);
            } catch (JSONException ignored) {
            }
        }
    }

    private static JSONArray fetchSessionMessages(String baseUrl, String authToken, String sessionId) {
        JSONArray messages = new JSONArray();
        if (sessionId.isEmpty()) return messages;
        try {
            JSONObject response = getJson(
                baseUrl + "/api/sessions/" + sessionId + "/messages?limit=" + MESSAGE_LIMIT,
                authToken
            );
            JSONArray rawMessages = response.optJSONArray("messages");
            if (rawMessages == null) return messages;
            for (int index = 0; index < rawMessages.length(); index++) {
                JSONObject raw = rawMessages.optJSONObject(index);
                if (raw == null) continue;
                String content = truncate(messageText(raw.opt("content")));
                if (content.isEmpty()) continue;
                JSONObject message = new JSONObject();
                message.put("role", raw.optString("role", ""));
                message.put("content", content);
                message.put("createdAt", raw.optString("createdAt", raw.optString("timestamp", "")));
                messages.put(message);
            }
        } catch (Exception ignored) {
        }
        return messages;
    }

    private static JSONArray fetchRoomMessages(String baseUrl, String authToken, String roomId) {
        JSONArray messages = new JSONArray();
        if (roomId.isEmpty()) return messages;
        try {
            JSONObject response = getJson(
                baseUrl + "/api/team-rooms/" + roomId + "?limit=" + MESSAGE_LIMIT,
                authToken
            );
            JSONArray rawMessages = response.optJSONArray("messages");
            if (rawMessages == null) return messages;
            for (int index = 0; index < rawMessages.length(); index++) {
                JSONObject raw = rawMessages.optJSONObject(index);
                if (raw == null) continue;
                String content = truncate(messageText(raw.opt("content")));
                if (content.isEmpty()) continue;
                JSONObject sender = raw.optJSONObject("sender");
                JSONObject message = new JSONObject();
                message.put("role", sender != null && "user".equals(sender.optString("kind", "")) ? "user" : "assistant");
                message.put("content", content);
                message.put("createdAt", raw.optString("createdAt", ""));
                messages.put(message);
            }
        } catch (Exception ignored) {
        }
        return messages;
    }

    private static String messageText(Object content) {
        if (content instanceof String) return (String) content;
        if (content instanceof JSONArray) {
            JSONArray parts = (JSONArray) content;
            StringBuilder text = new StringBuilder();
            for (int index = 0; index < parts.length(); index++) {
                JSONObject part = parts.optJSONObject(index);
                if (part != null) text.append(part.optString("text", ""));
            }
            return text.toString();
        }
        return content == null ? "" : String.valueOf(content);
    }

    private static String truncate(String content) {
        String trimmed = content.trim();
        return trimmed.length() <= RECENT_MESSAGE_CHARS
            ? trimmed
            : trimmed.substring(0, RECENT_MESSAGE_CHARS).trim() + "…";
    }

    private static JSONArray fetchMessages(String baseUrl, String authToken, String threadId) {
        JSONArray messages = new JSONArray();
        if (threadId.isEmpty()) return messages;
        try {
            JSONObject response = getJson(
                baseUrl + "/api/threads/" + threadId + "/activities?limit=" + MESSAGE_LIMIT,
                authToken
            );
            JSONArray activities = response.optJSONArray("activities");
            if (activities == null) return messages;
            for (int index = activities.length() - 1; index >= 0; index--) {
                JSONObject activity = activities.optJSONObject(index);
                if (activity == null || !"message".equals(activity.optString("kind", ""))) continue;
                JSONObject payload = activity.optJSONObject("payload");
                String role = payload == null ? "" : payload.optString("role", "");
                String content = payload == null
                    ? activity.optString("summary", "")
                    : payload.optString("content", activity.optString("summary", ""));
                if (content.trim().isEmpty()) continue;
                JSONObject message = new JSONObject();
                message.put("role", role);
                message.put("content", content);
                message.put("createdAt", activity.optString("createdAt", ""));
                messages.put(message);
            }
        } catch (Exception ignored) {
        }
        return messages;
    }

    private static JSONObject getJson(String url, String authToken) throws Exception {
        HttpURLConnection connection = (HttpURLConnection) new URL(url).openConnection();
        connection.setRequestMethod("GET");
        connection.setRequestProperty("Authorization", "Bearer " + authToken);
        connection.setRequestProperty("Accept", "application/json");
        connection.setConnectTimeout(5_000);
        connection.setReadTimeout(7_000);
        int statusCode = connection.getResponseCode();
        InputStream stream = statusCode >= 200 && statusCode < 300
            ? connection.getInputStream()
            : connection.getErrorStream();
        StringBuilder body = new StringBuilder();
        if (stream != null) {
            try (BufferedReader reader = new BufferedReader(
                new InputStreamReader(stream, StandardCharsets.UTF_8)
            )) {
                String line;
                while ((line = reader.readLine()) != null) body.append(line);
            }
        }
        connection.disconnect();
        if (statusCode < 200 || statusCode >= 300) {
            throw new IllegalStateException("Gateway returned " + statusCode);
        }
        return new JSONObject(body.toString());
    }

    private static JSONObject errorSnapshot(String message) {
        JSONObject snapshot = new JSONObject();
        try {
            snapshot.put("connected", false);
            snapshot.put("syncedAt", System.currentTimeMillis());
            snapshot.put("error", message);
            snapshot.put("totalThreads", 0);
            snapshot.put("activeThreads", 0);
            snapshot.put("updatedToday", 0);
            snapshot.put("threads", new JSONArray());
            snapshot.put("recent", new JSONArray());
            snapshot.put("projects", new JSONArray());
            snapshot.put("personal", new JSONArray());
        } catch (JSONException ignored) {
        }
        return snapshot;
    }

    private static String utcDay(long timestamp) {
        SimpleDateFormat format = new SimpleDateFormat("yyyy-MM-dd", Locale.US);
        format.setTimeZone(TimeZone.getTimeZone("UTC"));
        return format.format(new Date(timestamp));
    }
}
