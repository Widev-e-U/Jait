package dev.jait.mobile.wear;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import androidx.wear.widget.BoxInsetLayout;
import java.text.ParseException;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.TimeZone;

/**
 * Every screen of the watch app, rendered imperatively with plain widgets in the Jait
 * design language (see {@link WearTheme}):
 *
 * <ul>
 *   <li>{@link #buildHome} — the Dec 8 fixed home: logo, Record/Live talk tools, Recent
 *       (max ten, agent icons), Projects, Personal chats, inbox/all-chats rows, Settings.</li>
 *   <li>{@link #buildChats} — chat index with All/Running/Waiting filter pills.</li>
 *   <li>{@link #buildChat} — a chat transcript rendered as borderless message bubbles.</li>
 *   <li>{@link #buildRequests} — the agent inbox (questions that need a reply).</li>
 * </ul>
 *
 * Design rules: no hairline borders (everything is a subtle fill), centered content, and a
 * near-black dark palette. Everything sits inside a {@link BoxInsetLayout} with
 * {@code BOX_ALL} so headers, trailing buttons and footers clear the curved bezel of round
 * watch faces — this is what keeps the top-right controls fully visible.
 */
public final class WearDashboardView {
    private static final int MAX_CHATS_PER_PAGE = 4;
    /** Chat-panel parity: Recent never shows more than ten rows. */
    private static final int MAX_RECENT_ROWS = 10;
    /** Home Personal chats section cap (the phone caps its payload the same way). */
    private static final int MAX_PERSONAL_ROWS = 6;
    private static final int MAX_MESSAGES_PER_PAGE = 3;
    private static final int MAX_REQUESTS_PER_PAGE = 2;

    private static final String[] FILTERS = {"all", "running", "waiting"};

    /** Chat-list filter, process-wide so it survives activity re-renders. */
    private static String sFilter = "all";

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

        void onOpenProject(WearSnapshotStore.ProjectGroup project);

        void onThemeMode(String mode);
    }

    public WearDashboardView(Context context) {
        this.context = context;
        this.listener = null;
    }

    // ------------------------------------------------------------------ home dashboard

    /**
     * The Dec 8 fixed home, one scrolling round list: Jait logo, Record and
     * Live talk tools, Recent (chat-panel mirror, max ten, agent icons),
     * Projects, Personal chats, then the native inbox/all-chats rows and
     * Settings. Sections the payload does not carry yet are omitted whole
     * rather than rendered as dead placeholders.
     */
    public View buildHome(
        WearSnapshotStore.Snapshot snapshot,
        List<WearRequestStore.Entry> entries,
        Listener listener
    ) {
        this.listener = listener;

        LinearLayout body = root();
        body.addView(logoMark(), layoutWrap(0, 6, 0, 2));

        if (!snapshot.connected) {
            body.addView(centeredNote("Not connected \u2014 open Jait on your phone", 10),
                layoutMatch(0, 2, 0, 2));
        }

        body.addView(toolRow(), layoutMatch(0, 4, 0, 2));

        body.addView(sectionTitle("Recent"));
        if (!snapshot.recent.isEmpty()) {
            // The phone sends the chat-panel Recent list (promoted working
            // agents first, then recency, capped at ten) with agent icons.
            int limit = Math.min(MAX_RECENT_ROWS, snapshot.recent.size());
            for (int index = 0; index < limit; index++) {
                body.addView(recentCard(snapshot.recent.get(index), snapshot), layoutMatch(0, 3, 0, 3));
            }
        } else if (!snapshot.chats.isEmpty()) {
            // Cached snapshot from before Recent existed: fall back to the
            // newest synced thread chats so the section never goes blank.
            List<WearSnapshotStore.Chat> recent = sortedByUpdated(snapshot.chats);
            for (int index = 0; index < Math.min(3, recent.size()); index++) {
                body.addView(chatCard(recent.get(index)), layoutMatch(0, 3, 0, 3));
            }
        } else {
            body.addView(centeredNote("No chats yet.\nOpen Jait on your phone.", 11),
                layoutMatch(0, 4, 0, 2));
        }

        if (!snapshot.projects.isEmpty()) {
            body.addView(sectionTitle("Projects"));
            for (WearSnapshotStore.ProjectGroup project : snapshot.projects) {
                body.addView(projectRow(project), layoutMatch(0, 3, 0, 3));
            }
        }

        if (!snapshot.personal.isEmpty()) {
            body.addView(sectionTitle("Personal chats"));
            int limit = Math.min(MAX_PERSONAL_ROWS, snapshot.personal.size());
            for (int index = 0; index < limit; index++) {
                body.addView(recentCard(snapshot.personal.get(index), snapshot), layoutMatch(0, 3, 0, 3));
            }
        }

        int pending = pendingCount(entries);
        body.addView(navRow(R.drawable.ic_bell, "Agent inbox",
            pending > 0 ? String.valueOf(pending) : "", view -> listener.onRequests()),
            layoutMatch(0, 8, 0, 3));
        body.addView(navRow(R.drawable.ic_chat, "All chats",
            String.valueOf(snapshot.chats.size()), view -> listener.onChats()),
            layoutMatch(0, 3, 0, 3));
        body.addView(navRow(R.drawable.ic_settings, "Settings", "", view -> listener.onSettings()),
            layoutMatch(0, 3, 0, 3));

        TextView refresh = footer(tapToRefresh(), view -> listener.onRefresh());
        body.addView(refresh, layoutMatch(0, 2, 0, 2));

        return wrap(body, null);
    }

    // ------------------------------------------------------------------ project chats

    /** A project's chats: the same Recent-style rows, opened in place. */
    public View buildProjectChats(
        WearSnapshotStore.ProjectGroup project,
        WearSnapshotStore.Snapshot snapshot,
        Listener listener
    ) {
        this.listener = listener;

        LinearLayout body = root();
        body.addView(screenHeader(project.title, v -> listener.onHome()), layoutMatch(0, 10, 0, 8));

        if (project.entries.isEmpty()) {
            body.addView(centeredNote("No chats yet.", 11), layoutMatch(0, 16, 0, 4));
        } else {
            body.addView(sectionTitle("Chats"));
            int limit = Math.min(MAX_RECENT_ROWS, project.entries.size());
            for (int index = 0; index < limit; index++) {
                body.addView(recentCard(project.entries.get(index), snapshot), layoutMatch(0, 3, 0, 3));
            }
        }
        return wrap(body, null);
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

        return wrap(body, null);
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

    // ------------------------------------------------------------------ tools (not yet native)

    /**
     * Record meeting / Live talk tools. The Dec 8 design puts them on the
     * home; the native recording and voice-call features behind them are
     * tracked follow-ups, so each tool opens an honest explanation screen
     * instead of pretending to work.
     */
    public View buildRecordInfo(Listener listener) {
        return buildToolInfo(R.drawable.ic_mic, "Record meeting",
            "Meeting recording from your watch isn\u2019t available yet. "
                + "Start a recording from Jait on your phone for now.",
            listener);
    }

    public View buildLiveTalkInfo(Listener listener) {
        return buildToolInfo(R.drawable.ic_phone, "Live talk",
            "Live talk from your watch isn\u2019t available yet. "
                + "Open Jait on your phone or the web to talk live.",
            listener);
    }

    private View buildToolInfo(int iconRes, String title, String message, Listener listener) {
        this.listener = listener;

        LinearLayout body = root();
        body.addView(screenHeader(title, v -> listener.onHome()), layoutMatch(0, 10, 0, 8));
        body.addView(iconView(iconRes, WearTheme.primary(context), 36), layoutWrap(0, 24, 0, 0));
        TextView titleView = text(title, 13, WearTheme.foreground(context), true);
        titleView.setGravity(Gravity.CENTER);
        body.addView(titleView, layoutMatch(0, 10, 0, 0));
        TextView note = text(message, 10, WearTheme.mutedForeground(context));
        note.setGravity(Gravity.CENTER);
        note.setLineSpacing(0, 1.25f);
        note.setPadding(dp(24), dp(8), dp(24), 0);
        body.addView(note, layoutMatch(0, 0, 0, 0));
        return wrap(body, null);
    }

    // ------------------------------------------------------------------ chat index

    public View buildChats(WearSnapshotStore.Snapshot snapshot, int page, Listener listener) {
        this.listener = listener;

        LinearLayout body = root();
        body.addView(screenHeader("Chats", v -> listener.onHome()), layoutMatch(0, 10, 0, 8));
        body.addView(filterBar(), layoutWrap(0, 0, 0, 10));

        List<WearSnapshotStore.Chat> chats = matches(sortedByUpdated(snapshot.chats));
        int pageCount = Math.max(1, (chats.size() + MAX_CHATS_PER_PAGE - 1) / MAX_CHATS_PER_PAGE);
        int safePage = clamp(page, 0, pageCount - 1);

        if (chats.isEmpty()) {
            body.addView(centeredNote("all".equals(sFilter) ? "No chats synced yet." : "No " + sFilter + " chats.", 11),
                layoutMatch(0, 16, 0, 4));
        } else {
            body.addView(sectionTitle("Updated"));
            int start = safePage * MAX_CHATS_PER_PAGE;
            for (int index = start; index < chats.size() && index < start + MAX_CHATS_PER_PAGE; index++) {
                body.addView(chatCard(chats.get(index)), layoutMatch(0, 6, 0, 6));
            }
        }
        body.addView(pageNav(safePage, pageCount, "chats"), layoutWrap(0, 8, 0, 2));
        return wrap(body, null);
    }

    // ------------------------------------------------------------------ chat transcript

    public View buildChat(WearSnapshotStore.Chat chat, int page, Listener listener) {
        this.listener = listener;

        LinearLayout body = root();
        body.addView(screenHeader(chat.title, v -> listener.onChats()), layoutMatch(0, 10, 0, 8));
        body.addView(chatStatusRow(chat), layoutMatch(0, 0, 0, 10));

        int total = chat.messages.size();
        int pageCount = Math.max(1, (total + MAX_MESSAGES_PER_PAGE - 1) / MAX_MESSAGES_PER_PAGE);
        // page counts back from the newest message: 0 = latest page.
        int safePage = clamp(page, 0, pageCount - 1);
        int end = total - safePage * MAX_MESSAGES_PER_PAGE;
        int start = Math.max(0, end - MAX_MESSAGES_PER_PAGE);

        if (total == 0) {
            body.addView(centeredNote("No messages yet.", 10), layoutMatch(0, 14, 0, 4));
        }
        for (int index = start; index < end; index++) {
            body.addView(messageBubble(chat.messages.get(index)), layoutMatch(0, 0, 0, 8));
        }

        if (safePage == 0 && "running".equals(chat.status)) {
            body.addView(typingPill(), layoutWrap(0, 2, 0, 6));
        }
        body.addView(newerOlderNav(safePage, pageCount, total), layoutWrap(0, 2, 0, 2));
        return wrap(body, null);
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
        return wrap(body, null);
    }

    // ------------------------------------------------------------------ home widgets

    /** Centered Jait logo mark (Dec 8: logo, not a "Jait" text title). */
    private View logoMark() {
        ImageView logo = iconView(R.drawable.ic_jait_mark, WearTheme.foreground(context), 22);
        logo.setContentDescription("Jait");
        return logo;
    }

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

    /** Record | Live talk tools row (Live talk carries the primary tint). */
    private LinearLayout toolRow() {
        LinearLayout tools = row();
        LinearLayout record = toolButton(R.drawable.ic_mic, "Record",
            WearTheme.card(context), WearTheme.foreground(context));
        record.setOnClickListener(v -> listener.onRecord());
        // Dec 8 prototype: Record/Live talk grid is 0.9fr/1.1fr, gap 4px.
        LinearLayout.LayoutParams recordParams = new LinearLayout.LayoutParams(
            0, ViewGroup.LayoutParams.WRAP_CONTENT, 0.9f);
        recordParams.setMargins(0, 0, dp(2), 0);
        tools.addView(record, recordParams);

        LinearLayout liveTalk = toolButton(R.drawable.ic_phone, "Live talk",
            WearTheme.logoBackground(context), WearTheme.primary(context));
        liveTalk.setOnClickListener(v -> listener.onLiveTalk());
        LinearLayout.LayoutParams liveTalkParams = new LinearLayout.LayoutParams(
            0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.1f);
        liveTalkParams.setMargins(dp(2), 0, 0, 0);
        tools.addView(liveTalk, liveTalkParams);
        return tools;
    }

    private LinearLayout toolButton(int iconRes, String label, int fillColor, int textColor) {
        LinearLayout button = new LinearLayout(context);
        button.setOrientation(LinearLayout.HORIZONTAL);
        button.setGravity(Gravity.CENTER);
        button.setBackground(fill(22, fillColor));
        // Prototype .home-tool padding is 0 4px: inside the round-face inset
        // the wider Live talk pill has no room for 10dp side padding.
        button.setPadding(dp(4), dp(11), dp(4), dp(11));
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

    /** Project row: folder icon, title, chat count, chevron (prototype row). */
    private LinearLayout projectRow(final WearSnapshotStore.ProjectGroup project) {
        LinearLayout rowView = card(24, 10);
        View icon = iconView(R.drawable.ic_folder, WearTheme.mutedForeground(context), 18);
        iconMargins(icon, 0, 0, 8, 0);
        rowView.addView(icon);
        TextView title = text(
            TextUtils.isEmpty(project.title) ? "Untitled project" : project.title,
            11, WearTheme.foreground(context), true);
        title.setMaxLines(1);
        title.setEllipsize(TextUtils.TruncateAt.END);
        rowView.addView(title, stretch());
        int count = project.entries.size();
        rowView.addView(text(count + (count == 1 ? " chat" : " chats"), 9, WearTheme.mutedForeground(context)));
        rowView.addView(chevron());
        rowView.setOnClickListener(v -> listener.onOpenProject(project));
        return rowView;
    }

    /** Plain prototype row for the existing native screens (inbox, all chats, settings). */
    private LinearLayout navRow(int iconRes, String label, String rightText, View.OnClickListener onClick) {
        LinearLayout rowView = card(24, 10);
        View icon = iconView(iconRes, WearTheme.mutedForeground(context), 18);
        iconMargins(icon, 0, 0, 8, 0);
        rowView.addView(icon);
        TextView title = text(label, 11, WearTheme.foreground(context), true);
        title.setMaxLines(1);
        title.setEllipsize(TextUtils.TruncateAt.END);
        rowView.addView(title, stretch());
        if (!TextUtils.isEmpty(rightText)) {
            rowView.addView(text(rightText, 10, WearTheme.primary(context), true));
        }
        rowView.addView(chevron());
        rowView.setOnClickListener(onClick);
        return rowView;
    }

    private LinearLayout chatStatusRow(WearSnapshotStore.Chat chat) {
        LinearLayout rowView = card(12, 8);
        rowView.addView(chatIcon(chat.avatar, "running".equalsIgnoreCase(chat.status)), iconParams());
        TextView status = text(statusLabel(chat), 9, WearTheme.mutedForeground(context));
        rowView.addView(status, stretch());
        rowView.addView(text(shortTime(chat.updatedAt), 8, WearTheme.mutedForeground(context)));
        return rowView;
    }

    // ------------------------------------------------------------------ cards

    private LinearLayout chatCard(final WearSnapshotStore.Chat chat) {
        LinearLayout card = card(24, 10);
        card.addView(chatIcon(chat.avatar, "running".equalsIgnoreCase(chat.status)), iconParams());

        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);

        LinearLayout top = row();
        TextView title = text(chatTitle(chat), 11, WearTheme.foreground(context), true);
        title.setMaxLines(1);
        title.setEllipsize(TextUtils.TruncateAt.END);
        top.addView(title, stretch());
        top.addView(text(rightAge(chat.updatedAt), 8, WearTheme.mutedForeground(context)));
        column.addView(top);

        LinearLayout bottom = row();
        bottom.setPadding(0, dp(2), 0, 0);
        TextView status = text(statusLabel(chat), 9, statusColor(chat.status));
        bottom.addView(status, stretch());
        column.addView(bottom);

        card.addView(column, stretch());
        card.addView(chevron());
        card.setOnClickListener(v -> listener.onOpenChat(chat));
        return card;
    }

    /** Recent row mirroring the web SessionRow: agent icon left, name, status, time right. */
    private LinearLayout recentCard(final WearSnapshotStore.RecentEntry entry, final WearSnapshotStore.Snapshot snapshot) {
        LinearLayout card = card(24, 10);
        card.addView(recentIcon(entry), iconParams());

        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);

        LinearLayout top = row();
        TextView title = text(
            TextUtils.isEmpty(entry.title) ? "Untitled session" : entry.title,
            11, WearTheme.foreground(context), true
        );
        title.setMaxLines(1);
        title.setEllipsize(TextUtils.TruncateAt.END);
        top.addView(title, stretch());
        top.addView(text(rightAge(entry.updatedAt), 8, WearTheme.mutedForeground(context)));
        column.addView(top);

        LinearLayout bottom = row();
        bottom.setPadding(0, dp(2), 0, 0);
        TextView status = text(statusLabelText(entry.status), 9, statusColor(entry.status));
        bottom.addView(status, stretch());
        column.addView(bottom);

        card.addView(column, stretch());
        card.addView(chevron());
        card.setOnClickListener(v -> listener.onOpenChat(chatForEntry(entry, snapshot)));
        return card;
    }

    /**
     * The chat to open for a list entry. Project/Personal entries carry no
     * transcript in the snapshot (metadata only), so borrow the Recent
     * transcript when the same chat is in Recent; fetch-on-open over the
     * phone bridge is a follow-up.
     */
    private WearSnapshotStore.Chat chatForEntry(
        WearSnapshotStore.RecentEntry entry,
        WearSnapshotStore.Snapshot snapshot
    ) {
        WearSnapshotStore.Chat chat = entry.toChat();
        if (!chat.messages.isEmpty() || snapshot == null) return chat;
        for (WearSnapshotStore.RecentEntry recent : snapshot.recent) {
            if (recent.id.equals(entry.id) && !recent.messages.isEmpty()) {
                return new WearSnapshotStore.Chat(
                    chat.id, chat.title, chat.status, chat.providerId, chat.updatedAt,
                    recent.messages, chat.agentId, chat.agentName, chat.avatar
                );
            }
        }
        return chat;
    }

    private WearAgentIconView chatIcon(String avatar, boolean running) {
        return new WearAgentIconView(context, avatar, null, running);
    }

    private WearAgentIconView recentIcon(WearSnapshotStore.RecentEntry entry) {
        if ("room".equals(entry.kind)) {
            return new WearAgentIconView(context, "", entry.memberAvatars, entry.running);
        }
        return new WearAgentIconView(context, entry.avatar, null, entry.running);
    }

    private LinearLayout.LayoutParams iconParams() {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(dp(28), dp(28));
        params.setMargins(0, 0, dp(8), 0);
        return params;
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

    private LinearLayout messageBubble(WearSnapshotStore.Message message) {
        boolean fromUser = WearSnapshotStore.ROLE_USER.equals(message.role);

        LinearLayout holder = new LinearLayout(context);
        holder.setOrientation(LinearLayout.HORIZONTAL);

        LinearLayout bubble = new LinearLayout(context);
        bubble.setOrientation(LinearLayout.VERTICAL);
        bubble.setBackground(fill(12, fromUser ? WearTheme.userBubble(context) : WearTheme.card(context)));
        bubble.setPadding(dp(9), dp(7), dp(9), dp(7));

        TextView body = text(message.content, 10, WearTheme.foreground(context));
        body.setMaxLines(6);
        body.setLineSpacing(0, 1.12f);
        body.setEllipsize(TextUtils.TruncateAt.END);
        bubble.addView(body);

        LinearLayout.LayoutParams bubbleParams = new LinearLayout.LayoutParams(
            0, ViewGroup.LayoutParams.WRAP_CONTENT, fromUser ? 1f : 3f
        );
        if (fromUser) {
            bubbleParams.setMargins(dp(28), 0, 0, 0); // user bubble pushed right, indented
        } else {
            bubbleParams.setMargins(0, 0, dp(28), 0); // agent bubble pushed left
        }
        holder.addView(bubble, bubbleParams);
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
        titleView.setPadding(dp(34), 0, dp(34), 0);
        bar.addView(titleView, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER
        ));

        TextView backPill = iconPill("‹", WearTheme.card(context), WearTheme.foreground(context));
        backPill.setOnClickListener(back);
        bar.addView(backPill, edgeParams(Gravity.START, 0, 0, 0, 0));
        return bar;
    }

    private LinearLayout filterBar() {
        LinearLayout bar = new LinearLayout(context);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER);
        for (final String filter : FILTERS) {
            boolean selected = filter.equals(sFilter);
            TextView chip = pill(filter, selected ? WearTheme.surfaceActive(context) : WearTheme.card(context),
                selected ? WearTheme.primary(context) : WearTheme.mutedForeground(context));
            chip.setOnClickListener(v -> {
                sFilter = filter;
                listener.onChats();
            });
            bar.addView(chip, chipMargins());
        }
        return bar;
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

    /** Muted sentence-case section label (Recent, Projects, Personal chats), as in the Dec 8 design. */
    private TextView sectionTitle(String label) {
        TextView title = text(label, 10, WearTheme.mutedForeground(context), true);
        title.setPadding(dp(2), dp(10), 0, dp(3));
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
        layout.setPadding(dp(2), dp(2), dp(2), dp(12));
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

    /** Scrollable page inside BoxInsetLayout so content clears round bezels. */
    private View wrap(LinearLayout body, View overlayHeader) {
        body.setBackgroundColor(WearTheme.background(context));
        ScrollView scroll = new ScrollView(context);
        scroll.setFillViewport(true);
        scroll.setClipToPadding(false);
        scroll.setVerticalScrollBarEnabled(false);
        scroll.addView(body, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
        ));

        BoxInsetLayout box = new BoxInsetLayout(context);
        box.setBackgroundColor(WearTheme.background(context));

        BoxInsetLayout.LayoutParams scrollParams = new BoxInsetLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER
        );
        scrollParams.boxedEdges = BoxInsetLayout.LayoutParams.BOX_ALL;
        box.addView(scroll, scrollParams);

        if (overlayHeader != null) {
            BoxInsetLayout.LayoutParams headerParams = new BoxInsetLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP
            );
            headerParams.boxedEdges = BoxInsetLayout.LayoutParams.BOX_ALL;
            box.addView(overlayHeader, headerParams);
        }
        return box;
    }

    private LinearLayout row() {
        LinearLayout layout = new LinearLayout(context);
        layout.setOrientation(LinearLayout.HORIZONTAL);
        layout.setGravity(Gravity.CENTER_VERTICAL);
        return layout;
    }

    private View dot(int color) {
        View dot = new View(context);
        dot.setBackground(circle(color));
        dot.setLayoutParams(new LinearLayout.LayoutParams(dp(6), dp(6)));
        return dot;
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

    private int statusColor(String status) {
        String normalized = status == null ? "" : status.toLowerCase(Locale.US);
        switch (normalized) {
            case "running":
            case "active":
                return WearTheme.success(context);
            case "waiting":
            case "needs_input":
            case "pending":
                return WearTheme.warning(context);
            case "blocked":
            case "error":
            case "failed":
                return WearTheme.destructive(context);
            default:
                return WearTheme.mutedForeground(context);
        }
    }

    private List<WearSnapshotStore.Chat> matches(List<WearSnapshotStore.Chat> chats) {
        if ("all".equals(sFilter)) return chats;
        List<WearSnapshotStore.Chat> result = new ArrayList<>();
        for (WearSnapshotStore.Chat chat : chats) {
            if (sFilter.equalsIgnoreCase(chat.status)) result.add(chat);
        }
        return result;
    }

    private List<WearSnapshotStore.Chat> sortedByUpdated(List<WearSnapshotStore.Chat> chats) {
        List<WearSnapshotStore.Chat> copy = new ArrayList<>(chats);
        copy.sort((left, right) -> parseDate(right.updatedAt).compareTo(parseDate(left.updatedAt)));
        return copy;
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