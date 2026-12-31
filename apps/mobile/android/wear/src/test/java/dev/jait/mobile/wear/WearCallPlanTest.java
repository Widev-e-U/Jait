package dev.jait.mobile.wear;

import static org.junit.Assert.*;

import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import org.junit.Test;

public class WearCallPlanTest {
    private final WearCallAgent lead = new WearCallAgent("a", "Sam", "Sage", "Team lead", "", false);
    private final WearCallAgent manager = new WearCallAgent("b", "Riley", "Nova", "Engineer", "a", false);
    private final WearCallAgent design = new WearCallAgent("c", "Máya Lund", "Muse", "Designer", "b", false);
    private final WearCallAgent tester = new WearCallAgent("d", "Joanna", "Scout", "QA", "a", false);
    private final WearCallAgent paused = new WearCallAgent("e", "Alice", "", "", "", true);
    private final List<WearCallAgent> directory = Arrays.asList(design, manager, tester, paused, lead);
    private final WearCallPlan plan = new WearCallPlan(directory, directory);

    private static void expect(List<WearCallAgent> actual, WearCallAgent... expected) {
        assertEquals(Arrays.asList(expected), actual);
    }

    @Test public void defaultsToMostSeniorAttendeeAndIgnoresUninvitedManagers() {
        expect(plan.speakers("What should we do next?", tester), lead);
        expect(plan.speakers("Alice, what should we do?", null), lead);
        WearCallPlan team = new WearCallPlan(Arrays.asList(design, manager), directory);
        expect(team.speakers("How are we doing?", null), manager);
        expect(team.speakers("Can Sam help?", null), manager);
        WearCallPlan partial = new WearCallPlan(Arrays.asList(design, tester), directory);
        expect(partial.speakers("Good morning", null), tester);
        WearCallAgent peer = new WearCallAgent("x", "Taylor", "", "", "", false);
        WearCallPlan combined = new WearCallPlan(Arrays.asList(peer, design, lead), directory);
        expect(combined.speakers("Where are we?", null), lead);
        assertEquals("Call · Sam, Taylor +1", combined.historyTitle());
    }

    @Test public void nameBeatsRoleAndManagerWithoutSubstringMatches() {
        expect(plan.speakers("Hey, MAYA! Review the tests.", lead), design);
        expect(plan.speakers("What do you think about the code, Máya Lund?", tester), design);
        expect(plan.speakers("Riley, what did Joanna say?", lead), manager);
        expect(plan.speakers("Did the samples arrive?", null), lead);
        expect(plan.speakers("Riley, review Maya's design please", null), manager);
        expect(plan.speakers("Riley, can you tell Joanna?", null), manager);
        expect(plan.speakers("What do you think about Riley, Joanna?", null), tester);
        expect(plan.speakers("Tell me about Maya", null), lead);
        expect(plan.speakers("Let's hear from Maya", lead), design);
        expect(plan.speakers("A question for Joanna. How is the build?", null), tester);
        expect(plan.speakers("Joanna, can you check the layout?", lead), tester);
    }

    @Test public void referencesToSeveralPeopleDoNotInviteExtraAnswers() {
        expect(plan.speakers("Riley, what did Maya and Sam decide?", null), manager);
        expect(plan.speakers("Riley tell Maya and Joanna about our plan", null), manager);
        expect(plan.speakers("What is the difference between Riley and Joanna?", null), lead);
        expect(plan.speakers("Tell me about Maya and Riley and Joanna", null), lead);
        expect(plan.speakers("Let's hear from Maya and Sam", null), design, lead);
        expect(plan.speakers("Joanna, ask about Sam and then over to Maya", null), tester, design);
    }

    @Test public void namesInSpeechOrderAndEveryoneInReportingOrder() {
        expect(plan.speakers("Maya and Sam, thoughts? Maya?", null), design, lead);
        expect(plan.speakers("Everyone, thoughts?", null), lead, manager, tester, design);
        expect(plan.speakers("Each of you please weigh in", null), lead, manager, tester, design);
        WearCallPlan two = new WearCallPlan(Arrays.asList(design, lead, lead), directory);
        expect(two.speakers("What do you both think?", null), lead, design);
        expect(two.speakers("What about both options?", null), lead);
    }

    @Test public void topicAndShortFollowUpsCanGoToASpecialist() {
        expect(plan.speakers("Which tests failed?", lead), tester);
        expect(plan.speakers("How should the layout look?", null), design);
        expect(plan.speakers("How do we fix that bug?", null), manager);
        expect(plan.speakers("Tell me more.", design), design);
        expect(plan.speakers("What is our plan?", design), lead);
    }

    @Test public void sharedFirstNamesRequireMoreThanTheFirstToken() {
        WearCallAgent other = new WearCallAgent("f", "Maya Berg", "", "", "a", false);
        WearCallPlan three = new WearCallPlan(Arrays.asList(lead, design, other), directory);
        expect(three.speakers("Maya Berg, please go first.", null), other);
        expect(three.speakers("Maya Lund, your turn", null), design);
        assertTrue(three.speakers("Maya, your turn", null).isEmpty());
    }

    @Test public void cyclesAreBoundedAndSingleAgentCallsStayWithThatPerson() {
        WearCallAgent a = new WearCallAgent("1", "A", "", "", "2", false);
        WearCallAgent b = new WearCallAgent("2", "B", "", "", "1", false);
        WearCallPlan cyclic = new WearCallPlan(Arrays.asList(a, b), directory);
        expect(cyclic.speakers("Everyone", null), a, b);
        WearCallPlan single = new WearCallPlan(Collections.singletonList(design), directory);
        expect(single.speakers("Sam, everyone!", lead), design);
        assertFalse(single.group());
        assertTrue(new WearCallPlan(Collections.emptyList(), directory).speakers("Hi", null).isEmpty());
    }
}
