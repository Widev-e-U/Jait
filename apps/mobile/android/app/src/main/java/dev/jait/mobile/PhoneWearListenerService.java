package dev.jait.mobile;

import android.app.NotificationManager;
import android.content.Context;
import android.content.Intent;
import com.google.android.gms.wearable.MessageEvent;
import com.google.android.gms.wearable.WearableListenerService;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Handles watch answers and serves authenticated chat and meeting requests to paired watches.
 * Gateway credentials stay on the phone and are never sent over the Wearable Data Layer.
 */
public class PhoneWearListenerService extends WearableListenerService {
    private static final String ANSWER_PATH = "/jait/answer";
    private static final String SNAPSHOT_REQUEST_PATH = "/jait/snapshot/request";
    private static final ExecutorService READS = Executors.newFixedThreadPool(4);
    private static final int SNAPSHOT_THREAD_LIMIT = 50;
    private static final int SESSION_LIMIT = 100;
    /** Mirrors the chat panel: Recent never carries more than this many rows. */
    private static final int RECENT_LIMIT = 10;
    private static final int AGENT_LIMIT = 60;
    /** Home Projects/Personal sections (Dec 8 design): metadata-only caps. */
    private static final int PROJECT_LIMIT = 6;
    private static final int PROJECT_SESSION_LIMIT = 4;
    private static final int PERSONAL_LIMIT = 6;
    private static final int RECENT_MESSAGE_CHARS = 2000;

    @Override
    public void onChannelOpened(com.google.android.gms.wearable.ChannelClient.Channel channel) {
        if ("/jait/meeting".equals(channel.getPath())) {
            new Thread(() -> WearGateway.meeting(this, channel), "jait-watch-meeting").start();
        }
    }

    @Override
    public void onMessageReceived(MessageEvent event) {
        if ("/jait/chat".equals(event.getPath())) {
            String node = event.getSourceNodeId();
            String request = new String(event.getData(), StandardCharsets.UTF_8);
            new Thread(() -> WearGateway.chat(this, node, request), "jait-watch-chat").start();
            return;
        }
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
            long started = System.currentTimeMillis();
            WearGateway api = new WearGateway(context);
            // Use the same sessions as the chat panel. Conversation history is fetched on open.
            JSONArray sessions = api.json("sessions?status=active&limit=" + SESSION_LIMIT, "GET", null).getJSONArray("sessions");
            CompletableFuture<JSONArray> active = list(api, "sessions/streaming", "sessionIds");
            CompletableFuture<JSONArray> workers = list(api, "threads?limit=" + SNAPSHOT_THREAD_LIMIT, "threads");
            CompletableFuture<JSONArray> profiles = list(api, "persona-agents", "agents");
            CompletableFuture<JSONArray> rooms = list(api, "team-rooms", "rooms");
            CompletableFuture<JSONArray> projects = list(api, "projects?status=active&limit=" + PROJECT_LIMIT, "projects");
            CompletableFuture<JSONArray> personal = list(api, "sessions?status=active&personal=true&limit=10", "sessions");
            CompletableFuture<JSONArray> questions = list(api, "user-questions/requests", "requests");
            CompletableFuture<JSONArray> approvals = list(api, "consent/pending", "requests");
            JSONArray streaming = active.get();
            Set<String> seen = new HashSet<>();
            for (int i = 0; i < sessions.length(); i++) seen.add(sessions.getJSONObject(i).getString("id"));
            for (int i = 0; i < streaming.length(); i++) {
                String id = streaming.getString(i);
                if (seen.add(id)) {
                    try { sessions.put(api.json("sessions/" + android.net.Uri.encode(id), "GET", null)); }
                    catch (Exception ignored) { /* Session ended between requests. */ }
                }
            }
            JSONArray threads = workers.get();
            JSONArray agents = profiles.get();
            Set<String> waiting = new HashSet<>();
            for (JSONArray requests : new JSONArray[]{questions.get(), approvals.get()}) {
                for (int i = 0; i < requests.length(); i++) {
                    JSONObject item = requests.optJSONObject(i);
                    if (item != null) waiting.add(item.optString("sessionId"));
                }
            }
            JSONArray chats = chatIndex(sessions, agents, threads, streaming, waiting);
            snapshot.put("connected", true).put("syncedAt", started);
            snapshot.put("threads", chats).put("totalThreads", chats.length());
            JSONArray directory = agentDirectory(agents, threads);
            snapshot.put("agents", directory);
            JSONArray callers = callDirectory(agents);
            snapshot.put("callAgents", callers);
            snapshot.put("recent", buildRecentEntries(sessions, agents, rooms.get(), threads));
            snapshot.put("projects", buildProjectGroups(projects.get(), agents, threads));
            snapshot.put("personal", buildPersonalEntries(personal.get(), agents, threads));
            // Leave headroom under the Data Layer message limit, even with long UTF-8 titles.
            while (snapshot.toString().getBytes(StandardCharsets.UTF_8).length > 90000) {
                if (chats.length() > RECENT_LIMIT) chats.remove(chats.length() - 1);
                else if (directory.length() > 0) directory.remove(directory.length() - 1);
                else if (callers.length() > 0) callers.remove(callers.length() - 1);
                else if (chats.length() > 1) chats.remove(chats.length() - 1);
                else if (snapshot.has("projects")) snapshot.remove("projects");
                else return errorSnapshot("Chat list too large");
            }
            return snapshot;
        } catch (Exception error) {
            return errorSnapshot("Phone could not reach Jait");
        }
    }

    static JSONArray chatIndex(JSONArray sessions, JSONArray agents, JSONArray threads, JSONArray streaming, Set<String> waiting) throws JSONException {
        Set<String> running = new HashSet<>();
        for (int i = 0; i < streaming.length(); i++) running.add(streaming.getString(i));
        JSONArray rows = buildSessionEntries(sessions, agentsBySession(agents), activityByAgent(threads), sessions.length());
        List<JSONObject> ordered = new ArrayList<>();
        for (int i = 0; i < rows.length(); i++) {
            JSONObject row = rows.getJSONObject(i);
            if (waiting.contains(row.getString("id"))) {
                row.put("status", "waiting").put("running", false);
            } else if (running.contains(row.getString("id")) && !"waiting".equals(row.optString("status"))) {
                row.put("status", "running").put("running", true);
            }
            if (row.optBoolean("running")) row.put("unread", false);
            ordered.add(row);
        }
        ordered.sort(Comparator.comparingInt(row -> row.optBoolean("running") ? 0 : row.optBoolean("unread") ? 1 : 2));
        return new JSONArray(ordered);
    }

    // Same viewed/created fallback as packages/shared/src/session-unread.ts.
    static boolean unread(JSONObject session) {
        if (session.isNull("lastActiveAt")) return false;
        String active = session.optString("lastActiveAt", "");
        String viewed = session.isNull("viewedAt") ? "" : session.optString("viewedAt");
        if (viewed.isEmpty() && !session.isNull("createdAt")) viewed = session.optString("createdAt");
        return !active.isEmpty() && active.compareTo(viewed) > 0 && !"running".equals(loopStatus(session));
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

    // Chat rows require a session ID. Calls also include people who haven't had a chat yet.
    static JSONArray callDirectory(JSONArray agents) throws JSONException {
        JSONArray rows = new JSONArray();
        for (int i = 0; i < agents.length() && rows.length() < AGENT_LIMIT; i++) {
            JSONObject agent = agents.optJSONObject(i);
            if (agent == null || agent.isNull("id") || agent.optString("id").isEmpty()
                    || agent.isNull("name") || agent.optString("name").trim().isEmpty()) continue;
            JSONObject row = new JSONObject();
            for (String key : new String[]{"id", "name", "avatar", "role", "reportsToId"}) {
                if (!agent.isNull(key) && !agent.optString(key).isEmpty()) row.put(key, agent.getString(key));
            }
            if (agent.optBoolean("paused")) row.put("paused", true);
            rows.put(row);
        }
        return rows;
    }

    static JSONArray agentDirectory(JSONArray agents, JSONArray threads) throws JSONException {
        Map<String, JSONObject> activity = activityByAgent(threads);
        JSONArray rows = new JSONArray();
        for (int i = 0; i < agents.length() && rows.length() < AGENT_LIMIT; i++) {
            JSONObject agent = agents.optJSONObject(i);
            if (agent == null || agent.isNull("chatSessionId") || agent.optString("chatSessionId").isEmpty()) continue;
            JSONObject entry = agentRecentEntry(agent, activity.get(agent.optString("id")), "");
            entry.remove("model");
            rows.put(entry.put("id", agent.getString("chatSessionId")));
        }
        return rows;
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
            entry.put("title", session.isNull("name") ? "" : session.optString("name"));
            entry.put("avatar", "");
            String status = "running".equals(loopStatus) ? "running"
                : "waiting".equals(loopStatus) ? "waiting" : "idle";
            entry.put("status", status);
            entry.put("running", "running".equals(status));
        }
        if (entry.optString("title", "").isEmpty()) entry.put("title", "Untitled session");
        entry.put("id", session.optString("id", ""));
        entry.put("unread", unread(session));
        if ("running".equals(loopStatus)) entry.put("loopRunning", true);
        boolean failed = "error".equals(loopStatus);
        try {
            JSONObject chat = new JSONObject(session.optString("metadata", "")).optJSONObject("chat");
            if (chat != null) {
                entry.put("providerId", chat.optString("provider", ""));
                failed |= !chat.isNull("lastError") && !chat.optString("lastError").trim().isEmpty();
            }
        } catch (JSONException ignored) { /* No provider selected yet. */ }
        if (failed && "idle".equals(entry.optString("status"))) entry.put("status", "error");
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

    private static CompletableFuture<JSONArray> list(WearGateway api, String path, String key) {
        return CompletableFuture.supplyAsync(() -> {
            try { return api.json(path, "GET", null).getJSONArray(key); }
            catch (Exception unavailable) { return new JSONArray(); }
        }, READS);
    }

    static JSONArray transcript(JSONObject response, boolean room) throws JSONException {
        JSONArray messages = new JSONArray();
        JSONArray rawMessages = response.getJSONArray("messages");
        for (int i = 0; i < rawMessages.length(); i++) {
            JSONObject raw = rawMessages.getJSONObject(i);
            String role = raw.optString("role");
            if (room) {
                JSONObject sender = raw.optJSONObject("sender");
                role = sender != null && "user".equals(sender.optString("kind")) ? "user" : "assistant";
            }
            if (!"user".equals(role) && !"assistant".equals(role)) continue;
            String content = truncate(messageText(raw.opt("content")));
            if (content.isEmpty()) continue;
            JSONObject message = new JSONObject().put("role", role).put("content", content)
                .put("clientMessageId", raw.opt("clientMessageId"))
                .put("createdAt", raw.optString("createdAt", raw.optString("timestamp", "")));
            JSONObject persona = raw.optJSONObject("persona");
            if ("assistant".equals(role) && persona != null) {
                message.put("agentId", persona.optString("id"))
                    .put("agentName", persona.optString("name")).put("avatar", persona.optString("avatar"));
            }
            messages.put(message);
        }
        while (messages.toString().getBytes(StandardCharsets.UTF_8).length > 80000) messages.remove(0);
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
        return "";
    }

    private static String truncate(String content) {
        String trimmed = content.trim();
        return trimmed.length() <= RECENT_MESSAGE_CHARS
            ? trimmed
            : trimmed.substring(0, RECENT_MESSAGE_CHARS).trim() + "…";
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

}
