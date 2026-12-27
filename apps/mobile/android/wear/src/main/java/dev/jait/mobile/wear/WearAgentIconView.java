package dev.jait.mobile.wear;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RectF;
import android.view.View;
import androidx.core.graphics.PathParser;
import java.io.IOException;
import java.io.InputStream;
import java.util.List;
import java.util.Locale;

/** Shared 3D portraits with native team layout, activity ring and plain chat fallback. */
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
    // A bounded cache of ten small portraits, shared across dashboard redraws.
    private static final Bitmap[] PORTRAITS = new Bitmap[AVATAR_NAMES.length];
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
        fillPaint.setFilterBitmap(true);
        if (memberAvatars != null && memberAvatars.size() > 1) {
            for (int i = 0; i < Math.min(3, memberAvatars.size()); i++) {
                loadPortrait(context, avatarIndex(memberAvatars.get(i)));
            }
        } else if (!this.avatar.isEmpty() || (memberAvatars != null && !memberAvatars.isEmpty())) {
            loadPortrait(context, avatarIndex(this.avatar.isEmpty() ? memberAvatars.get(0) : this.avatar));
        }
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

    private static void loadPortrait(Context context, int index) {
        if (PORTRAITS[index] != null) return;
        String asset = "agent-avatars/" + AVATAR_NAMES[index].toLowerCase(Locale.ROOT) + ".png";
        try (InputStream stream = context.getAssets().open(asset)) {
            PORTRAITS[index] = BitmapFactory.decodeStream(stream);
        } catch (IOException ignored) {
            // The color remains a usable identity if the packaged portrait is missing.
        }
    }

    private void drawCreature(Canvas canvas, int index, RectF bounds, boolean creatureRunning, boolean stateBadge) {
        int color = colorForIndex(index);
        Bitmap portrait = PORTRAITS[index];
        if (portrait != null) {
            canvas.drawBitmap(portrait, null, bounds, fillPaint);
        } else {
            fillPaint.setColor(color);
            canvas.drawOval(bounds, fillPaint);
        }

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
