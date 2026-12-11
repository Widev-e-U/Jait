package dev.jait.mobile.wear;

import static org.junit.Assert.assertTrue;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Path;
import java.io.File;
import java.io.FileOutputStream;
import android.util.DisplayMetrics;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.TextView;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.TimeZone;
import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.GraphicsMode;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
public class WearDashboardRenderTest {
    private static final WearDashboardView.Listener NOOP = new WearDashboardView.Listener() {
        @Override public void onHome() { }
        @Override public void onChats() { }
        @Override public void onRequests() { }
        @Override public void onRefresh() { }
        @Override public void onOpenChat(WearSnapshotStore.Chat chat) { }
        @Override public void onOpenRequest(WearRequestStore.Entry entry) { }
        @Override public void onPage(int nextPage) { }
        @Override public void onSettings() { }
        @Override public void onRecord() { }
        @Override public void onLiveTalk() { }
        @Override public void onOpenProject(WearSnapshotStore.ProjectGroup project) { }
        @Override public void onThemeMode(String mode) { }
    };

    private static String isoMinutesAgo(long minutes) {
        SimpleDateFormat format = new SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'", Locale.US);
        format.setTimeZone(TimeZone.getTimeZone("UTC"));
        return format.format(new Date(System.currentTimeMillis() - minutes * 60000L));
    }

    private static JSONObject recentEntry(
        String id,
        String kind,
        String title,
        String avatar,
        String status,
        boolean running,
        long minutesAgo,
        JSONArray memberAvatars
    ) throws Exception {
        JSONObject entry = new JSONObject();
        entry.put("id", id);
        entry.put("kind", kind);
        entry.put("title", title);
        entry.put("avatar", avatar);
        entry.put("status", status);
        entry.put("running", running);
        entry.put("updatedAt", isoMinutesAgo(minutesAgo));
        if (memberAvatars != null) entry.put("memberAvatars", memberAvatars);
        entry.put("messages", new JSONArray());
        return entry;
    }

    private static WearSnapshotStore.Snapshot sampleSnapshot() throws Exception {
        JSONArray recent = new JSONArray()
            .put(recentEntry("sir-chat", "agent", "Sir Push-a-Lot", "Atlas", "running", true, 5, null))
            .put(recentEntry("james-chat", "agent", "James", "Bolt", "blocked", false, 62, null))
            .put(recentEntry(
                "room-1", "room", "Release crew", "", "idle", false, 180,
                new JSONArray().put("Nova").put("Pixel").put("Echo")
            ))
            .put(recentEntry("plain-1", "chat", "Personal project chat", "", "idle", false, 1560, null));
        JSONObject raw = new JSONObject();
        raw.put("connected", true);
        raw.put("syncedAt", System.currentTimeMillis());
        raw.put("threads", new JSONArray());
        raw.put("recent", recent);
        JSONObject project = new JSONObject();
        project.put("id", "proj-jait");
        project.put("title", "Jait mobile");
        project.put("sessions", new JSONArray()
            .put(recentEntry("proj-chat-1", "agent", "Mobile release", "Atlas", "running", true, 12, null)));
        raw.put("projects", new JSONArray().put(project));
        raw.put("personal", new JSONArray()
            .put(recentEntry("personal-1", "chat", "Daily briefing", "", "idle", false, 45, null)));
        return WearSnapshotStore.parse(raw);
    }

    private static void writePng(Bitmap bitmap, String path) throws Exception {
        File file = new File(path);
        if (file.getParentFile() != null) file.getParentFile().mkdirs();
        try (FileOutputStream out = new FileOutputStream(file)) {
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, out);
        }
    }

    private static void collectText(View view, List<String> texts) {
        if (view instanceof TextView) texts.add(((TextView) view).getText().toString());
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int index = 0; index < group.getChildCount(); index++) {
                collectText(group.getChildAt(index), texts);
            }
        }
    }

    @Test
    public void homeRendersDec8LayoutWithRecentRowsAndAgentIcons() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        DisplayMetrics metrics = context.getResources().getDisplayMetrics();
        metrics.density = 2f;
        metrics.scaledDensity = 2f;
        metrics.densityDpi = 320;

        WearSnapshotStore.Snapshot snapshot = sampleSnapshot();
        View home = new WearDashboardView(context).buildHome(
            snapshot, new ArrayList<WearRequestStore.Entry>(), NOOP
        );

        List<String> texts = new ArrayList<>();
        collectText(home, texts);
        // Dec 8 home order: tools, Recent, Projects, Personal chats, Settings.
        assertTrue(texts.contains("Record"));
        assertTrue(texts.contains("Live talk"));
        assertTrue(texts.contains("Recent"));
        assertTrue(texts.contains("Sir Push-a-Lot"));
        assertTrue(texts.contains("Working"));
        assertTrue(texts.contains("James"));
        assertTrue(texts.contains("Blocked"));
        assertTrue(texts.contains("Release crew"));
        assertTrue(texts.contains("Personal project chat"));
        assertTrue(texts.contains("Projects"));
        assertTrue(texts.contains("Jait mobile"));
        assertTrue(texts.contains("Personal chats"));
        assertTrue(texts.contains("Daily briefing"));
        assertTrue(texts.contains("Agent inbox"));
        assertTrue(texts.contains("All chats"));
        assertTrue(texts.contains("Settings"));

        // True watch geometry: 450px round face at density 2 (~225dp), not a phone
        // canvas. Robolectric does not apply BoxInsetLayout round insets, so the
        // harness pads by the inscribed-square inset Wear OS applies for BOX_ALL:
        // (450 - 450/sqrt(2)) / 2 = 66px on every side.
        int width = 450;
        int height = 450;
        int inset = (int) Math.round(width * (1 - 1 / Math.sqrt(2)) / 2);
        FrameLayout frame = new FrameLayout(context);
        frame.setPadding(inset, inset, inset, inset);
        frame.addView(home, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT
        ));
        home.measure(
            View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY)
        );
        home.layout(0, 0, width, height);
        frame.measure(
            View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY)
        );
        frame.layout(0, 0, width, height);
        Bitmap bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(bitmap);
        canvas.drawColor(android.graphics.Color.rgb(6, 7, 9));
        frame.draw(canvas);

        // Drawing above exercises WearAgentIconView paths (creature, team, fallback);
        // a throw here fails the test even though nothing is persisted.
        assertTrue(bitmap.getWidth() == width);

        String roundPath = System.getProperty("jait.render.round", System.getenv("JAIT_RENDER_ROUND"));
        if (roundPath != null) {
            Bitmap round = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
            Canvas roundCanvas = new Canvas(round);
            Path circle = new Path();
            circle.addCircle(width / 2f, height / 2f, width / 2f, Path.Direction.CW);
            roundCanvas.clipPath(circle);
            roundCanvas.drawBitmap(bitmap, 0, 0, null);
            writePng(round, roundPath);
        }

        // Tall strip at the same watch width shows the full scrollable content;
        // the on-watch viewport above is only the first screenful of it.
        String tallPath = System.getProperty("jait.render.tall", System.getenv("JAIT_RENDER_TALL"));
        if (tallPath != null) {
            int tallHeight = 1600;
            frame.measure(
                View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(tallHeight, View.MeasureSpec.EXACTLY)
            );
            frame.layout(0, 0, width, tallHeight);
            Bitmap tall = Bitmap.createBitmap(width, tallHeight, Bitmap.Config.ARGB_8888);
            Canvas tallCanvas = new Canvas(tall);
            tallCanvas.drawColor(android.graphics.Color.rgb(6, 7, 9));
            frame.draw(tallCanvas);
            writePng(tall, tallPath);
        }
    }
}
