package dev.jait.mobile;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28)
public class PhoneWearRecentTest {
    @Test public void callsIncludeProfilesBeforeTheirFirstChatButNeverSendPrivateFields() throws Exception {
        JSONArray agents = new JSONArray()
            .put(agent("lead", "Scout", "Scout", "chat-a").put("reportsToId", JSONObject.NULL))
            .put(agent("qa", "Nova", "Nova", "").put("role", "QA").put("reportsToId", "lead")
                .put("persona", "private").put("allowedTools", new JSONArray()).put("paused", true))
            .put(new JSONObject().put("name", "Not saved"));
        JSONArray rows = PhoneWearListenerService.callDirectory(agents);
        assertEquals(2, rows.length());
        assertFalse(rows.getJSONObject(0).has("reportsToId"));
        JSONObject caller = rows.getJSONObject(1);
        assertEquals("qa", caller.getString("id"));
        assertEquals("lead", caller.getString("reportsToId"));
        assertEquals("QA", caller.getString("role"));
        assertTrue(caller.getBoolean("paused"));
        assertFalse(caller.has("persona"));
        assertFalse(caller.has("allowedTools"));
        assertFalse(caller.has("model"));
        assertFalse(caller.has("chatSessionId"));
    }

    @Test public void directoryIncludesInactiveAgentsWithChatsOnly() throws Exception {
        JSONArray agents = new JSONArray().put(agent("a", "Scout", "Scout", "chat-a"))
            .put(agent("b", "Nova", "Nova", ""));
        JSONArray rows = PhoneWearListenerService.agentDirectory(agents, new JSONArray());
        assertEquals(1, rows.length());
        assertEquals("chat-a", rows.getJSONObject(0).getString("id"));
        assertEquals("Scout", rows.getJSONObject(0).getString("avatar"));
    }

    private static JSONObject agent(String id, String name, String avatar, String chatSessionId) throws Exception {
        JSONObject agent = new JSONObject();
        agent.put("id", id);
        agent.put("name", name);
        agent.put("avatar", avatar);
        agent.put("chatSessionId", chatSessionId);
        agent.put("providerId", "jait");
        agent.put("model", "muse-ember-1.1-free");
        return agent;
    }

    private static JSONObject session(String id, String name, String lastActiveAt) throws Exception {
        JSONObject session = new JSONObject();
        session.put("id", id);
        session.put("name", name);
        session.put("status", "active");
        session.put("lastActiveAt", lastActiveAt);
        session.put("createdAt", lastActiveAt);
        session.put("metadata", JSONObject.NULL);
        return session;
    }

    private static JSONObject thread(String agentId, String status, String updatedAt) throws Exception {
        JSONObject thread = new JSONObject();
        thread.put("id", "thread-" + agentId + "-" + status);
        thread.put("personaAgentId", agentId);
        thread.put("status", status);
        thread.put("updatedAt", updatedAt);
        return thread;
    }

    private static List<String> ids(JSONArray recent) throws Exception {
        List<String> ids = new ArrayList<>();
        for (int index = 0; index < recent.length(); index++) {
            ids.add(recent.getJSONObject(index).optString("id", ""));
        }
        return ids;
    }

    @Test
    public void promotesWorkingAgentAheadOfFresherSessionsAndDedupes() throws Exception {
        JSONArray agents = new JSONArray()
            .put(agent("agent-1", "Sir Push-a-Lot", "Atlas", "sir-chat"))
            .put(agent("agent-2", "Bugzilla", "Nova", "bugzilla-chat"));
        JSONArray sessions = new JSONArray()
            .put(session("sir-chat", "Chat with Sir Push-a-Lot", "2026-12-11T07:45:06.408Z"))
            .put(session("bugzilla-chat", "Chat with Bugzilla", "2026-12-11T07:00:00.000Z"))
            .put(session("fresh-plain", "Plain project chat", "2026-12-11T12:00:00.000Z"));
        JSONArray threads = new JSONArray()
            .put(thread("agent-2", "running", "2026-12-11T10:44:36.424Z"))
            .put(thread("agent-1", "running", "2026-12-11T10:44:42.702Z"));

        JSONArray recent = PhoneWearListenerService.buildRecentEntries(
            sessions, agents, new JSONArray(), threads
        );

        assertEquals(3, recent.length());
        assertEquals(Arrays.asList("sir-chat", "bugzilla-chat", "fresh-plain"), ids(recent));
        JSONObject promoted = recent.getJSONObject(0);
        assertEquals("agent", promoted.optString("kind"));
        assertEquals("Sir Push-a-Lot", promoted.optString("title"));
        assertEquals("Atlas", promoted.optString("avatar"));
        assertTrue(promoted.optBoolean("running"));
        assertEquals("running", promoted.optString("status"));
        // Display time stays the session's, like the web row.
        assertEquals("2026-12-11T07:45:06.408Z", promoted.optString("updatedAt"));
        // The plain chat carries no agent icon.
        assertEquals("", recent.getJSONObject(2).optString("avatar", ""));
    }

    @Test
    public void blockedAgentStaysPromotedWithoutRunning() throws Exception {
        JSONArray agents = new JSONArray().put(agent("agent-3", "James", "Bolt", "james-chat"));
        JSONArray sessions = new JSONArray()
            .put(session("james-chat", "Chat with James", "2026-12-11T08:00:00.000Z"))
            .put(session("other", "Other chat", "2026-12-11T09:00:00.000Z"));
        JSONArray threads = new JSONArray().put(thread("agent-3", "blocked", "2026-12-11T10:45:30.939Z"));

        JSONArray recent = PhoneWearListenerService.buildRecentEntries(
            sessions, agents, new JSONArray(), threads
        );

        assertEquals(Arrays.asList("james-chat", "other"), ids(recent));
        assertFalse(recent.getJSONObject(0).optBoolean("running"));
        assertEquals("blocked", recent.getJSONObject(0).optString("status"));
    }

    @Test
    public void interleavesTeamRoomsByRecencyWithMemberAvatars() throws Exception {
        JSONArray agents = new JSONArray()
            .put(agent("agent-1", "Sir Push-a-Lot", "Atlas", "sir-chat"))
            .put(agent("agent-2", "Bugzilla", "Nova", "bugzilla-chat"));
        JSONArray sessions = new JSONArray()
            .put(session("new", "Newest chat", "2026-12-11T12:00:00.000Z"))
            .put(session("old", "Oldest chat", "2026-12-11T10:00:00.000Z"));
        JSONObject room = new JSONObject();
        room.put("id", "room-1");
        room.put("rootAgentId", "agent-1");
        room.put("name", "Release crew");
        room.put("memberIds", new JSONArray().put("agent-1").put("agent-2"));
        room.put("lastActiveAt", "2026-12-11T11:00:00.000Z");
        JSONArray rooms = new JSONArray().put(room);

        JSONArray recent = PhoneWearListenerService.buildRecentEntries(
            sessions, agents, rooms, new JSONArray()
        );

        assertEquals(Arrays.asList("new", "room-1", "old"), ids(recent));
        JSONObject roomEntry = recent.getJSONObject(1);
        assertEquals("room", roomEntry.optString("kind"));
        assertEquals("Release crew", roomEntry.optString("title"));
        JSONArray members = roomEntry.optJSONArray("memberAvatars");
        assertEquals(2, members.length());
        assertEquals("Atlas", members.optString(0));
        assertEquals("Nova", members.optString(1));
    }

    @Test
    public void neverReturnsMoreThanTenRows() throws Exception {
        JSONArray sessions = new JSONArray();
        for (int index = 0; index < 12; index++) {
            sessions.put(session(
                "s" + index,
                "Chat " + index,
                String.format("2026-12-11T%02d:00:00.000Z", index)
            ));
        }

        JSONArray recent = PhoneWearListenerService.buildRecentEntries(
            sessions, new JSONArray(), new JSONArray(), new JSONArray()
        );

        assertEquals(10, recent.length());
        assertEquals("s11", recent.getJSONObject(0).optString("id"));
        assertEquals("s2", recent.getJSONObject(9).optString("id"));
    }

    @Test
    public void skipsArchivedSessions() throws Exception {
        JSONObject archived = session("archived", "Gone", "2026-12-11T23:00:00.000Z");
        archived.put("status", "archived");
        JSONArray sessions = new JSONArray()
            .put(archived)
            .put(session("live", "Live chat", "2026-12-11T10:00:00.000Z"));

        JSONArray recent = PhoneWearListenerService.buildRecentEntries(
            sessions, new JSONArray(), new JSONArray(), new JSONArray()
        );

        assertEquals(Arrays.asList("live"), ids(recent));
    }

    @Test
    public void buildsProjectGroupsWithNewestSessionsAndSkipsEmptyProjects() throws Exception {
        JSONArray agents = new JSONArray()
            .put(agent("agent-1", "Sir Push-a-Lot", "Atlas", "sir-chat"));
        JSONObject project = new JSONObject();
        project.put("id", "proj-1");
        project.put("rootPath", "/home/jakob/jait");
        project.put("title", JSONObject.NULL);
        project.put("sessions", new JSONArray()
            .put(session("older", "Older chat", "2026-12-11T09:00:00.000Z"))
            .put(session("newer", "Newer chat", "2026-12-11T11:00:00.000Z"))
            .put(session("sir-chat", "Working chat", "2026-12-11T10:00:00.000Z")));
        JSONObject empty = new JSONObject();
        empty.put("id", "proj-empty");
        empty.put("title", "Empty");
        empty.put("sessions", new JSONArray());
        JSONArray projects = new JSONArray().put(project).put(empty);
        JSONArray threads = new JSONArray()
            .put(thread("agent-1", "running", "2026-12-11T12:00:00.000Z"));

        JSONArray groups = PhoneWearListenerService.buildProjectGroups(
            projects, agents, threads
        );

        assertEquals(1, groups.length());
        JSONObject group = groups.getJSONObject(0);
        assertEquals("proj-1", group.optString("id"));
        assertEquals("jait", group.optString("title"));
        JSONArray entries = group.optJSONArray("sessions");
        assertEquals(Arrays.asList("newer", "sir-chat", "older"), ids(entries));
        JSONObject working = entries.getJSONObject(1);
        assertEquals("agent", working.optString("kind"));
        assertEquals("Atlas", working.optString("avatar"));
        assertEquals("running", working.optString("status"));
        assertTrue(working.optBoolean("running"));
    }

    @Test
    public void buildsPersonalEntriesExcludingProjectSessions() throws Exception {
        JSONObject inProject = session("proj-chat", "Project chat", "2026-12-11T12:00:00.000Z");
        inProject.put("projectId", "proj-1");
        JSONObject archived = session("archived", "Gone", "2026-12-11T13:00:00.000Z");
        archived.put("status", "archived");
        JSONArray sessions = new JSONArray()
            .put(inProject)
            .put(archived)
            .put(session("personal-old", "Old personal", "2026-12-11T08:00:00.000Z"))
            .put(session("personal-new", "New personal", "2026-12-11T10:00:00.000Z"));

        JSONArray personal = PhoneWearListenerService.buildPersonalEntries(
            sessions, new JSONArray(), new JSONArray()
        );

        assertEquals(Arrays.asList("personal-new", "personal-old"), ids(personal));
        assertEquals("chat", personal.getJSONObject(0).optString("kind"));
    }

    @Test public void prioritizesStreamingAndUnreadSessionsWithoutExecutionThreads() throws Exception {
        String now = "2026-12-10T12:00:00.000Z";
        String earlier = "2026-12-10T11:00:00.000Z";
        JSONArray sessions = new JSONArray()
            .put(session("read", "Read", now).put("viewedAt", now))
            .put(session("new", "New", now).put("createdAt", earlier).put("viewedAt", JSONObject.NULL)
                .put("metadata", "{\"chat\":{\"provider\":\"codex\"}}"))
            .put(session("stream", "Running", earlier).put("viewedAt", "2026-12-09T12:00:00.000Z"))
            .put(session("archived", "Old", earlier).put("status", "archived"));
        JSONArray rows = PhoneWearListenerService.chatIndex(sessions, new JSONArray(), new JSONArray(), new JSONArray().put("stream"), java.util.Collections.emptySet());
        assertEquals(3, rows.length());
        assertEquals("stream", rows.getJSONObject(0).getString("id"));
        assertFalse(rows.getJSONObject(0).getBoolean("unread"));
        assertEquals("running", rows.getJSONObject(0).getString("status"));
        assertTrue(rows.getJSONObject(1).getBoolean("unread"));
        assertEquals("codex", rows.getJSONObject(1).getString("providerId"));
        assertFalse(rows.getJSONObject(2).getBoolean("unread"));
    }

    @Test public void sidebarStatesDistinguishLoopsAndFailedRepliesWithoutSendingErrorText() throws Exception {
        String now = "2026-12-10T12:00:00.000Z";
        JSONArray sessions = new JSONArray()
            .put(session("failed", "Failed", now).put("metadata", "{\"chat\":{\"lastError\":\"test detail\"}}"))
            .put(session("loop", "Loop", now).put("metadata", "{\"loop\":{\"status\":\"running\"}}"));
        JSONArray rows = PhoneWearListenerService.chatIndex(sessions, new JSONArray(), new JSONArray(),
            new JSONArray(), java.util.Collections.emptySet());
        assertTrue(rows.getJSONObject(0).getBoolean("loopRunning"));
        assertEquals("error", rows.getJSONObject(1).getString("status"));
        assertFalse(rows.toString().contains("test detail"));
    }

    @Test public void transcriptContainsConversationWithoutToolOrSystemRecords() throws Exception {
        JSONArray messages = new JSONArray()
            .put(new JSONObject().put("role", "system").put("content", "system"))
            .put(new JSONObject().put("role", "user").put("content", "Hi").put("clientMessageId", "user-12345678"))
            .put(new JSONObject().put("role", "tool").put("content", "tool"))
            .put(new JSONObject().put("role", "assistant").put("content", new JSONArray().put(new JSONObject().put("text", "Hello"))));
        JSONArray transcript = PhoneWearListenerService.transcript(new JSONObject().put("messages", messages), false);
        assertEquals(2, transcript.length());
        assertEquals("user-12345678", transcript.getJSONObject(0).getString("clientMessageId"));
        assertEquals("Hi", transcript.getJSONObject(0).getString("content"));
        assertEquals("Hello", transcript.getJSONObject(1).getString("content"));
    }
}
