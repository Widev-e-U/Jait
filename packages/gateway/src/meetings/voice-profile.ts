import { createHash, randomUUID } from "node:crypto";

const minimumSamples = 3;
const maxRecentSamples = 24;

export interface VoiceEmbedding {
  model: string;
  vector: number[];
}

export interface VoiceProfile {
  enrollmentId: string;
  label: string;
  samples: number;
  model?: string;
  anchor?: number[];
  average?: number[];
  recent: string[];
}

export function newVoiceProfile(label: string): VoiceProfile {
  return { enrollmentId: randomUUID(), label, samples: 0, recent: [] };
}

function normalize(vector: number[]): number[] | undefined {
  const norm = Math.hypot(...vector);
  return Number.isFinite(norm) && norm > 0 ? vector.map(value => value / norm) : undefined;
}

export function parseVoiceEmbedding(value: unknown): VoiceEmbedding | undefined {
  if (!value || typeof value !== "object") return;
  const { model, vector } = value as VoiceEmbedding;
  if (typeof model !== "string" || !/^[a-f0-9]{64}$/.test(model) || !Array.isArray(vector)
    || vector.length < 16 || vector.length > 1024 || !vector.every(Number.isFinite)) return;
  const unit = normalize(vector);
  if (unit) return { model, vector: unit };
}

export function cosine(first: number[], second: number[]): number {
  if (first.length !== second.length) return -1;
  return first.reduce((sum, component, index) => sum + component * second[index]!, 0);
}

export function learnFromDictation(profile: VoiceProfile, sample: VoiceEmbedding, audio: Buffer): VoiceProfile {
  const digest = createHash("sha256").update(audio).digest("hex");
  if (profile.recent.includes(digest)) return profile;
  const sameModel = profile.model === sample.model;
  const anchor = sameModel ? profile.anchor : undefined;
  const average = sameModel ? profile.average : undefined;
  if (anchor && average && (cosine(anchor, sample.vector) < 0.65 || cosine(average, sample.vector) < 0.70)) return profile;
  const samples = sameModel ? profile.samples : 0;
  const weight = Math.min(samples, 20);
  const next = average && normalize(sample.vector.map((component, index) => component + weight * average[index]!));
  return { ...profile, model: sample.model, anchor: anchor ?? sample.vector,
    average: next || sample.vector, samples: samples + 1, recent: [...profile.recent, digest].slice(-maxRecentSamples) };
}

export function guestEnrollmentReady(profile?: VoiceProfile): profile is VoiceProfile & { model: string; anchor: number[]; average: number[] } {
  return !!profile && profile.samples >= minimumSamples && !!profile.model && !!profile.anchor && !!profile.average;
}

export function voiceMatchHeaders(profile?: VoiceProfile): Record<string, string> {
  if (!profile || profile.samples < minimumSamples || !profile.model || !profile.average) return {};
  const vector = Buffer.alloc(profile.average.length * 4);
  profile.average.forEach((value, index) => vector.writeFloatLE(value, index * 4));
  return { "x-jait-speaker-model": profile.model, "x-jait-speaker-reference": vector.toString("base64") };
}
