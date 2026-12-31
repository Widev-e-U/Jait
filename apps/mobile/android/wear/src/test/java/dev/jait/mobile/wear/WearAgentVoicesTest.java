package dev.jait.mobile.wear;

import static org.junit.Assert.*;

import android.content.Context;
import android.speech.tts.TextToSpeech;
import android.speech.tts.Voice;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28)
public class WearAgentVoicesTest {
    @Test public void initialChoicesUseAllVoicesBeforeRepeatingAndSurviveReopening() {
        Context context = RuntimeEnvironment.getApplication();
        WearAgentVoices voices = new WearAgentVoices(context);
        Set<WearAgentVoices.Preset> assigned = new HashSet<>();
        for (int i = 0; i < WearAgentVoices.Preset.values().length; i++) {
            WearAgentVoices.Preset voice = voices.forAgent("person-" + i);
            assertTrue(assigned.add(voice));
            assertEquals(voice, new WearAgentVoices(context).forAgent("person-" + i));
        }
        assertNotNull(voices.forAgent("another"));
    }

    @Test public void changingOnePersonsVoiceDoesNotChangeOtherPeople() {
        Context context = RuntimeEnvironment.getApplication();
        WearAgentVoices voices = new WearAgentVoices(context);
        WearAgentVoices.Preset first = voices.forAgent("same-name-a");
        WearAgentVoices.Preset second = voices.forAgent("same-name-b");
        assertNotEquals(first, second);
        voices.save("same-name-a", second);
        assertEquals(second, new WearAgentVoices(context).forAgent("same-name-a"));
        assertEquals(second, voices.forAgent("same-name-b"));
        voices.save("same-name-b", first);
        assertEquals(second, voices.forAgent("same-name-a"));
    }

    @Test public void prioritizesLocalVoicesInCurrentLocaleAndSkipsMissingData() {
        Voice uk = new Voice("a", Locale.UK, 300, 300, false, Collections.emptySet());
        Voice us = new Voice("b", Locale.US, 300, 300, false, Collections.emptySet());
        Set<Voice> library = new HashSet<>(Arrays.asList(uk, us,
            new Voice("c", Locale.FRANCE, 300, 300, false, Collections.emptySet()),
            new Voice("d", Locale.US, 300, 300, true, Collections.emptySet()),
            new Voice("e", Locale.US, 300, 300, false,
                Collections.singleton(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED))));
        assertEquals(Arrays.asList(us, uk), WearAgentVoices.installed(library, Locale.US));
        assertEquals(Arrays.asList(uk, us), WearAgentVoices.installed(library, Locale.UK));
        assertTrue(WearAgentVoices.installed(null, Locale.US).isEmpty());
        assertTrue(WearAgentVoices.installed(library, Locale.GERMAN).isEmpty());
    }
}
