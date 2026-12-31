package dev.jait.mobile.wear;

import android.content.Context;
import android.content.SharedPreferences;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

final class WearSnapshotStore {
    private static final String PREFS = "jait-wear-snapshot";
    private static final String KEY_SNAPSHOT = "snapshot";

    /** Sender role of a transcript message ("user" vs agent/assistant). */
    static final String ROLE_USER = "user";

    static final class Message {
        final String role;
        final String content;
        final String createdAt;

        final String clientMessageId;
        final String agentId, agentName, avatar;

        Message(String role, String content, String createdAt) {
            this(role, content, createdAt, "");
        }

        Message(String role, String content, String createdAt, String clientMessageId) {
            this(role, content, createdAt, clientMessageId, "", "", "");
        }

        Message(String role, String content, String createdAt, String clientMessageId,
                String agentId, String agentName, String avatar) {
            this.agentId = agentId;
            this.agentName = agentName;
            this.avatar = avatar;
            this.clientMessageId = clientMessageId;
            this.role = role;
            this.content = content;
            this.createdAt = createdAt;
        }
    }

    static final class Chat {
        final String id;
        final String title;
        final String status;
        final String providerId;
        final boolean unread;
        final boolean room;
        final String updatedAt;
        final List<Message> messages;
        /** Owning saved agent when the phone could resolve one (persona thread or agent chat). */
        final String agentId;
        final String agentName;
        /** Agent creature key (persona avatar name or legacy emoji); empty for plain chats. */
        final String avatar;

        boolean isRunning() {
            return "running".equals(status) || "loop".equals(status);
        }

        Chat(
            String id,
            String title,
            String status,
            String providerId,
            String updatedAt,
            List<Message> messages
        ) {
            this(id, title, status, providerId, updatedAt, messages, "", "", "", false, false);
        }

        Chat(
            String id,
            String title,
            String status,
            String providerId,
            String updatedAt,
            List<Message> messages,
            String agentId,
            String agentName,
            String avatar, boolean unread, boolean room
        ) {
            this.unread = unread;
            this.room = room;
            this.id = id;
            this.title = title;
            this.status = status;
            this.providerId = providerId;
            this.updatedAt = updatedAt;
            this.messages = messages;
            this.agentId = agentId;
            this.agentName = agentName;
            this.avatar = avatar;
        }
    }

    /**
     * One Recent row, mirroring the web chat panel: an agent chat (with its
     * creature avatar), a plain session chat, or a team room (member avatars).
     * Rows arrive pre-ordered and capped by the phone; the watch only renders.
     */
    static final class RecentEntry {
        final String id;
        final String title;
        final String status;
        final String updatedAt;
        final String kind;
        final String agentId;
        final String agentName;
        final String avatar;
        final boolean running;
        final List<String> memberAvatars;
        final List<Message> messages;

        final boolean unread;
        final String providerId;

        RecentEntry(
            String id,
            String title,
            String status,
            String updatedAt,
            String kind,
            String agentId,
            String agentName,
            String avatar,
            boolean running,
            List<String> memberAvatars,
            List<Message> messages, boolean unread, String providerId
        ) {
            this.unread = unread;
            this.providerId = providerId;
            this.id = id;
            this.title = title;
            this.status = status;
            this.updatedAt = updatedAt;
            this.kind = kind;
            this.agentId = agentId;
            this.agentName = agentName;
            this.avatar = avatar;
            this.running = running;
            this.memberAvatars = memberAvatars;
            this.messages = messages;
        }

        Chat toChat() {
            return new Chat(
                id, title, status, providerId, updatedAt, messages, agentId, agentName, avatar, unread, "room".equals(kind)
            );
        }
    }

    /** One project on the home list (Dec 8 design) with its chats as Recent-style rows. */
    static final class ProjectGroup {
        final String id;
        final String title;
        final List<RecentEntry> entries;

        ProjectGroup(String id, String title, List<RecentEntry> entries) {
            this.id = id;
            this.title = title;
            this.entries = entries;
        }
    }

    static final class Snapshot {
        final boolean connected;
        final String error;
        final long syncedAt;
        final int totalThreads;
        final int activeThreads;
        final int updatedToday;
        final List<Chat> chats;
        /** Chat-panel Recent mirror (max 10, phone-ordered); empty on old payloads. */
        final List<RecentEntry> recent;
        final List<RecentEntry> agents = new ArrayList<>();
        final List<WearCallAgent> callAgents = new ArrayList<>();
        boolean supportsAgentCalls;
        /** Projects for the home list; empty on payloads from before Projects existed. */
        final List<ProjectGroup> projects;
        /** Personal chats for the home list; empty on older payloads. */
        final List<RecentEntry> personal;

        Snapshot(
            boolean connected,
            String error,
            long syncedAt,
            int totalThreads,
            int activeThreads,
            int updatedToday,
            List<Chat> chats
        ) {
            this(connected, error, syncedAt, totalThreads, activeThreads, updatedToday, chats, new ArrayList<>(), new ArrayList<>(), new ArrayList<>());
        }

        Snapshot(
            boolean connected,
            String error,
            long syncedAt,
            int totalThreads,
            int activeThreads,
            int updatedToday,
            List<Chat> chats,
            List<RecentEntry> recent
        ) {
            this(connected, error, syncedAt, totalThreads, activeThreads, updatedToday, chats, recent, new ArrayList<>(), new ArrayList<>());
        }

        Snapshot(
            boolean connected,
            String error,
            long syncedAt,
            int totalThreads,
            int activeThreads,
            int updatedToday,
            List<Chat> chats,
            List<RecentEntry> recent,
            List<ProjectGroup> projects,
            List<RecentEntry> personal
        ) {
            this.connected = connected;
            this.error = error;
            this.syncedAt = syncedAt;
            this.totalThreads = totalThreads;
            this.activeThreads = activeThreads;
            this.updatedToday = updatedToday;
            this.chats = chats;
            this.recent = recent;
            this.projects = projects;
            this.personal = personal;
        }

        static Snapshot empty() {
            return new Snapshot(false, "Sync from your phone", 0L, 0, 0, 0, new ArrayList<>());
        }
    }

    private WearSnapshotStore() {
    }

    static void save(Context context, String rawSnapshot) {
        try {
            JSONObject next = new JSONObject(rawSnapshot);
            Snapshot current = read(context);
            if (next.optLong("syncedAt") < current.syncedAt) return;
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_SNAPSHOT, rawSnapshot)
                .apply();
        } catch (JSONException ignored) {
        }
    }

    static Snapshot read(Context context) {
        SharedPreferences preferences = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        String rawSnapshot = preferences.getString(KEY_SNAPSHOT, "");
        if (rawSnapshot == null || rawSnapshot.isEmpty()) return Snapshot.empty();
        try {
            return parse(new JSONObject(rawSnapshot));
        } catch (JSONException ignored) {
            return Snapshot.empty();
        }
    }

    private static String rowStatus(JSONObject row) {
        String status = row.optString("status", "idle");
        return "running".equals(status) && row.optBoolean("loopRunning") ? "loop" : status;
    }

    static Snapshot parse(JSONObject raw) {
        List<Chat> chats = new ArrayList<>();
        JSONArray rawChats = raw.optJSONArray("threads");
        if (rawChats != null) {
            for (int chatIndex = 0; chatIndex < rawChats.length(); chatIndex++) {
                JSONObject rawChat = rawChats.optJSONObject(chatIndex);
                if (rawChat == null) continue;
                chats.add(new Chat(
                    rawChat.optString("id", ""),
                    rawChat.optString("title", "Untitled chat"),
                    rowStatus(rawChat),
                    rawChat.optString("providerId", "jait"),
                    rawChat.optString("updatedAt", ""),
                    parseMessages(rawChat),
                    rawChat.optString("agentId", ""),
                    rawChat.optString("agentName", ""),
                    rawChat.optString("avatar", ""), rawChat.optBoolean("unread"), false
                ));
            }
        }
        List<RecentEntry> recent = parseRecentEntries(raw.optJSONArray("recent"));
        List<ProjectGroup> projects = new ArrayList<>();
        JSONArray rawProjects = raw.optJSONArray("projects");
        if (rawProjects != null) {
            for (int projectIndex = 0; projectIndex < rawProjects.length(); projectIndex++) {
                JSONObject rawProject = rawProjects.optJSONObject(projectIndex);
                if (rawProject == null) continue;
                projects.add(new ProjectGroup(
                    rawProject.optString("id", ""),
                    rawProject.optString("title", "Untitled project"),
                    parseRecentEntries(rawProject.optJSONArray("sessions"))
                ));
            }
        }
        List<RecentEntry> personal = parseRecentEntries(raw.optJSONArray("personal"));
        Snapshot snapshot = new Snapshot(
            raw.optBoolean("connected", false),
            raw.optString("error", ""),
            raw.optLong("syncedAt", 0L),
            raw.optInt("totalThreads", chats.size()),
            raw.optInt("activeThreads", 0),
            raw.optInt("updatedToday", 0),
            chats,
            recent,
            projects,
            personal
        );
        snapshot.agents.addAll(parseRecentEntries(raw.optJSONArray("agents")));
        JSONArray callers = raw.optJSONArray("callAgents");
        snapshot.supportsAgentCalls = callers != null;
        if (callers != null) {
            for (int i = 0; i < callers.length(); i++) {
                JSONObject row = callers.optJSONObject(i);
                if (row != null && !row.isNull("id") && !row.optString("id").isEmpty()
                        && !row.isNull("name") && !row.optString("name").trim().isEmpty()) {
                    snapshot.callAgents.add(new WearCallAgent(row.optString("id"), row.optString("name"),
                        row.optString("avatar"), row.optString("role"), row.optString("reportsToId"),
                        row.optBoolean("paused")));
                }
            }
        }
        return snapshot;
    }

    private static List<RecentEntry> parseRecentEntries(JSONArray rawEntries) {
        List<RecentEntry> entries = new ArrayList<>();
        if (rawEntries != null) {
            for (int entryIndex = 0; entryIndex < rawEntries.length(); entryIndex++) {
                JSONObject rawEntry = rawEntries.optJSONObject(entryIndex);
                if (rawEntry == null) continue;
                List<String> memberAvatars = new ArrayList<>();
                JSONArray rawMembers = rawEntry.optJSONArray("memberAvatars");
                if (rawMembers != null) {
                    for (int memberIndex = 0; memberIndex < rawMembers.length(); memberIndex++) {
                        memberAvatars.add(rawMembers.optString(memberIndex, ""));
                    }
                }
                entries.add(new RecentEntry(
                    rawEntry.optString("id", ""),
                    rawEntry.optString("title", "Untitled session"),
                    rowStatus(rawEntry),
                    rawEntry.optString("updatedAt", ""),
                    rawEntry.optString("kind", "chat"),
                    rawEntry.optString("agentId", ""),
                    rawEntry.optString("agentName", ""),
                    rawEntry.optString("avatar", ""),
                    rawEntry.optBoolean("running", false),
                    memberAvatars,
                    parseMessages(rawEntry), rawEntry.optBoolean("unread"), rawEntry.optString("providerId", "jait")
                ));
            }
        }
        return entries;
    }

    static List<Message> parseMessages(JSONObject rawChat) {
        List<Message> messages = new ArrayList<>();
        JSONArray rawMessages = rawChat.optJSONArray("messages");
        if (rawMessages != null) {
            for (int messageIndex = 0; messageIndex < rawMessages.length(); messageIndex++) {
                JSONObject rawMessage = rawMessages.optJSONObject(messageIndex);
                if (rawMessage == null) continue;
                String content = rawMessage.optString("content", "").trim();
                if (content.isEmpty()) continue;
                messages.add(new Message(
                    rawMessage.optString("role", ""),
                    content,
                    rawMessage.optString("createdAt", ""), rawMessage.optString("clientMessageId", ""),
                    rawMessage.optString("agentId"), rawMessage.optString("agentName"), rawMessage.optString("avatar")
                ));
            }
        }
        return messages;
    }
}
