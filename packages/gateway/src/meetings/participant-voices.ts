import { randomUUID } from "node:crypto";
import { MEETING_MAX_SECONDS, type MeetingVoiceProfile } from "@jait/shared";
import type { UserSecretService } from "../services/user-secrets.js";
import { cosine, guestEnrollmentReady, parseVoiceEmbedding, type VoiceEmbedding, type VoiceProfile } from "./voice-profile.js";

interface StoredProfile extends MeetingVoiceProfile {
  embedding: VoiceEmbedding;
  pcm?: string;
}

const secretType = "meeting-recording";
const secretKey = "participant-voices";
const sampleBytes = 4 * 16_000 * 2;

export class ParticipantVoices {
  constructor(private readonly secrets: UserSecretService) {}

  private read(userId: string): StoredProfile[] {
    return JSON.parse(this.secrets.getValue(userId, secretType, secretKey) ?? "[]") as StoredProfile[];
  }

  private write(userId: string, profiles: StoredProfile[]): void {
    this.secrets.save({ userId, type: secretType, key: secretKey, label: "Meeting voice profiles", value: JSON.stringify(profiles) });
  }

  list(userId: string): MeetingVoiceProfile[] {
    return this.read(userId).map(({ id, name, recordedAt, start }) => ({ id, name, recordedAt, start }));
  }

  sample(userId: string, id: string): Buffer | undefined {
    const pcm = this.read(userId).find(profile => profile.id === id)?.pcm;
    if (!pcm) return;
    const size = Buffer.byteLength(pcm, "base64");
    const header = Buffer.alloc(44);
    header.write("RIFF", 0);
    header.writeUInt32LE(size + 36, 4);
    header.write("WAVEfmt ", 8);
    header.writeUInt32LE(16, 16);
    header.writeUInt16LE(1, 20);
    header.writeUInt16LE(1, 22);
    header.writeUInt32LE(16_000, 24);
    header.writeUInt32LE(32_000, 28);
    header.writeUInt16LE(2, 32);
    header.writeUInt16LE(16, 34);
    header.write("data", 36);
    header.writeUInt32LE(size, 40);
    return Buffer.concat([header, Buffer.from(pcm, "base64")]);
  }

  update(userId: string, id: string, name?: string): boolean {
    const profiles = this.read(userId);
    const index = profiles.findIndex(profile => profile.id === id);
    if (index < 0) return false;
    if (name === undefined) profiles.splice(index, 1);
    else {
      const { id, recordedAt, start, embedding } = profiles[index]!;
      profiles[index] = { id, recordedAt, start, embedding, name };
    }
    this.write(userId, profiles);
    return true;
  }

  remember(userId: string, owner: VoiceProfile | undefined, recordedAt: string, candidates: unknown): void {
    if (!guestEnrollmentReady(owner) || !Array.isArray(candidates) || candidates.length > 12) return;
    const profiles = this.read(userId);
    const count = profiles.length;
    let pending = profiles.filter(profile => profile.name === null).length;
    for (const candidate of candidates) {
      if (profiles.length >= 100 || pending >= 12) break;
      if (!candidate || typeof candidate !== "object") continue;
      const { embeddings, pcm, start } = candidate as Record<string, unknown>;
      if (!Array.isArray(embeddings) || embeddings.length < 2 || embeddings.length > 15
        || typeof start !== "number" || !Number.isFinite(start) || start < 0 || start > MEETING_MAX_SECONDS - 4
        || typeof pcm !== "string" || pcm.length !== Math.ceil(sampleBytes / 3) * 4
        || !/^[A-Za-z0-9+/]+={0,2}$/.test(pcm) || Buffer.byteLength(pcm, "base64") !== sampleBytes) continue;
      const samples = embeddings.map(parseVoiceEmbedding);
      if (!samples.every((sample): sample is VoiceEmbedding => !!sample && sample.model === owner.model
        && sample.vector.length === owner.average.length && sample.vector.length === owner.anchor.length
        && cosine(sample.vector, owner.average) < 0.45 && cosine(sample.vector, owner.anchor) < 0.45)) continue;
      const embedding = samples[0]!;
      if (samples.some(sample => cosine(embedding.vector, sample.vector) < 0.78)) continue;
      // Leave ambiguous matches alone instead of creating duplicate identities.
      if (profiles.some(profile => profile.embedding.model === embedding.model
        && samples.some(sample => cosine(profile.embedding.vector, sample.vector) >= 0.60))) continue;
      profiles.push({ id: randomUUID(), name: null, recordedAt, start, embedding, pcm });
      pending++;
    }
    if (profiles.length > count) this.write(userId, profiles);
  }
}
