package dev.jait.mobile;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.Uri;
import android.util.Base64;
import com.google.android.gms.tasks.Tasks;
import com.google.android.gms.wearable.ChannelClient;
import com.google.android.gms.wearable.Wearable;
import java.io.BufferedReader;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.UUID;
import java.util.concurrent.TimeUnit;
import org.json.JSONObject;

/** Only the phone has a gateway URL and credentials. Watch commands select fixed API routes. */
final class WearGateway {
    private final String base;
    private final String token;

    WearGateway(Context context) throws IOException {
        SharedPreferences prefs = context.getSharedPreferences("jait-push", Context.MODE_PRIVATE);
        base = prefs.getString("gatewayUrl", "").replaceFirst("/$", "");
        token = prefs.getString("authToken", "");
        if (base.isEmpty() || token.isEmpty()) throw new IOException("Sign in on phone");
    }

    private HttpURLConnection open(String path, String method, JSONObject body) throws IOException {
        HttpURLConnection http = (HttpURLConnection) new URL(base + "/api/" + path).openConnection();
        http.setInstanceFollowRedirects(false);
        http.setConnectTimeout(5000);
        http.setReadTimeout("GET".equals(method) ? 7000 : 15000);
        http.setRequestMethod(method);
        http.setRequestProperty("Authorization", "Bearer " + token);
        try {
            if (body != null) {
                http.setRequestProperty("Content-Type", "application/json");
                http.setDoOutput(true);
                try (OutputStream out = http.getOutputStream()) {
                    // Android escapes slashes in JSON. Keep base64 chunks inside the gateway body limit.
                    String encoded = body.toString();
                    if (body.has("audio")) encoded = encoded.replace("\\/", "/");
                    out.write(encoded.getBytes(StandardCharsets.UTF_8));
                }
            }
            int code = http.getResponseCode();
            if (code < 200 || code >= 300) throw new IOException("Gateway returned " + code);
            return http;
        } catch (IOException error) {
            http.disconnect();
            throw error;
        }
    }

    JSONObject json(String path, String method, JSONObject body) throws Exception {
        HttpURLConnection http = open(path, method, body);
        try (BufferedReader in = new BufferedReader(new InputStreamReader(http.getInputStream(), StandardCharsets.UTF_8))) {
            StringBuilder result = new StringBuilder();
            String line;
            while ((line = in.readLine()) != null) result.append(line);
            return new JSONObject(result.toString());
        } finally { http.disconnect(); }
    }

    // Forward only the chat selection to /chat. Settings and credentials stay on the phone.
    static boolean applySelection(JSONObject body, JSONObject selection) throws Exception {
        if (selection == null || selection.isNull("provider") || selection.optString("provider").trim().isEmpty()) return false;
        body.put("provider", selection.getString("provider"));
        for (String field : new String[]{"model", "reasoningEffort"}) {
            if (!selection.isNull(field) && !selection.optString(field).isEmpty()) body.put(field, selection.getString(field));
        }
        return true;
    }

    private void selectProvider(JSONObject body, String id) throws Exception {
        if (!id.isEmpty()) {
            JSONObject session = json("sessions/" + Uri.encode(id), "GET", null);
            if (!session.isNull("metadata")) {
                JSONObject metadata = new JSONObject(session.getString("metadata"));
                if (applySelection(body, metadata.optJSONObject("chat"))) return;
            }
        }
        JSONObject settings = json("auth/settings", "GET", null);
        applySelection(body, new JSONObject().put("provider", settings.opt("chat_provider"))
            .put("model", settings.opt("selected_model")).put("reasoningEffort", settings.opt("reasoning_effort")));
    }

    static void chat(Context context, String node, String payload) {
        JSONObject result = new JSONObject();
        try {
            JSONObject request = new JSONObject(payload);
            String op = request.getString("op");
            String id = request.getString("id");
            boolean room = request.optBoolean("room");
            result.put("request", request.getString("request")).put("op", op).put("id", id);
            if (id.equals(".") || id.equals("..") || id.length() > 256) return;
            WearGateway api = new WearGateway(context);
            String path = (room ? "team-rooms/" : "sessions/") + Uri.encode(id);
            if ("read".equals(op) && !id.isEmpty()) {
                JSONObject page = api.json(path + (room ? "" : "/messages") + "?limit=16", "GET", null);
                result.put("messages", PhoneWearListenerService.transcript(page, room))
                    .put("streaming", page.optBoolean("streaming"))
                    .put("lastActiveAt", page.optString("lastActiveAt", ""));
            } else if ("viewed".equals(op) && !room && !id.isEmpty()) {
                api.json(path + "/viewed", "POST", new JSONObject().put("lastActiveAt", request.getString("lastActiveAt")));
            } else if ("send".equals(op)) {
                String text = request.getString("text").trim();
                if (text.isEmpty() || text.length() > 8000) throw new IOException();
                JSONObject body = new JSONObject().put("content", text);
                if (room && !id.isEmpty()) {
                    api.json(path + "/messages", "POST", body.put("clientKey", request.getString("request")));
                } else {
                    api.selectProvider(body, id);
                    body.put("clientMessageId", "user-" + request.getString("request"));
                    if (id.isEmpty()) {
                        id = api.json("sessions", "POST", new JSONObject().put("name", text.substring(0, Math.min(60, text.length())))).getString("id");
                        result.put("id", id);
                    }
                    HttpURLConnection stream = api.open("chat", "POST", body.put("sessionId", id));
                    result.put("providerId", body.optString("provider", "jait"));
                    // Acknowledge admission immediately. The watch reads the persistent conversation
                    // independently, including after the user lowers their wrist.
                    WearBridge.relay(context, node, "/jait/chat/result", result);
                    try (java.io.InputStream input = stream.getInputStream()) {
                        byte[] buffer = new byte[8192];
                        while (input.read(buffer) != -1) { /* drain server events */ }
                    } catch (IOException ignored) { /* subsequent reads reconcile the turn */ }
                    finally { stream.disconnect(); }
                    return;
                }
            } else return;
        } catch (Exception failure) {
            try { result.put("error", "Check Jait on your phone and retry."); }
            catch (org.json.JSONException ignored) { return; }
        }
        WearBridge.relay(context, node, "/jait/chat/result", result);
    }

    static void meeting(Context context, ChannelClient.Channel channel) {
        ChannelClient client = Wearable.getChannelClient(context);
        JSONObject result = new JSONObject();
        try (DataInputStream input = new DataInputStream(Tasks.await(client.getInputStream(channel), 10, TimeUnit.SECONDS))) {
            JSONObject header = new JSONObject(input.readUTF());
            String id = UUID.fromString(header.getString("id")).toString();
            result.put("id", id);
            int size = header.getInt("totalBytes");
            if (size <= 0 || size > 96 * 1024 * 1024) throw new IOException();
            new WearGateway(context).upload(input, header, id, size);
            result.put("accepted", true);
        } catch (Exception ignored) { /* Retain the watch copy on failure. */ }
        finally { client.close(channel); }
        WearBridge.relay(context, channel.getNodeId(), "/jait/meeting/result", result);
    }

    void upload(DataInputStream input, JSONObject header, String id, int size) throws Exception {
        String jobs = "meeting-recordings/jobs";
        JSONObject job = json(jobs, "POST", new JSONObject().put("id", id)
            .put("startedAt", header.getString("startedAt")).put("totalBytes", size).put("mimeType", "audio/mp4"));
        // Retry the same job after a dropped channel without duplicating uploaded bytes.
        int offset = job.getInt("uploadedBytes");
        if (offset < 0 || offset > size) throw new IOException();
        byte[] buffer = new byte[512 * 1024];
        for (int skip = offset; skip > 0; skip -= buffer.length) input.readFully(buffer, 0, Math.min(skip, buffer.length));
        while (offset < size) {
            int count = Math.min(size - offset, buffer.length);
            input.readFully(buffer, 0, count);
            job = json(jobs + "/" + id + "/audio", "PUT", new JSONObject().put("offset", offset)
                .put("audio", Base64.encodeToString(buffer, 0, count, Base64.NO_WRAP)));
            offset += count;
            if (job.getInt("uploadedBytes") != offset) throw new IOException();
        }
        if ("uploading".equals(job.getString("stage"))) {
            json(jobs + "/" + id + "/submit", "POST", new JSONObject()
                .put("complete", false).put("transcript", "").put("autoSave", false));
        }
    }
}
