# Review a run

Open the **•••** menu in the chat or worker composer and choose **Review run**. Use **Overview** for the checkpoint, **Evidence** to inspect results and **Context** for request history. If a run fails or pauses at its safety limit, choose **Review progress** next to its recovery controls. This feature uses the Rust gateway.

## Ask without interrupting

Choose **Ask a side question** from **•••** to open a separate conversation and keep your draft. To send a question directly, type `/btw What happened?` or choose **Ask a side question** from the send options while the agent is working. Direct questions accept plain text. If isolation fails, your draft stays in place.

On wide screens you can keep working in the original conversation. In narrow windows, use **Back** to return. You can also press Escape while focused in the pane. Stop affects only that conversation. Use **Resume question** after a reload in the same browser. The browser remembers the latest question session ID for that source. The conversation itself lives in session history.

The snapshot stays fixed. Start another question for newer progress. A chat includes the copied conversation and up to 12 recent tool summaries. A worker includes its title and up to 40 recent activity summaries. The question uses the native Jait provider without tools. An external provider that can act directly on the host cannot answer in this mode. The older **Ask in parallel** action retains its separate read-only tool policy.

## Recover progress

The gateway reconstructs the checkpoint from persisted events, even when a model never sent a final answer. It reads up to 100 recent tool and task events within a 4 MiB budget. Use the recent operations list when the transcript has loaded only part of the task. The next step is a suggestion. The review does not run commands or resume work.

**Outstanding** means the last recorded result indicated ongoing work. Check the execution ID before retrying. **Unverified** includes operations without a final result. A reported failure or nonzero exit code deserves inspection. **Succeeded** describes the operation alone. Data removed by retention cannot be reconstructed.

## Inspect context and conclusions

Expand a request to see JSON bytes for instructions, history, schemas and tool results, plus the largest result groups. The first system message counts as instructions and further system messages count as dynamic context. Counts cover the native request before provider transport. The token figures are estimates. Compaction savings measure the reduction in encoded history size. The latest 100 recorded requests can include retries. External providers or older sessions can have no measurements.

For the latest loaded request, expand a tool result to see its recorded summary. Label its relation to the answer before exporting. The tab remembers labels for matching answers and results. If either changes, review the evidence again. In **Network** under **Findings**, check the evidence if a previous risk acceptance or false positive needs review. Reaffirm the decision or reopen the finding.

## Share and check a report

Choose **Export report** in a run or **Export with manifest** on a security check. Review the JSON before sharing. Task text, answers and tool summaries can contain sensitive data. The ordinary redacted assessment export remains available separately.

Select **Verify report** to check a package locally. For an independent check, copy [verify-report.mjs](../scripts/verify-report.mjs) to a machine with Node.js 22.3 or later and run

```sh
node verify-report.mjs jait-run.json
```

The first entry is the report. Later entries are evidence. The verifier checks the count, SHA-256 digest of each JSON entry, unique identifiers and references. Keep object keys in their original order. A failure exits with status 1. A match establishes internal consistency only. A person who replaces both the data and the manifest can produce another consistent file. Verify the source separately.
