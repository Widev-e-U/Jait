"""Local speaker embeddings and conservative owner matching for Parakeet."""
import base64
import binascii
import hashlib
from math import ceil

from bisect import bisect_left

import numpy as np
import sherpa_onnx

SAMPLE_RATE = 16000
MIN_MATCH_SECONDS = 2.5
MIN_ENROLL_SECONDS = 4
MAX_ENROLL_SECONDS = 40


class SpeakerProfile:
    def __init__(self, embedding_model, segmentation_model, threads, match_threshold):
        with embedding_model.open('rb') as model:
            self.model_id = hashlib.file_digest(model, 'sha256').hexdigest()
        embedding = sherpa_onnx.SpeakerEmbeddingExtractorConfig(
            model=str(embedding_model), num_threads=threads,
        )
        config = sherpa_onnx.OfflineSpeakerDiarizationConfig(
            segmentation=sherpa_onnx.OfflineSpeakerSegmentationModelConfig(
                pyannote=sherpa_onnx.OfflineSpeakerSegmentationPyannoteModelConfig(model=str(segmentation_model)),
                num_threads=threads,
            ),
            embedding=embedding,
            clustering=sherpa_onnx.FastClusteringConfig(num_clusters=-1, threshold=0.5),
            min_duration_on=0.3,
            min_duration_off=0.2,
        )
        if not config.validate():
            raise ValueError('Invalid speaker model configuration')
        self.diarization = sherpa_onnx.OfflineSpeakerDiarization(config)
        self.extractor = sherpa_onnx.SpeakerEmbeddingExtractor(embedding)
        self.match_threshold = match_threshold

    def embedding(self, audio):
        stream = self.extractor.create_stream()
        stream.accept_waveform(sample_rate=SAMPLE_RATE, waveform=audio)
        stream.input_finished()
        if not self.extractor.is_ready(stream):
            return None
        vector = np.asarray(self.extractor.compute(stream), dtype=np.float32)
        norm = np.linalg.norm(vector)
        return vector / norm if np.isfinite(norm) and norm > 0 else None

    def speech_regions(self, audio):
        for turn in self.diarization.process(audio).sort_by_start_time():
            start = max(0, round(turn.start * SAMPLE_RATE))
            end = min(len(audio), round(turn.end * SAMPLE_RATE))
            if end > start:
                yield start, end, turn.speaker

    def enroll(self, audio):
        # Clip the work on long dictations. Select speech only and reject multiple speakers.
        audio = audio[:MAX_ENROLL_SECONDS * SAMPLE_RATE]
        if len(audio) < MIN_ENROLL_SECONDS * SAMPLE_RATE:
            return None
        turns = list(self.speech_regions(audio))
        if len({speaker for _, _, speaker in turns}) != 1:
            return None
        speech = np.concatenate([audio[start:end] for start, end, _ in turns])
        if len(speech) < MIN_ENROLL_SECONDS * SAMPLE_RATE:
            return None
        vector = self.embedding(speech)
        return {'model': self.model_id, 'vector': vector.tolist()} if vector is not None else None

    def reference(self, model_id, encoded):
        if model_id != self.model_id or not encoded or len(encoded) != 4 * ((4 * self.extractor.dim + 2) // 3):
            return None
        try:
            vector = np.frombuffer(base64.b64decode(encoded, validate=True), dtype='<f4')
        except (ValueError, binascii.Error):
            return None
        norm = np.linalg.norm(vector)
        if len(vector) == self.extractor.dim and np.isfinite(norm) and 0.99 <= norm <= 1.01:
            return vector / norm
        return None

    def guests(self, audio, reference):
        """Return samples only for consistent, clearly different diarization clusters."""
        candidates = []
        window = 60 * SAMPLE_RATE
        sample_size = 4 * SAMPLE_RATE
        for offset in range(0, len(audio), window):
            pcm = audio[offset:offset + window]
            if len(pcm) < 2 * sample_size:
                continue
            samples = pcm.astype(np.float32) / 32768
            turns = list(self.speech_regions(samples))
            starts = [start for start, _, _ in turns]
            latest_end = 0
            clusters = {}
            for i, (start, end, speaker) in enumerate(turns):
                overlapping = start < latest_end or bisect_left(starts, end) > i + 1
                latest_end = max(latest_end, end)
                if overlapping or end - start < sample_size:
                    continue
                clusters.setdefault(speaker, []).append((start, end))
            for ranges in clusters.values():
                # Take two separate turns and check every clean four-second block.
                if len(ranges) < 2:
                    continue
                vectors = []
                for start, end in ranges:
                    for block_end in range(start + sample_size, end + 1, sample_size):
                        vector = self.embedding(samples[block_end - sample_size:block_end])
                        if vector is None or np.dot(reference, vector) >= 0.45:
                            break
                        vectors.append(vector)
                    else:
                        continue
                    break
                else:
                    if len(vectors) < 2 or any(np.dot(vectors[0], vector) < 0.78 for vector in vectors[1:]):
                        continue
                    start = ranges[0][0]
                    candidates.append({
                        'embeddings': [{'model': self.model_id, 'vector': vector.tolist()} for vector in vectors],
                        'pcm': base64.b64encode(pcm[start:start + sample_size].tobytes()).decode('ascii'),
                        'start': (offset + start) / SAMPLE_RATE,
                    })
                    if len(candidates) >= 12:
                        return candidates
        return candidates

    def matches(self, audio, reference):
        """Return verified single-speaker ranges; overlapping and short speech stays unnamed."""
        if len(audio) < MIN_MATCH_SECONDS * SAMPLE_RATE:
            return []
        turns = list(self.speech_regions(audio))
        matches = []
        for i, (start, end, _) in enumerate(turns):
            if end - start < MIN_MATCH_SECONDS * SAMPLE_RATE:
                continue
            if any(start < other_end and other_start < end
                   for j, (other_start, other_end, _) in enumerate(turns) if i != j):
                continue
            # Verify throughout a long turn so that a merged cluster does not
            # assign a brief second speaker to the owner based on its average.
            windows = np.array_split(audio[start:end], ceil((end - start) / (6 * SAMPLE_RATE)))
            vectors = [self.embedding(window) for window in windows]
            if all(vector is not None and np.dot(reference, vector) >= self.match_threshold for vector in vectors):
                matches.append((start, end))
        return matches
