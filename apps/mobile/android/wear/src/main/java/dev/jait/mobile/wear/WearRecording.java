package dev.jait.mobile.wear;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.media.MediaRecorder;
import android.os.IBinder;
import com.google.android.gms.tasks.Tasks;
import com.google.android.gms.wearable.ChannelClient;
import com.google.android.gms.wearable.Node;
import com.google.android.gms.wearable.Wearable;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.time.Instant;
import java.util.UUID;
import java.util.concurrent.TimeUnit;
import org.json.JSONObject;

/** A foreground microphone on the watch. Keep a private local copy until the phone confirms submission. */
public final class WearRecording extends Service {
    static final String CHANGED = "dev.jait.mobile.wear.RECORDING";
    static final String STOP = "stop";
    private static final String CHANNEL = "watch-recording";
    private static boolean recording;
    private static volatile String uploading = "";
    private MediaRecorder recorder;

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(CHANNEL, MODE_PRIVATE);
    }

    private static File audio(Context context) { return new File(context.getNoBackupFilesDir(), "meeting.m4a"); }

    static String phase(Context context) {
        if (recording) return "recording";
        if (!uploading.isEmpty()) return "uploading";
        return prefs(context).getString("phase", "idle");
    }

    static long started(Context context) { return prefs(context).getLong("started", 0); }

    static void state(Context context, String phase) {
        prefs(context).edit().putString("phase", phase).apply();
        context.sendBroadcast(new Intent(CHANGED).setPackage(context.getPackageName()));
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent == null || STOP.equals(intent.getAction())) {
            finish(true);
            return START_NOT_STICKY;
        }
        if (recording) return START_NOT_STICKY;
        if (audio(this).exists() && !prefs(this).getString("id", "").isEmpty()) {
            state(this, "ready");
            stopSelf();
            return START_NOT_STICKY;
        }
        try {
            getSystemService(NotificationManager.class).createNotificationChannel(
                new NotificationChannel(CHANNEL, "Meeting recording", NotificationManager.IMPORTANCE_LOW));
            PendingIntent stop = PendingIntent.getService(this, 0, new Intent(this, WearRecording.class).setAction(STOP), PendingIntent.FLAG_IMMUTABLE);
            startForeground(4201, new Notification.Builder(this, CHANNEL).setSmallIcon(R.drawable.ic_mic)
                .setContentTitle("Jait is recording").setUsesChronometer(true).setOngoing(true)
                .addAction(new Notification.Action.Builder(null, "Stop", stop).build()).build());
            try {
                startCapture(true);
            } catch (SecurityException denied) {
                throw denied;
            } catch (java.io.IOException | RuntimeException unsupported) {
                // Some Wear encoders only accept the platform-selected sample rate.
                if (recorder != null) recorder.release();
                recorder = null;
                startCapture(false);
            }
            recording = true;
            prefs(this).edit().putString("id", UUID.randomUUID().toString()).putLong("started", System.currentTimeMillis()).apply();
            state(this, "ready");
        } catch (Exception failure) { finish(false); }
        return START_NOT_STICKY;
    }

    private void startCapture(boolean explicitRate) throws java.io.IOException {
        recorder = new MediaRecorder();
        recorder.setAudioSource(MediaRecorder.AudioSource.MIC);
        recorder.setOutputFormat(MediaRecorder.OutputFormat.MPEG_4);
        recorder.setAudioEncoder(MediaRecorder.AudioEncoder.AAC);
        if (explicitRate) {
            recorder.setAudioSamplingRate(24000);
            recorder.setAudioEncodingBitRate(64000);
        }
        recorder.setAudioChannels(1);
        recorder.setMaxDuration(7200000);
        recorder.setMaxFileSize(95L * 1024 * 1024);
        recorder.setOutputFile(audio(this));
        recorder.setOnErrorListener((r, what, extra) -> { if (r == recorder) finish(false); });
        recorder.setOnInfoListener((r, what, extra) -> {
            if (r != recorder) return;
            if (what == MediaRecorder.MEDIA_RECORDER_INFO_MAX_DURATION_REACHED ||
                what == MediaRecorder.MEDIA_RECORDER_INFO_MAX_FILESIZE_REACHED) finish(true);
        });
        recorder.prepare();
        recorder.start();
    }

    private void finish(boolean save) {
        if (recorder != null) {
            try { recorder.stop(); } catch (RuntimeException error) { save = false; }
            recorder.release();
            recorder = null;
        }
        if (recording || !save) {
            recording = false;
            if (save && audio(this).length() > 0) state(this, "ready");
            else { audio(this).delete(); state(this, "failed"); }
        }
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    @Override public void onDestroy() {
        if (recorder != null) finish(true);
        super.onDestroy();
    }

    static void discard(Context context) {
        if (recording || !uploading.isEmpty()) return;
        audio(context).delete();
        prefs(context).edit().clear().apply();
        state(context, "idle");
    }

    static synchronized void result(Context context, String id, boolean accepted) {
        if (id.isEmpty() || !id.equals(prefs(context).getString("id", ""))) return;
        uploading = "";
        if (accepted) {
            audio(context).delete();
            prefs(context).edit().clear().apply();
        }
        state(context, accepted ? "submitted" : "retry");
    }

    static synchronized void upload(Context context) {
        if (recording || !uploading.isEmpty()) return;
        String id = prefs(context).getString("id", "");
        if (id.isEmpty() || audio(context).length() == 0) {
            discard(context);
            state(context, "failed");
            return;
        }
        uploading = id;
        state(context, "ready");
        new Thread(() -> {
            ChannelClient client = Wearable.getChannelClient(context);
            ChannelClient.Channel channel = null;
            try {
                Node phone = WearNodes.reachable(context).get(0);
                channel = Tasks.await(client.openChannel(phone.getId(), "/jait/meeting"), 15, TimeUnit.SECONDS);
                try (DataOutputStream out = new DataOutputStream(Tasks.await(client.getOutputStream(channel), 10, TimeUnit.SECONDS));
                     FileInputStream in = new FileInputStream(audio(context))) {
                    out.writeUTF(new JSONObject().put("id", id).put("startedAt", Instant.ofEpochMilli(started(context)).toString())
                        .put("totalBytes", audio(context).length()).toString());
                    byte[] buffer = new byte[32768];
                    int count;
                    while ((count = in.read(buffer)) != -1) out.write(buffer, 0, count);
                }
                new android.os.Handler(context.getMainLooper()).postDelayed(() -> {
                    if (id.equals(uploading)) result(context, id, false);
                }, 60000);
            } catch (Exception failure) {
                if (channel != null) client.close(channel);
                result(context, id, false);
            }
        }, "jait-meeting-upload").start();
    }
}
