## Why

A saved manual can acquire a second owner field after approval. If the last field repeats the approved owner, ordinary JSON decoding can hide the change from a snapshot comparison.

## What Changes

Exercise the staged replacement under the document lock with an escaped owner key. Keep manual writes disabled and retain the existing checks for separate duplicate rows.
