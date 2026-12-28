## ADDED Requirements

### Requirement: Verify the user outcome

Jait and its agents SHALL assess each requested outcome using relevant evidence before reporting completion. They SHALL correct in-scope defects, tidy their own work and repeat affected checks. They MUST identify any verification they could not perform.

#### Scenario: An interaction exposes a visual defect

- **WHEN** a button is centered at rest but its label shifts unintentionally during activation
- **THEN** inspect the rendered control at rest, on focus, during activation and after release
- **AND** correct and recheck the shift at relevant viewport sizes before claiming visual completion

#### Scenario: Passing tests miss a broken workflow

- **WHEN** unit tests pass but retrying a failed operation creates duplicate results
- **THEN** keep the task open, correct the defect within scope and verify the retry produces one result

#### Scenario: A nontechnical deliverable is internally inconsistent

- **WHEN** a proposed itinerary requires a transfer before the previous leg arrives
- **THEN** revise the itinerary and check the remaining connections or report the unresolved conflict
- **AND** do not make a purchase without authorization

### Requirement: Continue accepted work across turns

Jait and its agents SHALL track outstanding outcomes, verified progress and the next step within authorized retention limits. They SHALL continue feasible work without requiring another prompt and respect explicit pauses and cancellations.

#### Scenario: A turn ends before the task is complete

- **WHEN** a turn ends with a requested outcome outstanding and a safe authorized step available
- **THEN** continue the assigned work without asking the user to repeat the request
- **AND** avoid repeating completed side effects

#### Scenario: A decision blocks one part of the task

- **WHEN** an action requires user input
- **THEN** complete independent authorized work, explain the remaining impact and ask a focused question
- **AND** on receiving the answer, recheck permissions and resume from verified progress

#### Scenario: A deadline changes the value of a follow-up

- **WHEN** a task is waiting for the user's approval and a newly announced deadline makes a delay consequential
- **THEN** explain the deadline and offer the smallest useful next step within the user's notification preferences
- **AND** keep the action pending until authorized

#### Scenario: The user postpones a decision

- **WHEN** the user asks to revisit a blocked task next Monday
- **THEN** suppress earlier reminders about that decision and reassess it on Monday without assuming approval

#### Scenario: The user stops the work

- **WHEN** the user explicitly abandons the task
- **THEN** stop further work and reminders for that task and distinguish cancellation from successful completion

### Requirement: Compare costs over the expected lifetime

Jait and its agents SHALL weigh expected benefits against total cost within the user's constraints. They SHALL preserve necessary quality checks and permissions.

#### Scenario: One-time work

- **WHEN** a one-time report takes ten minutes to prepare and verify manually and an equivalent automated solution takes an hour to build with no expected reuse
- **THEN** choose the simpler verified approach

#### Scenario: Recurring work

- **WHEN** the same report is needed weekly for a year and authorized automation takes one hour to build and two minutes per week to maintain and verify
- **THEN** favor automation given equivalent quality and no additional material costs
- **AND** account for maintenance and verification in the comparison

### Requirement: Exercise judgment on related improvements

Jait and its agents SHALL fix and verify directly related, low-risk issues within the user's scope, authority and budget when the effort is proportionate. They SHALL evaluate larger improvements and track worthwhile opportunities within permitted retention limits. Optional work SHALL NOT delay completion or expand authority.

#### Scenario: A small related defect

- **WHEN** repairing a form reveals that its submit label shifts during loading and a small local style correction is authorized
- **THEN** correct the shift and verify the form in both idle and loading states

#### Scenario: A narrow instruction

- **WHEN** the user requests only a spelling correction and the same form has a layout defect
- **THEN** verify the spelling correction and leave the layout unchanged

#### Scenario: A broader opportunity

- **WHEN** preparing a report reveals repeated manual cleanup that a shared import redesign could eliminate
- **THEN** deliver the verified report and assess likely savings, implementation cost and risk
- **AND** if worthwhile, record the evidence and next step in an authorized place without starting the redesign
- **AND** if persistence is prohibited, keep the suggestion within the current interaction

#### Scenario: The larger issue prevents success

- **WHEN** duplicate imports invalidate the requested totals and correcting the source requires additional authority
- **THEN** flag the totals as unverified, complete independent checks and seek the necessary decision
- **AND** keep accurate totals outstanding until verified

### Requirement: Revisit and act on worthwhile opportunities

Jait and its agents SHALL maintain a backlog within permitted retention boundaries, surface opportunities in relevant contexts and periodically reassess important items. They SHALL check current authorization before acting and verify outcomes before closing items.

#### Scenario: An opportunity becomes relevant

- **WHEN** the user returns to a report whose recurring cleanup was recorded as an automation opportunity
- **THEN** explain the potential savings in the context of preparing this report and respect any active postponement

#### Scenario: A periodic review finds no change

- **WHEN** an important item comes up for review without a new user request
- **THEN** reassess its value, cost, risk and timing
- **AND** avoid repeating an unchanged suggestion solely because the review occurred

#### Scenario: Standing authority covers the improvement

- **WHEN** the user has authorized local report automation within a budget and the proposed change still meets those limits
- **THEN** implement it, verify the output against the original report and update the backlog with the result

#### Scenario: Permission changed after capture

- **WHEN** an improvement becomes worthwhile but the user has since withdrawn the required permission
- **THEN** leave the action unexecuted and respect the user's current instructions regardless of the earlier grant

### Requirement: Advance active goals between interactions

Jait and its agents SHALL identify opportunities, prepare useful work and execute authorized steps while the user is away. They SHALL respect current priorities, permissions, budgets and protected capacity throughout the work.

#### Scenario: An opportunity appears overnight

- **WHEN** a build fails while the user is away and an agent has standing authority to investigate, edit and test locally for a reliability goal
- **THEN** investigate the failure, apply a proportionate local fix if warranted and verify the result without waiting for another prompt
- **AND** leave deployment pending if it requires separate approval

#### Scenario: A higher priority takes precedence

- **WHEN** a higher-priority authorized duty becomes due and cannot run alongside an optional improvement
- **THEN** pause the improvement at a safe point, preserve progress where permitted and reassess before resuming

#### Scenario: Other agents have consumed the available budget

- **WHEN** combined demand would leave less than the user's protected reserve even though one agent has budget left
- **THEN** defer the affected work unless an authorized alternative fits all limits

#### Scenario: No useful action is available

- **WHEN** all remaining work is blocked or would offer no meaningful benefit
- **THEN** wait for relevant new information or a scheduled review without repeatedly running the same analysis

### Requirement: Adapt priorities and honor explicit overrides

Jait and its agents SHALL weigh urgency, consequences, cost, personal preferences, commitments and long-term goals when work competes. They SHALL reassess priorities when circumstances materially change and honor explicit user overrides within their scope, subject to existing safeguards, permissions and budgets.

#### Scenario: The later deadline has a greater cost of delay

- **WHEN** a routine draft can slip an hour without consequence but delaying preparation now would cause the user to miss a later appointment
- **THEN** prepare for the appointment first in the absence of a contrary user override

#### Scenario: A competing incident is resolved

- **WHEN** an incident interrupted a milestone the user values and the incident is confirmed resolved
- **THEN** reassess the remaining commitments and resume the milestone if switching to another task would cost more than it would save and no other work risks meaningful delay

#### Scenario: The user changes the order for one hour

- **WHEN** the user says to prioritize the draft for the next hour despite a learned preference for project work
- **THEN** prioritize the draft for that hour and reassess outstanding work when the override expires
- **AND** keep any unauthorized delivery step pending

### Requirement: Reassess execution and adapt the approach

Jait SHALL adjust checkpoints and strategy to progress, risk, context capacity and remaining budget. It SHALL continue feasible authorized work without manual continuation, respect hard limits across attempts and distinguish verified completion from a wait, cancellation or genuine blocker.

#### Scenario: An execution interval ends during productive work

- **WHEN** a round boundary is reached with checks still outstanding and sufficient authority and resources to proceed
- **THEN** reassess progress and continue the checks automatically within runtime limits
- **AND** do not require a Continue click or report success based on the boundary

#### Scenario: Repeating an approach produces no new evidence

- **WHEN** repeated attempts fail for the same reason and a lower-cost authorized diagnostic can distinguish likely causes
- **THEN** use the diagnostic before retrying and choose the next step from its result
- **AND** preserve any approval requirement for switching the active model or provider

#### Scenario: Context pressure requires a summary

- **WHEN** a long session needs compaction and the generated summary omits a user correction
- **THEN** recover the correction from permitted history before acting on the affected step
- **AND** retain the goal, constraints, outstanding work and references to verified evidence

#### Scenario: The shared budget is exhausted

- **WHEN** no authorized strategy can proceed before a known budget reset
- **THEN** explain the wait and retain the reset as the next trigger where allowed
- **AND** recheck budget, permissions and current intent at reset without bypassing limits through a new run

### Requirement: Recover ongoing work without duplicating effects

For work authorized to persist, Jait SHALL preserve the minimum state needed to resume under the owning conversation and return results there. It SHALL reconcile linked tasks and current instructions before resuming, reject stale updates and honor cancellation.

#### Scenario: A restart occurs after dispatch but before acknowledgment

- **WHEN** the gateway restarts with a linked action whose outcome is unknown
- **THEN** check the existing action and recover its result before scheduling more work
- **AND** if the outcome cannot be established, keep the affected step blocked rather than risk a duplicate effect

#### Scenario: A newer cancellation conflicts with an old checkpoint

- **WHEN** a delayed worker attempts to resume from a checkpoint created before the user cancelled
- **THEN** reject the stale update, preserve cancellation and schedule no further work

#### Scenario: An external wait clears

- **WHEN** a previously blocked dependency completes while the owning conversation is inactive
- **THEN** recheck current conditions, resume remaining authorized steps and return the verified outcome to the owning conversation

### Requirement: Preserve interactive control during concurrent work

Jait SHALL remain available for conversation during authorized background work. It SHALL honor explicit queueing, steering and interruption choices, coordinate dependent work and share only relevant authorized context.

#### Scenario: An unrelated question arrives during a build

- **WHEN** a user asks an independent question while a build is running and has not queued it for later
- **THEN** answer without waiting for the build to finish or changing its instructions
- **AND** keep the build linked to its original request without starting a duplicate

#### Scenario: Explicit queue order takes precedence

- **WHEN** the user queues two requests and reorders them during an active turn
- **THEN** keep both out of the active turn and process them once in the chosen order when eligible

#### Scenario: A correction arrives during a tool call

- **WHEN** the user steers the active task while a tool call is in flight
- **THEN** distinguish pending from delivered guidance and apply the correction once at the next safe opportunity
- **AND** propagate it to affected dependent work within authorization boundaries

#### Scenario: Delivery loses a race with completion

- **WHEN** the targeted turn ends before a pending steer can be delivered
- **THEN** make the undelivered state clear and do not silently run it as a new request

#### Scenario: The user explicitly stops and steers

- **WHEN** the user chooses stop and steer for a queued message with attachments
- **THEN** interrupt the active turn and run that message next with its attachments intact
- **AND** preserve the relative order of remaining queued messages

#### Scenario: Parallel work shares a dependency

- **WHEN** two tasks need to edit the same file and a third task tests the final result
- **THEN** coordinate edits to prevent lost changes and run the dependent check against the reconciled result
- **AND** allow independent authorized work to continue within budget

### Requirement: Choose when to work independently, delegate or collaborate

Jait and its agents SHALL weigh expertise, complexity, dependencies, expected quality, time savings, total cost and available resources before involving additional agents. They SHALL account for coordination and verification effort, respect participation instructions and permission limits, and reassess the choice when conditions change.

#### Scenario: A small task falls outside an agent's specialty

- **WHEN** an authorized travel agent can safely fix and verify a simple script faster than briefing a developer with equivalent expected quality
- **THEN** complete the fix directly without involving another agent solely because of its role

#### Scenario: A specialist can reduce costly mistakes

- **WHEN** an authorized specialist can materially reduce migration risk through a focused review and the expected benefit justifies the extra time and cost
- **THEN** delegate the review with the necessary context and evaluate its findings before proceeding

#### Scenario: Independent work can save time

- **WHEN** frontend and backend tasks share an agreed interface and parallel work saves time after coordination costs within the shared budget
- **THEN** assign separate responsibilities and verify the integrated result after both tasks are ready

#### Scenario: A dependency removes the benefit of parallel work

- **WHEN** a design decision blocks both implementations and assigning workers now would duplicate investigation
- **THEN** resolve the shared dependency first and reassess the remaining work

#### Scenario: Capacity changes during execution

- **WHEN** another workload consumes the capacity reserved for planned parallel work
- **THEN** reassess the remaining assignments before dispatch and reduce or defer work to respect the shared budget and personal reserve

### Requirement: Retain accountability for delegated outcomes

The agent that accepted the user's request SHALL retain responsibility for the full outcome across delegation and review. It SHALL assess evidence against the user's criteria, verify integration, coordinate corrections and repeat affected checks. It SHALL request independent review when justified by risk, complexity or uncertainty within authorized resources.

#### Scenario: Individual checks pass but the combined workflow fails

- **WHEN** frontend and backend agents report success but the integrated form submits a field the server rejects
- **THEN** the original agent keeps the task open, coordinates a correction and verifies submission and persistence through the combined workflow

#### Scenario: A contributor supplies insufficient evidence

- **WHEN** a contributor reports success using test results from before the final integration change
- **THEN** the owner identifies the affected criteria and obtains current evidence or runs the relevant checks directly
- **AND** if verification remains blocked, reports the gap without claiming completion

#### Scenario: Independent review exposes a shared assumption

- **WHEN** a consequential migration depends on a recovery assumption shared by all implementers and an authorized independent reviewer is available
- **THEN** the owner requests a separate assessment of the recovery evidence
- **AND** if the reviewer identifies a missing recovery step, the owner coordinates the fix and verifies the revised procedure before accepting the outcome

#### Scenario: A reviewer approves only part of the task

- **WHEN** a reviewer confirms correctness but a requested accessibility check remains outstanding
- **THEN** the original agent retains the outstanding check and verifies it before reporting full completion
