package dev.jait.mobile;

import static org.junit.Assert.*;

import android.content.Context;
import java.io.BufferedReader;
import java.io.EOFException;
import java.io.InputStreamReader;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28)
public class WearAgentCallTest {
    private static JSONObject request(String key, String agent, boolean group, String session) throws Exception {
        return new JSONObject().put("op", "call").put("request", key).put("agentId", agent)
            .put("group", group).put("id", session).put("text", "Everyone, thoughts?")
            .put("title", "Call with Riley and Maya").put("runtimeMode", "full-access").put("provider", "ignored");
    }

    private static JSONObject exchange(ServerSocket server, String path, String response) throws Exception {
        try (Socket client = server.accept()) {
            client.setSoTimeout(5000);
            BufferedReader in = new BufferedReader(new InputStreamReader(client.getInputStream(), StandardCharsets.US_ASCII));
            assertEquals("POST /api/" + path + " HTTP/1.1", in.readLine());
            int length = 0;
            boolean authenticated = false;
            String line;
            while (!(line = in.readLine()).isEmpty()) {
                if (line.toLowerCase(java.util.Locale.ROOT).startsWith("content-length:"))
                    length = Integer.parseInt(line.substring(15).trim());
                if (line.equalsIgnoreCase("Authorization: Bearer test-only")) authenticated = true;
            }
            assertTrue(authenticated);
            assertTrue(length > 0 && length < 2000);
            char[] chars = new char[length];
            for (int n = 0; n < length;) {
                int count = in.read(chars, n, length - n);
                if (count < 0) throw new EOFException();
                n += count;
            }
            client.getOutputStream().write(("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: "
                + response.length() + "\r\n\r\n" + response).getBytes(StandardCharsets.US_ASCII));
            return new JSONObject(new String(chars));
        }
    }

    private static void assertCall(JSONObject body, String session, String agent, String request) throws Exception {
        assertEquals(session, body.getString("sessionId"));
        assertEquals(agent, body.getString("personaAgentId"));
        assertEquals("user-" + request, body.getString("clientMessageId"));
        assertFalse(body.has("runtimeMode"));
        assertFalse(body.has("provider"));
        assertFalse(body.has("authToken"));
    }

    @Test public void opensDirectProfileThenRoutesGroupSpeakersToOneSeparateSession() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        try (ServerSocket server = new ServerSocket(0, 4, InetAddress.getLoopbackAddress())) {
            server.setSoTimeout(6000);
            context.getSharedPreferences("jait-push", 0).edit().putString("authToken", "test-only")
                .putString("gatewayUrl", "http://127.0.0.1:" + server.getLocalPort()).commit();
            FutureTask<Void> receiver = new FutureTask<>(() -> {
                assertEquals(0, exchange(server, "persona-agents/design/chat", "{\"sessionId\":\"private\"}").length());
                JSONObject direct = exchange(server, "chat", "{}");
                assertCall(direct, "private", "design", "direct-123");
                assertEquals("Everyone, thoughts?", direct.getString("content"));
                JSONObject group = exchange(server, "sessions", "{\"id\":\"call-room\"}");
                assertEquals("isolated", group.getString("contextMode"));
                assertFalse(group.has("projectId"));
                assertFalse(group.has("sessionId"));
                assertCall(exchange(server, "chat", "{}"), "call-room", "lead", "speaker-1");
                JSONObject second = exchange(server, "chat", "{}");
                assertCall(second, "call-room", "design", "speaker-2");
                assertTrue(second.getString("content").contains("Everyone, thoughts?"));
                assertFalse(second.toString().contains("private"));
                return null;
            });
            new Thread(receiver).start();
            // The empty node keeps this loopback test off the Wearable Data Layer.
            WearGateway.chat(context, "", request("direct-123", "design", false, "").toString());
            WearGateway.chat(context, "", request("speaker-1", "lead", true, "").toString());
            WearGateway.chat(context, "", request("speaker-2", "design", true, "call-room")
                .put("nextSpeaker", true).toString());
            receiver.get(8, TimeUnit.SECONDS);
        }
    }

    @Test public void malformedCallNeverFallsBackToPersonalJaitOrARoom() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        context.getSharedPreferences("jait-push", 0).edit().putString("authToken", "test-only")
            .putString("gatewayUrl", "http://127.0.0.1:1").commit();
        WearGateway api = new WearGateway(context);
        for (JSONObject bad : new JSONObject[]{
            request("test", "", true, "private"),
            request("test", "..", false, "private"),
            request("test", "a", true, "").put("nextSpeaker", true),
            request("test", "a", false, "private").put("nextSpeaker", true),
            request("test", "a", true, "private").put("room", true)
        }) {
            try {
                api.prepareAgentCall(bad, new JSONObject());
                fail("Invalid caller accepted");
            } catch (java.io.IOException expected) { assertEquals("Invalid call", expected.getMessage()); }
        }
    }

    @Test public void historyRetainsOnlyTheSpeakingIdentity() throws Exception {
        JSONObject persona = new JSONObject().put("id", "qa").put("name", "Riley")
            .put("avatar", "Nova").put("model", "private").put("persona", "private");
        JSONObject message = new JSONObject().put("role", "assistant").put("content", "Ready").put("persona", persona);
        JSONObject page = new JSONObject().put("messages", new JSONArray().put(message));
        JSONObject row = PhoneWearListenerService.transcript(page, false).getJSONObject(0);
        assertEquals("qa", row.getString("agentId"));
        assertEquals("Riley", row.getString("agentName"));
        assertEquals("Nova", row.getString("avatar"));
        assertFalse(row.toString().contains("private"));
    }
}
