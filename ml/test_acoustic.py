"""Smoke & unit test for deterministic acoustic fluency metrics in ml/analyze.py."""

import json
import math
import struct
import subprocess
import sys
import tempfile
import wave
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import analyze


def write_synthetic_wav(path: Path, sr: int = 16000) -> None:
    """Create a 3.0s WAV with 2 voiced bursts separated by a 0.50s silent pause (>250ms)."""
    samples = []
    # Burst 1: 0.0s -> 1.0s (4 modulated syllable pulses at 220 Hz)
    for i in range(sr):
        t = i / sr
        env = 0.5 * (1.0 - math.cos(2.0 * math.pi * 4.0 * t))
        samples.append(int(12000 * env * math.sin(2.0 * math.pi * 220.0 * t)))
    # Pause: 1.0s -> 1.5s (0.50s silence)
    samples.extend([0] * int(0.5 * sr))
    # Burst 2: 1.5s -> 3.0s (6 modulated syllable pulses at 220 Hz)
    for i in range(int(1.5 * sr)):
        t = i / sr
        env = 0.5 * (1.0 - math.cos(2.0 * math.pi * 4.0 * t))
        samples.append(int(12000 * env * math.sin(2.0 * math.pi * 220.0 * t)))

    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sr)
        wf.writeframes(struct.pack("<" + "h" * len(samples), *samples))


def main() -> None:
    with tempfile.TemporaryDirectory() as td:
        wav_a = Path(td) / "day0.wav"
        wav_b = Path(td) / "day14.wav"
        write_synthetic_wav(wav_a)
        write_synthetic_wav(wav_b)

        metrics = analyze.compute_acoustic_metrics(wav_a)
        assert abs(metrics["duration_sec"] - 3.0) < 0.05, metrics
        assert metrics["pause_count"] >= 1, metrics
        assert metrics["syllable_peaks"] >= 4, metrics
        assert metrics["speech_rate_syllables_per_sec"] > 1.0, metrics
        assert 0.4 <= metrics["phonation_time_ratio"] <= 0.95, metrics
        assert metrics["mean_uninterrupted_run_sec"] > 0.0, metrics

        cli_out = subprocess.check_output(
            [
                sys.executable,
                str(Path(__file__).resolve().parent / "analyze.py"),
                "--acoustic",
                str(wav_a),
                "--compare",
                str(wav_b),
            ],
            text=True,
        )
        parsed = json.loads(cli_out)
        assert "baseline" in parsed and "followup" in parsed
        print("ml/test_acoustic.py PASSED:", json.dumps(metrics))


if __name__ == "__main__":
    main()
