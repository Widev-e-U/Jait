package dev.jait.mobile;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.content.Context;
import android.media.RingtoneManager;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public class QuestionNotificationsTest {
    @Test public void existingSilentChannelDoesNotMuteNewQuestionAlerts() {
        Context context = RuntimeEnvironment.getApplication();
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        NotificationChannel previous = new NotificationChannel(
            "jait-agent-questions-v2", "Agent questions", NotificationManager.IMPORTANCE_HIGH
        );
        previous.setSound(null, null);
        manager.createNotificationChannel(previous);

        QuestionNotifications.ensureChannel(context);

        NotificationChannel channel = manager.getNotificationChannel(QuestionNotifications.CHANNEL_ID);
        assertNotNull(channel);
        assertEquals(NotificationManager.IMPORTANCE_HIGH, channel.getImportance());
        assertEquals(RingtoneManager.getDefaultUri(RingtoneManager.TYPE_NOTIFICATION), channel.getSound());
        assertTrue(channel.shouldVibrate());
        assertNull(manager.getNotificationChannel(previous.getId()).getSound());
    }
}
