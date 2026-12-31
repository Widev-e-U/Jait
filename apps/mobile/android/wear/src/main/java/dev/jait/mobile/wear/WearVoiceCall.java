package dev.jait.mobile.wear;

import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import java.util.List;
import java.util.function.Consumer;

/** One foreground conversation. Never open the microphone while playing a reply. */
final class WearVoiceCall {
    enum Phase {
        CONNECTING("Connecting…"), LISTENING("Listening…"), CLARIFY("Repeat with a full name"),
        THINKING("Thinking…"), SPEAKING("Speaking…");
        final String label;
        Phase(String label) { this.label = label; }
    }

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Context context;
    final WearCallPlan plan;
    private final Consumer<Phase> display;
    private final Consumer<String> send, fail;
    private final WearAgentVoices voices;
    private WearAgentVoices.Playback playback;
    private List<WearCallAgent> speakers = java.util.Collections.emptyList();
    private WearCallAgent previous;
    private int index;
    private Phase phase;
    private final Consumer<Intent> systemInput;
    private SpeechRecognizer mic;
    private boolean useSystemInput;
    private TextToSpeech speaker;
    private volatile boolean closed;
    private String question = "";
    private String messageId = "";
    private String utterance = "";
    private final Runnable timeout = () -> stopWithError("Voice call timed out");

    WearVoiceCall(Context context, WearCallPlan plan, Consumer<Phase> display, Consumer<String> send,
                  Consumer<String> fail, Consumer<Intent> systemInput) {
        this.context = context;
        this.plan = plan;
        this.voices = new WearAgentVoices(context);
        this.display = display;
        this.send = send;
        this.fail = fail;
        this.systemInput = systemInput;
    }

    WearCallAgent current() {
        if (!speakers.isEmpty()) return speakers.get(index);
        return plan.members.size() == 1 ? plan.members.get(0) : null;
    }

    boolean nextSpeaker() { return index > 0; }

    boolean isClosed() { return closed; }

    private boolean listening() { return phase == Phase.LISTENING || phase == Phase.CLARIFY; }

    private void show(Phase next) {
        phase = next;
        display.accept(next);
    }

    void start() {
        if (closed || phase != null) return;
        show(Phase.CONNECTING);
        main.postDelayed(timeout, 15000);
        speaker = new TextToSpeech(context, status -> main.post(() -> {
            if (closed) return;
            if (status != TextToSpeech.SUCCESS) {
                stopWithError("Speech playback unavailable");
                return;
            }
            if (!plan.members.isEmpty()) playback = new WearAgentVoices.Playback(speaker);
            speaker.setOnUtteranceProgressListener(new UtteranceProgressListener() {
                @Override public void onStart(String id) {}
                @Override public void onDone(String id) {
                    main.post(() -> finished(id));
                }
                @Override public void onStop(String id, boolean interrupted) {
                    main.post(() -> {
                        if (utterance.equals(id)) stopWithError("Playback stopped");
                    });
                }
                @Override public void onError(String id) {
                    main.post(() -> {
                        if (utterance.equals(id)) stopWithError("Could not play reply");
                    });
                }
            });
            listen(Phase.LISTENING);
        }));
    }

    private void listen(Phase prompt) {
        main.removeCallbacks(timeout);
        main.postDelayed(timeout, 60000);
        speakers = java.util.Collections.emptyList();
        index = 0;
        show(prompt);
        openMic();
    }

    private void openSystemInput(Intent intent) {
        if (closed || !listening()) return;
        useSystemInput = true;
        SpeechRecognizer captured = mic;
        mic = null;
        if (captured != null) captured.destroy();
        try {
            systemInput.accept(intent);
        } catch (RuntimeException unavailable) {
            stopWithError("Voice input unavailable");
        }
    }

    private void openMic() {
        if (closed || !listening() || mic != null) return;
        Intent intent = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
            .putExtra(RecognizerIntent.EXTRA_PROMPT, phase == Phase.CLARIFY ? phase.label : plan.title())
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM);
        try {
            if (useSystemInput || !SpeechRecognizer.isRecognitionAvailable(context)) {
                openSystemInput(intent);
                return;
            }
            SpeechRecognizer active = SpeechRecognizer.createSpeechRecognizer(context);
            mic = active;
            active.setRecognitionListener(new RecognitionListener() {
                @Override public void onReadyForSpeech(Bundle params) {}
                @Override public void onBeginningOfSpeech() {}
                @Override public void onRmsChanged(float rms) {}
                @Override public void onBufferReceived(byte[] buffer) {}
                @Override public void onEndOfSpeech() {}
                @Override public void onPartialResults(Bundle partial) {}
                @Override public void onEvent(int type, Bundle params) {}
                @Override public void onError(int code) {
                    if (closed || !listening() || mic != active) return;
                    if (code == SpeechRecognizer.ERROR_SPEECH_TIMEOUT || code == SpeechRecognizer.ERROR_NO_MATCH) {
                        // Recognition services can time out in a few seconds. Keep the original idle deadline.
                        mic = null;
                        active.destroy();
                        main.postDelayed(WearVoiceCall.this::openMic, 600);
                    } else if (code == SpeechRecognizer.ERROR_CLIENT || code == SpeechRecognizer.ERROR_SERVER_DISCONNECTED) {
                        // A watch may advertise a recognition service that cannot bind. The
                        // system dictation activity can still work independently of that service.
                        openSystemInput(intent);
                    } else stopWithError("Voice input unavailable. Try again.");
                }
                @Override public void onResults(Bundle results) {
                    if (mic == active) heard(results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION));
                }
            });
            mic.startListening(intent);
        } catch (SecurityException denied) {
            stopWithError("Check microphone access");
        } catch (RuntimeException unavailable) {
            openSystemInput(intent);
        }
    }

    void heard(List<String> words) {
        if (closed || !listening()) return;
        SpeechRecognizer captured = mic;
        mic = null;
        if (captured != null) captured.destroy();
        question = words == null || words.isEmpty() ? "" : words.get(0).trim();
        if (question.isEmpty()) {
            stopWithError("No speech captured. Try again.");
            return;
        }
        speakers = plan.speakers(question, previous);
        if (plan.group() && speakers.isEmpty()) {
            question = "";
            listen(Phase.CLARIFY);
            return;
        }
        requestReply();
    }

    private void requestReply() {
        main.removeCallbacks(timeout);
        main.postDelayed(timeout, 120000);
        messageId = "";
        show(Phase.THINKING);
        send.accept(question);
    }

    boolean waiting() { return !closed && phase == Phase.THINKING && !messageId.isEmpty(); }

    void accepted(String request) {
        if (!closed && phase == Phase.THINKING && messageId.isEmpty()) messageId = "user-" + request;
    }

    static String replyFor(List<WearSnapshotStore.Message> messages, String question, String messageId, boolean streaming) {
        return replyFor(messages, question, messageId, streaming, true);
    }

    private static String replyFor(List<WearSnapshotStore.Message> messages, String question,
                                   String messageId, boolean streaming, boolean allowTextMatch) {
        if (streaming || question.isEmpty() || messages.isEmpty()) return "";
        WearSnapshotStore.Message last = messages.get(messages.size() - 1);
        if (!"assistant".equals(last.role)) return "";
        for (int i = messages.size() - 2; i >= 0; i--) {
            WearSnapshotStore.Message item = messages.get(i);
            if ("user".equals(item.role)) {
                // Older phone builds forward only the message text.
                boolean matches = item.clientMessageId.isEmpty() ? allowTextMatch && question.equals(item.content)
                    : messageId.equals(item.clientMessageId);
                return matches ? last.content : "";
            }
        }
        return "";
    }

    void receive(List<WearSnapshotStore.Message> messages, boolean streaming) {
        if (!waiting()) return;
        String reply = replyFor(messages, question, messageId, streaming, !plan.group());
        if (reply.isEmpty()) return;
        WearCallAgent agent = current();
        String actual = messages.get(messages.size() - 1).agentId;
        // A shared session changes personas. Only a direct chat with an older phone
        // can safely infer the speaker without an identity on the reply.
        if (agent != null && (plan.group() || !actual.isEmpty()) && !actual.equals(agent.id)) {
            stopWithError("Unexpected speaker. Check the chat.");
            return;
        }
        show(Phase.SPEAKING);
        main.removeCallbacks(timeout);
        main.postDelayed(timeout, 240000);
        utterance = messageId;
        if (agent != null) playback.apply(voices.forAgent(agent.id));
        if (speaker.speak(reply, TextToSpeech.QUEUE_ADD, null, utterance) == TextToSpeech.ERROR)
            stopWithError("Could not play reply");
    }

    // Only the completion callback for this exact utterance may release the floor.
    void finished(String id) {
        if (closed || phase != Phase.SPEAKING || !utterance.equals(id)) return;
        utterance = "";
        previous = current();
        if (index + 1 < speakers.size()) {
            index++;
            requestReply();
        } else {
            question = "";
            listen(Phase.LISTENING);
        }
    }

    private void stopWithError(String reason) {
        if (closed) return;
        close();
        fail.accept(reason);
    }

    void close() {
        if (closed) return;
        closed = true;
        main.removeCallbacksAndMessages(null);
        if (mic != null) mic.destroy();
        if (speaker != null) {
            speaker.stop();
            speaker.shutdown();
        }
    }
}
