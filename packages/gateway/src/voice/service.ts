import type { ConsentManager } from "../security/consent-manager.js";

export interface VoiceState {
  sessionId: string;
  wakeWordEnabled: boolean;
  talkModeEnabled: boolean;
  listening: boolean;
  lastTranscriptAt?: string;
  lastSpokenAt?: string;
}

export interface TranscriptionResult {
  text: string;
  wakeWordDetected: boolean;
  sentToAgent: boolean;
}

export class VoiceService {
  private readonly bySession = new Map<string, VoiceState>();

  getState(sessionId: string): VoiceState {
    const existing = this.bySession.get(sessionId);
    if (existing) return existing;
    const created: VoiceState = {
      sessionId,
      wakeWordEnabled: true,
      talkModeEnabled: false,
      listening: false,
    };
    this.bySession.set(sessionId, created);
    return created;
  }

  updateState(sessionId: string, patch: Partial<Omit<VoiceState, "sessionId">>): VoiceState {
    const current = this.getState(sessionId);
    const next = { ...current, ...patch, sessionId };
    this.bySession.set(sessionId, next);
    return next;
  }

  transcribe(input: { transcript?: string; audioBase64?: string; sessionId: string }): TranscriptionResult {
    const raw = (input.transcript ?? this.decodeAudioAsText(input.audioBase64) ?? "").trim();
    const text = VoiceService.normalizeTranscript(raw);
    const wakeWordDetected = /\bhey\s+jait\b/i.test(text);
    const state = this.getState(input.sessionId);

    if (wakeWordDetected && state.wakeWordEnabled) {
      this.updateState(input.sessionId, { listening: true });
    }

    if (text.length > 0) {
      this.updateState(input.sessionId, { lastTranscriptAt: new Date().toISOString() });
    }

    return {
      text,
      wakeWordDetected,
      sentToAgent: text.length > 0,
    };
  }

  speak(input: { sessionId: string; text: string }): { ok: true; audioBase64: string; mimeType: string } {
    this.updateState(input.sessionId, { lastSpokenAt: new Date().toISOString() });
    return {
      ok: true,
      audioBase64: Buffer.from(input.text, "utf8").toString("base64"),
      mimeType: "text/plain;base64",
    };
  }

  resolveConsentFromUtterance(
    consentManager: ConsentManager,
    input: { text: string; sessionId?: string },
  ): { handled: boolean; approved?: boolean; requestId?: string } {
    const normalized = input.text.trim().toLowerCase();
    const pending = consentManager.listPending(input.sessionId);
    if (pending.length === 0) return { handled: false };

    const target = pending[0];
    if (!target) return { handled: false };

    if (/^yes\b/.test(normalized)) {
      consentManager.approve(target.id, "voice", input.text);
      return { handled: true, approved: true, requestId: target.id };
    }
    if (/^(no|stop)\b/.test(normalized)) {
      consentManager.reject(target.id, "voice", input.text);
      return { handled: true, approved: false, requestId: target.id };
    }

    return { handled: false };
  }

  /**
   * Transcribe audio via a local Faster Whisper HTTP server.
   * The server exposes POST /transcribe accepting raw WAV body.
   * Returns the transcribed text or null on failure.
   */
  async transcribeViaWhisper(input: {
    audioBase64: string;
    whisperUrl: string;
    prompt?: string;
    signal?: AbortSignal;
  }): Promise<string | null> {
    const baseUrl = input.whisperUrl.replace(/\/+$/, "");
    const url = `${baseUrl}/transcribe`;
    const audioBuffer = Buffer.from(input.audioBase64, "base64");

    const prompt = input.prompt?.trim();
    const res = prompt
      ? await fetch(url, {
          method: "POST",
          signal: input.signal,
          body: (() => {
            const form = new FormData();
            form.append("audio", new Blob([audioBuffer], { type: "audio/wav" }), "audio.wav");
            form.append("prompt", prompt);
            return form;
          })(),
        })
      : await fetch(url, {
          method: "POST",
          signal: input.signal,
          headers: { "Content-Type": "audio/wav" },
          body: audioBuffer,
        });

    if (!res.ok) return null;
    const data = (await res.json()) as { text?: string };
    return data.text ?? null;
  }

  async transcribeViaGpt(input: {
    audioBase64: string;
    apiKey: string;
    baseUrl: string;
    model: string;
    prompt?: string;
    signal?: AbortSignal;
  }): Promise<string | null> {
    const url = `${input.baseUrl.replace(/\/+$/, "")}/audio/transcriptions`;
    const form = new FormData();
    const audioBuffer = Buffer.from(input.audioBase64, "base64");
    form.append("file", new Blob([audioBuffer], { type: "audio/wav" }), "audio.wav");
    form.append("model", input.model);
    if (input.prompt?.trim()) form.append("prompt", input.prompt.trim());

    const res = await fetch(url, {
      method: "POST",
      signal: input.signal,
      headers: { Authorization: `Bearer ${input.apiKey}` },
      body: form,
    });

    if (!res.ok) return null;
    const data = (await res.json()) as { text?: string };
    return data.text ?? null;
  }

  async transcribeViaElevenLabs(input: {
    audioBase64: string;
    apiKey: string;
    model: string;
    languageCode?: string;
    endpoint?: string;
    signal?: AbortSignal;
  }): Promise<string | null> {
    const url = (input.endpoint || "https://api.elevenlabs.io/v1/speech-to-text").replace(/\/+$/, "");
    const form = new FormData();
    const audioBuffer = Buffer.from(input.audioBase64, "base64");
    form.append("file", new Blob([audioBuffer], { type: "audio/wav" }), "audio.wav");
    form.append("model_id", input.model);
    if (input.languageCode) form.append("language_code", input.languageCode);

    const res = await fetch(url, {
      method: "POST",
      signal: input.signal,
      headers: { "xi-api-key": input.apiKey },
      body: form,
    });

    if (!res.ok) return null;
    const data = (await res.json()) as { text?: string };
    return data.text ?? null;
  }

  /**
   * Forward audio to a Home Assistant Wyoming/Whisper STT endpoint.
   * Returns the transcribed text or null on failure.
   */
  async transcribeViaWyoming(input: {
    audioBase64: string;
    haUrl: string;
    haToken: string;
    sttEntity?: string;
    signal?: AbortSignal;
  }): Promise<string | null> {
    const entity = input.sttEntity || "stt.faster_whisper";
    const url = `${input.haUrl.replace(/\/+$/, "")}/api/stt/${entity}`;
    const audioBuffer = Buffer.from(input.audioBase64, "base64");

    const res = await fetch(url, {
      method: "POST",
      signal: input.signal,
      headers: {
        Authorization: `Bearer ${input.haToken}`,
        "Content-Type": "audio/wav",
        "X-Speech-Content": "language=de, format=wav, codec=pcm, bit_rate=16, sample_rate=16000, channel=1",
      },
      body: audioBuffer,
    });

    if (!res.ok) return null;
    const data = (await res.json()) as { result?: string; text?: string };
    if (data.result === "success" && data.text) return data.text;
    return null;
  }

  private decodeAudioAsText(audioBase64?: string): string | null {
    if (!audioBase64) return null;
    try {
      return Buffer.from(audioBase64, "base64").toString("utf8");
    } catch {
      return null;
    }
  }

  /**
   * Correct common speech-to-text mishearings of the proper noun "Jait"
   * (spelled J-A-I-T). Even with a transcription prompt, models emit "Jade",
   * "Jate", "J.", "J.A.T." or hear a spoken "J-A-I-T" as "C-H-A-I-T". This
   * normalises every one of those back to "Jait" so downstream wake-word
   * detection and the LLM see the correct spelling.
   *
   * Deliberately conservative outside an address position: ambiguous
   * single-letter or short forms ("J", "jit") are only rewritten at the
   * start of a transcript or right after a greeting, where they can only be
   * a truncated address. Unrelated words merely containing a variant
   * ("jaded") are untouched.
   */
  static normalizeTranscript(text: string): string {
    if (!text) return text;
    const preserveCase = (match: string) =>
      match === match.toUpperCase() ? "JAIT" : "Jait";
    let out = text;
    // Spelled-out forms spoken letter by letter: "J-A-I-T", "J A I T",
    // "J.A.I.T.", the misheard "C-H-A-I-T", and "J.A.T." with the I dropped.
    out = out.replace(
      /\b(?:j\.a\.i\.t\.?|c\.h\.a\.i\.t\.?|j\.a\.t\.?|j[\s-]+a[\s-]+i[\s-]+t|c[\s-]+h[\s-]+a[\s-]+i[\s-]+t|j[\s-]+a[\s-]+t)(?![\p{L}\p{N}])/giu,
      "Jait",
    );
    // Truncated address: a lone "J" as the whole transcript, "J." at the
    // start or after a greeting, and a bare "J" right after a greeting.
    out = out.replace(/^\s*[Jj]\s*$/, "Jait");
    out = out.replace(
      /^(\s*(?:(?:hey|hi|hallo|hello|hej|okay|ok)[\s,]+)?)[Jj]\.(?=\s|$)/iu,
      "$1Jait",
    );
    out = out.replace(
      /^(\s*(?:(?:hey|hi|hallo|hello|hej|okay|ok)[\s,]+)+)[Jj](?=[\s,]|$)/iu,
      "$1Jait",
    );
    // Address-position variants that are real words elsewhere ("jit"):
    // only rewritten directly after a greeting.
    out = out.replace(
      /^(\s*(?:(?:hey|hi|hallo|hello|hej|okay|ok)[\s,]+)+)(?:jit)\b/iu,
      "$1Jait",
    );
    // Whole-word mishearings anywhere in the sentence.
    out = out.replace(
      /\b(jade|jaid|jate|jayd|jayit|jayt|jayed|jayett|jeid|jäit|dschaid|tscheit|dscheit|tschait|tschäd|jäd|chait)\b/gi,
      preserveCase,
    );
    return out;
  }
}
