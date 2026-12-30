## Scope

Classify proposals at their trusted entry points. Chat and scheduled review proposals require validation. An explicit owner-authored replacement and a reviewed restoration keep their current approval path. Legacy pending and applying forward proposals lack trusted origin metadata and require validation before any new publication. An already published revision can still finish its interrupted review record when the exact saved bytes are already active.

## Project cases

The project defines cases in `.jait/skills/<skill>/tests.json` next to the active `SKILL.md`. The two files are accessed through the same pinned project skill directory. The test file is bounded JSON with a `cases` array. Use two to four cases. Include at least one `fix` case that exercises the reported omission and one `regression` case that exercises previously working behavior. Each case declares a unique `name`, a `kind`, a synthetic `prompt` and an `expectedOutput`. The gateway compares the trimmed reply to the trimmed expected output. Keep case inputs synthetic and use a precise expected reply so that a result is reproducible and can be compared automatically.

## Run and review

The project owner starts a run with `POST /api/projects/{projectId}/skill-proposals/{proposalId}/test` and an explicit `model` from the account’s configured Jait backend. The gateway checks the owned local project, the eligible source Chat, the active base, the pending proposal and tool settings. It sends one tool-free model request per case with the exact staged Markdown and that case’s prompt. It keeps the expected results, other project files and Chat history out of the model request. The route bounds input, output, case count and run time. It records the case names and outcomes, model, timestamps and candidate and fixture digests in owner-scoped proposal detail. Provider replies and case input and expected text stay out of the result record.

Starting a new run supersedes prior evidence for that proposal. A result can settle only the latest run while the proposal, source, project and test file still match its inputs. This lets a run interrupted by a request or gateway failure be retried. A failed, incomplete or stale run leaves approval blocked. A passing run leaves the candidate staged for explicit owner approval.

## Publication

Check the evidence under the existing approval and publication transactions. Read the current fixture from the same pinned skill directory and compare its digest along with the exact candidate digest. Recheck the active base and fixture immediately before changing the file. Preserve the existing staged write, directory sync, rejection, idempotent retry and restoration behavior. Any new publication must meet these checks even if a prior approval was interrupted.
