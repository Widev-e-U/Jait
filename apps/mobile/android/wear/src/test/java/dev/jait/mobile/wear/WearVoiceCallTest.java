package dev.jait.mobile.wear;

import static org.junit.Assert.*;

import android.content.Intent;
import android.content.pm.ResolveInfo;
import android.content.pm.ServiceInfo;
import android.os.Bundle;
import android.os.Looper;
import android.speech.RecognitionService;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.speech.tts.TextToSpeech;
import org.robolectric.shadows.ShadowSpeechRecognizer;
import org.robolectric.shadows.ShadowTextToSpeech;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.Shadows;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.LooperMode;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28)
@LooperMode(LooperMode.Mode.PAUSED)
public class WearVoiceCallTest {
    private final WearCallAgent lead = new WearCallAgent("lead", "Riley", "Nova", "", "", false);
    private final WearCallAgent design = new WearCallAgent("design", "Maya", "Muse", "Designer", "lead", false);
    private final List<WearCallAgent> pair = Arrays.asList(design, lead);
    private final List<WearVoiceCall.Phase> phases = new ArrayList<>();
    private final List<String> sent = new ArrayList<>(), errors = new ArrayList<>();
    private final List<Intent> prompts = new ArrayList<>();
    private WearVoiceCall call;

    private void start(List<WearCallAgent> participants) {
        call = new WearVoiceCall(RuntimeEnvironment.getApplication(), new WearCallPlan(participants, pair),
            phases::add, text -> sent.add(call.current() == null ? "Jait" : call.current().name), errors::add, prompts::add);
        call.start();
        // Robolectric creates the speech engine but leaves initialization to the test.
        TextToSpeech engine = ShadowTextToSpeech.getLastTextToSpeechInstance();
        Shadows.shadowOf(engine).getOnInitListener().onInit(TextToSpeech.SUCCESS);
        Shadows.shadowOf(Looper.getMainLooper()).idle();
        assertEquals(Arrays.asList(WearVoiceCall.Phase.CONNECTING, WearVoiceCall.Phase.LISTENING), phases);
    }

    private List<WearSnapshotStore.Message> response(String key, String speakerId) {
        return Arrays.asList(new WearSnapshotStore.Message("user", "Everyone?", "", "user-" + key),
            new WearSnapshotStore.Message("assistant", "Hello", "", "", speakerId, "", ""));
    }

    private ShadowSpeechRecognizer startWithRecognizer() {
        ResolveInfo info = new ResolveInfo();
        info.serviceInfo = new ServiceInfo();
        info.serviceInfo.packageName = "dev.jait.test";
        info.serviceInfo.name = "TestRecognitionService";
        info.serviceInfo.exported = true;
        Shadows.shadowOf(RuntimeEnvironment.getApplication().getPackageManager())
            .addResolveInfoForIntent(new Intent(RecognitionService.SERVICE_INTERFACE), info);
        start(pair);
        assertTrue(prompts.isEmpty());
        return Shadows.shadowOf(ShadowSpeechRecognizer.getLatestSpeechRecognizer());
    }

    @Test public void unboundRecognizerReleasesMicBeforeSystemPromptAndKeepsThatPromptForNextTurn() {
        ShadowSpeechRecognizer mic = startWithRecognizer();
        mic.triggerOnError(SpeechRecognizer.ERROR_CLIENT);
        assertTrue(mic.isDestroyed());
        assertEquals(1, prompts.size());
        assertEquals(RecognizerIntent.ACTION_RECOGNIZE_SPEECH, prompts.get(0).getAction());
        assertTrue(sent.isEmpty());
        call.heard(Collections.singletonList("Maya, hello"));
        assertEquals(Collections.singletonList("Maya"), sent);
        call.accepted("first");
        call.receive(response("first", "design"), false);
        assertEquals(1, prompts.size());
        call.finished("user-first");
        assertEquals(2, prompts.size());
        assertTrue(errors.isEmpty());
        call.close();
    }

    @Test public void deniedMicDoesNotFallBackToAnotherInput() {
        ShadowSpeechRecognizer mic = startWithRecognizer();
        mic.triggerOnError(SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS);
        assertEquals(1, errors.size());
        assertTrue(prompts.isEmpty());
        assertTrue(sent.isEmpty());
        call.close();
        assertTrue(mic.isDestroyed());
    }

    @Test public void nativeRecognitionRestartsAfterSilenceButNeverAfterHangup() {
        ShadowSpeechRecognizer first = startWithRecognizer();
        first.triggerOnError(SpeechRecognizer.ERROR_NO_MATCH);
        assertTrue(first.isDestroyed());
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(java.time.Duration.ofMillis(610));
        ShadowSpeechRecognizer second = Shadows.shadowOf(ShadowSpeechRecognizer.getLatestSpeechRecognizer());
        assertNotSame(first, second);
        Bundle speech = new Bundle();
        speech.putStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION,
            new ArrayList<>(Collections.singletonList("Maya are you there")));
        second.triggerOnResults(speech);
        assertTrue(second.isDestroyed());
        assertEquals(Collections.singletonList("Maya"), sent);
        call.accepted("first");
        call.receive(response("first", "design"), false);
        call.close();
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(java.time.Duration.ofSeconds(70));
        assertSame(second, Shadows.shadowOf(ShadowSpeechRecognizer.getLatestSpeechRecognizer()));
        assertTrue(prompts.isEmpty());
        assertTrue(errors.isEmpty());
    }

    @Test public void onlyFinishingPlaybackCanAdvanceTheQueueAndReopenMicrophone() {
        start(pair);
        call.heard(Collections.singletonList("Everyone?"));
        assertEquals(Collections.singletonList("Riley"), sent);
        call.accepted("first");
        call.receive(response("old", "lead"), false);
        call.receive(Arrays.asList(new WearSnapshotStore.Message("user", "Everyone?", ""),
            new WearSnapshotStore.Message("assistant", "Stale", "")), false);
        call.receive(response("first", "lead"), true);
        assertTrue(call.waiting());
        call.receive(response("first", "lead"), false);
        assertFalse(call.waiting());
        call.receive(response("first", "lead"), false);
        call.heard(Collections.singletonList("Microphone echo"));
        call.finished("user-stale");
        assertEquals(1, sent.size());
        assertEquals(WearVoiceCall.Phase.SPEAKING, phases.get(phases.size() - 1));
        call.finished("user-first");
        assertTrue(call.nextSpeaker());
        assertEquals(Arrays.asList("Riley", "Maya"), sent);
        assertEquals(WearVoiceCall.Phase.THINKING, phases.get(phases.size() - 1));
        call.accepted("second");
        call.receive(response("first", "lead"), false);
        assertTrue(call.waiting());
        call.receive(response("second", "design"), false);
        call.finished("user-first");
        assertEquals(WearVoiceCall.Phase.SPEAKING, phases.get(phases.size() - 1));
        call.finished("user-second");
        assertEquals(WearVoiceCall.Phase.LISTENING, phases.get(phases.size() - 1));
        call.heard(Collections.singletonList("Maya, what do you think?"));
        assertEquals(Arrays.asList("Riley", "Maya", "Maya"), sent);
        assertFalse(call.nextSpeaker());
        assertTrue(errors.isEmpty());
        call.close();
    }

    @Test public void ambiguousFirstNameRequestsClarificationWithoutSendingATurn() {
        WearCallAgent other = new WearCallAgent("a", "Chris Lee", "Bolt", "", "lead", false);
        WearCallAgent peer = new WearCallAgent("b", "Chris Ray", "Muse", "", "lead", false);
        start(Arrays.asList(lead, other, peer));
        call.heard(Collections.singletonList("Chris, what do you think?"));
        assertTrue(sent.isEmpty());
        assertEquals(WearVoiceCall.Phase.CLARIFY, phases.get(phases.size() - 1));
        call.heard(Collections.singletonList("Chris Lee, what do you think?"));
        assertEquals(Collections.singletonList("Chris Lee"), sent);
        call.close();
    }

    @Test public void hangupDuringFirstVoiceSuppressesEverythingElse() {
        start(pair);
        call.heard(Collections.singletonList("Everyone?"));
        call.accepted("first");
        call.receive(response("first", "lead"), false);
        call.close();
        call.finished("user-first");
        call.heard(Collections.singletonList("Hello"));
        Shadows.shadowOf(Looper.getMainLooper()).idle();
        assertEquals(1, sent.size());
        assertTrue(errors.isEmpty());
    }

    @Test public void wrongAgentIsNeverReadInAnotherPersonsVoice() {
        start(pair);
        call.heard(Collections.singletonList("Everyone?"));
        call.accepted("first");
        call.receive(response("first", "design"), false);
        assertEquals(1, errors.size());
        assertFalse(phases.contains(WearVoiceCall.Phase.SPEAKING));
        call.close();
    }

    @Test public void unidentifiedGroupReplyCannotAdvanceToAnotherSpeaker() {
        start(pair);
        call.heard(Collections.singletonList("Everyone?"));
        call.accepted("first");
        call.receive(response("first", ""), false);
        assertTrue(call.isClosed());
        call.receive(response("first", "lead"), false);
        assertEquals(1, errors.size());
        assertFalse(phases.contains(WearVoiceCall.Phase.SPEAKING));
        call.finished("user-first");
        assertEquals(Collections.singletonList("Riley"), sent);
        call.close();
    }

    @Test public void regularJaitCallStaysOutsideTheAgentDirectory() {
        start(Collections.emptyList());
        call.heard(Collections.singletonList("Maya and Riley"));
        assertEquals(Collections.singletonList("Jait"), sent);
        call.accepted("plain");
        call.receive(response("plain", ""), false);
        call.finished("user-plain");
        assertEquals(WearVoiceCall.Phase.LISTENING, phases.get(phases.size() - 1));
        assertNull(call.current());
        call.close();
    }
}
