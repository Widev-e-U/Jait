import type { UserSecretService } from "../services/user-secrets.js";
import { emptyMeetingSettings, type MeetingConfiguration } from "./endpoints.js";

const secretType = "meeting-recording";
const secretKey = "configuration";

export function readMeetingConfiguration(secrets: UserSecretService, userId: string): MeetingConfiguration {
  const value = secrets.getValue(userId, secretType, secretKey);
  return value ? JSON.parse(value) as MeetingConfiguration : { ...emptyMeetingSettings, obsidianToken: "" };
}

export function saveMeetingConfiguration(secrets: UserSecretService, userId: string, configuration: MeetingConfiguration): void {
  secrets.save({ userId, type: secretType, key: secretKey, label: "Meeting recording settings", value: JSON.stringify(configuration) });
}
