"""Loopback-only Parakeet TDT v3 audio adapter for the Jait gateway."""
import argparse
import json
import logging
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from subprocess import run, SubprocessError

import numpy as np
import sherpa_onnx

from speaker_profile import MAX_ENROLL_SECONDS, SAMPLE_RATE, SpeakerProfile

WINDOW_SECONDS = 25
MAX_SECONDS = 7200
MAX_BYTES = 96 * 1024 * 1024


def transcription_ranges(samples, speakers, reference):
    start = 0
    if reference is not None:
        try:
            matches = speakers.matches(samples, reference)
        except (RuntimeError, ValueError):
            logging.warning("Speaker matching failed for a transcription window")
            matches = []
        for match_start, match_end in matches:
            if match_start > start:
                yield start, match_start, False
            yield match_start, match_end, True
            start = match_end
    if start < len(samples):
        yield start, len(samples), False


def segments(recognizer, audio, speakers=None, reference=None):
    window = WINDOW_SECONDS * SAMPLE_RATE
    for offset in range(0, len(audio), window):
        samples = audio[offset:offset + window].astype(np.float32) / 32768
        for start, end, match in transcription_ranges(samples, speakers, reference):
            part = samples[start:end]
            if not np.any(np.abs(part) > 0.001):
                continue
            stream = recognizer.create_stream()
            stream.accept_waveform(SAMPLE_RATE, part)
            recognizer.decode_stream(stream)
            result = stream.result
            if result.text.strip():
                first_token = result.timestamps[0] if len(result.timestamps) else 0
                segment = {"start": (offset + start) / SAMPLE_RATE + max(0, float(first_token)),
                           "text": result.text.strip()}
                if match:
                    segment["ownerMatch"] = True
                yield segment

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model-dir", type=Path, required=True)
    parser.add_argument("--port", type=int, default=18170)
    parser.add_argument("--threads", type=int, default=4)
    parser.add_argument("--speaker-model", type=Path)
    parser.add_argument("--speaker-segmentation-model", type=Path)
    parser.add_argument("--speaker-match-threshold", type=float, default=0.75)
    args = parser.parse_args()
    if bool(args.speaker_model) != bool(args.speaker_segmentation_model):
        parser.error("--speaker-model and --speaker-segmentation-model must be supplied together")
    if not 0 < args.speaker_match_threshold <= 1:
        parser.error("--speaker-match-threshold must be in (0, 1]")
    speakers = SpeakerProfile(args.speaker_model, args.speaker_segmentation_model, args.threads,
                              args.speaker_match_threshold) if args.speaker_model else None
    recognizer = sherpa_onnx.OfflineRecognizer.from_transducer(
        encoder=str(args.model_dir / "encoder.int8.onnx"), decoder=str(args.model_dir / "decoder.int8.onnx"),
        joiner=str(args.model_dir / "joiner.int8.onnx"), tokens=str(args.model_dir / "tokens.txt"),
        num_threads=args.threads, model_type="nemo_transducer",
    )

    class Handler(BaseHTTPRequestHandler):
        def setup(self):
            super().setup()
            self.connection.settimeout(60)

        def respond(self, status, payload):
            response = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(response)))
            self.end_headers()
            self.wfile.write(response)

        def do_GET(self):
            if self.path == "/health":
                health = {"ready": True}
                if speakers is not None:
                    health["speakerModel"] = speakers.model_id
                self.respond(200, health)
            else:
                self.send_error(404)

        def do_POST(self):
            if self.path not in ("/transcribe", "/speaker-candidates"):
                self.send_error(404)
                return
            try:
                size = int(self.headers.get("Content-Length", "0"))
                if not 0 < size <= MAX_BYTES:
                    self.send_error(413)
                    return
                # Android's MP4 metadata may follow the audio and require a
                # seekable input. Pass one anonymous file with no path access.
                with os.fdopen(os.memfd_create("jait-meeting"), "w+b") as source:
                    remaining = size
                    while remaining:
                        chunk = self.rfile.read(min(remaining, 512 * 1024))
                        if not chunk:
                            self.send_error(400)
                            return
                        source.write(chunk)
                        remaining -= len(chunk)
                    source.seek(0)
                    pcm = run(["ffmpeg", "-nostdin", "-v", "error", "-protocol_whitelist", "fd,pipe",
                               "-format_whitelist", "wav,matroska,webm,ogg,mov,mp4,m4a,3gp,3g2,mj2,aac,mp3",
                               "-fd", str(source.fileno()), "-i", "fd:", "-map", "0:a:0", "-vn", "-ac", "1",
                               "-ar", str(SAMPLE_RATE), "-t", str(MAX_SECONDS + 1), "-f", "s16le", "pipe:1"],
                              pass_fds=(source.fileno(),), capture_output=True, check=True, timeout=180).stdout
                if len(pcm) > MAX_SECONDS * SAMPLE_RATE * 2:
                    self.send_error(413)
                    return
                audio = np.frombuffer(pcm, dtype="<i2")
                reference = None
                if speakers is not None:
                    reference = speakers.reference(self.headers.get("X-Jait-Speaker-Model"),
                                                   self.headers.get("X-Jait-Speaker-Reference"))
                if self.path == "/speaker-candidates":
                    try:
                        candidates = speakers.guests(audio, reference) if reference is not None else []
                    except (RuntimeError, ValueError):
                        logging.warning("Could not extract meeting speaker candidates")
                        candidates = []
                    self.respond(200, candidates)
                    return
                result = {"segments": list(segments(recognizer, audio, speakers, reference))}
                if speakers is not None and result["segments"] and self.headers.get("X-Jait-Speaker-Enroll") == "1":
                    try:
                        embedding = speakers.enroll(audio[:MAX_ENROLL_SECONDS * SAMPLE_RATE].astype(np.float32) / 32768)
                        if embedding is not None:
                            result["embedding"] = embedding
                    except (RuntimeError, ValueError):
                        logging.warning("Could not extract a dictation embedding")
                self.respond(200, result)
            except (ValueError, SubprocessError):
                self.send_error(422, "Unable to decode recording")
            except (TimeoutError, BrokenPipeError, ConnectionResetError):
                return

    with HTTPServer(("127.0.0.1", args.port), Handler) as server:
        server.serve_forever()


if __name__ == "__main__":
    main()
