## Decisions
Share a small set of bilingual intent cues and alternative identifiers between the gateways. Apply the same policy before shortlisting, keyword scoring and the automatic selection limit. Keep the existing relevance check for ranked skills. Preserve explicit commands, pinned choices, profile filters and independent matches. A request to use an alternative suppresses the matching automatic native workflow. Naming an integration in a discussion does not invoke it. A name followed by a search field such as “in the subject” or “im Betreff” is search text. A direct tool request such as “Use Himalaya to search my email” still selects the integration.

Native skills consult the live catalog and available tool schemas at execution time. Missing or restricted tools call for an explanation and supported setup guidance. Selecting a skill grants no access. Keep the external skill files untouched.

## Verification
Use shared examples for German and English, competing candidates, missing core skills and explicit choices. Exercise the registry, keyword and ranked paths and validate the bundled YAML.

## Discovery and ownership
Exact searches remain available for intentional selection. For a task query, show the matching core workflow before ordinary keyword hits, even for German cues absent from English descriptions. Keep the built-in IDs with their bundled definitions during registry rescans so a second directory cannot inherit native priority. Preserve ordinary overrides for unrelated IDs.

## Maintaining the rules
Both gateways read `packages/gateway/src/services/core-skill-routing.json`. Add dedicated clients to `alternatives` for explicit invocation only. Use `shared` for multi-purpose clients that remain eligible on unrelated requests. A topic can enter relevance ranking. Keyword selection also needs an action. Keep expressions compatible with JavaScript and Rust's regress engine. Add bilingual examples to `tests/contract/core-skill-routing.json` when extending the rules.

## Skill names
Use the same short name for each bundled directory, skill name and routing ID. Each workflow uses its unprefixed ID as a slash command. Give the exact built-in ID precedence over a different skill with the same display name. Keep tool names and access checks unchanged.

When a user selects a core ID, exclude plugins with the same normalized name or ID from automatic matching for that request. Explicitly selecting a plugin by its own ID still works. Other matches remain eligible.

## Workflow boundaries
Use the shared routing data for both gateways. Distinguish personal inboxes, email conversations, execution threads, meeting notes, history, and timed jobs using the surrounding words. Keep plain technical requests out of account workflows. Use the optional `ignore` pattern to mask ambiguous phrases only for that workflow. Use `ignoreWhen` for context provided by an explicit skill, such as “inbox” after `/messenger`. Keep independent terms like “email” eligible in the same request and preserve the automatic selection limit. Keep the general policy in shared prompts. Each workflow describes available operations, scope, user authorization, failure handling and verification. Use live discovery for integration-dependent operations.

## Worker instructions
Use the enabled bundled definition for selected native workflows within the worker's allowed skills. Keep other skills on demand. Do not mount arbitrary plugin instructions by claiming a built-in name. Test the content a worker actually receives and preserve existing discovery for unrelated skills.

Treat OmniRoute Setup as a specialized workflow that overlaps with general settings. Check the real bundled descriptions as well as the shared routing examples. Preserve installation requests and the explicit setup command.
