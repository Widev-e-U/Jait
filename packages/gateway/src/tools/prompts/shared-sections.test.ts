import { describe, expect, it } from "vitest";
import { PROJECT_ARTIFACT_INSTRUCTIONS, JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS, JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS_LITE, PLAIN_LANGUAGE_INSTRUCTIONS, getSwarmModeInstructions } from "./shared-sections.js";

describe("shared prompt sections", () => {
  it("routes disposable output to managed storage while preserving source access", () => {
    expect(PROJECT_ARTIFACT_INSTRUCTIONS).toContain(".jait/artifacts/disposable/<task>-<unique-id>/");
    expect(PROJECT_ARTIFACT_INSTRUCTIONS).toContain("artifact-retention.py --run");
    expect(PROJECT_ARTIFACT_INSTRUCTIONS).toContain("reports, evidence, patches and authored source outside disposable");
    expect(PROJECT_ARTIFACT_INSTRUCTIONS).toContain("retain normal source editing access");
  });

  it("gives every agent plain-language rules for reader-facing messages", () => {
    expect(PLAIN_LANGUAGE_INSTRUCTIONS).toContain("speaking directly to them");
    expect(PLAIN_LANGUAGE_INSTRUCTIONS).toContain("1–3 short, plain sentences");
    expect(PLAIN_LANGUAGE_INSTRUCTIONS).toContain("Explain any technical term");
    expect(PLAIN_LANGUAGE_INSTRUCTIONS).toContain("Do not cram IDs, SHAs, test counts");
    expect(PLAIN_LANGUAGE_INSTRUCTIONS).toContain("instead of repeating it");
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS).toContain(PLAIN_LANGUAGE_INSTRUCTIONS);
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS_LITE).toContain(PLAIN_LANGUAGE_INSTRUCTIONS);
  });

  it("makes swarm mode deploy a task-appropriate team of specialist sub-agents", () => {
    const instructions = getSwarmModeInstructions();

    expect(instructions).toContain("agent tool");
    expect(instructions).toContain("concurrently");
    expect(instructions).toContain("independent sub-agents");
    expect(instructions).toContain("allowedTools");
    expect(instructions).toContain("Research Specialist");
    expect(instructions).toContain("Testing Specialist");
    expect(instructions).toContain("Validation Specialist");
    expect(instructions).toContain("reuse the same lineup for every task");
  });

  it("offers a named roster of built-in teams and allows inventing a custom one", () => {
    const instructions = getSwarmModeInstructions();

    expect(instructions).toContain("Developer Team");
    expect(instructions).toContain("Research Team");
    expect(instructions).toContain("Content Team");
    expect(instructions).toContain("Security Team");
    expect(instructions).toContain("Ops Team");
    expect(instructions).toContain("invent a new named team");
  });

  it("defines explicit memory-save heuristics", () => {
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS).toContain("stable user preferences");
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS).toContain("durable project facts");
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS).toContain("repeated corrections");
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS).toContain("Avoid saving transient chat details");
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS_LITE).toContain("Save only durable memories");
  });

  it("prefers Jait tools in both external provider prompts", () => {
    for (const prompt of [JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS, JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS_LITE]) {
      expect(prompt).toContain("Prefer Jait tools over provider-native equivalents.");
      expect(prompt).toContain("Only use an overlapping external skill or CLI when explicitly requested");
      expect(prompt).toContain("without switching tools to bypass it");
    }
  });

  it("hands terminal waits back to Jait in both external provider prompts", () => {
    for (const prompt of [JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS, JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS_LITE]) {
      expect(prompt).toContain("Do independent READY work first.");
      expect(prompt).toContain("If every remaining step depends on a running command, end the turn immediately.");
      expect(prompt).toContain("Jait resumes you automatically when the command finishes");
      expect(prompt).toContain("Never sleep or poll to wait for terminal completion.");
      expect(prompt).not.toContain("instead of polling or ending the turn to wait");
    }
  });

  it("requires external providers to use visible Jait terminals", () => {
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS).toContain("For every shell command, always use `jait.terminal`");
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS).toContain("Never use the provider's native shell");
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS).toContain("connected node uses that node's terminal");
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS).toContain("gateway project uses the gateway terminal");
    expect(JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS_LITE).toContain("always use `jait.terminal`");
  });
});
