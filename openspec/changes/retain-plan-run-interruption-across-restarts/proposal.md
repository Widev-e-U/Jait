## Why

Repeated gateway interruptions before an owner reviews a Plan Run must preserve
the same interrupted attempt and must never trigger automatic redispatch.

## What Changes

Extend the offline native crash fixture to check that a second process restart
and a resume request without a decision preserve the original attempt record.
