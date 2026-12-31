package dev.jait.mobile.wear;

import android.app.NotificationManager;
import android.Manifest;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.speech.RecognizerIntent;
import android.speech.tts.TextToSpeech;
import android.widget.ScrollView;
import android.widget.Toast;
import java.util.UUID;
import android.os.Build;
import android.os.Bundle;
import android.view.View;
import android.view.WindowManager;
import androidx.appcompat.app.AppCompatActivity;
import androidx.core.app.ActivityCompat;
import androidx.core.content.ContextCompat;
import com.google.android.gms.tasks.Tasks;
import com.google.android.gms.wearable.MessageClient;
import com.google.android.gms.wearable.Node;
import com.google.android.gms.wearable.Wearable;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.concurrent.TimeUnit;
import org.json.JSONException;
import org.json.JSONObject;

public class WearQuestionActivity extends AppCompatActivity {
    public static final String ACTION_DISMISS = "dev.jait.mobile.wear.QUESTION_DISMISS";
    public static final String EXTRA_REQUEST = "request";
    public static final String EXTRA_REQUEST_ID = "requestId";
    private static final String ANSWER_PATH = "/jait/answer";
    private static final String SNAPSHOT_REQUEST_PATH = "/jait/snapshot/request";

    private enum Screen {
        HOME,
        CHATS,
        CHAT,
        REQUESTS,
        SETTINGS,
        RECORD,
        LIVE_TALK,
        CALL_PICKER,
        VOICE,
        CALL,
        QUESTION
    }

    static final String CHAT_RESULT = "dev.jait.mobile.wear.CHAT_RESULT";
    private static final int DICTATE = 20;
    private static final int RECORD_AUDIO = 21;
    private static final int CALL_AUDIO = 22;
    private static final int CALL_INPUT = 23;
    private WearVoiceCall call;
    private WearCallPlan requestedCall;
    private final java.util.Set<String> chosen = new java.util.LinkedHashSet<>();
    private int voiceReturnOffset;
    private int speechGeneration;
    private boolean systemListening, startRecording, startCall;
    private boolean visible;
    private String pendingChat = "";
    private String chatNotice = "";
    private String lastViewed = "";
    private String viewedKey = "";
    private String draft = "";
    private String speakAfter = "";
    private TextToSpeech speech;
    private long snapshotRequested;
    private final Runnable sync = new Runnable() {
        @Override public void run() {
            if (!visible) return;
            if (screen == Screen.CALL && call != null && call.waiting()) readChat();
            if (screen == Screen.CHAT && page == 0) readChat();
            if (screen == Screen.HOME || screen == Screen.CHATS || screen == Screen.CALL_PICKER) requestSnapshot();
            answerHandler.postDelayed(this, screen == Screen.CALL ? 1800 : screen == Screen.CHAT ? 4000 : 15000);
        }
    };

    private String requestId = "";
    private String pendingAttemptId = "";
    private WearPromptView prompt;
    private final android.os.Handler answerHandler = new android.os.Handler(android.os.Looper.getMainLooper());
    private BroadcastReceiver companionReceiver;
    private Screen screen = Screen.HOME;
    private int page = 0;
    private WearSnapshotStore.Chat selectedChat;
    private final WearDashboardView dashboard = new WearDashboardView(this);
    private boolean openedFromHome;
    private int listOffset;
    private int listPage;

    private final WearDashboardView.Listener dashboardListener = new WearDashboardView.Listener() {
        @Override
        public void onHome() {
            renderHome();
        }

        @Override
        public void onChats() {
            if (screen == Screen.CHAT) returnToList();
            else renderChats(0);
        }

        @Override
        public void onRequests() {
            renderRequests(0);
        }

        @Override
        public void onRefresh() {
            requestSnapshot();
            renderHome();
        }

        @Override
        public void onOpenChat(WearSnapshotStore.Chat chat) {
            openedFromHome = screen == Screen.HOME;
            ScrollView list = findViewWithTagScroll();
            listOffset = list == null ? 0 : list.getScrollY();
            listPage = page;
            selectedChat = chat;
            lastViewed = viewedKey = pendingChat = speakAfter = "";
            chatNotice = "Loading…";
            renderChat(0);
            readChat();
        }

        @Override
        public void onOpenRequest(WearRequestStore.Entry entry) {
            if (!entry.isPending()) return;
            Intent requestIntent = new Intent(WearQuestionActivity.this, WearQuestionActivity.class);
            requestIntent.putExtra(EXTRA_REQUEST, entry.rawRequest);
            renderRequest(requestIntent);
        }

        @Override
        public void onPage(int nextPage) {
            if (screen == Screen.CHATS) renderChats(nextPage);
            else if (screen == Screen.CHAT) renderChat(nextPage);
            else if (screen == Screen.REQUESTS) renderRequests(nextPage);
        }

        @Override
        public void onSettings() {
            renderSettings();
        }

        @Override
        public void onRecord() {
            renderRecord();
        }

        @Override
        public void onCall() {
            List<WearCallAgent> people = new java.util.ArrayList<>();
            if (selectedChat != null && !selectedChat.agentId.isEmpty()) people.add(WearCallAgent.fromChat(selectedChat));
            requestCall(new WearCallPlan(people, people));
        }

        @Override public void onCallAgents() {
            chosen.clear();
            renderCallPicker();
            requestSnapshot();
        }

        @Override public void onVoice(WearCallAgent agent) {
            ScrollView old = findViewWithTagScroll();
            voiceReturnOffset = old == null ? 0 : old.getScrollY();
            pendingChat = speakAfter = "";
            stopSpeech();
            screen = Screen.VOICE;
            setContentView(dashboard.buildVoiceChoices(agent, WearQuestionActivity.this::onBackPressed, voice -> {
                if (!microphoneBusy()) speak("Hi, this is " + agent.name + ".", agent.id);
            }));
        }

        @Override
        public void onLiveTalk() {
            if (selectedChat == null) {
                openedFromHome = true;
                listOffset = 0;
            }
            stopSpeech();
            draft = pendingChat = chatNotice = "";
            renderLiveTalk();
            if (!microphoneBusy()) dictate();
        }

        @Override
        public void onThemeMode(String mode) {
            WearTheme.setMode(WearQuestionActivity.this, mode);
            refreshCurrentScreen();
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        enableFullscreen();
        getWindow().addFlags(
            WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                | WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON
                | WindowManager.LayoutParams.FLAG_DISMISS_KEYGUARD
        );
        ensureNotificationPermission();
        registerCompanionReceiver();
        // Make sure the phone can always see which version is installed here, even before any
        // question/snapshot traffic has ever been exchanged.
        publishVersion();
        renderRequest(getIntent());
    }

    void publishVersion() {
        WearVersionReporter.publish(this);
    }

    @Override
    protected void onResume() {
        super.onResume();
        enableFullscreen();
        visible = true;
        if (screen == Screen.RECORD) renderRecord();
        sync.run();
        resumeAudio();
    }

    private void resumeAudio() {
        if (!visible) return;
        if (startRecording && screen == Screen.RECORD) startRecorder();
        if (startCall && (screen == Screen.HOME || screen == Screen.CHAT || screen == Screen.CALL_PICKER)) beginCall();
        startRecording = startCall = false;
    }

    @Override protected void onPause() {
        visible = false;
        if (call != null && !systemListening) endCall("");
        answerHandler.removeCallbacks(sync);
        stopSpeech();
        super.onPause();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) enableFullscreen();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (call != null) endCall("");
        startRecording = startCall = false;
        requestedCall = null;
        stopSpeech();
        setIntent(intent);
        renderRequest(intent);
    }

    private void renderRequest(Intent intent) {
        String rawRequest = intent.getStringExtra(EXTRA_REQUEST);
        if (rawRequest == null) {
            renderHome();
            return;
        }

        try {
            JSONObject request = new JSONObject(rawRequest);
            requestId = request.optString("id", "");
            if (requestId.isEmpty()) {
                renderHome();
                return;
            }
            screen = Screen.QUESTION;
            page = 0;
            ((NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE))
                .cancel(WearQuestionListenerService.notificationId(requestId));
            pendingAttemptId = "";
            prompt = new WearPromptView(this, this::handleResult);
            setContentView(prompt.build(request));
        } catch (JSONException error) {
            renderHome();
        }
    }

    private void renderHome() {
        pendingChat = speakAfter = "";
        stopSpeech();
        requestId = "";
        selectedChat = null;
        screen = Screen.HOME;
        page = 0;
        setContentView(dashboard.buildHome(
            WearSnapshotStore.read(this),
            WearRequestStore.list(this),
            dashboardListener
        ));
    }

    private void returnToList() {
        if (openedFromHome) {
            if (viewedKey.isEmpty()) { snapshotRequested = 0; requestSnapshot(); }
            renderHome();
        } else {
            renderChats(listPage);
        }
        ScrollView list = findViewWithTagScroll();
        if (list != null) list.post(() -> list.scrollTo(0, listOffset));
    }

    private void renderChats(int requestedPage) {
        pendingChat = speakAfter = "";
        stopSpeech();
        if (screen == Screen.CHAT && viewedKey.isEmpty()) { snapshotRequested = 0; requestSnapshot(); }
        requestId = "";
        selectedChat = null;
        screen = Screen.CHATS;
        page = requestedPage;
        setContentView(dashboard.buildChats(
            WearSnapshotStore.read(this),
            page,
            dashboardListener
        ));
    }

    private void renderChat(int requestedPage) {
        if (screen != Screen.CHAT && visible) {
            answerHandler.removeCallbacks(sync);
            answerHandler.postDelayed(sync, 4000);
        }
        if (selectedChat == null) {
            renderChats(0);
            return;
        }
        requestId = "";
        screen = Screen.CHAT;
        page = requestedPage;
        setContentView(dashboard.buildChat(
            selectedChat, page, dashboardListener, chatNotice
        ));
    }

    private void renderRequests(int requestedPage) {
        requestId = "";
        selectedChat = null;
        screen = Screen.REQUESTS;
        page = requestedPage;
        setContentView(dashboard.buildRequests(
            WearRequestStore.list(this),
            page,
            dashboardListener
        ));
    }

    private void renderSettings() {
        requestId = "";
        selectedChat = null;
        screen = Screen.SETTINGS;
        setContentView(dashboard.buildSettings(dashboardListener));
    }

    private void renderRecord() {
        requestId = "";
        selectedChat = null;
        screen = Screen.RECORD;
        setContentView(dashboard.buildRecording(dashboardListener, this::recordAction,
            () -> new android.app.AlertDialog.Builder(this).setMessage("Delete this recording?")
                .setPositiveButton("Delete", (dialog, which) -> WearRecording.discard(this))
                .setNegativeButton("Keep", null).show()));
    }

    private void recordAction() {
        String phase = WearRecording.phase(this);
        Intent service = new Intent(this, WearRecording.class);
        if ("recording".equals(phase)) startService(service.setAction(WearRecording.STOP));
        else if ("ready".equals(phase) || "retry".equals(phase)) WearRecording.upload(getApplicationContext());
        else if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, RECORD_AUDIO);
        } else startRecorder();
    }

    private void startRecorder() {
        try {
            startForegroundService(new Intent(this, WearRecording.class));
        } catch (RuntimeException unavailable) {
            Toast.makeText(this, "Could not start recording. Check microphone access.", Toast.LENGTH_LONG).show();
        }
    }

    @Override public void onRequestPermissionsResult(int code, String[] names, int[] results) {
        super.onRequestPermissionsResult(code, names, results);
        if (code != RECORD_AUDIO && code != CALL_AUDIO) return;
        if (results.length == 0 || results[0] != PackageManager.PERMISSION_GRANTED) {
            requestedCall = null;
            Toast.makeText(this, "Allow microphone access in Settings", Toast.LENGTH_LONG).show();
            return;
        }
        startRecording = code == RECORD_AUDIO;
        startCall = code == CALL_AUDIO;
        resumeAudio();
    }

    private boolean microphoneBusy() {
        if (!"recording".equals(WearRecording.phase(this))) return false;
        Toast.makeText(this, "Stop recording before using voice input", Toast.LENGTH_LONG).show();
        return true;
    }

    private void renderCallPicker() {
        screen = Screen.CALL_PICKER;
        WearSnapshotStore.Snapshot snapshot = WearSnapshotStore.read(this);
        java.util.Set<String> available = new java.util.HashSet<>();
        for (WearCallAgent person : snapshot.callAgents) if (!person.paused) available.add(person.id);
        chosen.retainAll(available);
        setContentView(dashboard.buildCallPicker(snapshot, chosen, this::onBackPressed,
            this::requestCall, dashboardListener::onVoice));
    }

    private void requestCall(WearCallPlan plan) {
        if (call != null || microphoneBusy()) return;
        requestedCall = plan;
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, CALL_AUDIO);
        } else beginCall();
    }

    private void beginCall() {
        WearCallPlan plan = requestedCall;
        requestedCall = null;
        if (call != null || plan == null || microphoneBusy()) return;
        WearSnapshotStore.Snapshot snapshot = WearSnapshotStore.read(this);
        for (WearCallAgent person : snapshot.callAgents) {
            if (!person.paused) continue;
            for (WearCallAgent selected : plan.members) {
                if (person.id.equals(selected.id)) {
                    Toast.makeText(this, person.name + " is paused", Toast.LENGTH_SHORT).show();
                    return;
                }
            }
        }
        boolean legacy = selectedChat != null && !snapshot.supportsAgentCalls;
        stopSpeech();
        pendingChat = speakAfter = draft = chatNotice = "";
        screen = Screen.CALL;
        if (selectedChat == null) openedFromHome = true;
        answerHandler.removeCallbacks(sync);
        sync.run();
        call = new WearVoiceCall(this, plan, phase -> setContentView(dashboard.buildCall(
            plan, call.current(), phase, () -> endCall(""))),
            words -> {
                draft = words;
                chatCommand(plan.members.isEmpty() || legacy ? "send" : "call", words);
            }, this::endCall, intent -> {
                systemListening = true;
                startActivityForResult(intent, CALL_INPUT);
            });
        call.start();
    }

    private void endCall(String reason) {
        if (call == null) return;
        boolean group = call.plan.group();
        call.close();
        call = null;
        systemListening = false;
        pendingChat = draft = "";
        if (!reason.isEmpty()) Toast.makeText(this, reason, Toast.LENGTH_LONG).show();
        if (group) {
            selectedChat = null;
            renderCallPicker();
            if (visible) requestSnapshot();
        } else if (selectedChat == null) renderHome();
        else {
            renderChat(0);
            if (visible) readChat();
        }
    }

    private void stopSpeech() {
        speechGeneration++;
        if (speech != null) {
            speech.stop();
            speech.shutdown();
            speech = null;
        }
    }

    private void speak(String text, String agentId) {
        stopSpeech();
        int generation = speechGeneration;
        speech = new TextToSpeech(this, state -> answerHandler.post(() -> {
            if (generation != speechGeneration || !visible || (screen != Screen.CHAT && screen != Screen.VOICE)) return;
            if (state == TextToSpeech.SUCCESS) {
                if (!agentId.isEmpty()) new WearAgentVoices.Playback(speech).apply(new WearAgentVoices(this).forAgent(agentId));
                if (speech.speak(text, TextToSpeech.QUEUE_FLUSH, null, "preview-" + generation) != TextToSpeech.ERROR) return;
            }
            Toast.makeText(this, "Speech playback unavailable", Toast.LENGTH_SHORT).show();
        }));
    }

    private void renderLiveTalk() {
        screen = Screen.LIVE_TALK;
        setContentView(dashboard.buildTalk(selectedChat == null ? "New chat" : selectedChat.title,
            draft, chatNotice, !pendingChat.isEmpty(), this::onBackPressed, this::dictate, text -> {
                draft = text;
                chatNotice = "Sending…";
                chatCommand("send", text);
                renderLiveTalk();
            }));
    }

    private void dictate() {
        if (microphoneBusy()) return;
        try {
            startActivityForResult(new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_PROMPT, "Talk to Jait"), DICTATE);
        } catch (android.content.ActivityNotFoundException missing) {
            chatNotice = "Voice input unavailable. Tap to type.";
            renderLiveTalk();
        }
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        if (code == CALL_INPUT && call != null && systemListening) {
            systemListening = false;
            if (result == RESULT_OK && data != null) call.heard(data.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS));
            else endCall("");
            return;
        }
        if (code != DICTATE || screen != Screen.LIVE_TALK || result != RESULT_OK || data == null) return;
        List<String> words = data.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS);
        if (words != null && !words.isEmpty()) draft = words.get(0);
        renderLiveTalk();
    }

    private void readChat() {
        if (selectedChat != null && pendingChat.isEmpty()) chatCommand("read", "");
    }

    private void chatCommand(String op, String value) {
        String key = UUID.randomUUID().toString();
        JSONObject payload = new JSONObject();
        try {
            payload.put("op", op).put("request", key).put("id", selectedChat == null ? "" : selectedChat.id)
                .put("room", selectedChat != null && selectedChat.room)
                .put("viewed".equals(op) ? "lastActiveAt" : "text", value);
            if ("call".equals(op)) {
                if (call == null || call.current() == null) return;
                payload.put("agentId", call.current().id).put("group", call.plan.group())
                    .put("nextSpeaker", call.nextSpeaker()).put("title", call.plan.historyTitle());
            }
        } catch (JSONException impossible) { return; }
        if ("viewed".equals(op)) {
            viewedKey = key;
            answerHandler.postDelayed(() -> {
                if (key.equals(viewedKey)) lastViewed = viewedKey = "";
            }, 20000);
        } else {
            pendingChat = key;
            answerHandler.postDelayed(() -> chatFailed(key, "No reply. Check phone connection."), 30000);
        }
        sendChatToPhone(payload);
    }

    void sendChatToPhone(JSONObject payload) {
        WearVoiceCall origin = call;
        String key = payload.optString("request");
        new Thread(() -> {
            try {
                Node phone = WearNodes.reachable(this).get(0);
                if (origin != null && origin.isClosed()) return;
                Tasks.await(Wearable.getMessageClient(this).sendMessage(phone.getId(), "/jait/chat",
                    payload.toString().getBytes(StandardCharsets.UTF_8)), 8, TimeUnit.SECONDS);
            } catch (Exception offline) {
                runOnUiThread(() -> {
                    if (key.equals(viewedKey)) viewedKey = lastViewed = "";
                    else chatFailed(key, "Phone disconnected");
                });
            }
        }, "jait-watch-" + payload.optString("op")).start();
    }

    private void chatFailed(String key, String message) {
        if (!key.equals(pendingChat)) return;
        pendingChat = "";
        if (call != null) { endCall(message); return; }
        chatNotice = message;
        if (screen == Screen.CHAT || screen == Screen.LIVE_TALK) refreshCurrentScreen();
    }

    private void chatResult(String payload) {
        try {
            JSONObject result = new JSONObject(payload);
            String key = result.getString("request");
            if (key.equals(viewedKey)) {
                viewedKey = "";
                if (result.has("error")) lastViewed = "";
                else if (screen == Screen.CHATS || screen == Screen.HOME) {
                    snapshotRequested = 0;
                    requestSnapshot();
                }
                return;
            }
            if (!key.equals(pendingChat)) return;
            if (result.has("error")) { chatFailed(key, result.getString("error")); return; }
            pendingChat = "";
            String id = result.getString("id");
            if (screen == Screen.CALL && call != null) {
                String op = result.getString("op");
                if ("send".equals(op) || "call".equals(op)) {
                    WearCallAgent person = call.current();
                    if (id.isEmpty() || selectedChat != null && !selectedChat.id.equals(id)
                            || "call".equals(op) && (person == null || !person.id.equals(result.optString("agentId")))) {
                        endCall("Unexpected conversation. Check Jait on your phone.");
                        return;
                    }
                    call.accepted(key);
                    if (selectedChat == null) {
                        boolean direct = person != null && !call.plan.group();
                        selectedChat = new WearSnapshotStore.Chat(id, person == null ? draft : call.plan.title(),
                            "running", result.optString("providerId", "jait"), "", new java.util.ArrayList<>(),
                            direct ? person.id : "", direct ? person.name : "", direct ? person.avatar : "", false, false);
                    }
                    readChat();
                } else if (selectedChat != null && selectedChat.id.equals(id)) {
                    call.receive(WearSnapshotStore.parseMessages(result), result.optBoolean("streaming"));
                }
                return;
            }
            if (screen == Screen.LIVE_TALK && "send".equals(result.getString("op"))) {
                if (selectedChat == null) selectedChat = new WearSnapshotStore.Chat(id, draft, "running", result.optString("providerId", "jait"), "", new java.util.ArrayList<>());
                speakAfter = draft;
                draft = "";
                chatNotice = "Sent";
                renderChat(0);
                readChat();
                return;
            }
            if (screen != Screen.CHAT || selectedChat == null || !selectedChat.id.equals(id) || page != 0 || !visible) return;
            WearSnapshotStore.Chat chat = selectedChat;
            List<WearSnapshotStore.Message> messages = WearSnapshotStore.parseMessages(result);
            boolean running = result.optBoolean("streaming");
            String observed = result.optString("lastActiveAt", "");
            String status = running ? "running" : "idle";
            boolean changed = !chatNotice.isEmpty() || !chat.status.equals(status) || messages.size() != chat.messages.size();
            for (int i = 0; !changed && i < messages.size(); i++) {
                changed = !messages.get(i).content.equals(chat.messages.get(i).content) || !messages.get(i).role.equals(chat.messages.get(i).role);
            }
            chatNotice = "";
            selectedChat = new WearSnapshotStore.Chat(id, chat.title, status, chat.providerId, observed, messages,
                chat.agentId, chat.agentName, chat.avatar, false, chat.room);
            if (changed) {
                ScrollView before = findViewWithTagScroll();
                boolean follow = chat.messages.isEmpty() || before == null || !before.canScrollVertically(1);
                int offset = before == null ? 0 : before.getScrollY();
                renderChat(0);
                ScrollView after = findViewWithTagScroll();
                if (after != null) after.post(() -> after.scrollTo(0, follow ? after.getChildAt(0).getHeight() : offset));
            }
            if (!running && !messages.isEmpty() && !chat.room && !observed.isEmpty() && !observed.equals(lastViewed)) {
                getWindow().getDecorView().post(() -> {
                    ScrollView scroll = findViewWithTagScroll();
                    if (visible && screen == Screen.CHAT && selectedChat != null && id.equals(selectedChat.id) && page == 0
                        && scroll != null && !scroll.canScrollVertically(1)) {
                        lastViewed = observed;
                        chatCommand("viewed", observed);
                    }
                });
            }
            if (!running && !speakAfter.isEmpty() && messages.size() >= 2) {
                WearSnapshotStore.Message reply = messages.get(messages.size() - 1);
                WearSnapshotStore.Message question = messages.get(messages.size() - 2);
                if ("assistant".equals(reply.role) && "user".equals(question.role) && speakAfter.equals(question.content)) {
                    speakAfter = "";
                    speak(reply.content, reply.agentId.isEmpty() ? chat.agentId : reply.agentId);
                }
            }
        } catch (JSONException ignored) { }
    }

    private void handleResult(JSONObject result, boolean cancelled) {
        String completedRequestId = requestId;
        if (completedRequestId.isEmpty()) return;
        if (!pendingAttemptId.isEmpty()) return;
        String attemptId = java.util.UUID.randomUUID().toString();
        pendingAttemptId = attemptId;
        if (prompt != null) prompt.setSubmissionState(true, "Sending…");
        sendAnswer(completedRequestId, attemptId, result, cancelled);
        answerHandler.postDelayed(() -> answerFailed(attemptId,
            "No confirmation from phone. Check connection and tap Send to retry."), 45000);
    }

    private void answerFailed(String attemptId, String message) {
        if (!attemptId.equals(pendingAttemptId)) return;
        pendingAttemptId = "";
        if (prompt != null) prompt.setSubmissionState(false, message);
    }

    private void receiveAnswerResult(Intent intent) {
        try {
            JSONObject result = new JSONObject(intent.getStringExtra("result"));
            if (!requestId.equals(result.optString("requestId", ""))) return;
            if (result.optBoolean("accepted", false)) {
                pendingAttemptId = "";
                renderRequests(0);
            } else {
                answerFailed(result.optString("attemptId", ""), result.optString("error", "Could not send answer. Retry."));
            }
        } catch (JSONException ignored) { }
    }

    void requestSnapshot() {
        long now = android.os.SystemClock.elapsedRealtime();
        if (snapshotRequested != 0 && now - snapshotRequested < 2000) return;
        snapshotRequested = now;
        new Thread(() -> {
            try {
                byte[] data = new byte[0];
                MessageClient messageClient = Wearable.getMessageClient(this);
                for (Node node : WearNodes.reachable(this)) {
                    Tasks.await(
                        messageClient.sendMessage(node.getId(), SNAPSHOT_REQUEST_PATH, data),
                        5,
                        TimeUnit.SECONDS
                    );
                }
            } catch (Exception ignored) {
            }
        }, "jait-watch-snapshot-request").start();
    }

    private void sendAnswer(String requestId, String attemptId, JSONObject result, boolean cancelled) {
        new Thread(() -> {
            try {
                JSONObject payload = new JSONObject();
                payload.put("requestId", requestId);
                payload.put("attemptId", attemptId);
                payload.put("cancelled", cancelled);
                if (!cancelled && result != null) payload.put("result", result);
                byte[] data = payload.toString().getBytes(StandardCharsets.UTF_8);
                MessageClient messageClient = Wearable.getMessageClient(this);
                boolean delivered = false;
                for (Node node : WearNodes.reachable(this)) {
                    try {
                        Tasks.await(messageClient.sendMessage(node.getId(), ANSWER_PATH, data), 5, TimeUnit.SECONDS);
                        delivered = true;
                        break;
                    } catch (Exception ignored) { }
                }
                if (!delivered) runOnUiThread(() -> answerFailed(attemptId, "Phone unavailable. Reconnect and tap Send to retry."));
            } catch (Exception error) {
                runOnUiThread(() -> answerFailed(attemptId, "Could not send answer. Tap Send to retry."));
            }
        }, "jait-wear-answer").start();
    }

    private void registerCompanionReceiver() {
        companionReceiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                if (CHAT_RESULT.equals(intent.getAction())) { chatResult(intent.getStringExtra("result")); return; }
                if (WearRecording.CHANGED.equals(intent.getAction())) {
                    if (screen == Screen.RECORD) renderRecord();
                    else if (screen == Screen.HOME) renderHome();
                    return;
                }
                if (WearQuestionListenerService.ACTION_ANSWER_RESULT.equals(intent.getAction())) {
                    receiveAnswerResult(intent);
                    return;
                }
                if (WearQuestionListenerService.ACTION_SNAPSHOT_UPDATED.equals(intent.getAction())) {
                    refreshCurrentScreenAfterSnapshot();
                    return;
                }

                String dismissedRequestId = intent.getStringExtra(EXTRA_REQUEST_ID);
                WearRequestStore.markState(
                    WearQuestionActivity.this,
                    dismissedRequestId,
                    WearRequestStore.STATE_DISMISSED
                );
                if (screen == Screen.QUESTION && requestId.equals(dismissedRequestId)) {
                    renderRequests(0);
                } else if (screen == Screen.REQUESTS || screen == Screen.HOME) {
                    refreshCurrentScreen();
                }
            }
        };
        IntentFilter filter = new IntentFilter(ACTION_DISMISS);
        filter.addAction(CHAT_RESULT);
        filter.addAction(WearRecording.CHANGED);
        filter.addAction(WearQuestionListenerService.ACTION_SNAPSHOT_UPDATED);
        filter.addAction(WearQuestionListenerService.ACTION_ANSWER_RESULT);
        ContextCompat.registerReceiver(
            this,
            companionReceiver,
            filter,
            ContextCompat.RECEIVER_NOT_EXPORTED
        );
    }

    private void refreshCurrentScreenAfterSnapshot() {
        if (screen != Screen.HOME && screen != Screen.CHATS && screen != Screen.CALL_PICKER) return;
        ScrollView old = findViewWithTagScroll();
        if (screen == Screen.HOME && old != null) {
            dashboard.refreshHome(old, WearSnapshotStore.read(this), WearRequestStore.list(this));
            return;
        }
        int offset = old == null ? 0 : old.getScrollY();
        refreshCurrentScreen();
        ScrollView current = findViewWithTagScroll();
        if (current != null) current.post(() -> current.scrollTo(0, offset));
    }

    private ScrollView findViewWithTagScroll() {
        return getWindow().getDecorView().findViewWithTag("wear-scroll");
    }

    private void refreshCurrentScreen() {
        if (screen == Screen.HOME) renderHome();
        else if (screen == Screen.CHATS) renderChats(page);
        else if (screen == Screen.CALL_PICKER) renderCallPicker();
        else if (screen == Screen.CHAT) renderChat(page);
        else if (screen == Screen.REQUESTS) renderRequests(page);
        else if (screen == Screen.SETTINGS) renderSettings();
        else if (screen == Screen.RECORD) renderRecord();
        else if (screen == Screen.LIVE_TALK) renderLiveTalk();
    }

    /**
     * Watches on Android 13+ silently drop every notification until POST_NOTIFICATIONS is
     * granted at runtime, so ask once on the first launch of the dashboard.
     */
    private void ensureNotificationPermission() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return;
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS)
            == PackageManager.PERMISSION_GRANTED) {
            return;
        }
        ActivityCompat.requestPermissions(
            this,
            new String[]{Manifest.permission.POST_NOTIFICATIONS},
            1
        );
    }

    private void enableFullscreen() {
        getWindow().setStatusBarColor(Color.TRANSPARENT);
        getWindow().setNavigationBarColor(Color.TRANSPARENT);
        getWindow().getDecorView().setSystemUiVisibility(
            View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                | View.SYSTEM_UI_FLAG_FULLSCREEN
                | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
        );
    }

    @Override
    public void onBackPressed() {
        if (call != null) { endCall(""); return; }
        if (screen == Screen.VOICE) {
            stopSpeech();
            if (selectedChat == null) renderCallPicker();
            else { renderChat(0); readChat(); }
            ScrollView scroll = findViewWithTagScroll();
            if (scroll != null) scroll.post(() -> scroll.scrollTo(0, voiceReturnOffset));
            return;
        }
        if (screen == Screen.CALL_PICKER) {
            chosen.clear();
            renderHome();
            return;
        }
        if (screen == Screen.HOME && dashboard.leaveAgents()) { renderHome(); return; }
        if (screen == Screen.QUESTION) {
            handleResult(null, true);
        } else if (screen == Screen.LIVE_TALK && selectedChat != null) {
            pendingChat = chatNotice = "";
            renderChat(0);
            readChat();
        } else if (screen == Screen.CHAT) {
            returnToList();
        } else if (screen == Screen.CHATS || screen == Screen.REQUESTS
            || screen == Screen.SETTINGS
            || screen == Screen.RECORD || screen == Screen.LIVE_TALK) {
            renderHome();
        } else {
            finish();
        }
    }

    @Override
    protected void onDestroy() {
        if (call != null) call.close();
        if (companionReceiver != null) {
            unregisterReceiver(companionReceiver);
            companionReceiver = null;
        }
        stopSpeech();
        answerHandler.removeCallbacksAndMessages(null);
        super.onDestroy();
    }
}
