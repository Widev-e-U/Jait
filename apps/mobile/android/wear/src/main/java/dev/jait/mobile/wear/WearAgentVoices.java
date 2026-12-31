package dev.jait.mobile.wear;

import android.content.Context;
import android.content.SharedPreferences;
import android.speech.tts.TextToSpeech;
import android.speech.tts.Voice;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.ThreadLocalRandom;

/** Voice choices belong to saved agents, regardless of which chat or call they use. */
final class WearAgentVoices {
    enum Preset {
        WARM("Warm", 0.94f, 0.96f),
        BRIGHT("Bright", 1.12f, 1.04f),
        DEEP("Deep", 0.82f, 0.94f),
        CLEAR("Clear", 1.03f, 1.00f),
        STEADY("Steady", 0.89f, 1.04f),
        SOFT("Soft", 1.08f, 0.92f),
        BRISK("Brisk", 0.98f, 1.10f),
        LIVELY("Lively", 1.18f, 1.08f);

        final String label;
        final float pitch, speed;

        Preset(String label, float pitch, float speed) {
            this.label = label;
            this.pitch = pitch;
            this.speed = speed;
        }
    }

    private final SharedPreferences preferences;

    WearAgentVoices(Context context) {
        preferences = context.getSharedPreferences("jait-agent-voices", Context.MODE_PRIVATE);
    }

    Preset forAgent(String agentId) {
        if (agentId.isEmpty()) throw new IllegalArgumentException("Expected a saved agent");
        String saved = preferences.getString(agentId, "");
        for (Preset preset : Preset.values()) if (preset.name().equals(saved)) return preset;
        // Deal from the least-used voices so new callers sound different when possible.
        int[] counts = new int[Preset.values().length];
        for (Object value : preferences.getAll().values()) {
            for (Preset preset : Preset.values()) {
                if (preset.name().equals(value)) counts[preset.ordinal()]++;
            }
        }
        List<Preset> choices = new ArrayList<>();
        int least = Integer.MAX_VALUE;
        for (Preset preset : Preset.values()) {
            int count = counts[preset.ordinal()];
            if (count < least) {
                choices.clear();
                least = count;
            }
            if (count == least) choices.add(preset);
        }
        Preset choice = choices.get(ThreadLocalRandom.current().nextInt(choices.size()));
        save(agentId, choice);
        return choice;
    }

    void save(String agentId, Preset preset) {
        if (!agentId.isEmpty()) preferences.edit().putString(agentId, preset.name()).apply();
    }

    static List<Voice> installed(Set<Voice> available, Locale language) {
        List<Voice> voices = new ArrayList<>();
        if (available == null || language == null) return voices;
        for (Voice voice : available) {
            if (voice == null || voice.isNetworkConnectionRequired()
                    || !language.getLanguage().equals(voice.getLocale().getLanguage())) continue;
            Set<String> features = voice.getFeatures();
            if (features != null && features.contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED)) continue;
            voices.add(voice);
        }
        voices.sort(Comparator.comparing((Voice v) -> !language.equals(v.getLocale()))
            .thenComparing(Voice::getName));
        return voices;
    }

    /** One instance per speech engine. Keep its original language across speaker changes. */
    static final class Playback {
        private final TextToSpeech speaker;
        private final List<Voice> voices;

        Playback(TextToSpeech speaker) {
            this.speaker = speaker;
            Voice initial = speaker.getVoice();
            voices = installed(speaker.getVoices(), initial == null ? Locale.getDefault() : initial.getLocale());
        }

        void apply(Preset preset) {
            if (!voices.isEmpty()) {
                Voice voice = voices.get(preset.ordinal() % voices.size());
                if (speaker.setVoice(voice) == TextToSpeech.ERROR) speaker.setVoice(voices.get(0));
            }
            // Many watches ship just one voice. Keep distinct delivery on those engines too.
            speaker.setPitch(preset.pitch);
            speaker.setSpeechRate(preset.speed);
        }
    }
}
