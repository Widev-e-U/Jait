# Meeting recording services

Run the services on the gateway host, or on a trusted private network. The two
reference Python adapters listen on loopback. Jait uses the saved service URLs
from the gateway rather than from the device recording the audio.

| Settings field | Loopback example | Service contract |
| --- | --- | --- |
| Parakeet URL | `http://127.0.0.1:18170` | `GET /health` returns `{"ready":true}`. `POST /transcribe` takes binary audio and returns `{"segments":[{"start":0.0,"text":"…"}]}` with timestamps in seconds. |

Save the Parakeet URL in meeting settings. Your chat provider receives transcript text for live questions and automatic summaries. Open **Memory → Meetings** to browse the Markdown notes by year and month, edit them, or copy their source.

The gateway owner's chat microphone also uses the saved Parakeet URL when one
is set. Chat dictation only needs Parakeet. Press **Done** to keep the cleaned
transcript in the draft or use the send arrow to stop and submit in one action.

## Optional voice profile

The TypeScript gateway supports learning an owner's voice profile from future
chat dictations. On the Parakeet host, download the
[CampPlus speaker embedding model](https://github.com/k2-fsa/sherpa-onnx/releases/tag/speaker-recongition-models)
(`3dspeaker_speech_campplus_sv_zh-cn_16k-common.onnx`) and extract the
[Pyannote segmentation model](https://github.com/k2-fsa/sherpa-onnx/releases/tag/speaker-segmentation-models)
(`sherpa-onnx-pyannote-segmentation-3-0.tar.bz2`). Start Parakeet with both options:

```sh
python scripts/meeting-recording/parakeet-server.py --model-dir "$parakeet_model_dir" \
  --speaker-model "$campplus_onnx" --speaker-segmentation-model "$pyannote_onnx"
```

In **Memory → Biometric data → Voice profile**, save the name
Jait should use for your speaker label. Record at least three new dictations
with several seconds of clear speech while you're speaking alone. Jait accepts
consistent samples, updates the encrypted profile from later dictations, and
uses it for final live transcript lines and batch transcription. Short,
overlapping, or weakly matching meeting passages stay unnamed. You can edit
automatic names in the live recorder. Choose **Remove voice profile** to delete the
profile and turn off learning. Previous dictations are unavailable for training.
The gateway keeps profile vectors and recent deduplication hashes. The adapter
handles audio in memory, and Jait does not archive dictation audio for this feature.
Use a trusted private Parakeet endpoint because the gateway sends the profile's
reference vector to the adapter for matching.

Once your own voice profile is ready, **Memory → Biometric data → Meeting voice
profiles** can collect profiles for other meeting speakers with their permission.
Enable collection there and restart Parakeet with the current adapter code if
it was already running. A separate local analysis looks for consistent, clear
speech well outside the owner match range. When you return to Jait, it offers a
four-second excerpt so you can name or discard the profile. Naming a profile
removes its audio excerpt. You can rename or delete saved profiles in Memory.

## Example service setup

On Linux, create a virtual environment with `sherpa-onnx==2.0.3` and `numpy`.
Install FFmpeg with the `fd` protocol enabled. Download and extract the
[Parakeet TDT v3 INT8 model](https://k2-fsa.github.io/sherpa/onnx/pretrained_models/offline-transducer/nemo-transducer-models.html).

```sh
python scripts/meeting-recording/parakeet-server.py --model-dir "$parakeet_model_dir"
```

Failed uploads can be resumed on the originating device. Stopping the recorder
starts the save to Jait Memory automatically. Jait uses the
live transcript and speaker edits, and transcribes the recording if preview
audio was missed. After a complete upload, the gateway keeps processing if the client disconnects
and resumes from saved stages after a gateway restart. Raw audio is removed from
the active job once transcription is checkpointed, or after speaker analysis when
meeting voice collection is enabled. Records have a two-hour,
96 MiB upper bound.

Windows Tauri combines the microphone with audio from the default Windows
playback device. Choose that output in the call app. Other Tauri platforms
capture the microphone. Android captures the microphone with a foreground
notification and a Stop action. Android and call apps control concurrent
microphone availability and playback capture permissions.
