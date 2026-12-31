package dev.jait.mobile.wear;

import java.text.Normalizer;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

/** A fixed set of participants for the duration of a call. No routing outside this list. */
final class WearCallPlan {
    final List<WearCallAgent> members;
    private final Map<String, WearCallAgent> names = new HashMap<>();
    private int longestName;

    WearCallPlan(List<WearCallAgent> selected, List<WearCallAgent> directory) {
        Map<String, WearCallAgent> available = new LinkedHashMap<>();
        Map<String, String> managers = new HashMap<>();
        for (WearCallAgent person : directory) managers.put(person.id, person.reportsToId);
        for (WearCallAgent person : selected) {
            if (person.paused || person.id.isEmpty()) continue;
            managers.put(person.id, person.reportsToId);
            available.put(person.id, person);
        }
        if (!selected.isEmpty() && available.isEmpty()) throw new IllegalArgumentException("No active agents");
        List<WearCallAgent> ordered = new ArrayList<>(available.values());
        // Include intervening managers even when they aren't on this call. Among peers,
        // favour the person leading more of the attendees, then keep the picker order.
        Map<String, Integer> depth = new HashMap<>(), reports = new HashMap<>();
        for (WearCallAgent person : ordered) {
            Set<String> seen = new HashSet<>();
            String id = person.id;
            while (id != null && !id.isEmpty() && seen.add(id)) {
                if (!id.equals(person.id)) reports.merge(id, 1, Integer::sum);
                id = managers.get(id);
            }
            depth.put(person.id, seen.size());
        }
        ordered.sort(Comparator.comparingInt((WearCallAgent person) -> depth.get(person.id))
            .thenComparingInt(person -> -reports.getOrDefault(person.id, 0)));
        members = Collections.unmodifiableList(ordered);
        for (WearCallAgent person : members) {
            String name = normalize(person.name);
            if (name.isEmpty()) continue;
            addName(name, person);
            int space = name.indexOf(' ');
            if (space > 0) addName(name.substring(0, space), person);
        }
    }

    private void addName(String key, WearCallAgent person) {
        // Require the full name if two people share the same first name.
        names.put(key, names.containsKey(key) ? null : person);
        longestName = Math.max(longestName, key.split(" ").length);
    }

    private static String normalize(String text) {
        return Normalizer.normalize(text.toLowerCase(Locale.ROOT), Normalizer.Form.NFD)
            .replaceAll("\\p{M}+", "").replaceAll("[^\\p{L}\\p{N}]+", " ").trim();
    }

    boolean group() { return members.size() > 1; }

    String title() {
        if (members.isEmpty()) return "Jait";
        if (!group()) return members.get(0).name;
        return members.size() + " agents";
    }

    String historyTitle() {
        if (!group()) return title();
        String names = members.get(0).name + ", " + members.get(1).name;
        if (members.size() > 2) names += " +" + (members.size() - 2);
        return "Call · " + (names.length() <= 90 ? names : title());
    }

    List<WearCallAgent> speakers(String question, WearCallAgent previous) {
        if (!group()) return members;
        String words = normalize(question);
        List<WearCallAgent> named = addressed(words);
        if (named != null) return named;
        if (words.matches(".*\\b(everyone|everybody|all of you|each of you|both of you|you both|every agent|all agents)\\b.*")
                || members.size() == 2 && words.matches("^both( please| answer| speak| respond| share|$).*")) return members;

        Set<String> terms = new HashSet<>(Arrays.asList(words.split(" ")));
        WearCallAgent best = members.get(0);
        int score = 0;
        for (WearCallAgent person : members) {
            int relevance = relevance(terms, normalize(person.role));
            if (relevance > score) {
                best = person;
                score = relevance;
            }
        }
        if (score == 0 && members.contains(previous)
                && words.matches("^(why|how so|go on|tell me more|what else|can you elaborate|and then|what do you mean)\\b.*")) {
            best = previous;
        }
        return Collections.singletonList(best);
    }

    /** Null means nobody was addressed. An empty list means the name was ambiguous. */
    private List<WearCallAgent> addressed(String words) {
        List<WearCallAgent> result = new ArrayList<>();
        String[] tokens = words.split(" ");
        int lastAddress = -2, lastMention = -2;
        for (int i = 0; i < tokens.length; i++) {
            // Speech recognition often drops punctuation. Match whole names, longest first.
            StringBuilder name = new StringBuilder();
            int end = -1;
            WearCallAgent person = null;
            for (int j = i; j < tokens.length && j < i + longestName; j++) {
                if (j != i) name.append(' ');
                name.append(tokens[j]);
                String key = name.toString();
                if (names.containsKey(key)) {
                    person = names.get(key);
                    end = j;
                }
            }
            if (end < 0) continue;
            String before = i == 0 ? "" : tokens[i - 1];
            String after = end + 1 == tokens.length ? "" : tokens[end + 1];
            // "Riley, what did Maya say?" and "Riley, review Maya's design" address Riley alone.
            boolean invited = i >= 2 && (tokens[i - 2] + " " + before).matches(
                "hear from|question for|one for|over to|turn to|ask for|thoughts from");
            // In "Riley, what did Maya and Sam decide?", both names belong to the same mention.
            boolean joinedMention = i == lastMention + 2 && before.matches("and|or|plus");
            boolean mention = !invited && (joinedMention || before.matches(
                    "about|from|with|for|by|of|did|does|has|is|was|like|tell|thank|compare|between"))
                || "s".equals(after)
                || tokens[i].matches("will|may") && after.matches("i|we|you|it|this|they");
            boolean anotherAddress = invited || result.isEmpty() || i == lastAddress + 1
                || before.matches("and|then|also|next|plus|hey");
            if (!mention && anotherAddress) {
                if (person == null) return Collections.emptyList();
                if (!result.contains(person)) result.add(person);
                lastAddress = end;
            } else {
                lastMention = end;
            }
            i = end;
        }
        return result.isEmpty() ? null : result;
    }

    // Follow the gateway's team-chat vocabulary, with hierarchy breaking equal scores.
    private static int relevance(Set<String> terms, String role) {
        if (role.isEmpty()) return 0;
        int score = 0;
        for (String word : role.split(" ")) {
            if (terms.contains(word) && !word.matches("a|an|and|the|of|to|on|in|for|with")) score += 2;
        }
        if (role.matches(".*\\b(qa|tester|testing)\\b.*")
                && matches(terms, "test", "tests", "testing", "verify", "regression")) score++;
        if (role.matches(".*\\b(developer|engineer|programmer)\\b.*")
                && matches(terms, "code", "build", "bug", "implement", "fix")) score++;
        if (role.contains("design") && matches(terms, "design", "layout", "colors", "typography", "ui")) score++;
        if (role.contains("review") && matches(terms, "review", "audit")) score++;
        if (role.contains("research") && matches(terms, "research", "investigate", "compare")) score++;
        return score;
    }

    private static boolean matches(Set<String> terms, String... words) {
        for (String word : words) if (terms.contains(word)) return true;
        return false;
    }
}
