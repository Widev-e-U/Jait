package dev.jait.mobile.wear;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotEquals;

import org.junit.Test;

public class WearAgentIconViewTest {
    @Test
    public void personaNamesMapToTheirCreatureIndex() {
        assertEquals(0, WearAgentIconView.avatarIndex("Nova"));
        assertEquals(1, WearAgentIconView.avatarIndex("Atlas"));
        assertEquals(9, WearAgentIconView.avatarIndex("Cosmo"));
    }

    @Test
    public void legacyEmojiAvatarsMapToTheSameIndexAsTheirPersonaReplacement() {
        assertEquals(0, WearAgentIconView.avatarIndex("\uD83E\uDD8A")); // fox -> Nova
        assertEquals(1, WearAgentIconView.avatarIndex("\uD83E\uDD89")); // owl -> Atlas
        assertEquals(9, WearAgentIconView.avatarIndex("\uD83E\uDDED")); // compass -> Cosmo
    }

    @Test
    public void unknownAvatarsFallBackToTheFirstCreature() {
        assertEquals(0, WearAgentIconView.avatarIndex("NotAnAgent"));
        assertEquals(0, WearAgentIconView.avatarIndex(""));
        assertEquals(0, WearAgentIconView.avatarIndex(null));
    }

    @Test
    public void everyCreatureHasItsOwnColorAndColorsWrap() {
        int first = WearAgentIconView.colorForIndex(0);
        for (int index = 1; index < 10; index++) {
            assertNotEquals(WearAgentIconView.colorForIndex(index), first);
        }
        assertEquals(first, WearAgentIconView.colorForIndex(10));
        assertEquals(first, WearAgentIconView.colorForIndex(-10));
    }
}
