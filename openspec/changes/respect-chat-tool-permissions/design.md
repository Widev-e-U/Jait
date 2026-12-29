# Design
Keep tool admission, ownership checks, action preparation, cancellation and dispatch checks independent of dialog policy. Keep unattended jobs isolated and command safety checks intact. Use the existing owner-scoped question service for each prepared email. Fail closed without an explicit Send answer.
