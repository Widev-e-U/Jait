# Independent Plan Run dispatch verification

Strict OpenSpec validation passed before implementation in execution `5d89c326-36bf-4185-ad86-ec06dfd5a25c` on terminal `term-01a2bddc-9172-7bc3-a342-07c11aa79e34`.

Source inspection found that settlement marks an unpaused run interrupted when there is no active attempt. The current scheduler then skips all its ready tasks. Gateway restart and owner halt already set the explicit run-wide pause. Those controls can continue to fence the entire run while a task-local interruption leaves independent ready tasks eligible.

The claim transaction checks prerequisites from the frozen native task in the same run. A missing or non-passed row rejects the candidate before reserving an attempt. A separate ready task can be selected in an unpaused, interrupted run, and the claim updates the aggregate status with the task. The interruption remains on the original attempt. The existing halt and pause conditions still gate the scheduler, and queue accounting includes interrupted runs with ready work while excluding the same run during resume.

The focused Plan Run dispatcher and tool batch is tracked as execution `5bf1813d-11a2-4a6c-87bc-d2a91c9856f5` on terminal `term-01a2bde0-aadf-7b06-92b4-bb12e4f32e74`. It passed 22 checks, including independent progress after a late result, refusal to run a task with an unmet prerequisite, and the halt, cancellation and restart guards. The queue-limit test stopped during setup because its synthetic runs omitted the required worker limit. The corrected fixture copies that column from the original run.

The corrected queue fixture passed formatting, whitespace and strict validation in execution `768219fb-31b8-4c80-ac67-0cb6e758c967`. The corrected combined test batch is execution `7a1c0553-946a-4466-9eb1-3075550bacce` on terminal `term-01a2bde0-aadf-7b06-92b4-bb12e4f32e74`.

The corrected batch exited successfully with 23 passing tests. It includes the queue-limit regression, which verifies that an unpaused interrupted run with ready work counts once toward admission and is excluded from its own resume check.
