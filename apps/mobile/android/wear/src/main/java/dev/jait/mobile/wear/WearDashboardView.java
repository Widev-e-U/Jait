package dev.jait.mobile.wear;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.text.ParseException;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.TimeZone;

/** Native watch pages. Scroll the full face, with extra space at the curved ends. */
public final class WearDashboardView {
    private static final int MAX_CHATS_PER_PAGE = 4;
    /** Chat-panel parity: Recent never shows more than ten rows. */
    private static final int MAX_RECENT_ROWS = 10;
    /** Home Personal chats section cap (the phone caps its payload the same way). */
    private static final int MAX_PERSONAL_ROWS = 6;
    private static final int MAX_MESSAGES_PER_PAGE = 3;
    private static final int MAX_REQUESTS_PER_PAGE = 2;
    private static final String[] FILTERS = {"all", "unread", "running", "waiting"};

    private final Context context;
    private Listener listener;

    /** Callbacks fired by the screens; implemented by {@link WearQuestionActivity}. */
    public interface Listener {
        void onHome();

        void onChats();

        void onRequests();

        void onRefresh();

        void onOpenChat(WearSnapshotStore.Chat chat);

        void onOpenRequest(WearRequestStore.Entry entry);

        void onPage(int nextPage);

        void onSettings();

        void onRecord();

        void onLiveTalk();

        void onCall();

        void onCallAgents();

        void onVoice(WearCallAgent agent);

        void onThemeMode(String mode);
    }

    public WearDashboardView(Context context) {
        this.context = context;
        this.listener = null;
    }

    // ------------------------------------------------------------------ home dashboard

    // The toolbar stays attached while snapshots arrive so the keyboard and query survive sync.
    private String query = "";
    private String expandedProject = "";
    private String selectedId = "";
    private String homeFilter = "all";
    private String chatsFilter = "all";

    public View buildHome(WearSnapshotStore.Snapshot snapshot, List<WearRequestStore.Entry> entries, Listener listener) {
        this.listener = listener;
        LinearLayout body = root();
        body.setPadding(dp(9), dp(6), dp(9), dp(48));
        body.setFocusableInTouchMode(true);
        body.addView(toolRow(), layoutWrap(0, 0, 0, 1));
        LinearLayout toolbar = row();
        toolbar.setTag("toolbar");
        body.addView(toolbar, layoutMatch(0, 0, 0, 2));
        ScrollView scroll = (ScrollView) wrap(body);
        EditText search = new EditText(context);
        search.setHint("Search");
        search.setContentDescription("Search chats and projects");
        search.setSingleLine();
        search.setTextSize(10);
        search.setTextColor(WearTheme.foreground(context));
        search.setHintTextColor(WearTheme.mutedForeground(context));
        search.setBackground(fill(6, WearTheme.searchField(context)));
        search.setPadding(dp(5), 0, dp(3), 0);
        search.setMinHeight(dp(28));
        search.setText(query);
        android.graphics.drawable.Drawable glass = context.getDrawable(R.drawable.ic_search);
        glass.setTint(WearTheme.mutedForeground(context));
        glass.setBounds(0, 0, dp(13), dp(13));
        search.setCompoundDrawables(glass, null, null, null);
        search.setCompoundDrawablePadding(dp(3));
        search.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH);
        toolbar.addView(search, stretch());
        LinearLayout filters = filterBar(homeFilter, filter -> {
            homeFilter = filter;
            renderRows(body);
        });
        filters.setPaddingRelative(dp(4), 0, 0, 0);
        toolbar.addView(filters);
        search.setOnFocusChangeListener((v, focused) -> filters.setVisibility(focused ? View.GONE : View.VISIBLE));
        search.setOnEditorActionListener((v, action, event) -> {
            body.requestFocus();
            return false;
        });
        search.addTextChangedListener(new android.text.TextWatcher() {
            @Override public void beforeTextChanged(CharSequence value, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence value, int start, int before, int count) {}
            @Override public void afterTextChanged(android.text.Editable value) {
                query = value.toString();
                renderRows(body);
            }
        });
        refreshHome(scroll, snapshot, entries);
        return scroll;
    }

    private boolean showingAgents;
    private WearSnapshotStore.Snapshot homeSnapshot;
    private List<WearRequestStore.Entry> inbox;

    void refreshHome(ScrollView scroll, WearSnapshotStore.Snapshot snapshot, List<WearRequestStore.Entry> entries) {
        homeSnapshot = snapshot;
        inbox = entries;
        renderRows((LinearLayout) scroll.getChildAt(0));
    }

    private void renderRows(LinearLayout body) {
        body.removeViews(2, body.getChildCount() - 2);
        WearSnapshotStore.Snapshot snapshot = homeSnapshot;
        if (!snapshot.connected) {
            body.addView(centeredNote(snapshot.error.isEmpty() ? "Open Jait on your phone" : snapshot.error, 10));
        }

        String term = query.trim().toLowerCase(Locale.ROOT);
        java.util.Map<String, WearSnapshotStore.Chat> agents = new java.util.LinkedHashMap<>();
        for (WearSnapshotStore.RecentEntry entry : snapshot.agents) agents.put(entry.id, resolve(entry, snapshot));
        for (WearSnapshotStore.RecentEntry entry : snapshot.recent) {
            if ("agent".equals(entry.kind)) agents.putIfAbsent(entry.id, resolve(entry, snapshot));
        }
        for (WearSnapshotStore.Chat chat : snapshot.chats) {
            if (!chat.agentId.isEmpty()) agents.putIfAbsent(chat.id, chat);
        }
        if (term.isEmpty() && "all".equals(homeFilter)) {
            LinearLayout tabs = row();
            tabs.addView(homeTab("Recent", false, body), stretch());
            tabs.addView(spacer(dp(4)));
            tabs.addView(homeTab("Agents", true, body), stretch());
            body.addView(tabs, layoutMatch(8, 4, 8, 4));
            if (showingAgents) {
                LinearLayout call = toolButton(R.drawable.ic_phone, "Call agents", WearTheme.primary(context),
                    WearTheme.primaryForeground(context));
                call.setMinimumHeight(dp(40));
                call.setOnClickListener(v -> listener.onCallAgents());
                body.addView(call, layoutMatch(13, 1, 13, 4));
                for (WearSnapshotStore.Chat agent : agents.values()) body.addView(agentRow(agent));
                if (agents.isEmpty()) body.addView(centeredNote("No agent chats yet", 11));
                return;
            }
        }
        boolean filtering = !term.isEmpty() || !"all".equals(homeFilter);
        java.util.Set<String> shown = new java.util.HashSet<>();
        if (filtering) {
            body.addView(sectionTitle(term.isEmpty() ? filterLabel(homeFilter) : "Search results"));
            for (WearSnapshotStore.Chat chat : agents.values()) {
                if (visible(chat, term) && shown.add(chat.id)) body.addView(agentRow(chat));
            }
            for (WearSnapshotStore.Chat chat : snapshot.chats) {
                if (visible(chat, term) && shown.add(chat.id)) body.addView(chatCard(chat));
            }
            for (WearSnapshotStore.RecentEntry entry : snapshot.recent) {
                WearSnapshotStore.Chat chat = resolve(entry, snapshot);
                if (visible(chat, term) && shown.add(chat.id)) body.addView(recentCard(entry, snapshot));
            }
        } else {
            for (WearSnapshotStore.RecentEntry entry : snapshot.recent) {
                if (shown.size() >= MAX_RECENT_ROWS) break;
                if (shown.add(entry.id)) body.addView(recentCard(entry, snapshot));
            }
            if (snapshot.recent.isEmpty()) {
                for (WearSnapshotStore.Chat chat : snapshot.chats) {
                    if (shown.size() >= MAX_RECENT_ROWS) break;
                    if (shown.add(chat.id)) body.addView(chatCard(chat));
                }
            }
        }

        boolean projects = false;
        for (WearSnapshotStore.ProjectGroup project : snapshot.projects) {
            boolean titleMatch = project.title.toLowerCase(Locale.ROOT).contains(term);
            List<WearSnapshotStore.RecentEntry> children = new ArrayList<>();
            for (WearSnapshotStore.RecentEntry entry : project.entries) {
                if (visible(resolve(entry, snapshot), titleMatch ? "" : term)) children.add(entry);
            }
            if (filtering && children.isEmpty()) continue;
            if (!projects) body.addView(sectionTitle("Projects"));
            projects = true;
            boolean open = project.id.equals(expandedProject);
            body.addView(projectRow(project, children, open, v -> {
                expandedProject = open ? "" : project.id;
                renderRows(body);
            }));
            if (open) {
                for (WearSnapshotStore.RecentEntry entry : children) {
                    LinearLayout child = recentCard(entry, snapshot);
                    child.setPaddingRelative(dp(12), 0, dp(4), 0);
                    body.addView(child);
                }
            }
        }

        int personal = 0;
        for (WearSnapshotStore.RecentEntry entry : snapshot.personal) {
            if (personal >= MAX_PERSONAL_ROWS) break;
            if (!visible(resolve(entry, snapshot), term)) continue;
            if (personal++ == 0) body.addView(sectionTitle("Personal chats"));
            body.addView(recentCard(entry, snapshot));
        }
        if (shown.isEmpty() && !projects && personal == 0 && snapshot.connected) {
            body.addView(centeredNote(filtering ? "No matching chats" : "No chats yet", 11));
        }

        int pending = pendingCount(inbox);
        body.addView(navRow(R.drawable.ic_bell, "Agent inbox",
            pending > 0 ? String.valueOf(pending) : "", view -> listener.onRequests()));
        body.addView(navRow(R.drawable.ic_chat, "All chats",
            String.valueOf(snapshot.chats.size()), view -> { chatsFilter = "all"; listener.onChats(); }));
        body.addView(navRow(R.drawable.ic_settings, "Settings", "", view -> listener.onSettings()));
        body.addView(footer(tapToRefresh(), view -> listener.onRefresh()));
    }

    private boolean visible(WearSnapshotStore.Chat chat, String term) {
        return matches(chat, homeFilter) && chatTitle(chat).toLowerCase(Locale.ROOT).contains(term);
    }

    // ------------------------------------------------------------------ settings

    /**
     * Watch Settings (Dec 8 design): the only control is appearance \u2014 Light,
     * System (the default, following the watch system theme), Dark \u2014 as a
     * segmented icon toggle. The old sun/moon header toggle is gone.
     */
    public View buildSettings(Listener listener) {
        this.listener = listener;

        LinearLayout body = root();
        body.addView(screenHeader("Settings", v -> listener.onHome()), layoutMatch(0, 10, 0, 8));

        LinearLayout themeBlock = new LinearLayout(context);
        themeBlock.setOrientation(LinearLayout.VERTICAL);
        themeBlock.setGravity(Gravity.CENTER_HORIZONTAL);
        TextView themeLabel = text("Theme", 10, WearTheme.mutedForeground(context), true);
        themeLabel.setPadding(0, dp(10), 0, dp(6));
        themeBlock.addView(themeLabel);
        themeBlock.addView(themeOptions());
        TextView themeNote = text("System follows your watch appearance.", 9, WearTheme.mutedForeground(context));
        themeNote.setPadding(dp(20), dp(8), dp(20), 0);
        themeBlock.addView(themeNote);
        body.addView(themeBlock, layoutMatch(0, 6, 0, 0));

        return wrap(body);
    }

    private LinearLayout themeOptions() {
        LinearLayout options = new LinearLayout(context);
        options.setOrientation(LinearLayout.HORIZONTAL);
        options.setGravity(Gravity.CENTER);
        String selected = WearTheme.mode(context);
        options.addView(themeOption(WearTheme.MODE_LIGHT, R.drawable.ic_sun, "Light", selected), chipMargins());
        options.addView(themeOption(WearTheme.MODE_SYSTEM, R.drawable.ic_monitor, "System", selected), chipMargins());
        options.addView(themeOption(WearTheme.MODE_DARK, R.drawable.ic_moon, "Dark", selected), chipMargins());
        return options;
    }

    private View themeOption(final String mode, int iconRes, String label, String selected) {
        boolean active = mode.equals(selected);
        LinearLayout option = new LinearLayout(context);
        option.setOrientation(LinearLayout.HORIZONTAL);
        option.setGravity(Gravity.CENTER);
        option.setBackground(fill(999, active ? WearTheme.surfaceActive(context) : WearTheme.card(context)));
        option.setPadding(dp(10), dp(8), dp(10), dp(8));
        option.setClickable(true);
        option.setFocusable(true);
        option.setContentDescription(label);
        ImageView icon = iconView(iconRes, active ? WearTheme.primary(context) : WearTheme.mutedForeground(context), 16);
        option.addView(icon);
        option.setOnClickListener(v -> listener.onThemeMode(mode));
        return option;
    }

    View buildRecording(Listener listener, Runnable action, Runnable discard) {
        LinearLayout body = root();
        body.setGravity(Gravity.CENTER_HORIZONTAL);
        String phase = WearRecording.phase(context);
        boolean active = "recording".equals(phase);
        boolean pending = "ready".equals(phase) || "retry".equals(phase);
        body.addView(screenHeader("Record", v -> listener.onHome()), layoutMatch(0, 12, 0, 12));
        if (active) {
            android.widget.Chronometer timer = new android.widget.Chronometer(context);
            timer.setBase(android.os.SystemClock.elapsedRealtime() - (System.currentTimeMillis() - WearRecording.started(context)));
            timer.setTextColor(WearTheme.foreground(context));
            timer.setTextSize(22);
            timer.start();
            body.addView(timer, layoutWrap(0, 4, 0, 5));
        }
        String note = active ? "Recording on watch" : "submitted".equals(phase) ? "Sent to Jait Meetings"
            : "retry".equals(phase) ? "Saved on watch. Check phone connection."
            : "uploading".equals(phase) ? "Sending to Jait…" : pending ? "Saved on watch"
            : "failed".equals(phase) ? "Recording failed. Check microphone access." : "Use the watch microphone";
        body.addView(centeredNote(note, 12), layoutMatch(0, 3, 0, 8));
        if (!"uploading".equals(phase)) {
            LinearLayout button = toolButton(active ? R.drawable.ic_stop : pending ? R.drawable.ic_send : R.drawable.ic_mic,
                active ? "Stop" : pending ? "Send to Meetings" : "Start recording",
                active ? WearTheme.destructive(context) : WearTheme.primary(context), WearTheme.primaryForeground(context));
            button.setMinimumHeight(dp(44));
            button.setOnClickListener(v -> action.run());
            body.addView(button, layoutMatch(4, 2, 4, 4));
        }
        if (pending) body.addView(footer("Delete recording", v -> discard.run()), layoutMatch(0, 4, 0, 0));
        return wrap(body);
    }

    View buildCall(WearCallPlan plan, WearCallAgent current, WearVoiceCall.Phase phase, Runnable hangUp) {
        LinearLayout body = root();
        body.setGravity(Gravity.CENTER);
        body.setPadding(dp(12), dp(8), dp(12), dp(22));
        View portrait;
        if (plan.members.isEmpty()) portrait = new WearVoiceGlobe(context, phase);
        else if (current != null) {
            portrait = new WearAgentIconView(context, current.avatar, null, phase == WearVoiceCall.Phase.SPEAKING);
        } else {
            List<String> avatars = new ArrayList<>();
            for (WearCallAgent member : plan.members) avatars.add(member.avatar);
            portrait = new WearAgentIconView(context, "", avatars, false);
        }
        // The globe draws into the smaller dimension. Give it the space left after
        // measuring the labels and hangup control, including on 192 dp watches.
        if (plan.members.isEmpty()) {
            body.addView(portrait, new LinearLayout.LayoutParams(dp(70), dp(36), 1f));
        } else {
            body.addView(portrait, new LinearLayout.LayoutParams(dp(60), dp(60)));
        }
        TextView name = text(current == null ? plan.title() : current.name, 15, WearTheme.foreground(context), true);
        name.setMaxLines(1);
        name.setEllipsize(TextUtils.TruncateAt.END);
        name.setGravity(Gravity.CENTER);
        body.addView(name, layoutMatch(8, 2, 8, 0));
        String status = plan.group() && current != null ? phase.label + " · " + plan.title() : phase.label;
        TextView note = centeredNote(status, 12);
        note.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        body.addView(note, layoutMatch(2, 2, 2, 8));
        LinearLayout end = toolButton(R.drawable.ic_phone, "End call", WearTheme.destructive(context), WearTheme.primaryForeground(context));
        end.getChildAt(0).setRotation(135);
        end.setOnClickListener(v -> hangUp.run());
        body.addView(end, new LinearLayout.LayoutParams(dp(116), dp(44)));
        return wrap(body);
    }

    View buildCallPicker(WearSnapshotStore.Snapshot snapshot, java.util.Set<String> chosen,
                         Runnable back, java.util.function.Consumer<WearCallPlan> start,
                         java.util.function.Consumer<WearCallAgent> editVoice) {
        LinearLayout body = root();
        body.setPadding(dp(13), dp(10), dp(13), dp(6));
        body.addView(screenHeader("Call agents", v -> back.run()), layoutMatch(0, 0, 0, 1));
        List<WearCallAgent> available = new ArrayList<>();
        for (WearCallAgent agent : snapshot.callAgents) if (!agent.paused) available.add(agent);
        if (available.isEmpty()) {
            String hint = !snapshot.connected ? "Open Jait on your phone to sync agents."
                : !snapshot.supportsAgentCalls ? "Update Jait on your phone to call agents."
                : snapshot.callAgents.isEmpty() ? "Add an agent in Jait to start a call."
                : "Resume an agent in Jait to start a call.";
            body.addView(centeredNote(hint, 12), layoutMatch(12, 18, 12, 12));
            return wrap(body);
        }

        LinearLayout screen = new LinearLayout(context);
        screen.setOrientation(LinearLayout.VERTICAL);
        screen.setGravity(Gravity.CENTER_HORIZONTAL);
        screen.setBackgroundColor(WearTheme.background(context));
        View list = wrap(body);
        list.setVerticalFadingEdgeEnabled(true);
        list.setFadingEdgeLength(dp(9));
        screen.addView(list, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        LinearLayout call = toolButton(R.drawable.ic_phone, "", WearTheme.primary(context), WearTheme.primaryForeground(context));
        LinearLayout.LayoutParams bottom = new LinearLayout.LayoutParams(dp(134), dp(40));
        bottom.setMargins(0, dp(4), 0, dp(21));
        screen.addView(call, bottom);
        Runnable update = () -> {
            int count = chosen.size();
            call.setEnabled(count > 0);
            call.setAlpha(count == 0 ? 0.55f : 1f);
            ((TextView) call.getChildAt(1)).setText(count == 0 ? "Select agents" :
                count == 1 ? "Call 1 agent" : "Call " + count + " agents");
        };
        call.setOnClickListener(v -> {
            List<WearCallAgent> selected = new ArrayList<>();
            for (WearCallAgent person : available) if (chosen.contains(person.id)) selected.add(person);
            if (!selected.isEmpty()) start.accept(new WearCallPlan(selected, snapshot.callAgents));
        });
        WearAgentVoices voices = new WearAgentVoices(context);
        for (WearCallAgent person : available) {
            LinearLayout row = row();
            LinearLayout select = row();
            select.setPadding(dp(5), 0, 0, 0);
            FrameLayout portrait = new FrameLayout(context);
            portrait.addView(new WearAgentIconView(context, person.avatar, null, false),
                new FrameLayout.LayoutParams(dp(30), dp(30), Gravity.CENTER));
            ImageView tick = iconView(R.drawable.ic_voice_selected, WearTheme.primaryForeground(context), 14);
            tick.setBackground(fill(7, WearTheme.primary(context)));
            portrait.addView(tick, new FrameLayout.LayoutParams(dp(14), dp(14), Gravity.BOTTOM | Gravity.END));
            select.addView(portrait, new LinearLayout.LayoutParams(dp(34), dp(34)));
            LinearLayout labels = new LinearLayout(context);
            labels.setOrientation(LinearLayout.VERTICAL);
            labels.setPadding(dp(6), 0, 0, 0);
            TextView label = text(person.name, 12, WearTheme.foreground(context), true);
            label.setMaxLines(1);
            label.setEllipsize(TextUtils.TruncateAt.END);
            labels.addView(label);
            TextView detail = text(person.role.isEmpty() ? voices.forAgent(person.id).label + " voice" : person.role,
                10, WearTheme.mutedForeground(context));
            detail.setMaxLines(1);
            detail.setEllipsize(TextUtils.TruncateAt.END);
            labels.addView(detail);
            select.addView(labels, stretch());
            row.addView(select, new LinearLayout.LayoutParams(0, dp(40), 1f));
            ImageView sound = iconView(R.drawable.ic_voice, WearTheme.foreground(context), 40);
            sound.setPadding(dp(12), dp(12), dp(12), dp(12));
            sound.setContentDescription("Change " + person.name + "’s voice");
            sound.setOnClickListener(v -> editVoice.accept(person));
            row.addView(sound);
            Runnable mark = () -> {
                boolean selected = chosen.contains(person.id);
                select.setSelected(selected);
                select.setContentDescription(person.name + (selected ? ", selected" : ", not selected"));
                tick.setVisibility(selected ? View.VISIBLE : View.GONE);
                row.setBackground(fill(14, selected ? WearTheme.surfaceActive(context) : WearTheme.card(context)));
                update.run();
            };
            select.setOnClickListener(v -> {
                if (!chosen.remove(person.id)) chosen.add(person.id);
                mark.run();
            });
            mark.run();
            body.addView(row, layoutMatch(0, 1, 0, 1));
        }
        if (available.size() > 1) {
            body.addView(centeredNote("Say a name or “everyone” to choose who answers.", 11),
                layoutMatch(5, 6, 5, 6));
        }
        return screen;
    }

    View buildVoiceChoices(WearCallAgent agent, Runnable back,
                           java.util.function.Consumer<WearAgentVoices.Preset> preview) {
        WearAgentVoices voices = new WearAgentVoices(context);
        LinearLayout body = root();
        body.addView(screenHeader(agent.name, v -> back.run()), layoutMatch(0, 8, 0, 2));
        body.addView(centeredNote("Tap to set and hear a voice", 11), layoutMatch(0, 0, 0, 6));
        WearAgentVoices.Preset saved = voices.forAgent(agent.id);
        for (WearAgentVoices.Preset voice : WearAgentVoices.Preset.values()) {
            LinearLayout option = toolButton(R.drawable.ic_voice, voice.label, WearTheme.card(context), WearTheme.foreground(context));
            option.setMinimumHeight(dp(42));
            markVoice(option, voice == saved);
            option.setOnClickListener(v -> {
                voices.save(agent.id, voice);
                for (int i = 2; i < body.getChildCount(); i++)
                    markVoice((LinearLayout) body.getChildAt(i), body.getChildAt(i) == option);
                preview.accept(voice);
            });
            body.addView(option, layoutMatch(6, 1, 6, 2));
        }
        return wrap(body);
    }

    private void markVoice(LinearLayout option, boolean selected) {
        option.setSelected(selected);
        option.setBackground(fill(22, selected ? WearTheme.surfaceActive(context) : WearTheme.card(context)));
        ImageView icon = (ImageView) option.getChildAt(0);
        icon.setImageResource(selected ? R.drawable.ic_voice_selected : R.drawable.ic_voice);
        icon.setImageTintList(android.content.res.ColorStateList.valueOf(
            selected ? WearTheme.logoForeground(context) : WearTheme.mutedForeground(context)));
    }

    View buildTalk(String title, String draft, String notice, boolean sending, Runnable back, Runnable dictate,
                   java.util.function.Consumer<String> send) {
        LinearLayout body = root();
        body.addView(screenHeader(title, v -> back.run()), layoutMatch(0, 12, 0, 12));
        android.widget.EditText input = new android.widget.EditText(context);
        input.setHint("Message Jait");
        input.setHintTextColor(WearTheme.mutedForeground(context));
        input.setTextColor(WearTheme.foreground(context));
        input.setTextSize(13);
        input.setPadding(dp(10), dp(8), dp(10), dp(8));
        input.setBackground(fill(12, WearTheme.card(context)));
        input.setText(draft);
        input.setEnabled(!sending);
        body.addView(input, layoutMatch(0, 0, 0, 6));
        if (!notice.isEmpty()) body.addView(centeredNote(notice, 11));
        if (!sending) {
            LinearLayout actions = row();
            LinearLayout mic = toolButton(R.drawable.ic_mic, "Talk", WearTheme.card(context), WearTheme.foreground(context));
            mic.setOnClickListener(v -> dictate.run());
            actions.addView(mic, stretch());
            actions.addView(spacer(dp(4)));
            LinearLayout submit = toolButton(R.drawable.ic_send, "Send", WearTheme.primary(context), WearTheme.primaryForeground(context));
            submit.setOnClickListener(v -> {
                String value = input.getText().toString().trim();
                if (!value.isEmpty()) send.accept(value);
                else input.requestFocus();
            });
            actions.addView(submit, stretch());
            body.addView(actions, layoutMatch(0, 4, 0, 0));
        }
        return wrap(body);
    }

    // ------------------------------------------------------------------ chat index

    public View buildChats(WearSnapshotStore.Snapshot snapshot, int page, Listener listener) {
        this.listener = listener;

        LinearLayout body = root();
        body.addView(screenHeader(filterLabel(chatsFilter), v -> listener.onHome()), layoutMatch(0, 10, 0, 8));
        body.addView(filterBar(chatsFilter, filter -> {
            chatsFilter = filter;
            listener.onChats();
        }), layoutWrap(0, 0, 0, 4));

        List<WearSnapshotStore.Chat> chats = matches(snapshot.chats);
        int pageCount = Math.max(1, (chats.size() + MAX_CHATS_PER_PAGE - 1) / MAX_CHATS_PER_PAGE);
        int safePage = clamp(page, 0, pageCount - 1);

        if (chats.isEmpty()) {
            body.addView(centeredNote("all".equals(chatsFilter) ? "No chats synced yet." : "No matching chats.", 11),
                layoutMatch(0, 16, 0, 4));
        } else {
            int start = safePage * MAX_CHATS_PER_PAGE;
            for (int index = start; index < chats.size() && index < start + MAX_CHATS_PER_PAGE; index++) {
                body.addView(chatCard(chats.get(index)));
            }
        }
        body.addView(pageNav(safePage, pageCount, "chats"), layoutWrap(0, 8, 0, 2));
        return wrap(body);
    }

    // ------------------------------------------------------------------ chat transcript

    public View buildChat(WearSnapshotStore.Chat chat, int page, Listener listener, String notice) {
        this.listener = listener;

        LinearLayout body = root();
        body.addView(screenHeader(chat.title, v -> listener.onChats()), layoutMatch(0, 10, 0, 8));
        if (!notice.isEmpty()) body.addView(centeredNote(notice, 11));

        int total = chat.messages.size();
        int pageCount = Math.max(1, (total + MAX_MESSAGES_PER_PAGE - 1) / MAX_MESSAGES_PER_PAGE);
        // page counts back from the newest message: 0 = latest page.
        int safePage = clamp(page, 0, pageCount - 1);
        int end = total - safePage * MAX_MESSAGES_PER_PAGE;
        int start = Math.max(0, end - MAX_MESSAGES_PER_PAGE);

        if (total == 0 && notice.isEmpty()) {
            body.addView(centeredNote("No messages yet.", 10), layoutMatch(0, 14, 0, 4));
        }
        for (int index = start; index < end; index++) {
            body.addView(messageBubble(chat, chat.messages.get(index)), layoutMatch(0, 0, 0, 8));
        }

        if (safePage == 0 && chat.isRunning()) {
            body.addView(typingPill(), layoutWrap(0, 2, 0, 6));
        }
        if (pageCount > 1) body.addView(newerOlderNav(safePage, pageCount, total), layoutWrap(0, 2, 0, 2));
        LinearLayout reply = toolButton(R.drawable.ic_mic, "Reply", WearTheme.card(context), WearTheme.foreground(context));
        reply.setOnClickListener(v -> listener.onLiveTalk());
        if (chat.room) body.addView(reply, layoutMatch(23, 3, 23, 0));
        else {
            LinearLayout actions = row();
            actions.addView(reply, stretch());
            actions.addView(spacer(dp(4)));
            LinearLayout call = toolButton(R.drawable.ic_phone, "Call", WearTheme.primary(context), WearTheme.primaryForeground(context));
            call.setContentDescription("Voice call");
            call.setOnClickListener(v -> listener.onCall());
            actions.addView(call, stretch());
            body.addView(actions, layoutMatch(4, 3, 4, 0));
            if (!chat.agentId.isEmpty()) {
                WearAgentVoices.Preset voice = new WearAgentVoices(context).forAgent(chat.agentId);
                LinearLayout change = toolButton(R.drawable.ic_voice, voice.label + " voice",
                    WearTheme.card(context), WearTheme.foreground(context));
                change.setContentDescription("Change agent voice");
                change.setOnClickListener(v -> listener.onVoice(WearCallAgent.fromChat(chat)));
                body.addView(change, layoutMatch(14, 4, 14, 2));
            }
        }
        return wrap(body);
    }

    // ------------------------------------------------------------------ agent inbox

    public View buildRequests(final List<WearRequestStore.Entry> entries, int page, Listener listener) {
        this.listener = listener;

        LinearLayout body = root();
        body.addView(screenHeader("Agent inbox", v -> listener.onHome()), layoutMatch(0, 10, 0, 8));

        int pageCount = Math.max(1, (entries.size() + MAX_REQUESTS_PER_PAGE - 1) / MAX_REQUESTS_PER_PAGE);
        int safePage = clamp(page, 0, pageCount - 1);
        int start = safePage * MAX_REQUESTS_PER_PAGE;

        if (entries.isEmpty()) {
            body.addView(centeredNote("All quiet — nothing needs you.", 11), layoutMatch(0, 16, 0, 4));
        }
        for (int index = start; index < entries.size() && index < start + MAX_REQUESTS_PER_PAGE; index++) {
            body.addView(requestCard(entries.get(index)), layoutMatch(0, 6, 0, 6));
        }
        body.addView(pageNav(safePage, pageCount, "requests"), layoutWrap(0, 8, 0, 2));
        return wrap(body);
    }

    // ------------------------------------------------------------------ home widgets

    /** Tinted Lucide icon at a fixed dp size, for rows and tool buttons. */
    private ImageView iconView(int iconRes, int tintColor, int sizeDp) {
        ImageView icon = new ImageView(context);
        icon.setImageResource(iconRes);
        icon.setImageTintList(android.content.res.ColorStateList.valueOf(tintColor));
        icon.setLayoutParams(new LinearLayout.LayoutParams(dp(sizeDp), dp(sizeDp)));
        return icon;
    }

    private void iconMargins(View view, int left, int top, int right, int bottom) {
        ViewGroup.MarginLayoutParams params = (ViewGroup.MarginLayoutParams) view.getLayoutParams();
        params.setMargins(dp(left), dp(top), dp(right), dp(bottom));
    }

    private View chevron() {
        View chevron = iconView(R.drawable.ic_chevron_right, WearTheme.mutedForeground(context), 14);
        iconMargins(chevron, 6, 0, 0, 0);
        return chevron;
    }

    private LinearLayout toolRow() {
        LinearLayout tools = row();
        boolean recording = "recording".equals(WearRecording.phase(context));
        tools.addView(voiceButton(recording ? R.drawable.ic_stop : R.drawable.ic_mic, recording ? "Stop" : "Record",
            recording ? WearTheme.destructive(context) : WearTheme.mutedForeground(context), v -> listener.onRecord()));
        tools.addView(voiceButton(R.drawable.ic_phone, "Call Jait", WearTheme.mutedForeground(context), v -> listener.onCall()));
        return tools;
    }

    private View voiceButton(int res, String label, int color, View.OnClickListener click) {
        ImageView button = iconView(res, color, 32);
        button.setPadding(dp(9), dp(9), dp(9), dp(9));
        button.setContentDescription(label);
        button.setFocusable(true);
        button.setOnClickListener(click);
        return button;
    }

    private LinearLayout toolButton(int iconRes, String label, int fillColor, int textColor) {
        LinearLayout button = new LinearLayout(context);
        button.setOrientation(LinearLayout.HORIZONTAL);
        button.setGravity(Gravity.CENTER);
        button.setBackground(fill(22, fillColor));
        button.setPadding(dp(4), dp(9), dp(4), dp(9));
        button.setClickable(true);
        button.setFocusable(true);
        View icon = iconView(iconRes, textColor, 16);
        iconMargins(icon, 0, 0, 4, 0);
        button.addView(icon);
        TextView labelView = text(label, 11, textColor, true);
        labelView.setMaxLines(1);
        labelView.setEllipsize(TextUtils.TruncateAt.END);
        button.addView(labelView);
        return button;
    }

    private LinearLayout sidebarRow(boolean selected) {
        LinearLayout line = row();
        line.setTag("chat-row");
        line.setMinimumHeight(dp(30));
        line.setPadding(dp(3), 0, dp(4), 0);
        line.setFocusable(true);
        line.setSelected(selected);
        android.graphics.drawable.StateListDrawable background = new android.graphics.drawable.StateListDrawable();
        background.addState(new int[]{android.R.attr.state_pressed}, fill(5, WearTheme.surfaceActive(context)));
        background.addState(new int[]{android.R.attr.state_focused}, fill(5, WearTheme.surfaceActive(context)));
        background.addState(new int[]{android.R.attr.state_selected}, fill(5, WearTheme.surfaceActive(context)));
        line.setBackground(background);
        line.addView(iconView(R.drawable.ic_grip_vertical, tint(WearTheme.mutedForeground(context), 135), 11));
        line.addView(spacer(dp(3)));
        return line;
    }

    private TextView rowTitle(String label, boolean bold) {
        TextView title = text(label, 10.5f, WearTheme.foreground(context), bold);
        title.setSingleLine();
        title.setEllipsize(TextUtils.TruncateAt.END);
        title.setPadding(dp(4), 0, dp(3), 0);
        return title;
    }

    private TextView age(String timestamp) {
        TextView age = text(rightAge(timestamp), 8.5f, WearTheme.mutedForeground(context));
        age.setPadding(dp(4), 0, 0, 0);
        age.setMinWidth(dp(35));
        return age;
    }

    private LinearLayout projectRow(WearSnapshotStore.ProjectGroup project,
            List<WearSnapshotStore.RecentEntry> children, boolean open, View.OnClickListener click) {
        LinearLayout line = sidebarRow(open);
        int color = open ? WearTheme.primary(context) : WearTheme.mutedForeground(context);
        line.addView(iconView(open ? R.drawable.ic_folder_open : R.drawable.ic_folder, color, 13));
        line.addView(rowTitle(TextUtils.isEmpty(project.title) ? "Untitled project" : project.title, true), stretch());
        int running = 0;
        int failed = 0;
        for (WearSnapshotStore.RecentEntry child : children) {
            WearSnapshotStore.Chat chat = resolve(child, homeSnapshot);
            if (chat.isRunning()) running++;
            if (failed(chat)) failed++;
        }
        if (failed > 0) line.addView(countBadge(failed, WearTheme.destructive(context), "failed"));
        if (running > 0) line.addView(countBadge(running, WearTheme.primary(context), "running"));
        if (!children.isEmpty()) line.addView(age(children.get(0).updatedAt));
        line.addView(iconView(open ? R.drawable.ic_chevron_down : R.drawable.ic_chevron_right,
            WearTheme.mutedForeground(context), 12));
        line.setOnClickListener(click);
        return line;
    }

    private View countBadge(int count, int color, String state) {
        TextView badge = text(String.valueOf(count), 8, color, true);
        badge.setContentDescription(count + " " + state);
        badge.setGravity(Gravity.CENTER);
        GradientDrawable ring = circle(Color.TRANSPARENT);
        ring.setStroke(dp(0.75f), color);
        badge.setBackground(ring);
        badge.setLayoutParams(new LinearLayout.LayoutParams(dp(15), dp(15)));
        return badge;
    }

    private LinearLayout navRow(int iconRes, String label, String rightText, View.OnClickListener onClick) {
        LinearLayout line = row();
        line.setTag("chat-row");
        line.setMinimumHeight(dp(34));
        line.setPadding(dp(5), 0, dp(4), 0);
        line.addView(iconView(iconRes, WearTheme.mutedForeground(context), 14));
        line.addView(rowTitle(label, false), stretch());
        line.addView(text(rightText, 10, WearTheme.mutedForeground(context)));
        line.addView(chevron());
        line.setOnClickListener(onClick);
        return line;
    }

    private TextView homeTab(String label, boolean agents, LinearLayout body) {
        boolean selected = showingAgents == agents;
        TextView tab = text(label, 12, selected ? WearTheme.foreground(context) : WearTheme.mutedForeground(context), selected);
        tab.setSelected(selected);
        tab.setGravity(Gravity.CENTER);
        tab.setMinimumHeight(dp(34));
        if (selected) tab.setBackground(fill(12, WearTheme.surfaceActive(context)));
        tab.setOnClickListener(v -> {
            showingAgents = agents;
            renderRows(body);
        });
        return tab;
    }

    boolean leaveAgents() {
        if (!showingAgents) return false;
        showingAgents = false;
        return true;
    }

    private LinearLayout agentRow(WearSnapshotStore.Chat chat) {
        LinearLayout line = sidebarRow(chat.id.equals(selectedId));
        line.setMinimumHeight(dp(44));
        line.addView(new WearAgentIconView(context, chat.avatar, null, chat.isRunning()),
            new LinearLayout.LayoutParams(dp(32), dp(32)));
        LinearLayout labels = new LinearLayout(context);
        labels.setOrientation(LinearLayout.VERTICAL);
        labels.setPaddingRelative(dp(6), 0, dp(4), 0);
        TextView name = text(chat.agentName.isEmpty() ? chat.title : chat.agentName, 12, WearTheme.foreground(context), true);
        name.setMaxLines(1);
        name.setEllipsize(TextUtils.TruncateAt.END);
        labels.addView(name);
        labels.addView(text(statusLabel(chat), 10, failed(chat) ? WearTheme.destructive(context)
            : chat.isRunning() ? WearTheme.primary(context) : WearTheme.mutedForeground(context)));
        line.addView(labels, stretch());
        View provider = providerIcon(chat);
        if (provider != null) line.addView(provider);
        line.setOnClickListener(v -> {
            selectedId = chat.id;
            listener.onOpenChat(chat);
        });
        return line;
    }

    private LinearLayout chatCard(WearSnapshotStore.Chat chat) {
        return chatRow(chat, null);
    }

    // The chat index has the live streaming and approval state for these same sessions.
    private WearSnapshotStore.Chat resolve(WearSnapshotStore.RecentEntry entry, WearSnapshotStore.Snapshot snapshot) {
        if (!"room".equals(entry.kind)) {
            for (WearSnapshotStore.Chat chat : snapshot.chats) {
                if (chat.id.equals(entry.id)) return chat;
            }
        }
        return entry.toChat();
    }

    private LinearLayout recentCard(WearSnapshotStore.RecentEntry entry, WearSnapshotStore.Snapshot snapshot) {
        return chatRow(resolve(entry, snapshot), entry.memberAvatars);
    }

    private LinearLayout chatRow(WearSnapshotStore.Chat chat, List<String> members) {
        boolean selected = !selectedId.isEmpty() && selectedId.equals(chat.id);
        LinearLayout line = sidebarRow(selected);
        line.addView(statusIcon(chat, members, selected));
        line.addView(rowTitle(chatTitle(chat), chat.unread), stretch());
        View provider = providerIcon(chat);
        if (provider != null) line.addView(provider);
        line.addView(age(chat.updatedAt));
        line.setContentDescription(chatTitle(chat) + (chat.unread ? ", Unread" : "")
            + (chat.isRunning() ? ", Running" : "idle".equals(chat.status) ? "" : ", " + statusLabel(chat))
            + ", " + rightAge(chat.updatedAt));
        line.setOnClickListener(v -> {
            selectedId = chat.id;
            listener.onOpenChat(chat);
        });
        return line;
    }

    private static boolean failed(WearSnapshotStore.Chat chat) {
        return "error".equals(chat.status) || "failed".equals(chat.status);
    }

    private View statusIcon(WearSnapshotStore.Chat chat, List<String> members, boolean selected) {
        if ("waiting".equals(chat.status) || "blocked".equals(chat.status)) {
            return iconView(R.drawable.ic_circle_question_mark, WearTheme.warning(context), 13);
        }
        if (failed(chat)) return iconView(R.drawable.ic_message_square_x, WearTheme.destructive(context), 13);
        if (chat.room || !chat.avatar.isEmpty()) {
            View avatar = new WearAgentIconView(context, chat.avatar, chat.room ? members : null, chat.isRunning());
            avatar.setLayoutParams(new LinearLayout.LayoutParams(dp(21), dp(21)));
            return avatar;
        }
        if ("loop".equals(chat.status)) return iconView(R.drawable.ic_infinity, WearTheme.primary(context), 14);
        if (chat.isRunning()) {
            ImageView spinner = iconView(R.drawable.ic_running, WearTheme.primary(context), 13);
            android.view.animation.RotateAnimation spin = new android.view.animation.RotateAnimation(0, 360,
                android.view.animation.Animation.RELATIVE_TO_SELF, 0.5f,
                android.view.animation.Animation.RELATIVE_TO_SELF, 0.5f);
            spin.setInterpolator(new android.view.animation.LinearInterpolator());
            spin.setDuration(1000);
            spin.setRepeatCount(android.view.animation.Animation.INFINITE);
            spinner.startAnimation(spin);
            return spinner;
        }
        return iconView(R.drawable.ic_chat, selected ? WearTheme.primary(context) : WearTheme.mutedForeground(context), 13);
    }

    // Monochrome @lobehub/icons marks from the web provider-icons library.
    private View providerIcon(WearSnapshotStore.Chat chat) {
        String provider = chat.providerId.toLowerCase(Locale.US).replace("-", "").replace("_", "");
        int icon;
        int color = WearTheme.primary(context);
        if (provider.contains("codex")) { icon = R.drawable.ic_codex; color = 0xff818cf8; }
        else if (provider.contains("claudecode")) { icon = R.drawable.ic_claudecode; color = 0xfffb923c; }
        else if (provider.contains("claude")) { icon = R.drawable.ic_claude; color = 0xfffb923c; }
        else if (provider.contains("openai")) icon = R.drawable.ic_openai;
        else if (provider.contains("gemini")) icon = R.drawable.ic_gemini;
        else if (provider.contains("githubcopilot")) icon = R.drawable.ic_githubcopilot;
        else if (provider.contains("opencode")) icon = R.drawable.ic_opencode;
        else if (provider.contains("cursor")) icon = R.drawable.ic_cursor;
        else if (provider.contains("ollama")) icon = R.drawable.ic_ollama;
        else if (provider.contains("grok")) icon = R.drawable.ic_grok;
        else if (provider.contains("deepseek")) icon = R.drawable.ic_deepseek;
        else if (provider.contains("qwen")) icon = R.drawable.ic_qwen;
        else if (provider.contains("kimi")) icon = R.drawable.ic_kimi;
        else if (provider.contains("mistral")) icon = R.drawable.ic_mistral;
        else if (provider.contains("anthropic")) icon = R.drawable.ic_anthropic;
        else if (provider.contains("cline")) icon = R.drawable.ic_cline;
        else if (provider.contains("goose")) icon = R.drawable.ic_goose;
        else if (provider.contains("amp")) icon = R.drawable.ic_amp;
        else if (provider.contains("windsurf")) icon = R.drawable.ic_windsurf;
        else if (provider.contains("antigravity")) icon = R.drawable.ic_antigravity;
        else return null;
        return iconView(icon, chat.unread ? color : tint(WearTheme.mutedForeground(context), 140), 14);
    }

    private LinearLayout requestCard(final WearRequestStore.Entry entry) {
        LinearLayout card = card(14, 9);
        card.setOrientation(LinearLayout.VERTICAL);

        TextView title = text(entry.title, 11, WearTheme.foreground(context), true);
        title.setMaxLines(1);
        title.setEllipsize(TextUtils.TruncateAt.END);
        card.addView(title);

        TextView question = text(entry.question, 10, WearTheme.mutedForeground(context));
        question.setMaxLines(2);
        question.setLineSpacing(0, 1.1f);
        question.setEllipsize(TextUtils.TruncateAt.END);
        question.setPadding(0, dp(3), 0, 0);
        card.addView(question);

        TextView action = text("tap to answer  →", 9, WearTheme.primary(context), true);
        action.setPadding(0, dp(7), 0, 0);
        card.addView(action);

        card.setOnClickListener(v -> listener.onOpenRequest(entry));
        return card;
    }

    private LinearLayout messageBubble(WearSnapshotStore.Chat chat, WearSnapshotStore.Message message) {
        boolean user = WearSnapshotStore.ROLE_USER.equals(message.role);
        LinearLayout holder = new LinearLayout(context);
        holder.setOrientation(LinearLayout.VERTICAL);
        holder.setGravity(user ? Gravity.END : Gravity.START);
        if (!user) {
            LinearLayout byline = row();
            String name = message.agentName.isEmpty() ? chat.agentName : message.agentName;
            View provider = !message.avatar.isEmpty() ? new WearAgentIconView(context, message.avatar, null, false)
                : chat.avatar.isEmpty() ? providerIcon(chat) : null;
            byline.addView(provider == null ? statusIcon(chat, null, false) : provider,
                new LinearLayout.LayoutParams(dp(15), dp(15)));
            byline.addView(spacer(dp(5)));
            byline.addView(text(name.isEmpty() ? "Jait" : name, 11, WearTheme.mutedForeground(context), true));
            holder.addView(byline, layoutMatch(0, 0, 0, 4));
        }
        TextView body = text(message.content, 13, WearTheme.foreground(context));
        body.setLineSpacing(0, 1.1f);
        if (user) {
            body.setBackground(fill(13, WearTheme.userBubble(context)));
            body.setPadding(dp(10), dp(7), dp(10), dp(7));
            holder.setPadding(dp(18), 0, 0, 0);
        }
        holder.addView(body, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        return holder;
    }

    private TextView typingPill() {
        TextView pill = text("agent is typing…", 9, WearTheme.mutedForeground(context));
        pill.setTypeface(Typeface.create(Typeface.DEFAULT, Typeface.ITALIC));
        pill.setGravity(Gravity.CENTER);
        return pill;
    }

    // ------------------------------------------------------------------ headers & nav

    /** Screen header: centered title, back on the readable left. No theme toggle (Dec 8). */
    private View screenHeader(String title, View.OnClickListener back) {
        FrameLayout bar = new FrameLayout(context);

        TextView titleView = text(title, 12, WearTheme.foreground(context), true);
        titleView.setGravity(Gravity.CENTER);
        titleView.setMaxLines(1);
        titleView.setEllipsize(TextUtils.TruncateAt.END);
        titleView.setPadding(dp(50), 0, dp(34), 0);
        bar.addView(titleView, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER
        ));

        ImageView backPill = iconView(R.drawable.ic_chevron_right, WearTheme.foreground(context), 16);
        backPill.setRotation(180);
        backPill.setContentDescription("Back");
        backPill.setPadding(dp(6), dp(6), dp(6), dp(6));
        backPill.setOnClickListener(back);
        bar.addView(backPill, edgeParams(Gravity.START, 22, 0, 0, 0));
        return bar;
    }

    private static String filterLabel(String filter) {
        switch (filter) {
            case "unread": return "Unread";
            case "running": return "Running";
            case "waiting": return "Needs attention";
            default: return "All chats";
        }
    }

    private LinearLayout filterBar(String current, java.util.function.Consumer<String> select) {
        LinearLayout bar = row();
        int[] icons = {R.drawable.ic_list_filter, R.drawable.ic_circle_dot, R.drawable.ic_play, R.drawable.ic_bell_ring};
        for (int i = 0; i < FILTERS.length; i++) {
            String filter = FILTERS[i];
            ImageView button = iconView(icons[i], WearTheme.mutedForeground(context), 28);
            button.setPadding(dp(7), dp(7), dp(7), dp(7));
            button.setContentDescription(filterLabel(filter));
            button.setFocusable(true);
            button.setOnClickListener(v -> {
                updateFilters(bar, filter);
                select.accept(filter);
            });
            bar.addView(button);
        }
        updateFilters(bar, current);
        return bar;
    }

    private void updateFilters(LinearLayout bar, String current) {
        for (int i = 0; i < FILTERS.length; i++) {
            ImageView button = (ImageView) bar.getChildAt(i);
            boolean selected = current.equals(FILTERS[i]);
            button.setSelected(selected);
            button.setBackground(selected ? fill(5, WearTheme.searchField(context)) : null);
            button.setImageTintList(android.content.res.ColorStateList.valueOf(
                selected ? WearTheme.foreground(context) : WearTheme.mutedForeground(context)));
        }
    }

    static boolean matches(WearSnapshotStore.Chat chat, String filter) {
        if ("unread".equals(filter)) return chat.unread;
        if ("running".equals(filter)) return chat.isRunning();
        if ("waiting".equals(filter)) return "waiting".equals(chat.status) || "blocked".equals(chat.status) || failed(chat);
        return "all".equals(filter);
    }

    private LinearLayout pageNav(int page, int pageCount, String noun) {
        LinearLayout nav = new LinearLayout(context);
        nav.setOrientation(LinearLayout.HORIZONTAL);
        nav.setGravity(Gravity.CENTER);
        if (pageCount <= 1) {
            nav.addView(spacer(dp(4)));
            return nav;
        }
        TextView prev = iconPill("‹", WearTheme.card(context), WearTheme.foreground(context));
        prev.setOnClickListener(v -> listener.onPage(Math.max(0, page - 1)));
        nav.addView(prev, iconPillParams());

        TextView counter = text((page + 1) + "/" + pageCount + " " + noun, 9, WearTheme.mutedForeground(context));
        LinearLayout.LayoutParams counterParams = new LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
        );
        counterParams.setMargins(dp(8), 0, dp(8), 0);
        nav.addView(counter, counterParams);

        TextView next = iconPill("›", WearTheme.card(context), WearTheme.foreground(context));
        next.setOnClickListener(v -> listener.onPage(Math.min(pageCount - 1, page + 1)));
        nav.addView(next, iconPillParams());
        return nav;
    }

    private LinearLayout newerOlderNav(int page, int pageCount, int total) {
        LinearLayout nav = new LinearLayout(context);
        nav.setOrientation(LinearLayout.HORIZONTAL);
        nav.setGravity(Gravity.CENTER);
        boolean hasOlder = (page + 1) * MAX_MESSAGES_PER_PAGE < total;
        boolean hasNewer = page > 0;
        if (hasOlder) {
            TextView older = pill("older  ‹", WearTheme.card(context), WearTheme.mutedForeground(context));
            older.setOnClickListener(v -> listener.onPage(page + 1));
            nav.addView(older, chipMargins());
        }
        if (hasNewer) {
            TextView newer = pill("›  newer", WearTheme.card(context), WearTheme.mutedForeground(context));
            newer.setOnClickListener(v -> listener.onPage(page - 1));
            nav.addView(newer, chipMargins());
        }
        if (!hasOlder && !hasNewer) nav.addView(spacer(dp(4)));
        return nav;
    }

    private TextView sectionTitle(String label) {
        TextView title = text(label, 10, WearTheme.mutedForeground(context), true);
        title.setTag("chat-row");
        title.setPadding(dp(4), dp(6), 0, dp(3));
        return title;
    }

    private TextView footer(String label, View.OnClickListener onClick) {
        TextView footer = text(label, 8, WearTheme.mutedForeground(context));
        footer.setGravity(Gravity.CENTER);
        footer.setClickable(true);
        footer.setFocusable(true);
        footer.setOnClickListener(onClick);
        footer.setPadding(0, dp(6), 0, dp(2));
        return footer;
    }

    private TextView centeredNote(String message, float sizeSp) {
        TextView note = text(message, sizeSp, WearTheme.mutedForeground(context));
        note.setGravity(Gravity.CENTER);
        note.setLineSpacing(0, 1.15f);
        return note;
    }

    // ------------------------------------------------------------------ layout helpers

    private LinearLayout root() {
        LinearLayout layout = new LinearLayout(context);
        layout.setOrientation(LinearLayout.VERTICAL);
        layout.setPadding(dp(17), dp(10), dp(17), dp(42));
        return layout;
    }

    /** Borderless surface: rounded fill, no stroke. */
    private LinearLayout card(int radiusDp, int padDp) {
        LinearLayout layout = new LinearLayout(context);
        layout.setOrientation(LinearLayout.HORIZONTAL);
        layout.setGravity(Gravity.CENTER_VERTICAL);
        layout.setBackground(fill(radiusDp, WearTheme.card(context)));
        layout.setPadding(dp(padDp), dp(padDp), dp(padDp), dp(padDp));
        layout.setClickable(true);
        layout.setFocusable(true);
        return layout;
    }

    private View wrap(LinearLayout body) {
        body.setBackgroundColor(WearTheme.background(context));
        ScrollView scroll = new ScrollView(context) {
            private final Paint bar = new Paint(Paint.ANTI_ALIAS_FLAG);

            @Override public void onDrawForeground(Canvas canvas) {
                super.onDrawForeground(canvas);
                int height = getHeight();
                int range = body.getHeight() - height;
                if (range <= 0 || height != getWidth()) return;

                float position = Math.max(0f, Math.min(1f, getScrollY() / (float) range));
                float sweep = Math.max(6f, 48f * height / body.getHeight());
                float inset = dp(3);
                float top = getScrollY() + inset;
                float bottom = getScrollY() + height - inset;
                bar.setStyle(Paint.Style.STROKE);
                bar.setStrokeCap(Paint.Cap.ROUND);
                bar.setStrokeWidth(dp(2));
                bar.setColor(0x505F7088);
                canvas.drawArc(inset, top, height - inset, bottom, -24, 48, false, bar);
                bar.setColor(0xFF96ABCA);
                canvas.drawArc(inset, top, height - inset, bottom,
                    -24 + position * (48 - sweep), sweep, false, bar);
            }
        };
        scroll.setTag("wear-scroll");
        scroll.setFillViewport(true);
        scroll.setClipToPadding(false);
        scroll.setVerticalScrollBarEnabled(false);
        scroll.addView(body, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
        ));

        // Taper only list rows at the curved ends. Keep the centre at full scale.
        scroll.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> taperRows(scroll, body));
        body.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> taperRows(scroll, body));
        scroll.setOnScrollChangeListener((v, x, y, oldX, oldY) -> taperRows(scroll, body));
        scroll.setBackgroundColor(WearTheme.background(context));
        return scroll;
    }

    private void taperRows(ScrollView scroll, LinearLayout body) {
        float radius = scroll.getHeight() / 2f;
        if (radius <= 0 || scroll.getWidth() != scroll.getHeight()) return;
        for (int i = 0; i < body.getChildCount(); i++) {
            View child = body.getChildAt(i);
            boolean toolbar = "toolbar".equals(child.getTag());
            if (!toolbar && !"chat-row".equals(child.getTag())) continue;
            float distance = Math.abs(child.getTop() + child.getHeight() / 2f - scroll.getScrollY() - radius) / radius;
            float scale = Math.max(0.65f, Math.min(1f, 1.24f - 0.70f * distance));
            child.setScaleX(scale);
            child.setScaleY(scale);
            child.setAlpha(Math.max(0, Math.min(1, (0.92f - distance) * 5)));
        }
    }

    private LinearLayout row() {
        LinearLayout layout = new LinearLayout(context);
        layout.setOrientation(LinearLayout.HORIZONTAL);
        layout.setGravity(Gravity.CENTER_VERTICAL);
        return layout;
    }

    private View spacer(int width) {
        View spacer = new View(context);
        spacer.setLayoutParams(new LinearLayout.LayoutParams(width, 1));
        return spacer;
    }

    private LinearLayout.LayoutParams stretch() {
        return new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
    }

    /** Full-width block with outer margins (left, top, right, bottom dp). */
    private LinearLayout.LayoutParams layoutMatch(int left, int top, int right, int bottom) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
        );
        params.setMargins(dp(left), dp(top), dp(right), dp(bottom));
        return params;
    }

    /** Centered wrap-content block with outer margins (left, top, right, bottom dp). */
    private LinearLayout.LayoutParams layoutWrap(int left, int top, int right, int bottom) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
        );
        // Wrap-content blocks on the home/chat/request screens are centered on the
        // face (see the design rules at the top of this file); without this they
        // hug the left edge of the inset column.
        params.gravity = Gravity.CENTER_HORIZONTAL;
        params.setMargins(dp(left), dp(top), dp(right), dp(bottom));
        return params;
    }

    private LinearLayout.LayoutParams chipMargins() {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
        );
        params.setMargins(dp(3), 0, dp(3), 0);
        return params;
    }

    private LinearLayout.LayoutParams iconPillParams() {
        return new LinearLayout.LayoutParams(dp(28), dp(28));
    }

    private FrameLayout.LayoutParams edgeParams(int gravity, int left, int top, int right, int bottom) {
        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(dp(28), dp(28), gravity);
        params.setMargins(dp(left), dp(top), dp(right), dp(bottom));
        return params;
    }

    // ------------------------------------------------------------------ drawing helpers

    /** Rounded fill with no border — the Jait watch style. */
    private GradientDrawable fill(float radiusDp, int fillColor) {
        GradientDrawable drawable = new GradientDrawable();
        drawable.setShape(GradientDrawable.RECTANGLE);
        drawable.setCornerRadius(dp(radiusDp));
        drawable.setColor(fillColor);
        return drawable;
    }

    private GradientDrawable circle(int fillColor) {
        GradientDrawable drawable = new GradientDrawable();
        drawable.setShape(GradientDrawable.OVAL);
        drawable.setColor(fillColor);
        return drawable;
    }

    private int tint(int base, int alpha255) {
        return Color.argb(alpha255, Color.red(base), Color.green(base), Color.blue(base));
    }

    private TextView pill(String label, int fillColor, int textColor) {
        TextView pill = new TextView(context);
        pill.setText(label);
        pill.setTextColor(textColor);
        pill.setTextSize(9);
        pill.setTypeface(Typeface.DEFAULT_BOLD);
        pill.setGravity(Gravity.CENTER);
        pill.setBackground(fill(10, fillColor));
        pill.setPadding(dp(9), dp(5), dp(9), dp(5));
        pill.setClickable(true);
        pill.setFocusable(true);
        return pill;
    }

    private TextView iconPill(String glyph, int fillColor, int textColor) {
        TextView pill = new TextView(context);
        pill.setText(glyph);
        pill.setTextColor(textColor);
        pill.setTextSize(13);
        pill.setTypeface(Typeface.DEFAULT_BOLD);
        pill.setGravity(Gravity.CENTER);
        pill.setBackground(fill(999, fillColor));
        pill.setClickable(true);
        pill.setFocusable(true);
        return pill;
    }

    private TextView text(String label, float sizeSp, int color) {
        TextView view = new TextView(context);
        view.setText(label);
        view.setTextColor(color);
        view.setTextSize(sizeSp);
        return view;
    }

    private TextView text(String label, float sizeSp, int color, boolean bold) {
        TextView view = text(label, sizeSp, color);
        if (bold) view.setTypeface(Typeface.DEFAULT_BOLD);
        return view;
    }

    private int dp(float value) {
        return Math.max(1, Math.round(TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP, value, context.getResources().getDisplayMetrics()
        )));
    }

    private static int clamp(int value, int min, int max) {
        return Math.max(min, Math.min(max, value));
    }

    // ------------------------------------------------------------------ data helpers

    private String chatTitle(WearSnapshotStore.Chat chat) {
        return TextUtils.isEmpty(chat.title) ? "Untitled chat" : chat.title;
    }

    private String statusLabel(WearSnapshotStore.Chat chat) {
        return statusLabelText(chat.status);
    }

    /** Same labels as the web agent live-state presentation (Working, Waiting for you, …). */
    private String statusLabelText(String status) {
        String normalized = status == null ? "" : status.toLowerCase(Locale.US);
        switch (normalized) {
            case "running":
            case "active":
                return "Working";
            case "waiting":
            case "needs_input":
            case "pending":
                return "Waiting for you";
            case "blocked":
                return "Blocked";
            case "queued":
                return "Queued";
            case "halted":
                return "Work paused";
            case "completed":
                return "Done";
            case "interrupted":
                return "Stopped";
            case "error":
            case "failed":
                return "Needs attention";
            default:
                return "Idle";
        }
    }

    private List<WearSnapshotStore.Chat> matches(List<WearSnapshotStore.Chat> chats) {
        if ("all".equals(chatsFilter)) return chats;
        List<WearSnapshotStore.Chat> result = new ArrayList<>();
        for (WearSnapshotStore.Chat chat : chats) {
            if (matches(chat, chatsFilter)) result.add(chat);
        }
        return result;
    }

    private List<WearRequestStore.Entry> pendingOnly(List<WearRequestStore.Entry> entries) {
        List<WearRequestStore.Entry> pending = new ArrayList<>();
        for (WearRequestStore.Entry entry : entries) {
            if (entry.isPending()) pending.add(entry);
        }
        return pending;
    }

    private int pendingCount(List<WearRequestStore.Entry> entries) {
        return pendingOnly(entries).size();
    }

    private Date parseDate(String raw) {
        Long parsed = parseTimestamp(raw);
        return new Date(parsed == null ? 0L : parsed);
    }

    /** Best-effort ISO-8601 parser; returns epoch millis or null. */
    private static Long parseTimestamp(String raw) {
        if (raw == null || raw.isEmpty()) return null;
        String[] patterns = {
            "yyyy-MM-dd'T'HH:mm:ss.SSS'Z'",
            "yyyy-MM-dd'T'HH:mm:ss'Z'",
            "yyyy-MM-dd'T'HH:mm:ss.SSSXXX",
            "yyyy-MM-dd'T'HH:mm:ssXXX",
            "yyyy-MM-dd HH:mm:ss"
        };
        for (String pattern : patterns) {
            try {
                SimpleDateFormat format = new SimpleDateFormat(pattern, Locale.US);
                format.setTimeZone(TimeZone.getTimeZone("UTC"));
                return format.parse(raw).getTime();
            } catch (ParseException ignored) {
            }
        }
        return null;
    }

    private String rightAge(String iso) {
        Long epoch = parseTimestamp(iso);
        if (epoch == null) return "";
        return relativeSince(epoch);
    }

    /** Mirrors the web row's formatAgo: "just now", "5m ago", "2h ago", then a date. */
    private String relativeSince(long epochMillis) {
        long delta = Math.max(0, System.currentTimeMillis() - epochMillis);
        long minutes = delta / 60000L;
        if (minutes < 1) return "just now";
        if (minutes < 60) return minutes + "m ago";
        long hours = minutes / 60;
        if (hours < 24) return hours + "h ago";
        return new SimpleDateFormat("MM/dd", Locale.US).format(new Date(epochMillis));
    }

    private String shortTime(String iso) {
        Long epoch = parseTimestamp(iso);
        if (epoch == null) return "";
        return new SimpleDateFormat("HH:mm", Locale.US).format(new Date(epoch));
    }

    private String tapToRefresh() {
        return "tap to refresh";
    }
}
