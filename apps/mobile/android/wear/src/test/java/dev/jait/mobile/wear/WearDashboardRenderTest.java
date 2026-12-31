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
        @Override public void onCall() { }
        @Override public void onCallAgents() { }
        @Override public void onVoice(WearCallAgent person) { }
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
        JSONObject deploy = recentEntry("deploy", "agent", "Deploy McDuck", "Sage", "idle", false, 960, null);
        JSONObject watch = recentEntry("watch", "chat", "Redesign Jait Watch and Fix Chat Sync", "", "idle", false, 3, null)
            .put("providerId", "codex");
        JSONObject unread = recentEntry("auth", "chat", "Evaluate Pocket ID alongside authentik", "", "error", false, 0, null)
            .put("providerId", "codex").put("unread", true);
        JSONObject running = recentEntry("build", "chat", "Verify Whether Agents Run Self-Checks", "", "running", true, 5, null)
            .put("providerId", "codex");
        JSONObject loop = recentEntry("fork", "chat", "Fork · Investigate Slow Terminal Commands", "", "running", true, 60, null)
            .put("providerId", "codex").put("loopRunning", true);
        JSONArray recent = new JSONArray()
            .put(deploy).put(watch).put(unread).put(running).put(loop)
            .put(recentEntry("james-chat", "agent", "James", "Bolt", "blocked", false, 62, null))
            .put(recentEntry(
                "room-1", "room", "Release crew", "", "idle", false, 180,
                new JSONArray().put("Nova").put("Pixel").put("Echo")
            ))
            .put(recentEntry("plain-1", "chat", "Personal project chat", "", "idle", false, 1560, null));
        JSONObject raw = new JSONObject();
        raw.put("connected", true);
        raw.put("syncedAt", System.currentTimeMillis());
        raw.put("threads", new JSONArray().put(running).put(watch).put(unread).put(loop).put(deploy));
        raw.put("recent", recent);
        raw.put("agents", new JSONArray()
            .put(recentEntry("qa", "agent", "Riley", "Nova", "running", true, 1, null).put("providerId", "codex"))
            .put(recentEntry("design", "agent", "Maya", "Muse", "waiting", false, 4, null).put("providerId", "claude"))
            .put(deploy));
        JSONObject project = new JSONObject().put("id", "proj-jait").put("title", "Jait")
            .put("sessions", new JSONArray().put(watch).put(running).put(loop));
        raw.put("projects", new JSONArray()
            .put(new JSONObject().put("id", "auth").put("title", "authentik jait")
                .put("sessions", new JSONArray().put(unread)))
            .put(project));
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

    static View find(View view, String label) {
        if (label.contentEquals(String.valueOf(view.getContentDescription()))
                || view instanceof TextView && label.contentEquals(((TextView) view).getText())) return view;
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) {
                View found = find(group.getChildAt(i), label);
                if (found != null) return found;
            }
        }
        return null;
    }

    private static View rowFor(View home, String title) {
        return (View) find(home, title).getParent();
    }

    @Test
    public void searchFiltersAndProjectExpansionSurviveSync() throws Exception {
        WearDashboardView dashboard = new WearDashboardView(RuntimeEnvironment.getApplication());
        WearSnapshotStore.Snapshot snapshot = sampleSnapshot();
        android.widget.ScrollView home = (android.widget.ScrollView) dashboard.buildHome(snapshot, new ArrayList<>(), NOOP);
        String running = snapshot.chats.get(0).title;
        String unread = snapshot.chats.get(2).title;
        find(home, "Unread").performClick();
        assertTrue(find(home, unread) != null && find(home, running) == null);
        find(home, "Running").performClick();
        assertTrue(find(home, unread) == null && find(home, running) != null && find(home, snapshot.chats.get(3).title) != null);
        find(home, "Needs attention").performClick();
        assertTrue(find(home, unread) != null && find(home, "James") != null && find(home, running) == null);
        find(home, "All chats").performClick();
        android.widget.EditText search = (android.widget.EditText) find(home, "Search chats and projects");
        search.setText("SELF-checks");
        dashboard.refreshHome(home, sampleSnapshot(), new ArrayList<>());
        assertTrue(find(home, running) != null && find(home, unread) == null);
        search.setText("");
        rowFor(home, "Jait").performClick();
        dashboard.refreshHome(home, sampleSnapshot(), new ArrayList<>());
        assertTrue(rowFor(home, "Jait").isSelected());
        assertTrue(find(home, "2 running") != null);
        rowFor(home, "Jait").performClick();
        assertTrue(!rowFor(home, "Jait").isSelected());
    }

    @Test public void agentCallsAndVoiceChoicesFitRoundScreens() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        DisplayMetrics metrics = context.getResources().getDisplayMetrics();
        metrics.density = metrics.scaledDensity = 2f;
        metrics.densityDpi = 320;
        WearTheme.setMode(context, WearTheme.MODE_DARK);
        WearSnapshotStore.Snapshot snapshot = sampleSnapshot();
        WearCallAgent lead = new WearCallAgent("lead", "Riley", "Nova", "Team lead", "", false);
        WearCallAgent designer = new WearCallAgent("design", "Maya", "Muse", "Designer", "lead", false);
        snapshot.callAgents.add(lead);
        snapshot.callAgents.add(designer);
        snapshot.callAgents.add(new WearCallAgent("eng", "Sam", "Sage", "Engineer", "lead", false));
        snapshot.callAgents.add(new WearCallAgent("away", "Paused agent", "Bolt", "", "lead", true));
        WearDashboardView dashboard = new WearDashboardView(context);
        View agents = dashboard.buildHome(snapshot, new ArrayList<>(), NOOP);
        find(agents, "Agents").performClick();
        assertTrue(find(agents, "Call agents") != null);

        WearCallAgent[] edited = {null};
        WearCallPlan[] started = {null};
        java.util.Set<String> chosen = new java.util.LinkedHashSet<>();
        View picker = dashboard.buildCallPicker(snapshot, chosen, () -> {}, plan -> started[0] = plan,
            person -> edited[0] = person);
        assertTrue(find(picker, "Paused agent") == null);
        assertTrue(!((View) find(picker, "Select agents").getParent()).isEnabled());
        find(picker, "Maya, not selected").performClick();
        ((View) find(picker, "Call 1 agent").getParent()).performClick();
        assertTrue(started[0].members.size() == 1 && started[0].members.get(0) == designer);
        find(picker, "Riley, not selected").performClick();
        find(picker, "Riley, selected").performClick();
        assertTrue(chosen.size() == 1);
        find(picker, "Riley, not selected").performClick();
        ((View) find(picker, "Call 2 agents").getParent()).performClick();
        assertTrue(started[0].members.size() == 2 && started[0].members.get(0) == lead);
        find(picker, "Change Maya’s voice").performClick();
        assertTrue(edited[0] == designer && chosen.size() == 2);

        WearAgentVoices.Preset[] previewed = {null};
        View voices = dashboard.buildVoiceChoices(edited[0], () -> {}, preset -> previewed[0] = preset);
        ((View) find(voices, "Bright").getParent()).performClick();
        assertTrue(previewed[0] == WearAgentVoices.Preset.BRIGHT);
        assertTrue(new WearAgentVoices(context).forAgent("design") == previewed[0]);
        assertTrue(((View) find(voices, "Bright").getParent()).isSelected());

        WearCallPlan jait = new WearCallPlan(new ArrayList<>(), new ArrayList<>());
        View globe = dashboard.buildCall(jait, null, WearVoiceCall.Phase.LISTENING, () -> {});
        View group = dashboard.buildCall(started[0], null, WearVoiceCall.Phase.LISTENING, () -> {});
        View speaking = dashboard.buildCall(started[0], designer, WearVoiceCall.Phase.SPEAKING, () -> {});
        assertTrue(find(globe, "Jait voice globe") instanceof WearVoiceGlobe);
        assertTrue(find(group, "2 agents") != null && find(group, "Jait voice globe") == null);
        assertTrue(find(speaking, "Maya") != null && find(speaking, "End call") != null);
        View[] screens = {globe, agents, picker, voices, group, speaking};
        String preview = System.getenv("JAIT_RENDER_CALLS");
        for (int size : new int[]{450, 384}) {
            int side = View.MeasureSpec.makeMeasureSpec(size, View.MeasureSpec.EXACTLY);
            Bitmap sheet = Bitmap.createBitmap(3 * size + 80, 2 * size + 60, Bitmap.Config.ARGB_8888);
            Canvas output = new Canvas(sheet);
            output.drawColor(android.graphics.Color.rgb(32, 35, 40));
            for (int i = 0; i < screens.length; i++) {
                View screen = screens[i];
                screen.measure(side, side);
                screen.layout(0, 0, size, size);
                if (screen == globe || screen == group || screen == speaking) {
                    assertTrue("Call controls must fit without scrolling at " + size, !screen.canScrollVertically(1));
                    View button = (View) find(screen, "End call").getParent();
                    float radius = size / 2f;
                    float x = button.getRight() - radius;
                    float y = button.getBottom() - radius;
                    assertTrue("Keep hangup inside the round display", x * x + y * y <= radius * radius);
                }
                output.save();
                output.translate(20 + (i % 3) * (size + 20), 20 + i / 3 * (size + 20));
                Path mask = new Path();
                mask.addCircle(size / 2f, size / 2f, size / 2f, Path.Direction.CW);
                output.clipPath(mask);
                screen.draw(output);
                output.restore();
            }
            if (preview != null) writePng(sheet, size == 450 ? preview : preview.replace(".png", "-small.png"));
        }
    }

    @Test
    public void homeRendersChatStatesAndAgentIcons() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        DisplayMetrics metrics = context.getResources().getDisplayMetrics();
        metrics.density = 2f;
        metrics.scaledDensity = 2f;
        metrics.densityDpi = 320;

        WearTheme.setMode(context, WearTheme.MODE_DARK);
        WearSnapshotStore.Snapshot snapshot = sampleSnapshot();
        WearDashboardView dashboard = new WearDashboardView(context);
        View initial = dashboard.buildHome(snapshot, new ArrayList<>(), NOOP);
        rowFor(initial, snapshot.chats.get(1).title).performClick();
        View home = dashboard.buildHome(
            snapshot, new ArrayList<WearRequestStore.Entry>(), NOOP
        );

        List<String> texts = new ArrayList<>();
        collectText(home, texts);
        assertTrue(find(home, "Record") != null && find(home, "Call Jait") != null);
        assertTrue(texts.contains("Recent"));
        assertTrue(texts.contains("Deploy McDuck"));
        assertTrue(rowFor(home, snapshot.chats.get(1).title).isSelected());
        assertTrue(((TextView) find(home, snapshot.chats.get(2).title)).getTypeface().isBold());
        assertTrue(texts.contains("James"));
        assertTrue(texts.contains("Release crew"));
        assertTrue(texts.contains("Personal project chat"));
        assertTrue(texts.contains("Projects"));
        assertTrue(texts.contains("Jait"));
        assertTrue(texts.contains("Personal chats"));
        assertTrue(texts.contains("Daily briefing"));
        assertTrue(texts.contains("Agent inbox"));
        assertTrue(texts.contains("All chats"));
        assertTrue(texts.contains("Settings"));

        assertTrue(WearDashboardView.matches(snapshot.chats.get(0), "running"));
        assertTrue(WearDashboardView.matches(snapshot.chats.get(2), "unread"));
        assertTrue(!WearDashboardView.matches(snapshot.chats.get(1), "unread"));
        int width = 450;
        int height = 450;
        FrameLayout frame = new FrameLayout(context);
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
            int small = View.MeasureSpec.makeMeasureSpec(384, View.MeasureSpec.EXACTLY);
            frame.measure(small, small);
            frame.layout(0, 0, 384, 384);
            home.scrollTo(0, 120);
            Bitmap compact = Bitmap.createBitmap(384, 384, Bitmap.Config.ARGB_8888);
            Canvas compactCanvas = new Canvas(compact);
            circle.reset();
            circle.addCircle(192, 192, 192, Path.Direction.CW);
            compactCanvas.clipPath(circle);
            frame.draw(compactCanvas);
            writePng(compact, roundPath + ".small.png");
            home.scrollTo(0, 0);
        }

        WearSnapshotStore.Chat chat = snapshot.chats.get(1);
        chat.messages.add(new WearSnapshotStore.Message("user", "What did we decide?", ""));
        chat.messages.add(new WearSnapshotStore.Message("assistant", "We’ll test on Friday and ship on Monday.", ""));
        View chatView = dashboard.buildChat(chat, 0, NOOP, "");
        View recording = dashboard.buildRecording(NOOP, () -> {}, () -> {});
        View talk = dashboard.buildTalk("New chat", "Read my notes", "", false, () -> {}, () -> {}, value -> {});
        texts.clear();
        collectText(recording, texts);
        collectText(talk, texts);
        collectText(chatView, texts);
        assertTrue(texts.contains("Start recording"));
        assertTrue(texts.contains("Send"));
        assertTrue(texts.contains("Reply"));
        assertTrue(texts.contains("What did we decide?"));
        assertTrue(texts.contains("We’ll test on Friday and ship on Monday."));
        View agents = dashboard.buildHome(snapshot, new ArrayList<>(), NOOP);
        find(agents, "Agents").performClick();
        assertTrue(find(agents, "Riley") != null && find(agents, "Working") != null);
        assertTrue(find(agents, "Agents").isSelected());
        assertTrue(find(agents, "Waiting for you") != null);
        assertTrue(find(chatView, "Voice call") != null);
        boolean[] ended = {false};
        WearCallAgent riley = new WearCallAgent("qa", "Riley", "Nova", "QA", "", false);
        WearCallPlan plan = new WearCallPlan(java.util.Collections.singletonList(riley), new ArrayList<>());
        View call = dashboard.buildCall(plan, riley, WearVoiceCall.Phase.LISTENING, () -> ended[0] = true);
        ((View) find(call, "End call").getParent()).performClick();
        assertTrue(ended[0]);
        String preview = System.getenv("JAIT_RENDER_PREVIEW");
        if (preview != null) {
            View[] screens = {home, agents, chatView, talk, recording, call};
            Bitmap sheet = Bitmap.createBitmap(3 * width + 80, 2 * height + 60, Bitmap.Config.ARGB_8888);
            Canvas output = new Canvas(sheet);
            output.drawColor(android.graphics.Color.rgb(32, 35, 40));
            for (int i = 0; i < screens.length; i++) {
                View screen = screens[i];
                screen.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                    View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY));
                screen.layout(0, 0, width, height);
                output.save();
                output.translate(20 + (i % 3) * (width + 20), 20 + i / 3 * (height + 20));
                Path circle = new Path();
                circle.addCircle(width / 2f, height / 2f, width / 2f, Path.Direction.CW);
                output.clipPath(circle);
                screen.draw(output);
                output.restore();
            }
            writePng(sheet, preview);
        }

        rowFor(home, "Jait").performClick();
        // Tall strip at the same watch width shows the full scrollable content;
        // the on-watch viewport above is only the first screenful of it.
        String tallPath = System.getProperty("jait.render.tall", System.getenv("JAIT_RENDER_TALL"));
        if (tallPath != null) {
            int tallHeight = 1560;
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
