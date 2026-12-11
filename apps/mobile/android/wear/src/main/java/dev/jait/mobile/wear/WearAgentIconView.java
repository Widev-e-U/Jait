package dev.jait.mobile.wear;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RectF;
import android.view.View;
import androidx.core.graphics.PathParser;
import java.util.List;

/**
 * Native drawing of the web agent creature ({@code AgentAvatar} in
 * apps/web/src/components/manager/agent-avatar.tsx): one of ten colored
 * blob bodies chosen by the agent's avatar key (persona name or legacy
 * emoji), with eyes, mouth, and — while running — the spinner ring plus
 * lightning badge. Keeping the same index tables means the same agent
 * wears the same colors/body on the wrist as in the chat panel.
 *
 * <p>With no avatar key it draws the plain-chat fallback (a filled circle
 * with message lines, mirroring the web row's chat icon slot), and with a
 * member list it draws up to three overlapping mini creatures, mirroring
 * the web team avatar.
 */
final class WearAgentIconView extends View {
    private static final String[] AVATAR_NAMES = {
        "Nova", "Atlas", "Pixel", "Orbit", "Echo", "Sage", "Bolt", "Muse", "Scout", "Cosmo"
    };
    private static final String[] LEGACY_AVATARS = {
        "\uD83E\uDD8A", "\uD83E\uDD89", "\uD83D\uDC3C", "\uD83E\uDD81", "\uD83D\uDC3B",
        "\uD83E\uDD8B", "\uD83C\uDF3F", "\u2B50", "\uD83C\uDFA8", "\uD83E\uDDED"
    };
    private static final int[] COLORS = {
        0xFFA78BFA, 0xFF60A5FA, 0xFFFB7185, 0xFF2DD4BF, 0xFFFBBF24,
        0xFF86EFAC, 0xFFFB923C, 0xFFE879F9, 0xFF38BDF8, 0xFFC4B5FD
    };
    private static final String[] BODIES = {
        "M18 42 Q12 20 32 20 Q35 8 45 19 Q68 9 76 31 Q89 51 73 72 Q49 85 26 72 Q13 63 18 42Z",
        "M22 30 Q20 12 32 17 L41 25 Q50 21 59 25 L69 15 Q81 12 76 33 Q90 68 69 77 Q48 86 28 75 Q10 64 22 30Z",
        "M19 43 Q10 27 26 23 Q26 9 40 17 Q51 6 61 20 Q83 15 80 39 Q94 58 76 75 Q51 87 27 74 Q9 62 19 43Z",
        "M17 51 Q15 28 33 24 Q45 10 59 23 Q84 23 82 51 Q82 80 50 81 Q18 81 17 51Z",
        "M22 35 L25 15 Q37 15 40 28 Q49 24 58 28 Q62 13 74 16 L77 38 Q86 66 68 77 Q47 86 29 75 Q14 61 22 35Z"
    };
    private static final String ARMS = "M25 57 Q18 51 17 60 M75 57 Q83 51 84 60";
    private static final String[] MOUTHS = {
        "M43 62 Q50 69 57 62",
        "M46 63 Q50 66 54 63",
        "M44 62 Q50 66 56 62"
    };
    private static final String HORN = "M44 25 Q49 17 55 25";
    private static final String BOLT = "M80 70 L75 78 H80 L78 84 L84 76 H79Z";
    private static final int INK = 0xFF243047;

    private final String avatar;
    private final List<String> memberAvatars;
    private final boolean running;

    private final Paint fillPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint strokePaint = new Paint(Paint.ANTI_ALIAS_FLAG);

    WearAgentIconView(Context context, String avatar, List<String> memberAvatars, boolean running) {
        super(context);
        this.avatar = avatar == null ? "" : avatar;
        this.memberAvatars = memberAvatars;
        this.running = running;
        setContentDescription("Agent");
    }

    /** Index into the shared persona table; unknown keys render as the first creature. */
    static int avatarIndex(String avatar) {
        if (avatar == null || avatar.isEmpty()) return 0;
        for (int index = 0; index < LEGACY_AVATARS.length; index++) {
            if (LEGACY_AVATARS[index].equals(avatar)) return index;
        }
        for (int index = 0; index < AVATAR_NAMES.length; index++) {
            if (AVATAR_NAMES[index].equals(avatar)) return index;
        }
        return 0;
    }

    static int colorForIndex(int index) {
        int normalized = ((index % COLORS.length) + COLORS.length) % COLORS.length;
        return COLORS[normalized];
    }

    @Override
    protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        int size = Math.min(getWidth(), getHeight());
        if (size <= 0) return;
        if (memberAvatars != null && memberAvatars.size() > 1) {
            drawTeam(canvas, size);
        } else if (!avatar.isEmpty() || (memberAvatars != null && memberAvatars.size() == 1)) {
            String key = avatar.isEmpty() ? memberAvatars.get(0) : avatar;
            drawCreature(canvas, avatarIndex(key), new RectF(0, 0, size, size), running, true);
        } else {
            drawFallback(canvas, size);
        }
    }

    private void drawTeam(Canvas canvas, int size) {
        int count = Math.min(3, memberAvatars.size());
        float creatureSize = size * 0.68f;
        for (int index = count - 1; index >= 0; index--) {
            float left = index * (size - creatureSize) / Math.max(1, count - 1);
            RectF bounds = new RectF(left, (size - creatureSize) / 2f, left + creatureSize, (size + creatureSize) / 2f);
            drawCreature(canvas, avatarIndex(memberAvatars.get(index)), bounds, false, false);
        }
        if (running) drawRunningRing(canvas, new RectF(0, 0, size, size), WearTheme.success(getContext()));
    }

    private void drawCreature(Canvas canvas, int index, RectF bounds, boolean creatureRunning, boolean stateBadge) {
        int color = colorForIndex(index);
        canvas.save();
        canvas.translate(bounds.left, bounds.top);
        float scale = Math.min(bounds.width(), bounds.height()) / 100f;
        canvas.scale(scale, scale);

        // Ground shadow.
        fillPaint.setStyle(Paint.Style.FILL);
        fillPaint.setColor(color);
        fillPaint.setAlpha(36);
        canvas.drawOval(26, 83, 74, 91, fillPaint);
        fillPaint.setAlpha(255);

        Path body = parsePath(BODIES[index % BODIES.length]);
        if (body != null) {
            fillPaint.setColor(color);
            canvas.drawPath(body, fillPaint);
            strokePaint.setStyle(Paint.Style.STROKE);
            strokePaint.setColor(color);
            strokePaint.setStrokeWidth(8);
            strokePaint.setStrokeCap(Paint.Cap.ROUND);
            Path arms = parsePath(ARMS);
            if (arms != null) canvas.drawPath(arms, strokePaint);
        } else {
            fillPaint.setColor(color);
            canvas.drawOval(14, 14, 86, 86, fillPaint);
        }

        // Eyes: white sclera with dark pupils, gaze alternating by creature.
        fillPaint.setColor(Color.WHITE);
        canvas.drawOval(31, 37, 45, 55, fillPaint);
        canvas.drawOval(55, 37, 69, 55, fillPaint);
        fillPaint.setColor(INK);
        float pupilOffset = index % 2 == 0 ? -1 : 1;
        canvas.drawOval(38 + pupilOffset - 3, 42.5f, 38 + pupilOffset + 3, 51.5f, fillPaint);
        canvas.drawOval(62 + pupilOffset - 3, 42.5f, 62 + pupilOffset + 3, 51.5f, fillPaint);

        strokePaint.setStyle(Paint.Style.STROKE);
        strokePaint.setColor(INK);
        strokePaint.setStrokeWidth(2.5f);
        strokePaint.setStrokeCap(Paint.Cap.ROUND);
        Path mouth = parsePath(MOUTHS[index % MOUTHS.length]);
        if (mouth != null) canvas.drawPath(mouth, strokePaint);
        if (index >= 5) {
            strokePaint.setAlpha(128);
            Path horn = parsePath(HORN);
            if (horn != null) canvas.drawPath(horn, strokePaint);
            strokePaint.setAlpha(255);
        }
        canvas.restore();

        if (creatureRunning) {
            drawRunningRing(canvas, bounds, color);
            if (stateBadge) drawStateBadge(canvas, bounds);
        }
    }

    private void drawRunningRing(Canvas canvas, RectF bounds, int color) {
        float inset = bounds.width() * 0.03f;
        RectF ring = new RectF(
            bounds.left + inset, bounds.top + inset,
            bounds.right - inset, bounds.bottom - inset
        );
        strokePaint.setStyle(Paint.Style.STROKE);
        strokePaint.setStrokeCap(Paint.Cap.ROUND);
        strokePaint.setColor(color);
        strokePaint.setAlpha(70);
        strokePaint.setStrokeWidth(Math.max(1.5f, bounds.width() * 0.06f));
        canvas.drawArc(ring, -90, 360, false, strokePaint);
        strokePaint.setAlpha(255);
        strokePaint.setStrokeWidth(Math.max(1.5f, bounds.width() * 0.07f));
        // Same 86/209 sweep share as the web spinner dash.
        canvas.drawArc(ring, -90, 360f * 86f / 209f, false, strokePaint);
    }

    private void drawStateBadge(Canvas canvas, RectF bounds) {
        float scale = Math.min(bounds.width(), bounds.height()) / 100f;
        canvas.save();
        canvas.translate(bounds.left, bounds.top);
        canvas.scale(scale, scale);
        fillPaint.setStyle(Paint.Style.FILL);
        fillPaint.setColor(INK);
        canvas.drawCircle(79, 77, 11, fillPaint);
        strokePaint.setStyle(Paint.Style.STROKE);
        strokePaint.setColor(Color.WHITE);
        strokePaint.setStrokeWidth(2);
        canvas.drawCircle(79, 77, 11, strokePaint);
        fillPaint.setColor(Color.WHITE);
        Path bolt = parsePath(BOLT);
        if (bolt != null) canvas.drawPath(bolt, fillPaint);
        canvas.restore();
    }

    private void drawFallback(Canvas canvas, int size) {
        float radius = size / 2f;
        fillPaint.setStyle(Paint.Style.FILL);
        fillPaint.setColor(WearTheme.card(getContext()));
        canvas.drawCircle(radius, radius, radius - 1, fillPaint);
        strokePaint.setStyle(Paint.Style.STROKE);
        strokePaint.setColor(WearTheme.mutedForeground(getContext()));
        strokePaint.setStrokeWidth(Math.max(1.5f, size * 0.07f));
        strokePaint.setStrokeCap(Paint.Cap.ROUND);
        float left = size * 0.3f;
        float right = size * 0.7f;
        canvas.drawLine(left, size * 0.38f, right, size * 0.38f, strokePaint);
        canvas.drawLine(left, size * 0.52f, size * 0.62f, size * 0.52f, strokePaint);
        canvas.drawLine(left, size * 0.66f, size * 0.55f, size * 0.66f, strokePaint);
        if (running) drawRunningRing(canvas, new RectF(0, 0, size, size), WearTheme.success(getContext()));
    }

    private static Path parsePath(String pathData) {
        try {
            return PathParser.createPathFromPathData(pathData);
        } catch (RuntimeException ignored) {
            return null;
        }
    }
}
