## Why
Agents looking for several capabilities can send many separate requests. Combining unrelated phrases into one query makes them compete for the same result slots. The collapsed chat row also makes it hard to see how many tools came back.

## What Changes
Let agents send several independent queries to `tools.search` in one call. Return a ranked list for each query, share definitions across the lists and keep single searches compatible. Teach agents to reuse results. Show the search and tool counts in chat.

## Impact
The Rust gateway, project and scoped chat instructions, and web tool card change. Discovery uses existing permissions and never executes the tools it finds. No database or deployment changes are needed.
