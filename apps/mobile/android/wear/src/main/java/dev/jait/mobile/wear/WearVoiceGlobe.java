package dev.jait.mobile.wear;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.os.SystemClock;
import android.view.View;
import java.util.ArrayList;
import java.util.List;

/** Native counterpart of web's voice-wireframe.tsx, redrawn only during a visible Jait call. */
final class WearVoiceGlobe extends View {
    private static final int COUNT = 128;
    private static final float[] X = new float[COUNT], Y = new float[COUNT], Z = new float[COUNT];
    private static final List<int[]> EDGES = new ArrayList<>();
    private static final double TILT_COS = Math.cos(0.48), TILT_SIN = Math.sin(0.48);

    static {
        double angle = Math.PI * (3 - Math.sqrt(5));
        for (int i = 0; i < COUNT; i++) {
            Y[i] = 1 - 2f * i / (COUNT - 1);
            double radius = Math.sqrt(1 - Y[i] * Y[i]);
            X[i] = (float) (radius * Math.cos(i * angle));
            Z[i] = (float) (radius * Math.sin(i * angle));
            for (int j = 0; j < i; j++) {
                float dx = X[i] - X[j], dy = Y[i] - Y[j], dz = Z[i] - Z[j];
                if (dx * dx + dy * dy + dz * dz < 0.18f) EDGES.add(new int[]{i, j});
            }
        }
    }

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final float[] x = new float[COUNT], y = new float[COUNT], depth = new float[COUNT];
    private final long started = SystemClock.uptimeMillis();
    private final int[] colors;
    private final float speed, pulse;
    private final int period;

    WearVoiceGlobe(Context context, WearVoiceCall.Phase phase) {
        super(context);
        setContentDescription("Jait voice globe");
        switch (phase) {
            case LISTENING:
                colors = new int[]{0xff225464, 0xff3695a9, 0xff7ed8e2};
                speed = 0.00056f; pulse = 0.16f; period = 2300;
                break;
            case THINKING:
                colors = new int[]{0xff443d72, 0xff796bc6, 0xffc2b6fd};
                speed = 0.00105f; pulse = 0.24f; period = 1200;
                break;
            case SPEAKING:
                colors = new int[]{0xff233d86, 0xff477fda, 0xff9cd4ff};
                speed = 0.00065f; pulse = 0.20f; period = 1000;
                break;
            default:
                colors = new int[]{0xff2d4376, 0xff557cce, 0xffa3c2ff};
                speed = 0.0021f; pulse = 0.46f; period = 850;
        }
    }

    @Override protected void onDraw(Canvas canvas) {
        boolean animate = isShown() && ValueAnimator.areAnimatorsEnabled();
        long elapsed = animate ? SystemClock.uptimeMillis() - started : 0;
        double angle = 0.6 + elapsed * speed;
        double cos = Math.cos(angle), sin = Math.sin(angle);
        double level = animate ? pulse * (0.5 + 0.5 * Math.sin(2 * Math.PI * elapsed / period)) : 0;
        float unit = Math.min(getWidth(), getHeight()) / 210f;
        for (int i = 0; i < COUNT; i++) {
            double px = X[i] * cos + Z[i] * sin;
            double pz = Z[i] * cos - X[i] * sin;
            double py = Y[i] * TILT_COS - pz * TILT_SIN;
            depth[i] = (float) (Y[i] * TILT_SIN + pz * TILT_COS);
            double ripple = Math.sin(Y[i] * 8 + X[i] * 4 - elapsed / 90.0)
                + 0.45 * Math.sin(Z[i] * 9 + elapsed / 140.0);
            double radius = unit * (87 + level * (10 + ripple * 8)) * (1 + depth[i] * 0.1);
            x[i] = getWidth() / 2f + (float) (px * radius);
            y[i] = getHeight() / 2f - (float) (py * radius);
        }
        paint.setStrokeWidth(1.8f * unit);
        for (int band = 0; band < colors.length; band++) {
            paint.setColor(colors[band]);
            for (int[] edge : EDGES) {
                int a = edge[0], b = edge[1];
                float z = (depth[a] + depth[b]) * 0.5f;
                if ((z < -0.15f ? 0 : z < 0.48f ? 1 : 2) == band)
                    canvas.drawLine(x[a], y[a], x[b], y[b], paint);
            }
        }
        for (int i = 0; i < COUNT; i++) {
            if (depth[i] >= -0.15f) canvas.drawCircle(x[i], y[i], (2.4f + depth[i]) * unit, paint);
        }
        if (animate) postInvalidateDelayed(42);
    }
}
