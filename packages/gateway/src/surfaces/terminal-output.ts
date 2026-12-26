export function getTerminalOutputSlice(
  outputBuffer: string[],
  outputChunkCount: number,
  outputOffset: number,
  outputEndOffset?: number,
  lines = 100,
  trimAtDoneMarker = false,
): string {
  const normalizedOffset = Number.isFinite(outputOffset) ? Math.max(0, Math.trunc(outputOffset)) : 0;
  const normalizedEndOffset = typeof outputEndOffset === "number" && Number.isFinite(outputEndOffset)
    ? Math.max(normalizedOffset, Math.trunc(outputEndOffset))
    : outputChunkCount;
  const retainedStart = Math.max(0, outputChunkCount - outputBuffer.length);
  const offsetIndex = Math.max(0, Math.min(outputBuffer.length, normalizedOffset - retainedStart));
  const endIndex = Math.max(offsetIndex, Math.min(outputBuffer.length, normalizedEndOffset - retainedStart));

  // A bounded slice (the client supplied a command-local end offset — e.g. the
  // toolcard replaying one finished command) must deliver the command's *entire*
  // output: it starts partway into the buffer, so head-truncating it to the last
  // `lines` chunks would silently drop the top of the output. The `lines` cap
  // only bounds the unbounded live view, which has no lower anchor and always
  // wants the recent tail.
  const boundedSlice = typeof outputEndOffset === "number" && Number.isFinite(outputEndOffset);
  const startIndex = boundedSlice ? offsetIndex : Math.max(offsetIndex, endIndex - lines);
  // An empty range has no output to reconnect to a preceding partial line.
  if (startIndex === endIndex) return "";
  let output = outputBuffer.slice(startIndex, endIndex).join("");

  // The end offset can point *into* the chunk that carries the OSC 633;D
  // "command finished" marker: the marker usually arrives bundled with the
  // next prompt redraw (633;A/633;E/633;B + prompt text) in the same PTY
  // read. The toolcard must render only the command's own output, so when
  // the caller knows the end offset was pinned at a D marker, cut the
  // joined slice at the marker itself — everything after it (marker plus
  // next-prompt drawing) belongs to the shell, not the command.
  if (trimAtDoneMarker) {
    const doneIndex = output.lastIndexOf("\x1b]633;D");
    if (doneIndex !== -1) output = output.slice(0, doneIndex);
  }

  if (startIndex !== offsetIndex || offsetIndex === 0) return output;

  const outputBeforeOffset = outputBuffer.slice(0, offsetIndex).join("");
  const activeLineStart = Math.max(
    outputBeforeOffset.lastIndexOf("\n"),
    outputBeforeOffset.lastIndexOf("\r"),
  ) + 1;
  return outputBeforeOffset.slice(activeLineStart) + output;
}
const GITHUB_INSTALLATION_TOKEN_PREFIX = "ghs_";
const GITHUB_INSTALLATION_TOKEN_BODY = /^[A-Za-z0-9_.*-]+/;

/** Filter raw and partially masked App tokens before any terminal output is published. */
export class TerminalOutputRedactor {
  private prefixFragment = "";
  private inToken = false;

  push(chunk: string): string {
    let input = this.prefixFragment + chunk;
    this.prefixFragment = "";
    let output = "";

    while (input.length > 0) {
      if (this.inToken) {
        input = input.slice(input.match(GITHUB_INSTALLATION_TOKEN_BODY)?.[0].length ?? 0);
        if (input.length === 0) break;
        this.inToken = false;
      }

      const start = input.indexOf(GITHUB_INSTALLATION_TOKEN_PREFIX);
      if (start !== -1) {
        output += input.slice(0, start) + "[redacted GitHub App token]";
        input = input.slice(start + GITHUB_INSTALLATION_TOKEN_PREFIX.length);
        this.inToken = true;
        continue;
      }

      // A prefix can straddle PTY reads. Keep at most three characters until
      // the next read, without buffering token bodies or delaying whole lines.
      for (let length = GITHUB_INSTALLATION_TOKEN_PREFIX.length - 1; length > 0; length--) {
        const fragment = GITHUB_INSTALLATION_TOKEN_PREFIX.slice(0, length);
        if (input.endsWith(fragment)) {
          this.prefixFragment = fragment;
          input = input.slice(0, -length);
          break;
        }
      }
      output += input;
      break;
    }

    return output;
  }
}
