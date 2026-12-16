package dev.jait.mobile;

import static org.junit.Assert.*;

import android.content.Context;
import java.net.ServerSocket;
import java.net.Socket;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.util.concurrent.FutureTask;
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.io.EOFException;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Base64;
import java.util.UUID;
import java.util.concurrent.atomic.AtomicInteger;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28)
public class WearGatewayTest {
    @Test public void resumesInterruptedRecordingWithBoundedChunksAndExplicitReview() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        ServerSocket server = new ServerSocket(0, 1, java.net.InetAddress.getLoopbackAddress());
        server.setSoTimeout(5000);
        String id = UUID.randomUUID().toString();
        int chunk = 512 * 1024;
        byte[] audio = new byte[chunk + 137];
        Arrays.fill(audio, (byte) 0xff); // slash-heavy base64 exercises JSON size limits
        AtomicInteger uploaded = new AtomicInteger();
        AtomicInteger submitted = new AtomicInteger();
        FutureTask<Void> receiver = new FutureTask<>(() -> {
            for (int request = 0; request < 5; request++) try (Socket client = server.accept()) {
                client.setSoTimeout(5000);
                BufferedReader input = new BufferedReader(new InputStreamReader(client.getInputStream(), StandardCharsets.UTF_8));
                String[] requestLine = input.readLine().split(" ");
                String path = requestLine[1];
                assertTrue(path.startsWith("/api/meeting-recordings/jobs"));
                int size = 0;
                boolean authenticated = false;
                String line;
                while (!(line = input.readLine()).isEmpty()) {
                    if (line.toLowerCase().startsWith("content-length:")) size = Integer.parseInt(line.substring(15).trim());
                    if (line.equalsIgnoreCase("Authorization: Bearer test-token")) authenticated = true;
                }
                assertTrue(authenticated);
                assertTrue(size > 0 && size <= 710000);
                char[] bytes = new char[size];
                for (int n = 0; n < size;) {
                    int count = input.read(bytes, n, size - n);
                    if (count < 0) throw new EOFException();
                    n += count;
                }
                JSONObject body = new JSONObject(new String(bytes));
                if (path.endsWith("/jobs")) {
                    assertEquals(id, body.getString("id"));
                    assertEquals(audio.length, body.getInt("totalBytes"));
                } else if (path.endsWith("/" + id + "/audio")) {
                    assertEquals("PUT", requestLine[0]);
                    assertEquals(uploaded.get(), body.getInt("offset"));
                    byte[] data = Base64.getDecoder().decode(body.getString("audio"));
                    assertEquals(Math.min(chunk, audio.length - uploaded.get()), data.length);
                    uploaded.addAndGet(data.length);
                } else {
                    assertTrue(path.endsWith("/" + id + "/submit"));
                    assertEquals(audio.length, uploaded.get());
                    assertFalse(body.getBoolean("autoSave"));
                    submitted.incrementAndGet();
                }
                byte[] response = new JSONObject().put("uploadedBytes", uploaded.get()).put("stage", "uploading")
                    .toString().getBytes(StandardCharsets.UTF_8);
                client.getOutputStream().write(("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: " + response.length + "\r\n\r\n").getBytes(StandardCharsets.UTF_8));
                client.getOutputStream().write(response);
            }
            return null;
        });
        new Thread(receiver).start();
        try {
            context.getSharedPreferences("jait-push", 0).edit().putString("authToken", "test-token")
                .putString("gatewayUrl", "http://127.0.0.1:" + server.getLocalPort()).commit();
            WearGateway api = new WearGateway(context);
            JSONObject header = new JSONObject().put("startedAt", "2026-12-10T12:00:00.000Z");
            try {
                api.upload(new DataInputStream(new ByteArrayInputStream(audio, 0, chunk)), header, id, audio.length);
                fail("truncated transfer");
            } catch (EOFException expected) { assertEquals(0, submitted.get()); }
            assertEquals(chunk, uploaded.get());
            api.upload(new DataInputStream(new ByteArrayInputStream(audio)), header, id, audio.length);
            assertEquals(1, submitted.get());
        } finally { server.close(); receiver.get(6, java.util.concurrent.TimeUnit.SECONDS); }
    }

    @Test public void repliesRetainChatSelectionAndExcludeOtherFields() throws Exception {
        JSONObject request = new JSONObject().put("content", "hello");
        assertFalse(WearGateway.applySelection(request, null));
        assertTrue(WearGateway.applySelection(request, new JSONObject().put("provider", "codex-123")
            .put("model", "model-a").put("reasoningEffort", "high").put("runtimeMode", "full-access")));
        assertEquals("codex-123", request.getString("provider"));
        assertEquals("model-a", request.getString("model"));
        assertEquals("high", request.getString("reasoningEffort"));
        assertFalse(request.has("runtimeMode"));
    }
}
