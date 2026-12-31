package dev.jait.mobile.wear;

import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;

import android.Manifest;
import android.app.Activity;
import android.app.Application;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.os.Looper;
import android.speech.RecognizerIntent;
import android.speech.tts.TextToSpeech;
import android.view.View;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.android.controller.ActivityController;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.LooperMode;
import org.robolectric.shadows.ShadowActivity;
import org.robolectric.shadows.ShadowTextToSpeech;

/** Real activity and permission lifecycle with a local stand-in at the paired phone boundary. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28)
@LooperMode(LooperMode.Mode.PAUSED)
public class WearCallActivityTest {
    public static class OfflineWatch extends WearQuestionActivity {
        final List<JSONObject> sent = new ArrayList<>();
        @Override protected void onCreate(Bundle state) {
            setTheme(R.style.AppTheme_Wear);
            super.onCreate(state);
        }
        @Override void requestSnapshot() { }
        @Override void publishVersion() { }
        @Override void sendChatToPhone(JSONObject payload) { sent.add(payload); }
    }

    private ActivityController<OfflineWatch> controller;
    private OfflineWatch watch;

    @Before public void setup() throws Exception {
        Application app = RuntimeEnvironment.getApplication();
        // The real merged manifest includes AndroidX's signature permission. Robolectric
        // does not automatically grant it to this app on pre-Android 13 devices.
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO,
            app.getPackageName() + ".DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION");
        JSONArray people = new JSONArray()
            .put(new JSONObject().put("id", "qa").put("name", "Riley").put("reportsToId", "lead")
                .put("avatar", "Nova").put("role", "QA"))
            .put(new JSONObject().put("id", "lead").put("name", "Sam").put("avatar", "Sage"));
        WearSnapshotStore.save(app, new JSONObject().put("syncedAt", 1).put("connected", true)
            .put("callAgents", people).toString());
        controller = Robolectric.buildActivity(OfflineWatch.class).setup();
        watch = controller.get();
    }

    @After public void close() {
        if (controller != null) controller.pause().stop().destroy();
    }

    private View find(String label) {
        return WearDashboardRenderTest.find(watch.getWindow().getDecorView(), label);
    }

    private void tap(String label) {
        View view = find(label);
        assertNotNull(label, view);
        while (!view.isClickable()) view = (View) view.getParent();
        assertTrue(view.performClick());
    }

    private void say(String words) {
        TextToSpeech speaker = ShadowTextToSpeech.getLastTextToSpeechInstance();
        shadowOf(speaker).getOnInitListener().onInit(TextToSpeech.SUCCESS);
        shadowOf(Looper.getMainLooper()).idle();
        ShadowActivity.IntentForResult input = shadowOf(watch).getNextStartedActivityForResult();
        assertNotNull(input);
        assertEquals(RecognizerIntent.ACTION_RECOGNIZE_SPEECH, input.intent.getAction());
        Intent speech = new Intent().putStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS,
            new ArrayList<>(Collections.singletonList(words)));
        watch.onActivityResult(input.requestCode, Activity.RESULT_OK, speech);
    }

    private void result(JSONObject packet) {
        watch.sendBroadcast(new Intent(WearQuestionActivity.CHAT_RESULT).setPackage(watch.getPackageName())
            .putExtra("result", packet.toString()));
        shadowOf(Looper.getMainLooper()).idle();
    }

    @Test public void recordingStartsOnlyAfterGrantAndReturnToForeground() {
        Application app = watch.getApplication();
        shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO);
        tap("Record");
        tap("Start recording");
        ShadowActivity.PermissionsRequest permission = shadowOf(watch).getLastRequestedPermission();
        assertArrayEquals(new String[]{Manifest.permission.RECORD_AUDIO}, permission.requestedPermissions);
        controller.pause();
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO);
        watch.onRequestPermissionsResult(permission.requestCode, permission.requestedPermissions,
            new int[]{PackageManager.PERMISSION_GRANTED});
        assertNull(shadowOf(app).getNextStartedService());
        controller.resume();
        Intent start = shadowOf(app).getNextStartedService();
        assertNotNull(start);
        assertEquals(WearRecording.class.getName(), start.getComponent().getClassName());
        controller.pause().resume();
        assertNull(shadowOf(app).getNextStartedService());
    }

    @Test public void denyingRecordingPermissionDoesNotStartItLater() {
        Application app = watch.getApplication();
        shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO);
        tap("Record");
        tap("Start recording");
        ShadowActivity.PermissionsRequest permission = shadowOf(watch).getLastRequestedPermission();
        controller.pause();
        watch.onRequestPermissionsResult(permission.requestCode, permission.requestedPermissions,
            new int[]{PackageManager.PERMISSION_DENIED});
        controller.resume();
        assertNull(shadowOf(app).getNextStartedService());
        assertNotNull(find("Start recording"));
        assertTrue(watch.sent.isEmpty());
    }

    @Test public void recordingKeepsTheMicrophoneUntilStopped() {
        WearRecording service = Robolectric.buildService(WearRecording.class).create().get();
        service.onStartCommand(new Intent(), 0, 1);
        try {
            assertEquals("recording", WearRecording.phase(watch));
            tap("Call Jait");
            assertNull(find("End call"));
            tap("Agents");
            tap("Call agents");
            tap("Riley, not selected");
            tap("Call 1 agent");
            assertNull(find("End call"));
            assertTrue(watch.sent.isEmpty());
        } finally {
            service.onStartCommand(new Intent(WearRecording.STOP), 0, 2);
            WearRecording.discard(service);
        }
        tap("Call 1 agent");
        assertNotNull(find("End call"));
        tap("End call");
    }

    @Test public void groupSelectionSurvivesVoiceEditingAndPermissionDialog() throws Exception {
        shadowOf(watch.getApplication()).denyPermissions(Manifest.permission.RECORD_AUDIO);
        tap("Agents");
        tap("Call agents");
        tap("Riley, not selected");
        tap("Sam, not selected");
        tap("Change Riley’s voice");
        tap("Warm");
        tap("Back");
        tap("Call 2 agents");
        assertNull(find("End call"));
        ShadowActivity.PermissionsRequest permission = shadowOf(watch).getLastRequestedPermission();
        assertArrayEquals(new String[]{Manifest.permission.RECORD_AUDIO}, permission.requestedPermissions);
        controller.pause();
        shadowOf(watch.getApplication()).grantPermissions(Manifest.permission.RECORD_AUDIO);
        watch.onRequestPermissionsResult(permission.requestCode, permission.requestedPermissions,
            new int[]{PackageManager.PERMISSION_GRANTED});
        assertNull(find("End call"));
        controller.resume();
        assertNotNull(find("End call"));
        say("Everyone, thoughts?");
        JSONObject lead = watch.sent.get(0);
        assertTrue(lead.getBoolean("group"));
        assertEquals("", lead.getString("id"));
        assertEquals("call", lead.getString("op"));
        assertEquals("lead", lead.getString("agentId"));
        assertNotNull(find("Sam"));
        result(new JSONObject(lead.toString()).put("id", "new-call"));
        JSONObject read = watch.sent.get(1);
        assertEquals("read", read.getString("op"));
        assertEquals("new-call", read.getString("id"));
        JSONArray messages = new JSONArray().put(new JSONObject().put("role", "user").put("content", "Everyone, thoughts?")
            .put("clientMessageId", "user-" + lead.getString("request")))
            .put(new JSONObject().put("role", "assistant").put("content", "First answer").put("agentId", "lead"));
        result(new JSONObject(read.toString()).put("messages", messages));
        assertEquals(3, watch.sent.size());
        JSONObject next = watch.sent.get(2);
        assertEquals("new-call", next.getString("id"));
        assertTrue(next.getBoolean("nextSpeaker"));
        assertEquals("qa", next.getString("agentId"));
        tap("End call");
        result(next);
        assertEquals(3, watch.sent.size());
        assertNotNull(find("Call 2 agents"));
    }

    @Test public void leavingTheWatchScreenDropsPendingGroupReplies() throws Exception {
        tap("Agents");
        tap("Call agents");
        tap("Sam, not selected");
        tap("Riley, not selected");
        tap("Call 2 agents");
        say("Everyone, thoughts?");
        JSONObject lead = watch.sent.get(0);
        result(new JSONObject(lead.toString()).put("id", "active-call"));
        JSONObject read = watch.sent.get(1);
        controller.pause();
        controller.resume();
        assertNull(find("End call"));
        assertNotNull(find("Call 2 agents"));
        JSONArray messages = new JSONArray()
            .put(new JSONObject().put("role", "user").put("content", "Everyone, thoughts?")
                .put("clientMessageId", "user-" + lead.getString("request")))
            .put(new JSONObject().put("role", "assistant").put("content", "Too late").put("agentId", "lead"));
        result(new JSONObject(read.toString()).put("messages", messages));
        assertEquals(2, watch.sent.size());
        assertNull(find("End call"));
    }

    @Test public void directCallWithoutPriorChatKeepsAgentIdentity() throws Exception {
        tap("Agents");
        tap("Call agents");
        tap("Riley, not selected");
        tap("Call 1 agent");
        say("Hi");
        JSONObject direct = watch.sent.get(0);
        assertEquals("qa", direct.getString("agentId"));
        assertFalse(direct.getBoolean("group"));
        assertEquals("", direct.getString("id"));
        result(new JSONObject(direct.toString()).put("id", "private-qa"));
        tap("End call");
        assertNotNull(find("Change agent voice"));
        assertNotNull(find("Riley"));
    }

    @Test public void leavingPickerCannotLeakSelectionIntoJaitCall() throws Exception {
        tap("Agents");
        tap("Call agents");
        tap("Riley, not selected");
        watch.onBackPressed();
        tap("Call Jait");
        assertNotNull(find("Jait voice globe"));
        say("Hi Riley");
        JSONObject normal = watch.sent.get(0);
        assertEquals("send", normal.getString("op"));
        assertEquals("", normal.getString("id"));
        assertFalse(normal.has("agentId"));
        assertFalse(normal.has("group"));
        tap("End call");
        assertNull(find("Jait voice globe"));
    }
}
