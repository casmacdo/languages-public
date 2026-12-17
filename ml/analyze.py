#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10,<3.13"
# dependencies = [
#   "torch",
#   "torchaudio",
#   "torchvision",
#   "whisperx>=3.3.0",
#   "spacy>=3.8.0,<3.9.0",
#   "fr-core-news-sm @ https://github.com/explosion/spacy-models/releases/download/fr_core_news_sm-3.8.0/fr_core_news_sm-3.8.0-py3-none-any.whl",
# ]
#
# [tool.uv.sources]
# # Swap "cpu" to "cu124" below when running on an NVIDIA CUDA GPU host.
# torch = { index = "pytorch-cpu" }
# torchaudio = { index = "pytorch-cpu" }
# torchvision = { index = "pytorch-cpu" }
#
# [[tool.uv.index]]
# name = "pytorch-cpu"
# url = "https://download.pytorch.org/whl/cpu"
# explicit = true
# ///
"""Stateless local French speech analysis sidecar: audio path -> AnalysisResult JSON on stdout."""

from __future__ import annotations

import argparse
import array
import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
import wave
from pathlib import Path
from typing import Any

# PyTorch 2.6+ defaults torch.load(weights_only=True), which breaks pyannote/whisperx VAD checkpoints.
os.environ.setdefault("TORCH_FORCE_NO_WEIGHTS_ONLY_LOAD", "1")

MIN_CLIP_MS = 4_000
MAX_CLIP_MS = 12_000
PAUSE_SPLIT_MS = 450
MERGE_GAP_MAX_MS = 1_000
EDGE_PAD_MS = 80
SENTENCE_ENDINGS = (".", "!", "?", "…")
NON_LEXICAL_POS = {"PUNCT", "SPACE", "SYM"}


def log(msg: str) -> None:
    print(f"[analyze.py] {msg}", file=sys.stderr, flush=True)


def extract_aligned_words(aligned_result: dict[str, Any]) -> list[dict[str, Any]]:
    """Flatten WhisperX aligned segments into clean word-level records with interpolated bounds."""
    words: list[dict[str, Any]] = []
    for seg in aligned_result.get("segments", []):
        seg_start = float(seg.get("start", 0.0))
        seg_end = float(seg.get("end", seg_start))
        raw_words = seg.get("words") or []
        if not raw_words:
            text = (seg.get("text") or "").strip()
            if not text or seg_end <= seg_start:
                continue
            tokens = text.split()
            step = (seg_end - seg_start) / max(len(tokens), 1)
            for idx, tok in enumerate(tokens):
                w_start = seg_start + idx * step
                w_end = seg_start + (idx + 1) * step
                words.append(
                    {
                        "word": tok,
                        "start_ms": max(0, round(w_start * 1000)),
                        "end_ms": max(0, round(w_end * 1000)),
                    }
                )
            continue

        # Fill missing start/end timestamps smoothly using neighbors or segment bounds
        n = len(raw_words)
        starts: list[float | None] = [
            float(w["start"]) if w.get("start") is not None else None for w in raw_words
        ]
        ends: list[float | None] = [
            float(w["end"]) if w.get("end") is not None else None for w in raw_words
        ]
        for idx, raw_w in enumerate(raw_words):
            tok = (raw_w.get("word") or "").strip()
            if not tok:
                continue
            st = starts[idx]
            en = ends[idx]
            if st is None:
                prev_end = next(
                    (ends[j] for j in range(idx - 1, -1, -1) if ends[j] is not None),
                    seg_start,
                )
                st = prev_end
            if en is None:
                next_start = next(
                    (starts[j] for j in range(idx + 1, n) if starts[j] is not None),
                    seg_end,
                )
                en = max(st + 0.05, next_start)
            start_ms = max(0, round(st * 1000))
            end_ms = max(start_ms + 10, round(en * 1000))
            words.append({"word": tok, "start_ms": start_ms, "end_ms": end_ms})

    words.sort(key=lambda w: (w["start_ms"], w["end_ms"]))
    return words


def build_utterance_chunks(
    words: list[dict[str, Any]], duration_ms: int
) -> list[list[dict[str, Any]]]:
    """Group word timestamps into natural 4-12s utterances split on punctuation or pauses."""
    if not words:
        return []

    raw_chunks: list[list[dict[str, Any]]] = []
    current: list[dict[str, Any]] = []

    for w in words:
        if not current:
            current.append(w)
            continue

        prev = current[-1]
        gap_ms = max(0, w["start_ms"] - prev["end_ms"])
        cur_dur_ms = prev["end_ms"] - current[0]["start_ms"]
        projected_dur_ms = w["end_ms"] - current[0]["start_ms"]

        ends_sentence = prev["word"].endswith(SENTENCE_ENDINGS)

        # Skip silence/music gap by starting a fresh utterance
        if gap_ms >= MERGE_GAP_MAX_MS:
            raw_chunks.append(current)
            current = [w]
            continue

        # Natural split once we're inside the target 4-12s window
        if cur_dur_ms >= MIN_CLIP_MS and (ends_sentence or gap_ms >= PAUSE_SPLIT_MS):
            raw_chunks.append(current)
            current = [w]
            continue

        # Prevent exceeding 12s: split at best pause/clause boundary inside current chunk
        if projected_dur_ms > MAX_CLIP_MS:
            split_idx = find_best_split_index(current)
            if split_idx is not None and 0 < split_idx < len(current):
                raw_chunks.append(current[:split_idx])
                current = current[split_idx:] + [w]
            else:
                raw_chunks.append(current)
                current = [w]
            continue

        current.append(w)

    if current:
        raw_chunks.append(current)

    # Merge adjacent short chunks if close together and combined <= MAX_CLIP_MS
    merged: list[list[dict[str, Any]]] = []
    for chunk in raw_chunks:
        if not merged:
            merged.append(chunk)
            continue
        prev = merged[-1]
        prev_dur = prev[-1]["end_ms"] - prev[0]["start_ms"]
        gap = chunk[0]["start_ms"] - prev[-1]["end_ms"]
        combined_dur = chunk[-1]["end_ms"] - prev[0]["start_ms"]
        if prev_dur < MIN_CLIP_MS and gap <= MERGE_GAP_MAX_MS and combined_dur <= MAX_CLIP_MS:
            merged[-1] = prev + chunk
        else:
            merged.append(chunk)

    # Keep only valid 4-12s utterances (within audio duration)
    final_chunks: list[list[dict[str, Any]]] = []
    for chunk in merged:
        dur = chunk[-1]["end_ms"] - chunk[0]["start_ms"]
        if MIN_CLIP_MS <= dur <= MAX_CLIP_MS and chunk[0]["start_ms"] < duration_ms:
            final_chunks.append(chunk)
    return final_chunks


def find_best_split_index(words: list[dict[str, Any]]) -> int | None:
    """Find best word index to split an overly long utterance (prefers punctuation/pauses)."""
    start_ms = words[0]["start_ms"]
    best_idx: int | None = None
    best_score = -1.0
    for idx in range(1, len(words)):
        left_dur = words[idx - 1]["end_ms"] - start_ms
        if left_dur < MIN_CLIP_MS:
            continue
        gap = max(0, words[idx]["start_ms"] - words[idx - 1]["end_ms"])
        prev_word = words[idx - 1]["word"]
        score = float(gap)
        if prev_word.endswith(SENTENCE_ENDINGS):
            score += 2_000.0
        elif prev_word.endswith((",", ";", ":")):
            score += 600.0
        if score > best_score:
            best_score = score
            best_idx = idx
    return best_idx


def analyze_audio(
    audio_path: Path,
    device: str,
    compute_type: str,
    model_name: str,
    language: str,
    batch_size: int,
) -> dict[str, Any]:
    import spacy
    import torch
    import whisperx

    resolved_device = device
    if resolved_device == "auto":
        resolved_device = "cuda" if torch.cuda.is_available() else "cpu"

    resolved_compute = compute_type
    if resolved_compute == "auto":
        resolved_compute = "float16" if resolved_device == "cuda" else "int8"

    log(
        f"Loading WhisperX model={model_name} device={resolved_device} compute_type={resolved_compute}"
    )
    model = whisperx.load_model(
        model_name,
        resolved_device,
        compute_type=resolved_compute,
        language=language,
    )

    log(f"Loading audio: {audio_path}")
    audio = whisperx.load_audio(str(audio_path))
    duration_ms = round(len(audio) / 16_000.0 * 1000.0)

    log("Transcribing...")
    result = model.transcribe(audio, batch_size=batch_size, language=language)

    log(f"Running wav2vec2 forced alignment ({language})...")
    align_model, metadata = whisperx.load_align_model(
        language_code=language, device=resolved_device
    )
    aligned = whisperx.align(
        result["segments"],
        align_model,
        metadata,
        audio,
        resolved_device,
        return_char_alignments=False,
    )

    log("Loading spaCy fr_core_news_sm...")
    nlp = spacy.load("fr_core_news_sm")

    words = extract_aligned_words(aligned)
    chunks = build_utterance_chunks(words, duration_ms)
    log(f"Extracted {len(words)} aligned words -> {len(chunks)} utterances (4-12s)")

    segments: list[dict[str, Any]] = []
    for idx, chunk in enumerate(chunks):
        raw_start = chunk[0]["start_ms"]
        raw_end = chunk[-1]["end_ms"]

        prev_end = chunks[idx - 1][-1]["end_ms"] if idx > 0 else 0
        next_start = chunks[idx + 1][0]["start_ms"] if idx + 1 < len(chunks) else duration_ms

        start_ms = max(prev_end, raw_start - EDGE_PAD_MS, 0)
        end_ms = min(next_start, raw_end + EDGE_PAD_MS, duration_ms)
        if end_ms <= start_ms:
            start_ms = raw_start
            end_ms = raw_end

        text = " ".join(w["word"] for w in chunk).strip()
        if not text:
            continue

        doc = nlp(text)
        tokens = [
            {"text": tok.text, "lemma": tok.lemma_, "pos": tok.pos_}
            for tok in doc
            if not tok.is_space
        ]
        lexical_count = sum(1 for tok in doc if not tok.is_space and tok.pos_ not in NON_LEXICAL_POS)
        dur_min = max((end_ms - start_ms) / 60_000.0, 1e-6)
        wpm = round(lexical_count / dur_min, 1)

        segments.append(
            {
                "start_ms": int(start_ms),
                "end_ms": int(end_ms),
                "text": text,
                "wpm": wpm,
                "words": [
                    {
                        "word": w["word"],
                        "start_ms": int(w["start_ms"]),
                        "end_ms": int(w["end_ms"]),
                    }
                    for w in chunk
                ],
                "tokens": tokens,
            }
        )

    return {
        "language": language,
        "duration_ms": int(duration_ms),
        "segments": segments,
    }


def _read_pcm_mono_16k(audio_path: Path) -> tuple[list[float], int]:
    """Read a WAV file (or transcode .webm/.opus via ffmpeg if available) to normalized mono floats."""
    if audio_path.suffix.lower() == ".wav":
        with wave.open(str(audio_path), "rb") as wf:
            n_channels = wf.getnchannels()
            sampwidth = wf.getsampwidth()
            sr = wf.getframerate()
            raw = wf.readframes(wf.getnframes())
    else:
        ffmpeg = shutil.which("ffmpeg")
        if not ffmpeg:
            raise RuntimeError(
                f"ffmpeg is required to decode non-WAV audio ({audio_path.name})"
            )
        with tempfile.NamedTemporaryFile(suffix=".wav") as tmp:
            subprocess.run(
                [ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-i", str(audio_path), "-ac", "1", "-ar", "16000", tmp.name],
                check=True,
            )
            with wave.open(tmp.name, "rb") as wf:
                n_channels = wf.getnchannels()
                sampwidth = wf.getsampwidth()
                sr = wf.getframerate()
                raw = wf.readframes(wf.getnframes())

    if sampwidth != 2:
        raise ValueError(f"Unsupported WAV sample width: {sampwidth} bytes (expected 16-bit PCM)")
    samples = array.array("h")
    samples.frombytes(raw)
    if sys.byteorder == "big":
        samples.byteswap()
    if n_channels > 1:
        mono = [
            sum(samples[i + c] for c in range(n_channels)) / (n_channels * 32768.0)
            for i in range(0, len(samples), n_channels)
        ]
    else:
        mono = [s / 32768.0 for s in samples]
    return mono, sr


def compute_acoustic_metrics(audio_path: Path) -> dict[str, Any]:
    """Deterministic signal-processing acoustic fluency metrics (no LLM grading)."""
    mono, sr = _read_pcm_mono_16k(audio_path)
    if not mono or sr <= 0:
        raise ValueError(f"Empty audio file: {audio_path}")

    duration_sec = len(mono) / float(sr)
    frame_len = max(1, int(sr * 0.020))  # 20ms frames
    hop_len = max(1, int(sr * 0.010))    # 10ms hop (100 fps)
    frame_dt = hop_len / float(sr)

    rms_env: list[float] = []
    for start in range(0, max(1, len(mono) - frame_len + 1), hop_len):
        chunk = mono[start : start + frame_len]
        rms = math.sqrt(sum(v * v for v in chunk) / len(chunk))
        rms_env.append(rms)

    peak_rms = max(rms_env) if rms_env else 0.0
    # Adaptive voicing threshold above noise floor
    vad_thresh = max(0.015, peak_rms * 0.12)
    voiced = [r >= vad_thresh for r in rms_env]

    # Syllable-nucleus proxy: local peaks in smoothed voiced RMS envelope >= 120ms apart
    smooth = [
        sum(rms_env[max(0, i - 2) : min(len(rms_env), i + 3)])
        / len(rms_env[max(0, i - 2) : min(len(rms_env), i + 3)])
        for i in range(len(rms_env))
    ]
    min_syllable_frames = max(1, int(0.12 / frame_dt))
    syllable_peaks = 0
    last_peak = -min_syllable_frames
    for i in range(1, len(smooth) - 1):
        if (
            voiced[i]
            and smooth[i] >= smooth[i - 1]
            and smooth[i] > smooth[i + 1]
            and smooth[i] >= vad_thresh * 1.2
            and (i - last_peak) >= min_syllable_frames
        ):
            syllable_peaks += 1
            last_peak = i

    voiced_frames = sum(1 for v in voiced if v)
    phonation_time_ratio = round(voiced_frames / max(1, len(voiced)), 3)

    # Identify pauses (> 250ms silent runs inside speech) and uninterrupted voiced runs
    min_pause_frames = max(1, int(0.250 / frame_dt))
    pauses_sec: list[float] = []
    runs_sec: list[float] = []
    cur_silence = 0
    cur_run = 0
    seen_speech = False

    for v in voiced:
        if v:
            if seen_speech and cur_silence >= min_pause_frames:
                pauses_sec.append(cur_silence * frame_dt)
            cur_silence = 0
            cur_run += 1
            seen_speech = True
        else:
            if cur_run > 0:
                runs_sec.append(cur_run * frame_dt)
                cur_run = 0
            if seen_speech:
                cur_silence += 1
    if cur_run > 0:
        runs_sec.append(cur_run * frame_dt)

    total_pause_sec = round(sum(pauses_sec), 3)
    mean_pause_sec = round(total_pause_sec / len(pauses_sec), 3) if pauses_sec else 0.0
    mean_run_sec = round(sum(runs_sec) / len(runs_sec), 3) if runs_sec else 0.0
    speech_rate = round(syllable_peaks / max(duration_sec, 1e-6), 2)

    return {
        "file": str(audio_path),
        "duration_sec": round(duration_sec, 3),
        "syllable_peaks": syllable_peaks,
        "speech_rate_syllables_per_sec": speech_rate,
        "phonation_time_ratio": phonation_time_ratio,
        "pause_count": len(pauses_sec),
        "total_pause_sec": total_pause_sec,
        "mean_pause_sec": mean_pause_sec,
        "mean_uninterrupted_run_sec": mean_run_sec,
    }


def format_acoustic_markdown(baseline: dict[str, Any], followup: dict[str, Any] | None = None) -> str:
    if followup is None:
        return (
            "| Metric | Value |\n| --- | --- |\n"
            f"| Duration (s) | {baseline['duration_sec']} |\n"
            f"| Speech rate (syll/s) | {baseline['speech_rate_syllables_per_sec']} |\n"
            f"| Phonation ratio | {baseline['phonation_time_ratio']} |\n"
            f"| Pauses (>250ms) | {baseline['pause_count']} |\n"
            f"| Mean pause (s) | {baseline['mean_pause_sec']} |\n"
            f"| Mean uninterrupted run (s) | {baseline['mean_uninterrupted_run_sec']} |\n"
        )
    return (
        "| Metric | Day 0 | Follow-up | Delta |\n"
        "| --- | --- | --- | --- |\n"
        f"| Speech rate (syll/s) | {baseline['speech_rate_syllables_per_sec']} | {followup['speech_rate_syllables_per_sec']} | {round(followup['speech_rate_syllables_per_sec'] - baseline['speech_rate_syllables_per_sec'], 2):+} |\n"
        f"| Phonation ratio | {baseline['phonation_time_ratio']} | {followup['phonation_time_ratio']} | {round(followup['phonation_time_ratio'] - baseline['phonation_time_ratio'], 3):+} |\n"
        f"| Pauses (>250ms) | {baseline['pause_count']} | {followup['pause_count']} | {followup['pause_count'] - baseline['pause_count']:+} |\n"
        f"| Mean uninterrupted run (s) | {baseline['mean_uninterrupted_run_sec']} | {followup['mean_uninterrupted_run_sec']} | {round(followup['mean_uninterrupted_run_sec'] - baseline['mean_uninterrupted_run_sec'], 3):+} |\n"
    )


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Analyze French audio with WhisperX + spaCy or compute deterministic acoustic fluency metrics."
    )
    parser.add_argument("audio_path", type=Path, help="Path to local audio file")
    parser.add_argument("--acoustic", action="store_true", help="Compute deterministic acoustic fluency metrics only (no ML/LLM)")
    parser.add_argument("--compare", type=Path, default=None, help="Optional follow-up audio file to compare against baseline")
    parser.add_argument("--format", choices=["json", "markdown"], default="json")
    parser.add_argument("--device", choices=["auto", "cpu", "cuda"], default="auto")
    parser.add_argument(
        "--compute-type",
        choices=["auto", "int8", "float16", "float32"],
        default="auto",
    )
    parser.add_argument(
        "--model", choices=["tiny", "base", "small", "medium"], default="small"
    )
    parser.add_argument("--language", default="fr")
    parser.add_argument("--batch-size", type=int, default=8)
    args = parser.parse_args()

    if not args.audio_path.is_file():
        log(f"Audio file not found: {args.audio_path}")
        return 1

    if args.acoustic:
        base_metrics = compute_acoustic_metrics(args.audio_path)
        followup_metrics = (
            compute_acoustic_metrics(args.compare)
            if args.compare is not None and args.compare.is_file()
            else None
        )
        if args.format == "markdown":
            print(format_acoustic_markdown(base_metrics, followup_metrics))
        else:
            payload = (
                {"baseline": base_metrics, "followup": followup_metrics}
                if followup_metrics is not None
                else base_metrics
            )
            print(json.dumps(payload, ensure_ascii=False))
        return 0

    # Guarantee third-party libraries cannot pollute JSON stdout
    real_stdout = sys.stdout
    sys.stdout = sys.stderr
    try:
        output = analyze_audio(
            audio_path=args.audio_path,
            device=args.device,
            compute_type=args.compute_type,
            model_name=args.model,
            language=args.language,
            batch_size=args.batch_size,
        )
    finally:
        sys.stdout = real_stdout

    real_stdout.write(json.dumps(output, ensure_ascii=False))
    real_stdout.write("\n")
    real_stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
