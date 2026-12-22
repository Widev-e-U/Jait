import type { MeetingSetup } from "@jait/shared";
import { z } from "zod";
import type { UserSecretService } from "../services/user-secrets.js";
import { meetingEndpoint, type MeetingConfiguration } from "./endpoints.js";
import { guestEnrollmentReady, newVoiceProfile } from "./voice-profile.js";

const text = z.string().trim().max(500);
export const voiceLabel = z.string().trim().max(80).regex(/^[^:[\]\p{Cc}\p{Zl}\p{Zp}]*$/u);
export const obsidianTokenSchema = z.string().trim().max(2000).regex(/^[\x21-\x7e]*$/);
export const meetingSettingsSchema = z.object({
  parakeetUrl: text, obsidianUrl: text.optional(), obsidianVault: text.optional(),
  dictationVoiceLabel: voiceLabel.optional(),
  obsidianToken: obsidianTokenSchema.optional(),
});

const secretType = "meeting-recording";
const secretKey = "configuration";

export function readMeetingConfiguration(secrets: UserSecretService, userId: string): MeetingConfiguration {
  const value = secrets.getValue(userId, secretType, secretKey);
  const stored: Partial<MeetingConfiguration> = value ? JSON.parse(value) : {};
  const { parakeetUrl, obsidianUrl, obsidianVault, obsidianToken, voiceProfile, learnMeetingVoices } = stored;
  return { parakeetUrl: parakeetUrl ?? "", obsidianUrl: obsidianUrl ?? "", obsidianVault: obsidianVault ?? "",
    obsidianToken: obsidianToken ?? "", voiceProfile, learnMeetingVoices };
}

export function saveMeetingConfiguration(secrets: UserSecretService, userId: string, configuration: MeetingConfiguration): void {
  secrets.save({ userId, type: secretType, key: secretKey, label: "Meeting recording settings", value: JSON.stringify(configuration) });
}

export function meetingSetup({ obsidianToken, voiceProfile, learnMeetingVoices, ...settings }: MeetingConfiguration): MeetingSetup {
  const hasObsidianToken = !!obsidianToken;
  return { ...settings, hasObsidianToken, configured: !!(settings.parakeetUrl),
    learnMeetingVoices: !!learnMeetingVoices, dictationVoiceLabel: voiceProfile?.label ?? "", voiceProfileSamples: voiceProfile?.samples ?? 0 };
}

export function patchMeetingConfiguration(
  secrets: UserSecretService, userId: string,
  patch: Partial<z.infer<typeof meetingSettingsSchema>> & { learnMeetingVoices?: boolean },
): { setup: MeetingSetup } | { status: 400 | 409; error: string } {
  const previous = readMeetingConfiguration(secrets, userId);
  const { dictationVoiceLabel, ...changes } = patch;
  const configuration = { ...previous, ...changes };
  try {
    for (const key of ["parakeetUrl", "obsidianUrl"] as const) {
      if (changes[key]) meetingEndpoint(changes[key]);
    }
  } catch {
    return { status: 400, error: "Use HTTP(S) endpoint URLs with explicit ports and a private IP or localhost." };
  }
  if (dictationVoiceLabel && !configuration.parakeetUrl) {
    return { status: 400, error: "Save a Parakeet URL to enable the voice profile." };
  }
  if (dictationVoiceLabel !== undefined || changes.parakeetUrl !== undefined) {
    const label = dictationVoiceLabel ?? previous.voiceProfile?.label;
    const sameEndpoint = previous.parakeetUrl === configuration.parakeetUrl || (
      !!previous.parakeetUrl && !!configuration.parakeetUrl &&
      meetingEndpoint(previous.parakeetUrl) === meetingEndpoint(configuration.parakeetUrl)
    );
    configuration.voiceProfile = label && configuration.parakeetUrl
      ? sameEndpoint && previous.voiceProfile ? { ...previous.voiceProfile, label } : newVoiceProfile(label)
      : undefined;
  }
  if (changes.learnMeetingVoices === true && !guestEnrollmentReady(configuration.voiceProfile)) {
    return { status: 409, error: "Train your own voice profile before enabling meeting voice collection." };
  }
  saveMeetingConfiguration(secrets, userId, configuration);
  return { setup: meetingSetup(configuration) };
}
