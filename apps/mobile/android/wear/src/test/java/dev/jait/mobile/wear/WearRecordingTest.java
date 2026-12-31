package dev.jait.mobile.wear;

import static org.junit.Assert.*;

import android.content.Context;
import android.content.Intent;
import java.io.File;
import java.io.FileOutputStream;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28)
public class WearRecordingTest {
    @Test public void callOnlyReadsCompletedRepliesForCurrentQuestion() {
        java.util.List<WearSnapshotStore.Message> messages = java.util.Arrays.asList(
            new WearSnapshotStore.Message("user", "Hello", ""),
            new WearSnapshotStore.Message("assistant", "Checking", ""),
            new WearSnapshotStore.Message("assistant", "Ready", ""));
        assertEquals("", WearVoiceCall.replyFor(messages, "Hello", "user-1", true));
        assertEquals("", WearVoiceCall.replyFor(messages, "Different question", "user-1", false));
        assertEquals("Ready", WearVoiceCall.replyFor(messages, "Hello", "user-1", false));
        messages.set(0, new WearSnapshotStore.Message("user", "Hello", "", "user-1"));
        assertEquals("", WearVoiceCall.replyFor(messages, "Hello", "user-2", false));
        assertEquals("Ready", WearVoiceCall.replyFor(messages, "Hello", "user-1", false));
    }

    @Test public void hangingUpIgnoresLateSpeechAndReplies() {
        WearVoiceCall call = new WearVoiceCall(RuntimeEnvironment.getApplication(),
            new WearCallPlan(java.util.Collections.emptyList(), java.util.Collections.emptyList()),
            state -> fail(state.label), text -> fail(text), reason -> fail(reason), intent -> fail());
        call.close();
        call.heard(java.util.Collections.singletonList("Hello"));
        call.receive(java.util.Collections.emptyList(), false);
        assertFalse(call.waiting());
    }

    @Test public void startsAndStopsAndOnlyDeletesAfterMatchingAcceptance() throws Exception {
        WearRecording service = Robolectric.buildService(WearRecording.class).create().get();
        service.onStartCommand(new Intent(), 0, 1);
        assertEquals("recording", WearRecording.phase(service));
        File audio = new File(service.getNoBackupFilesDir(), "meeting.m4a");
        // The simulated microphone does not produce real audio.
        try (FileOutputStream stream = new FileOutputStream(audio)) { stream.write(123); }
        service.onStartCommand(new Intent(WearRecording.STOP), 0, 2);
        assertEquals("ready", WearRecording.phase(service));
        String id = service.getSharedPreferences("watch-recording", 0).getString("id", "");
        WearRecording.result(service, id, false);
        assertEquals("retry", WearRecording.phase(service));
        WearRecording.result(service, "old", true);
        assertTrue(audio.exists());
        WearRecording.result(service, id, true);
        assertFalse(audio.exists());
        assertEquals("submitted", WearRecording.phase(service));
    }

    @Test public void olderSnapshotsCannotOverwriteCurrentChats() {
        Context context = RuntimeEnvironment.getApplication();
        WearSnapshotStore.save(context, "{\"syncedAt\":20,\"threads\":[{\"id\":\"a\",\"unread\":true}]}");
        WearSnapshotStore.save(context, "{\"syncedAt\":10,\"threads\":[]}");
        assertTrue(WearSnapshotStore.read(context).chats.get(0).unread);
    }
}
