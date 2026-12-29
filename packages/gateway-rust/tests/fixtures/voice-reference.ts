import { loadConfig } from '../../../gateway/src/config.ts';
import { VoiceService } from '../../../gateway/src/voice/service.ts';

const [fixture, ...providers] = process.argv.slice(2);
if (!fixture || !/^http:\/\/127\.0\.0\.1:\d+$/.test(fixture)) throw new Error("Expected an isolated voice fixture");
const voice = new VoiceService();
const signal = AbortSignal.timeout(5_000);
const prompt = '  Jait  ';
const cases = {
  'whisper-default': () => voice.transcribeViaWhisper({
    audioBase64: 'ZGVmYXVsdCBhdWRpbw==', whisperUrl: fixture, prompt: loadConfig().sttPrompt, signal,
  }),
  'whisper-raw': () => voice.transcribeViaWhisper({
    audioBase64: 'cmF3IGF1ZGlv', whisperUrl: fixture, signal,
  }),
  'whisper-prompted': () => voice.transcribeViaWhisper({
    audioBase64: 'cHJvbXB0ZWQgYXVkaW8=', whisperUrl: fixture, prompt, signal,
  }),
  gpt: () => voice.transcribeViaGpt({
    audioBase64: 'aGk=', apiKey: 'gpt-key', baseUrl: `${fixture}/v1/`,
    model: 'gpt-4o-mini-transcribe', prompt, signal,
  }),
  elevenlabs: () => voice.transcribeViaElevenLabs({
    audioBase64: 'aGk=', apiKey: 'el-key', endpoint: `${fixture}/v1/speech-to-text/`,
    model: 'scribe_v2', languageCode: 'de', signal,
  }),
};
console.log(JSON.stringify(await Promise.all(providers.map(provider => {
  if (!Object.hasOwn(cases, provider)) throw new Error("Unknown transcription case");
  return cases[provider as keyof typeof cases]();
}))));
