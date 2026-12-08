package dev.jait.mobile;

import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.app.job.JobWorkItem;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import org.json.JSONObject;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;

/** Sends exact notification receipts even when the WebView is suspended. */
public final class NotificationReceiptJob extends JobService {
    private static final int JOB_ID = 0x4a414954;
    private volatile JobParameters active;

    static void enqueue(Context context, String id, String sessionId, String scope) {
        if (id == null || id.isEmpty() || scope == null || scope.isEmpty()) return;
        Intent receipt = new Intent().putExtra("id", id).putExtra("sessionId", sessionId).putExtra("scope", scope);
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            Context app = context.getApplicationContext();
            new Thread(() -> send(app, receipt), "jait-notification-receipt").start();
            return;
        }
        JobInfo job = new JobInfo.Builder(JOB_ID, new ComponentName(context, NotificationReceiptJob.class))
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
            .build();
        context.getSystemService(JobScheduler.class).enqueue(job, new JobWorkItem(receipt));
    }

    @Override public boolean onStartJob(JobParameters params) {
        active = params;
        new Thread(() -> deliver(params), "jait-notification-receipts").start();
        return true;
    }

    @Override public boolean onStopJob(JobParameters params) {
        active = null;
        return true;
    }

    private void deliver(JobParameters params) {
        while (active == params) {
            JobWorkItem work = params.dequeueWork();
            if (work == null) {
                // Android completes the job automatically once the queue is empty.
                return;
            }
            boolean delivered = send(this, work.getIntent());
            if (delivered) {
                try { params.completeWork(work); }
                catch (IllegalArgumentException stopped) { return; }
            } else {
                new Handler(Looper.getMainLooper()).post(() -> {
                    if (active == params) {
                        active = null;
                        jobFinished(params, true);
                    }
                });
                return;
            }
        }
    }

    private static boolean send(Context context, Intent receipt) {
        SharedPreferences prefs = context.getSharedPreferences("jait-push", MODE_PRIVATE);
        String gateway = prefs.getString("gatewayUrl", "");
        String token = prefs.getString("authToken", "");
        if (gateway.isEmpty() || token.isEmpty() || !gateway.equals(receipt.getStringExtra("scope"))) return true;
        HttpURLConnection connection = null;
        try {
            connection = (HttpURLConnection) new URL(gateway.replaceAll("/+$", "") + "/api/mobile/notifications/read").openConnection();
            connection.setInstanceFollowRedirects(false);
            connection.setConnectTimeout(5000);
            connection.setReadTimeout(5000);
            connection.setRequestMethod("POST");
            connection.setRequestProperty("Authorization", "Bearer " + token);
            connection.setRequestProperty("Content-Type", "application/json");
            connection.setDoOutput(true);
            JSONObject payload = new JSONObject().put("id", receipt.getStringExtra("id"));
            String sessionId = receipt.getStringExtra("sessionId");
            if (sessionId != null && !sessionId.isEmpty()) payload.put("sessionId", sessionId);
            try (java.io.OutputStream output = connection.getOutputStream()) {
                output.write(payload.toString().getBytes(StandardCharsets.UTF_8));
            }
            int status = connection.getResponseCode();
            return status < 500 && status != 408 && status != 429;
        } catch (Exception unavailable) {
            return false;
        } finally {
            if (connection != null) connection.disconnect();
        }
    }
}
