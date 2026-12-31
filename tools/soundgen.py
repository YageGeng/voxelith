"""Synthesize the sounds of hunting that no free recording covers, encoded by ffmpeg.

Every noise has a fixed seed, so each run gives the same samples. SOURCES.md beside the shipped files
tells which sounds have a script, and how the others were made.
"""

from __future__ import annotations

import math
import subprocess
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor

import numpy as np
from common import PACK, Output

SR = 44100
TARGET_PEAK = 10 ** (-3.0 / 20.0)  # -3 dBFS
FADE_IN_MS = 12.0


def one_pole_lp(x: np.ndarray, cutoff_hz: float) -> np.ndarray:
    """Apply a gentle single-pole low-pass filter."""
    rc = 1.0 / (2.0 * math.pi * cutoff_hz)
    dt = 1.0 / SR
    a = dt / (rc + dt)
    y = []
    acc = 0.0
    # Plain numbers are several times faster here than the elements of an array.
    for value in x.tolist():
        acc += a * (value - acc)
        y.append(acc)
    return np.array(y, dtype=x.dtype)


def one_pole_hp(x: np.ndarray, cutoff_hz: float) -> np.ndarray:
    """Apply a gentle single-pole high-pass filter."""
    return x - one_pole_lp(x, cutoff_hz)


def biquad_bandpass(x: np.ndarray, freq_hz: float, q: float = 2.0) -> np.ndarray:
    """Apply a resonant bandpass biquad filter (direct form I)."""
    w0 = 2.0 * math.pi * freq_hz / SR
    alpha = math.sin(w0) / (2.0 * q)
    b0 = alpha
    b2 = -alpha
    a0 = 1.0 + alpha
    a1 = -2.0 * math.cos(w0)
    a2 = 1.0 - alpha
    b0, b2, a1, a2 = b0 / a0, b2 / a0, a1 / a0, a2 / a0
    y = []
    x1 = x2 = y1 = y2 = 0.0
    for x0 in x.tolist():
        y0 = b0 * x0 + b2 * x2 - a1 * y1 - a2 * y2
        y.append(y0)
        x2, x1 = x1, x0
        y2, y1 = y1, y0
    return np.array(y, dtype=x.dtype)


def trim_silence(
    x: np.ndarray, thresh_ratio: float = 0.04, pad_ms: float = 12.0
) -> np.ndarray:
    """Trim leading and trailing silence while preserving a tiny natural attack/release pad."""
    peak = float(np.max(np.abs(x))) if len(x) else 0.0
    if peak < 1e-6:
        return x
    idx = np.flatnonzero(np.abs(x) > peak * thresh_ratio)
    if len(idx) == 0:
        return x
    pad = int(pad_ms * SR / 1000.0)
    lo = max(0, int(idx[0]) - pad)
    hi = min(len(x), int(idx[-1]) + pad)
    return x[lo:hi]


def finish(x: np.ndarray, fade_out_ms: float) -> np.ndarray:
    """Remove DC, trim silence, fade edges and normalize to -3 dBFS."""
    x = x.astype(np.float32)
    x = x - float(np.mean(x))
    x = trim_silence(x)
    fi = min(len(x) // 4, int(FADE_IN_MS * SR / 1000.0))
    fo = min(len(x) // 3, int(fade_out_ms * SR / 1000.0))
    if fi > 0:
        x[:fi] *= np.linspace(0.0, 1.0, fi, dtype=np.float32)
    if fo > 0:
        x[-fo:] *= np.linspace(1.0, 0.0, fo, dtype=np.float32)
    peak = float(np.max(np.abs(x))) if len(x) else 0.0
    if peak > 1e-6:
        x = x * (TARGET_PEAK / peak)
    return x


def encode(x: np.ndarray) -> bytes:
    """Encode samples as OGG Vorbis."""
    command = ["ffmpeg", "-v", "error", "-f", "f32le", "-ar", str(SR), "-ac", "1"]
    command += ["-i", "-", "-c:a", "libvorbis", "-q:a", "5", "-f", "ogg", "-"]
    encoded = subprocess.run(
        command, input=x.tobytes(), stdout=subprocess.PIPE, check=True
    )
    return encoded.stdout


def rabbit_alarm() -> np.ndarray:
    """Synthesize a crisp rabbit hind-foot ground thump (double low hollow tap)."""
    rng = np.random.default_rng(101)
    dur = 0.48
    n = int(dur * SR)
    y = np.zeros(n, dtype=np.float32)
    for start_s, amp, f0 in ((0.0, 1.0, 128.0), (0.19, 0.82, 114.0)):
        i0 = int(start_s * SR)
        m = int(0.18 * SR)
        t = np.arange(m, dtype=np.float32) / SR
        freq = f0 * np.exp(-t * 11.0) + 46.0
        phase = 2.0 * np.pi * np.cumsum(freq) / SR
        body = np.sin(phase) * np.exp(-t * 24.0)
        scuff = (
            one_pole_lp(rng.standard_normal(m).astype(np.float32), 680.0)
            * np.exp(-t * 48.0)
            * 0.45
        )
        y[i0 : i0 + m] += amp * (body + scuff)
    return y


def deer_alarm() -> np.ndarray:
    """Synthesize a sharp wild deer alarm snort/bark (explosive nasal puff + brief rasp)."""
    rng = np.random.default_rng(202)
    dur = 0.56
    t = np.arange(int(dur * SR), dtype=np.float32) / SR
    # Sharp nasal blast envelope.
    env = np.clip(t / 0.018, 0.0, 1.0) * np.exp(-t * 7.2)
    env += 0.25 * np.exp(-(((t - 0.14) / 0.06) ** 2))
    noise = rng.standard_normal(len(t)).astype(np.float32)
    puff = biquad_bandpass(noise, 1350.0, q=1.5) * 0.85
    puff += biquad_bandpass(noise, 620.0, q=2.2) * 0.55
    # Brief rough glottal bark core beneath the snort.
    f0 = 310.0 - 95.0 * (t / dur)
    ph = 2.0 * np.pi * np.cumsum(f0) / SR
    bark = np.sin(ph) + 0.5 * np.sin(2.0 * ph) + 0.25 * np.sin(3.0 * ph)
    bark = (
        biquad_bandpass(bark.astype(np.float32), 780.0, q=1.8) * np.exp(-t * 9.5) * 0.55
    )
    return (puff + bark) * env


def glottal_grunt(
    dur: float,
    f_start: float,
    f_end: float,
    formants: tuple[float, float],
    seed: int,
    *,
    rough: float = 0.35,
) -> np.ndarray:
    """Build a realistic mammalian nasal grunt/growl using modulated glottal pulses + formants."""
    rng = np.random.default_rng(seed)
    t = np.arange(int(dur * SR), dtype=np.float32) / SR
    jitter = one_pole_lp(rng.standard_normal(len(t)).astype(np.float32), 35.0) * 18.0
    freq = np.linspace(f_start, f_end, len(t)) + jitter
    phase = np.cumsum(np.maximum(30.0, freq)) / SR
    # Asymmetric glottal pulse wave rich in low/mid harmonics.
    saw = 2.0 * (phase % 1.0) - 1.0
    sub = np.sin(np.pi * phase) * 0.45
    rasp = 1.0 + rough * np.sin(
        2.0 * np.pi * 34.0 * t
        + 0.4 * rng.standard_normal(len(t)).astype(np.float32) * 0.05
    )
    raw = (saw * 0.65 + sub) * rasp
    noise = rng.standard_normal(len(t)).astype(np.float32)
    breath = biquad_bandpass(noise, formants[1], q=2.5) * 0.28
    voiced = biquad_bandpass(raw.astype(np.float32), formants[0], q=2.1) * 0.9
    voiced += biquad_bandpass(raw.astype(np.float32), formants[1], q=2.8) * 0.6
    env = np.clip(t / 0.035, 0.0, 1.0) * np.exp(
        -(((t - dur * 0.42) / (dur * 0.45)) ** 2)
    )
    return (voiced + breath) * env


def pig_idle(variant: int) -> np.ndarray:
    """Synthesize relaxed double rooting oink/grunt."""
    g1 = glottal_grunt(
        0.24, 155 if variant == 1 else 132, 98, (360, 880), 300 + variant, rough=0.45
    )
    gap = np.zeros(int(0.08 * SR), dtype=np.float32)
    g2 = glottal_grunt(
        0.19, 130 if variant == 1 else 168, 86, (320, 760), 310 + variant, rough=0.5
    )
    return np.concatenate([g1, gap, g2 * 0.78])


def pig_alarm() -> np.ndarray:
    """Synthesize startled short wild-pig bark-woof + nasal snort."""
    rng = np.random.default_rng(321)
    g = glottal_grunt(0.32, 235, 118, (480, 1150), 322, rough=0.6)
    sn = one_pole_hp(
        one_pole_lp(rng.standard_normal(int(0.22 * SR)).astype(np.float32), 2400.0),
        400.0,
    )
    t = np.arange(len(sn), dtype=np.float32) / SR
    sn *= np.exp(-t * 14.0) * 0.55
    out = np.zeros(max(len(g), len(sn) + int(0.18 * SR)), dtype=np.float32)
    out[: len(g)] += g
    out[int(0.18 * SR) : int(0.18 * SR) + len(sn)] += sn
    return out


def pig_squeal(dur: float, f0: float, f1: float, seed: int) -> np.ndarray:
    """Synthesize high harmonic pig hurt/death squeal with strained wobble."""
    rng = np.random.default_rng(seed)
    t = np.arange(int(dur * SR), dtype=np.float32) / SR
    vib = np.sin(2.0 * np.pi * 17.0 * t) * 28.0
    freq = np.linspace(f0, f1, len(t)) + vib
    ph = np.cumsum(freq) / SR
    # Strained nasal harmonic stack.
    sig = 0.65 * (2.0 * (ph % 1.0) - 1.0) + 0.35 * np.sin(2.0 * np.pi * ph)
    sig = (
        biquad_bandpass(sig.astype(np.float32), 1450.0, q=1.5) * 0.75
        + biquad_bandpass(sig.astype(np.float32), 680.0, q=2.0) * 0.55
    )
    grit = (
        biquad_bandpass(rng.standard_normal(len(t)).astype(np.float32), 2100.0, q=2.0)
        * 0.18
    )
    env = np.clip(t / 0.02, 0.0, 1.0) * np.exp(-t * (1.8 / dur))
    return (sig + grit) * env


def wolf_idle() -> np.ndarray:
    """Synthesize low quiet wolf panting breath / soft chuff."""
    rng = np.random.default_rng(401)
    y = np.zeros(int(0.72 * SR), dtype=np.float32)
    for offset_s, amp, f_bp in ((0.0, 0.85, 480.0), (0.31, 0.62, 410.0)):
        m = int(0.24 * SR)
        t = np.arange(m, dtype=np.float32) / SR
        n = rng.standard_normal(m).astype(np.float32)
        env = np.sin(np.pi * t / 0.24) ** 1.6
        breath = biquad_bandpass(n, f_bp, q=1.6) * env * amp
        grunt = glottal_grunt(0.24, 108, 88, (260, 560), 405, rough=0.3) * 0.22
        i0 = int(offset_s * SR)
        y[i0 : i0 + m] += breath + grunt
    return y


def wolf_growl(dur: float, f0: float, seed: int) -> np.ndarray:
    """Synthesize menacing low timber-wolf throat growl with rattling amplitude modulation."""
    rng = np.random.default_rng(seed)
    t = np.arange(int(dur * SR), dtype=np.float32) / SR
    rattle = 0.58 + 0.42 * np.sin(
        2.0 * np.pi * (28.0 + 4.0 * np.sin(2.0 * np.pi * 2.1 * t)) * t
    )
    f_curve = f0 + 14.0 * np.sin(2.0 * np.pi * 1.4 * t) - 10.0 * (t / dur)
    ph = np.cumsum(f_curve) / SR
    core = 0.7 * (2.0 * (ph % 1.0) - 1.0) + 0.45 * np.sin(np.pi * ph)
    body = biquad_bandpass(core.astype(np.float32), 230.0, q=1.7) * 1.1
    body += biquad_bandpass(core.astype(np.float32), 540.0, q=2.4) * 0.72
    body += biquad_bandpass(core.astype(np.float32), 1150.0, q=3.0) * 0.28
    snarl_noise = (
        biquad_bandpass(rng.standard_normal(len(t)).astype(np.float32), 920.0, q=1.6)
        * 0.34
    )
    env = np.clip(t / 0.12, 0.0, 1.0) * np.clip((dur - t) / 0.22, 0.0, 1.0)
    return (body + snarl_noise) * rattle * env


def wolf_hurt() -> np.ndarray:
    """Synthesize sharp canine yelp/snap cry."""
    t = np.arange(int(0.42 * SR), dtype=np.float32) / SR
    freq = 640.0 * np.exp(-t * 4.5) + 210.0
    ph = np.cumsum(freq) / SR
    sig = 0.65 * (2.0 * (ph % 1.0) - 1.0) + 0.35 * np.sin(2.0 * np.pi * ph)
    sig = (
        biquad_bandpass(sig.astype(np.float32), 1080.0, q=1.9)
        + biquad_bandpass(sig.astype(np.float32), 480.0, q=2.0) * 0.6
    )
    env = np.clip(t / 0.015, 0.0, 1.0) * np.exp(-t * 7.5)
    return sig * env


def wolf_death() -> np.ndarray:
    """Synthesize descending weak wolf whine fading into a breathy sigh."""
    rng = np.random.default_rng(499)
    dur = 1.15
    t = np.arange(int(dur * SR), dtype=np.float32) / SR
    freq = 510.0 * np.exp(-t * 1.65) + 125.0
    ph = np.cumsum(freq) / SR
    whine = biquad_bandpass(
        (np.sin(2.0 * np.pi * ph) + 0.4 * np.sin(4.0 * np.pi * ph)).astype(np.float32),
        680.0,
        q=2.2,
    )
    sigh = (
        biquad_bandpass(rng.standard_normal(len(t)).astype(np.float32), 420.0, q=1.6)
        * 0.35
    )
    env = np.clip(t / 0.04, 0.0, 1.0) * np.exp(-t * 2.4)
    return (whine * 0.85 + sigh) * env


def bow_shot() -> np.ndarray:
    """Synthesize wooden bowstring twang + crisp arrow release whoosh."""
    rng = np.random.default_rng(501)
    dur = 0.46
    t = np.arange(int(dur * SR), dtype=np.float32) / SR
    # Damped taut flax string pitch drop.
    freq = 165.0 + 48.0 * np.exp(-t * 26.0)
    ph = np.cumsum(freq) / SR
    twang = (
        np.sin(2.0 * np.pi * ph)
        + 0.48 * np.sin(4.0 * np.pi * ph)
        + 0.2 * np.sin(6.0 * np.pi * ph)
    )
    twang *= np.exp(-t * 14.5)
    # Crisp leather/wood release snap.
    snap = (
        one_pole_hp(
            one_pole_lp(rng.standard_normal(len(t)).astype(np.float32), 3600.0), 700.0
        )
        * np.exp(-t * 58.0)
        * 0.75
    )
    # Fletching air whoosh.
    whoosh_env = np.clip(t / 0.03, 0.0, 1.0) * np.exp(-(((t - 0.07) / 0.085) ** 2))
    whoosh = (
        biquad_bandpass(rng.standard_normal(len(t)).astype(np.float32), 1650.0, q=1.4)
        * whoosh_env
        * 0.55
    )
    return twang * 0.85 + snap + whoosh


def arrow_hit() -> np.ndarray:
    """Synthesize firm meaty/wooden arrow impact thud."""
    rng = np.random.default_rng(502)
    dur = 0.28
    t = np.arange(int(dur * SR), dtype=np.float32) / SR
    thump_f = 155.0 * np.exp(-t * 22.0) + 58.0
    thump = np.sin(2.0 * np.pi * np.cumsum(thump_f) / SR) * np.exp(-t * 24.0)
    crack = (
        biquad_bandpass(rng.standard_normal(len(t)).astype(np.float32), 1180.0, q=1.8)
        * np.exp(-t * 62.0)
        * 0.7
    )
    rattle = np.sin(2.0 * np.pi * 240.0 * t) * np.exp(-t * 18.0) * 0.16
    return thump + crack + rattle


def trap_shut() -> np.ndarray:
    """Synthesize wooden basket/cage trap lid dropping shut with prop-stick rattle."""
    rng = np.random.default_rng(503)
    dur = 0.44
    n = int(dur * SR)
    y = np.zeros(n, dtype=np.float32)
    # Initial sharp prop stick slip + main heavy wooden slam + quick bounce clatter.
    for t0, amp, f_wood in (
        (0.0, 0.45, 520.0),
        (0.045, 1.0, 195.0),
        (0.14, 0.38, 320.0),
        (0.21, 0.22, 410.0),
    ):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.16 * SR))
        t = np.arange(m, dtype=np.float32) / SR
        wood = (
            np.sin(2.0 * np.pi * f_wood * t)
            + 0.45 * np.sin(2.0 * np.pi * f_wood * 1.92 * t)
        ) * np.exp(-t * 36.0)
        clack = (
            biquad_bandpass(
                rng.standard_normal(m).astype(np.float32), f_wood * 2.1, q=2.5
            )
            * np.exp(-t * 58.0)
            * 0.7
        )
        y[i0 : i0 + m] += amp * (wood * 0.65 + clack)
    return y


def tree_fall() -> np.ndarray:
    """Synthesize a felled tree: logs thud to the ground under breaking twigs and leaves."""
    rng = np.random.default_rng(504)
    dur = 1.25
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    # The trunk lands first, and bounces once.
    y = np.zeros(n, dtype=np.float32)
    for t0, amp in ((0.05, 1.0), (0.24, 0.34)):
        i0 = int(t0 * SR)
        s = t[: n - i0]
        freq = 74.0 * np.exp(-s * 9.0) + 36.0
        body = np.sin(2.0 * np.pi * np.cumsum(freq) / SR) * np.exp(-s * 10.0)
        soil = one_pole_lp(rng.standard_normal(len(s)).astype(np.float32), 260.0)
        y[i0:] += amp * (body + 1.6 * soil * np.exp(-s * 16.0))
    # The crown rushes down on both sides of that.
    rush = biquad_bandpass(rng.standard_normal(n).astype(np.float32), 2600.0, q=0.7)
    rush = one_pole_lp(rush, 4200.0) * np.exp(-(((t - 0.16) / 0.2) ** 2))
    y += 0.55 * rush * (0.7 + 0.3 * np.sin(2.0 * np.pi * 17.0 * t))
    # Single twigs snap in between.
    for t0 in rng.uniform(0.02, 0.7, 14):
        i0 = int(t0 * SR)
        s = t[: min(n - i0, int(0.05 * SR))]
        snap = biquad_bandpass(
            rng.standard_normal(len(s)).astype(np.float32),
            rng.uniform(900, 2400),
            q=2.0,
        )
        y[i0 : i0 + len(s)] += (
            rng.uniform(0.2, 0.6) * (1.0 - t0) * snap * np.exp(-s * 90.0)
        )
    return y


def pouring() -> np.ndarray:
    """Synthesize heavy metal that runs into a dry mold, hisses and settles."""
    rng = np.random.default_rng(606)
    dur = 1.35
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    # The stream starts at once, lasts as long as the hold and ends in a hiss.
    stream = np.clip(t / 0.09, 0.0, 1.0) * np.clip((1.08 - t) / 0.16, 0.0, 1.0)
    low = biquad_bandpass(rng.standard_normal(n).astype(np.float32), 260.0, q=0.9)
    body = biquad_bandpass(rng.standard_normal(n).astype(np.float32), 640.0, q=1.1)
    hiss = biquad_bandpass(rng.standard_normal(n).astype(np.float32), 5200.0, q=0.6)
    wobble = 0.8 + 0.2 * np.sin(2.0 * np.pi * (5.5 * t + 1.4 * t * t))
    y = stream * wobble * (0.9 * low + 0.5 * body)
    y += hiss * (0.12 * stream + 0.2 * np.exp(-((t - 1.0) ** 2) / 0.012))
    # The hollow fills up, so its notes rise while the metal gurgles in.
    for t0 in np.sort(rng.uniform(0.06, 0.95, 22)):
        i0 = int(t0 * SR)
        s = t[: int(0.05 * SR)]
        freq = (210.0 + 260.0 * t0) * rng.uniform(0.9, 1.15) * (1.0 + 2.5 * s)
        note = np.sin(2.0 * np.pi * np.cumsum(freq) / SR) * np.exp(-s * 62.0)
        y[i0 : i0 + len(s)] += rng.uniform(0.1, 0.26) * note
    return y


def panning() -> np.ndarray:
    """Synthesize gravel and water that go round in a wooden pan three times."""
    rng = np.random.default_rng(505)
    # As long as three rounds of the motion.
    dur = 3.75
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    # Each round swells and dies down, and the next one follows without a silence.
    swell = 0.18 + 0.82 * np.sin(np.pi * t / 1.25) ** 2
    slosh = biquad_bandpass(rng.standard_normal(n).astype(np.float32), 520.0, q=0.8)
    spray = biquad_bandpass(rng.standard_normal(n).astype(np.float32), 2300.0, q=0.7)
    y = swell * (0.85 * slosh + 0.22 * spray * swell)
    # Pebbles rasp over the wood while the water is fastest.
    for t0 in rng.uniform(0.05, dur - 0.1, 138):
        i0 = int(t0 * SR)
        s = t[: int(0.03 * SR)]
        tick = biquad_bandpass(
            rng.standard_normal(len(s)).astype(np.float32),
            rng.uniform(1700, 4200),
            q=3.0,
        )
        y[i0 : i0 + len(s)] += (
            rng.uniform(0.15, 0.55) * swell[i0] * tick * np.exp(-s * 160.0)
        )
    # Single drops fall back from the rim, each one a short rising note.
    for t0 in rng.uniform(0.2, dur - 0.2, 9):
        i0 = int(t0 * SR)
        s = t[: int(0.07 * SR)]
        freq = rng.uniform(620, 1150) * (1.0 + 5.0 * s)
        drop = np.sin(2.0 * np.pi * np.cumsum(freq) / SR) * np.exp(-s * 55.0)
        y[i0 : i0 + len(s)] += rng.uniform(0.08, 0.2) * drop
    return y


def hammer() -> np.ndarray:
    """Synthesize a hammer on hot copper: a dull blow, and the anvil that rings after it."""
    rng = np.random.default_rng(506)
    dur = 0.62
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    # Soft metal swallows most of the blow.
    thump = np.sin(2.0 * np.pi * (150.0 * t + 1.6 * (1.0 - np.exp(-t * 45.0))))
    y = 0.8 * thump * np.exp(-t * 38.0)
    strike = biquad_bandpass(rng.standard_normal(n).astype(np.float32), 3100.0, q=1.2)
    y += 1.1 * strike * np.exp(-t * 130.0)
    # The partials of a heavy block have no common base, and the high ones die down first.
    for freq, amp, decay in (
        (742.0, 0.34, 9.0),
        (1187.0, 0.42, 11.0),
        (1963.0, 0.3, 15.0),
        (2871.0, 0.22, 21.0),
        (4210.0, 0.12, 32.0),
    ):
        # Two close tones beat against each other.
        for detune in (0.9985, 1.0015):
            tone = np.sin(2.0 * np.pi * freq * detune * t)
            y += 0.5 * amp * tone * np.exp(-t * decay)
    return y


def bell() -> np.ndarray:
    """Synthesize a hammered copper bell on the neck of an animal: two dull clanks."""
    rng = np.random.default_rng(606)
    n = int(0.9 * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)
    # The partials of a folded sheet are no harmonics, and the high ones die first.
    partials = (
        (1.0, 1.0, 9.0),
        (1.47, 0.62, 12.0),
        (2.09, 0.5, 17.0),
        (3.31, 0.28, 30.0),
    )
    for start, amp, pitch in ((0.0, 1.0, 742.0), (0.21, 0.6, 716.0)):
        i0 = int(start * SR)
        s = t[: n - i0]
        clank = np.zeros(len(s), dtype=np.float32)
        for ratio, share, decay in partials:
            clank += (
                share * np.sin(2.0 * np.pi * pitch * ratio * s) * np.exp(-s * decay)
            )
        # The clapper is a pebble or a bit of wood.
        tap = biquad_bandpass(
            rng.standard_normal(len(s)).astype(np.float32), 2600.0, q=1.2
        )
        y[i0:] += amp * (clank + 0.6 * tap * np.exp(-s * 140.0))
    return y


def shearing() -> np.ndarray:
    """Synthesize three snips of shears, each with the hiss of wool that parts."""
    rng = np.random.default_rng(607)
    n = int(1.05 * SR)
    y = np.zeros(n, dtype=np.float32)
    for start, amp in ((0.0, 0.8), (0.33, 1.0), (0.68, 0.9)):
        s = np.arange(int(0.3 * SR), dtype=np.float32) / SR
        noise = rng.standard_normal(len(s)).astype(np.float32)
        # The blades slide over each other for as long as they close.
        slide = biquad_bandpass(noise, 5600.0, q=1.4) * np.clip(s / 0.1, 0.0, 1.0)
        slide *= np.clip((0.15 - s) / 0.02, 0.0, 1.0)
        wool = biquad_bandpass(noise, 1500.0, q=0.7) * np.exp(
            -(((s - 0.1) / 0.05) ** 2)
        )
        # And they meet with a dull click.
        after = np.clip(s - 0.15, 0.0, None)
        click = np.exp(-after * 70.0) * (s >= 0.15)
        click = click * np.sin(2.0 * np.pi * rng.uniform(2300.0, 2500.0) * after)
        i0 = int(start * SR)
        y[i0 : i0 + len(s)] += amp * (0.5 * slide + 0.45 * wool + 0.5 * click)
    return y


def crushing() -> np.ndarray:
    """Synthesize a dry iron-hammer blow shattering stone, followed by settling gravel chips."""
    rng = np.random.default_rng(608)
    dur = 0.56
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Low dry rock/stump impact thud with fast decay and no sustained metallic ring.
    thud_freq = 165.0 * np.exp(-t * 28.0) + 48.0
    thud = np.sin(2.0 * np.pi * np.cumsum(thud_freq) / SR) * np.exp(-t * 40.0)
    y += 0.85 * thud

    # Sharp dry brittle crack bursts as the stone splits under the hammer.
    noise = rng.standard_normal(n).astype(np.float32)
    crack_low = biquad_bandpass(noise, 1050.0, q=1.1) * np.exp(-t * 74.0)
    crack_mid = biquad_bandpass(noise, 2450.0, q=1.3) * np.exp(-t * 98.0)
    crack_hi = biquad_bandpass(noise, 4300.0, q=1.5) * np.exp(-t * 145.0)
    y += 1.05 * crack_low + 0.95 * crack_mid + 0.60 * crack_hi

    # Secondary fracture crunch right after impact sells stone shattering apart.
    for offset_s, amp, center_hz in ((0.032, 0.58, 1950.0), (0.072, 0.44, 2900.0)):
        i0 = int(offset_s * SR)
        m = min(n - i0, int(0.085 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        burst = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32), center_hz, q=1.6
        )
        y[i0 : i0 + m] += amp * burst * np.exp(-s * 76.0)

    # Short grit/dust tail and scattered small stone chips bouncing on the slab (0.09..0.52 s).
    dust = (
        one_pole_hp(
            one_pole_lp(rng.standard_normal(n).astype(np.float32), 4800.0), 850.0
        )
        * np.clip((t - 0.02) / 0.03, 0.0, 1.0)
        * np.exp(-t * 7.8)
    )
    y += 0.24 * dust
    chip_times = list(np.sort(rng.uniform(0.09, 0.48, 24))) + [0.465, 0.505]
    for t0 in chip_times:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.032 * SR))
        if m <= 0:
            continue
        s = np.arange(m, dtype=np.float32) / SR
        chip = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32),
            rng.uniform(1500.0, 4800.0),
            q=2.6,
        )
        decay_env = math.exp(-(t0 - 0.09) * 3.0)
        amp = rng.uniform(0.32, 0.62) * decay_env
        if t0 >= 0.46:
            amp = max(amp, 0.26)
        y[i0 : i0 + m] += amp * chip * np.exp(-s * 145.0)
    return y


def mill_grind() -> np.ndarray:
    """Synthesize a steady low millstone grind with subtle cracking grain (loop-friendly)."""
    rng = np.random.default_rng(701)
    dur = 1.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR

    # Continuous mineral friction kept above thunder/sub-bass range yet rich and low.
    raw = rng.standard_normal(n).astype(np.float32)
    stone_low = biquad_bandpass(raw, 175.0, q=1.3) * 1.45
    stone_body = biquad_bandpass(raw, 310.0, q=1.5) * 1.05
    stone_grit = (
        biquad_bandpass(rng.standard_normal(n).astype(np.float32), 720.0, q=1.6) * 0.34
    )
    stone_dust = (
        biquad_bandpass(rng.standard_normal(n).astype(np.float32), 1320.0, q=1.4) * 0.10
    )

    # Even-symmetric rotational roughness (2 cycles across 1.6 s) for balanced loop edges.
    motion = 0.88 - 0.12 * np.cos(2.0 * np.pi * (2.0 / dur) * t)
    motion *= 0.94 + 0.06 * np.cos(2.0 * np.pi * (14.0 / dur) * t)
    bed = (stone_low + stone_body + stone_grit + stone_dust) * motion
    bed = one_pole_hp(one_pole_hp(bed, 98.0), 98.0)

    # Fine dry grain cracks sitting lightly inside the stone grind rather than dominating it.
    cracks = np.zeros(n, dtype=np.float32)
    for t0 in rng.uniform(0.08, dur - 0.09, 72):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.012 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        tick = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32),
            float(rng.uniform(1800.0, 3600.0)),
            q=2.8,
        )
        cracks[i0 : i0 + m] += (
            float(rng.uniform(0.11, 0.30)) * tick * np.exp(-s * 300.0)
        )

    # Symmetric cosine fade edges so back-to-back playback stays smooth and steady.
    fade_n = int(0.12 * SR)
    env = np.ones(n, dtype=np.float32)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env[:fade_n] = 0.05 + 0.95 * ramp
    env[-fade_n:] = 0.05 + 0.95 * ramp[::-1]
    return (bed + cracks) * env


def mill_saw() -> np.ndarray:
    """Synthesize a circular saw cutting wood: mid-band fibrous hiss with gentle undulation."""
    rng = np.random.default_rng(702)
    dur = 1.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR

    # Soft saw-tooth ripple at moderate rate so it sounds like cutting wood, not a harsh buzzer.
    tooth_am = 0.85 + 0.15 * np.sin(2.0 * np.pi * 38.0 * t)
    # Even-symmetric feeding undulation so both ends of the loop match in energy.
    u = t / dur
    swell = 0.80 - 0.20 * np.cos(2.0 * np.pi * 2.0 * u)
    swell *= 0.91 + 0.09 * np.cos(2.0 * np.pi * 4.0 * u)

    noise = rng.standard_normal(n).astype(np.float32)
    wood_body = biquad_bandpass(noise, 520.0, q=1.7) * 0.62
    mid_hiss = biquad_bandpass(noise, 1080.0, q=1.2) * 1.05
    bite_hiss = (
        biquad_bandpass(rng.standard_normal(n).astype(np.float32), 1780.0, q=1.5) * 0.78
    )
    air = (
        biquad_bandpass(rng.standard_normal(n).astype(np.float32), 2480.0, q=1.7) * 0.30
    )

    # Very faint woody blade core tucked underneath the hiss (no protruding sine line).
    blade_f = 288.0 + 22.0 * np.cos(2.0 * np.pi * 2.0 * u)
    blade_ph = 2.0 * np.pi * np.cumsum(blade_f) / SR
    blade = (np.sin(blade_ph) + 0.32 * np.sin(2.0 * blade_ph)) * 0.065

    # Symmetric filter tilt for natural wood-grain variation.
    tilt = 0.5 - 0.5 * np.cos(2.0 * np.pi * 2.0 * u)
    sig = (
        wood_body * (0.92 + 0.16 * (1.0 - tilt))
        + mid_hiss
        + bite_hiss * (0.76 + 0.38 * tilt)
        + air * (0.68 + 0.44 * tilt)
        + blade
    )
    # Roll off harsh highs and muddy lows so the loop stays smooth and non-fatiguing.
    sig = one_pole_lp(one_pole_lp(one_pole_hp(sig, 240.0), 3300.0), 3700.0)
    sig = sig * tooth_am * swell

    fade_n = int(0.12 * SR)
    env = np.ones(n, dtype=np.float32)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env[:fade_n] = 0.05 + 0.95 * ramp
    env[-fade_n:] = 0.05 + 0.95 * ramp[::-1]
    return sig * env


def mill_turn() -> np.ndarray:
    """Synthesize one slow wooden wheel turn: a soft wooden creak and a canvas sail whoosh."""
    rng = np.random.default_rng(703)
    dur = 1.40
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR

    # Soft canvas sail sweeping through wind, peaking slightly after the creak begins.
    whoosh_env = (np.sin(np.pi * np.clip(t / dur, 0.0, 1.0)) ** 1.35) * (
        0.58 + 0.42 * np.clip(t / 0.58, 0.0, 1.0)
    )
    wind_n = rng.standard_normal(n).astype(np.float32)
    sail_low = biquad_bandpass(wind_n, 380.0, q=0.95) * 0.58
    sail_cloth = (
        biquad_bandpass(rng.standard_normal(n).astype(np.float32), 920.0, q=1.1) * 0.36
    )
    sail_air = (
        biquad_bandpass(rng.standard_normal(n).astype(np.float32), 1650.0, q=1.3) * 0.14
    )
    whoosh = one_pole_hp(sail_low + sail_cloth + sail_air, 185.0) * whoosh_env

    # One slow, light stick-slip wooden creak emerging clearly in the first half.
    creak_t0, creak_dur = 0.10, 0.52
    i0 = int(creak_t0 * SR)
    m = int(creak_dur * SR)
    s = np.arange(m, dtype=np.float32) / SR
    u = s / creak_dur
    # Smooth wooden rub rate that rises gently and relaxes.
    pulse_f = 48.0 + 26.0 * np.sin(np.pi * u) + 3.0 * np.sin(2.0 * np.pi * 6.0 * s)
    phase = np.cumsum(pulse_f) / SR
    slip = np.exp(-((phase % 1.0) * 9.0)) - 0.12
    # Add a soft pitched wooden harmonic arch so the creak reads distinctly against the wind.
    arch_f = 330.0 + 115.0 * np.sin(np.pi * u)
    arch_ph = 2.0 * np.pi * np.cumsum(arch_f) / SR
    arch = (np.sin(arch_ph) + 0.45 * np.sin(2.0 * arch_ph)) * (
        0.55 + 0.45 * np.clip(slip * 1.4, -0.5, 1.0)
    )
    scrape = biquad_bandpass(
        rng.standard_normal(m).astype(np.float32), 720.0, q=2.2
    ) * (0.55 + 0.45 * slip)
    wood_creak = (
        biquad_bandpass(slip.astype(np.float32), 340.0, q=3.8) * 1.05
        + biquad_bandpass(slip.astype(np.float32), 720.0, q=4.2) * 0.78
        + biquad_bandpass(slip.astype(np.float32), 1180.0, q=4.5) * 0.34
        + biquad_bandpass(arch.astype(np.float32), 420.0, q=3.0) * 0.42
        + scrape * 0.18
    )
    creak_env = (np.sin(np.pi * u) ** 1.35) * (
        0.84 + 0.16 * np.sin(2.0 * np.pi * 6.5 * s)
    )
    y = whoosh * 0.62
    y[i0 : i0 + m] += wood_creak * creak_env * 0.85
    return one_pole_lp(y, 3400.0)


def shaft_creak() -> np.ndarray:
    """Synthesize urgent heavy wooden shaft creaks (three strained bursts nearing failure)."""
    rng = np.random.default_rng(704)
    dur = 0.92
    n = int(dur * SR)
    y = np.zeros(n, dtype=np.float32)

    # Three tightening, escalating creak bursts with rising strained upper-mid pitch.
    bursts = (
        (0.01, 0.25, 0.72, 74.0, 112.0, 620.0),
        (0.28, 0.26, 0.88, 86.0, 138.0, 820.0),
        (0.56, 0.32, 1.00, 96.0, 168.0, 1020.0),
    )
    for start_s, b_dur, amp, f0, f1, formant_mid in bursts:
        i0 = int(start_s * SR)
        m = min(n - i0, int(b_dur * SR))
        s = np.arange(m, dtype=np.float32) / SR
        u = s / b_dur
        jitter = one_pole_lp(rng.standard_normal(m).astype(np.float32), 48.0) * 11.0
        # Rising strained stick-slip pulse train with wood-fiber roughness.
        rate = f0 + (f1 - f0) * (u**1.15) + jitter
        ph = np.cumsum(np.maximum(35.0, rate)) / SR
        frac = ph % 1.0
        pulses = (np.exp(-frac * 10.5) - 0.14) * (
            1.0 + 0.38 * np.sin(2.0 * np.pi * 31.0 * s)
        )
        pulses_f32 = pulses.astype(np.float32)
        # Tense, organically wobbling fiber-groan tone layered over stick-slip impulses.
        wobble = one_pole_lp(rng.standard_normal(m).astype(np.float32), 28.0) * 65.0
        groan_f = (formant_mid * 0.85) + (formant_mid * 0.35) * u + wobble
        groan_ph = 2.0 * np.pi * np.cumsum(np.maximum(120.0, groan_f)) / SR
        groan = (np.sin(groan_ph) + 0.45 * np.sin(1.98 * groan_ph)) * (
            0.5 + 0.5 * np.clip(pulses_f32, 0.0, 1.0)
        )
        low_wood = biquad_bandpass(pulses_f32, 245.0, q=2.8) * 0.92
        mid_groan = biquad_bandpass(pulses_f32, formant_mid, q=4.2) * 1.18
        high_strain = biquad_bandpass(pulses_f32, formant_mid * 1.85, q=4.4) * 0.70
        rasp = (
            biquad_bandpass(
                rng.standard_normal(m).astype(np.float32), formant_mid * 1.35, q=2.2
            )
            * 0.30
        )
        env = np.clip(s / 0.018, 0.0, 1.0) * np.clip((b_dur - s) / 0.036, 0.0, 1.0)
        env *= 0.78 + 0.22 * np.sin(2.0 * np.pi * 12.0 * s + 0.5)
        y[i0 : i0 + m] += (
            amp * (low_wood + mid_groan + high_strain + groan * 0.26 + rasp) * env
        )

    # Low continuous tension rumble connecting the three bursts so it feels loaded.
    t = np.arange(n, dtype=np.float32) / SR
    tension = biquad_bandpass(
        rng.standard_normal(n).astype(np.float32), 210.0, q=2.0
    ) * (0.045 * np.clip(t / 0.04, 0.0, 1.0) * np.clip((dur - t) / 0.08, 0.0, 1.0))
    y += tension

    # Crisp warning micro-splinters inside the final heavy groan.
    for t0, amp in ((0.66, 0.45), (0.74, 0.56), (0.80, 0.68)):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.022 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        tick = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32),
            float(rng.uniform(2100.0, 3800.0)),
            q=2.0,
        )
        y[i0 : i0 + m] += amp * tick * np.exp(-s * 185.0)
    return one_pole_hp(one_pole_lp(y, 4400.0), 120.0)


def shaft_snap() -> np.ndarray:
    """Synthesize a snapping wooden shaft: one crisp break followed by pieces hitting ground."""
    rng = np.random.default_rng(705)
    dur = 0.85
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Tight loaded-wood shock thump right as the shaft breaks.
    thump_f = 158.0 * np.exp(-t * 32.0) + 68.0
    thump = np.sin(2.0 * np.pi * np.cumsum(thump_f) / SR) * np.exp(-t * 48.0)
    y += 0.32 * thump

    # Crisp, bright primary fracture crack plus staggered brittle splinter tears.
    noise = rng.standard_normal(n).astype(np.float32)
    y += 0.85 * biquad_bandpass(noise, 1180.0, q=1.1) * np.exp(-t * 58.0)
    y += 1.18 * biquad_bandpass(noise, 2450.0, q=1.2) * np.exp(-t * 74.0)
    y += 0.88 * biquad_bandpass(noise, 4200.0, q=1.4) * np.exp(-t * 110.0)

    for offset_s, amp, center_hz in (
        (0.012, 0.62, 1850.0),
        (0.032, 0.50, 2850.0),
        (0.060, 0.34, 3450.0),
    ):
        i0 = int(offset_s * SR)
        m = min(n - i0, int(0.052 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        tear = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32), center_hz, q=1.7
        )
        y[i0 : i0 + m] += amp * tear * np.exp(-s * 92.0)

    # Fallen wood chunks hitting and bouncing on the ground (dry hollow knocks).
    pieces = (
        (0.20, 0.90, 210.0, 960.0),
        (0.35, 0.66, 270.0, 1240.0),
        (0.47, 0.72, 330.0, 1440.0),
        (0.61, 0.56, 395.0, 1680.0),
        (0.71, 0.44, 455.0, 1920.0),
    )
    for t0, amp, f_wood, f_clack in pieces:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.085 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        body = (
            np.sin(2.0 * np.pi * f_wood * s)
            + 0.44 * np.sin(2.0 * np.pi * f_wood * 1.88 * s)
            + 0.18 * np.sin(2.0 * np.pi * f_wood * 2.94 * s)
        ) * np.exp(-s * 60.0)
        clack = one_pole_lp(
            biquad_bandpass(rng.standard_normal(m).astype(np.float32), f_clack, q=2.0),
            3200.0,
        ) * np.exp(-s * 86.0)
        y[i0 : i0 + m] += amp * (body * 0.32 + clack * 0.96)
    return one_pole_hp(y, 90.0)


def bellows_puff() -> np.ndarray:
    """Synthesize one hide-bellows stroke: leather/wood press followed by air flaring coals."""
    rng = np.random.default_rng(710)
    dur = 1.02
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Distinct muffled press of wooden paddle and folded leather hide at the stroke start.
    board_f = 132.0 * np.exp(-t * 24.0) + 56.0
    board_thump = np.sin(2.0 * np.pi * np.cumsum(board_f) / SR) * np.exp(-t * 26.0)
    hide_noise = rng.standard_normal(n).astype(np.float32)
    hide_flex = (
        biquad_bandpass(hide_noise, 240.0, q=1.6) * 0.90
        + biquad_bandpass(hide_noise, 520.0, q=1.9) * 0.48
    )
    hide_env = np.clip(t / 0.012, 0.0, 1.0) * np.exp(-(((t - 0.038) / 0.042) ** 2))
    y += 0.78 * board_thump + 0.85 * hide_flex * hide_env

    # Long pressurized air jet rushing through the tuyere into hot charcoal.
    jet_env = (
        np.clip((t - 0.035) / 0.08, 0.0, 1.0)
        * np.exp(-(((np.maximum(t - 0.25, 0.0)) / 0.50) ** 1.45))
        * (0.91 + 0.09 * np.sin(2.0 * np.pi * 5.0 * t))
    )
    jet_noise = rng.standard_normal(n).astype(np.float32)
    jet_core = biquad_bandpass(jet_noise, 430.0, q=0.95) * 0.95
    jet_body = biquad_bandpass(jet_noise, 860.0, q=1.05) * 0.48
    jet_hiss = (
        biquad_bandpass(rng.standard_normal(n).astype(np.float32), 1650.0, q=0.85)
        * 0.16
    )
    y += (jet_core + jet_body + jet_hiss) * jet_env

    # Delayed warm charcoal roar flaring up as the draft feeds the fire ("whoosh").
    fire_env = (
        np.clip((t - 0.11) / 0.17, 0.0, 1.0)
        * np.exp(-(((np.maximum(t - 0.40, 0.0)) / 0.46) ** 1.4))
        * (0.82 + 0.18 * np.sin(2.0 * np.pi * 10.5 * t + 0.6))
    )
    fire_noise = rng.standard_normal(n).astype(np.float32)
    fire_low = biquad_bandpass(fire_noise, 185.0, q=1.05) * 1.40
    fire_mid = biquad_bandpass(fire_noise, 340.0, q=1.15) * 0.88
    y += (fire_low + fire_mid) * fire_env

    # Sparse small ember crackles awakened inside the rising draft.
    for t0, amp, freq in (
        (0.28, 0.15, 1950.0),
        (0.46, 0.19, 2550.0),
        (0.67, 0.13, 2150.0),
        (0.84, 0.11, 2400.0),
    ):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.016 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        tick = biquad_bandpass(rng.standard_normal(m).astype(np.float32), freq, q=2.5)
        y[i0 : i0 + m] += amp * tick * np.exp(-s * 240.0)

    return one_pole_hp(one_pole_lp(one_pole_lp(y, 2900.0), 3600.0), 75.0)


def helve_thud() -> np.ndarray:
    """Synthesize a heavy helve hammer striking hot iron on a wooden frame (non-harsh)."""
    rng = np.random.default_rng(711)
    dur = 0.72
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Massive low impact body carrying physical weight well below the hand hammer.
    body_f = 128.0 * np.exp(-t * 15.0) + 56.0
    body = np.sin(2.0 * np.pi * np.cumsum(body_f) / SR) * np.exp(-t * 4.4)
    mass_f = 178.0 * np.exp(-t * 17.0) + 92.0
    mass = np.sin(2.0 * np.pi * np.cumsum(mass_f) / SR) * np.exp(-t * 5.2)
    y += 0.90 * body + 0.72 * mass

    # Wooden frame and heavy beam shuddering through the full ~0.7 s decay.
    shudder_mod = 0.86 + 0.14 * np.sin(2.0 * np.pi * 13.5 * t)
    wood_res = (
        (
            0.52 * np.sin(2.0 * np.pi * 142.0 * t + 0.3)
            + 0.34 * np.sin(2.0 * np.pi * 218.0 * t + 1.1)
            + 0.16 * np.sin(2.0 * np.pi * 296.0 * t + 0.7)
        )
        * np.exp(-t * 2.8)
        * shudder_mod
    )
    noise = rng.standard_normal(n).astype(np.float32)
    wood_body = biquad_bandpass(noise, 240.0, q=1.2) * np.exp(-t * 4.8) * 0.95
    frame_thump = biquad_bandpass(noise, 460.0, q=1.3) * np.exp(-t * 10.5) * 0.78
    y += wood_res + wood_body + frame_thump

    # Subtle secondary timber settle around 0.22 s as the heavy beam rebounds slightly.
    i_reb = int(0.22 * SR)
    m_reb = n - i_reb
    s_reb = np.arange(m_reb, dtype=np.float32) / SR
    reb_f = 108.0 * np.exp(-s_reb * 9.0) + 60.0
    rebound = np.sin(2.0 * np.pi * np.cumsum(reb_f) / SR) * np.exp(-s_reb * 4.5)
    reb_wood = biquad_bandpass(
        rng.standard_normal(m_reb).astype(np.float32), 210.0, q=1.45
    ) * np.exp(-s_reb * 7.5)
    y[i_reb:] += 0.30 * rebound + 0.28 * reb_wood

    # Muffled dark metal clunk on soft hot iron: strictly low-mid and heavily damped.
    for freq, amp, decay in (
        (312.0, 0.52, 11.5),
        (468.0, 0.38, 15.0),
        (692.0, 0.20, 22.0),
    ):
        for detune in (0.9965, 1.0035):
            y += (
                0.5 * amp * np.sin(2.0 * np.pi * freq * detune * t) * np.exp(-t * decay)
            )
    contact = biquad_bandpass(noise, 560.0, q=1.05) * np.exp(-t * 36.0) * 0.85
    y += contact

    # Gentle high roll-off keeps repeating every-two-seconds blows warm and non-fatiguing.
    return one_pole_hp(one_pole_lp(one_pole_lp(y, 1300.0), 1750.0), 52.0)


def bloomery_roar() -> np.ndarray:
    """Synthesize a calm low bloomery draft-and-fire roar with occasional ember pops (loopable)."""
    rng = np.random.default_rng(712)
    dur = 3.00
    xfade = 0.30
    n = int(dur * SR)
    n_xf = int(xfade * SR)
    n_ext = n + n_xf

    # Build an extended continuous noise bed so wrapping the tail produces a seamless loop.
    raw = rng.standard_normal(n_ext).astype(np.float32)
    raw2 = rng.standard_normal(n_ext).astype(np.float32)
    sub_rumble = biquad_bandpass(raw, 115.0, q=1.15) * 1.10
    fire_core = biquad_bandpass(raw, 215.0, q=0.95) * 1.08
    draft_mid = biquad_bandpass(raw2, 420.0, q=0.95) * 0.62
    flame_air = biquad_bandpass(raw2, 820.0, q=0.90) * 0.22
    bed_ext = one_pole_hp(
        one_pole_lp(
            one_pole_lp(sub_rumble + fire_core + draft_mid + flame_air, 1650.0),
            2050.0,
        ),
        68.0,
    )

    # Equal-power circular crossfade joins the tail cleanly back into the opening.
    w_in = np.sin(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    w_out = np.cos(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    bed = bed_ext[:n].copy()
    bed[:n_xf] = bed_ext[:n_xf] * w_in + bed_ext[n : n + n_xf] * w_out

    # Gentle periodic chimney draft swell (integer cycles across 3.0 s) preserves the seam.
    t = np.arange(n, dtype=np.float32) / SR
    u = t / dur
    draft_swell = (
        0.92 - 0.06 * np.cos(2.0 * np.pi * u) + 0.025 * np.cos(2.0 * np.pi * 3.0 * u)
    )
    draft_swell *= 0.96 + 0.04 * np.cos(2.0 * np.pi * 7.0 * u)
    y = bed * draft_swell

    # Occasional modest charcoal crackles placed irregularly away from the loop seam.
    for t0, amp, freq in (
        (0.38, 0.30, 1850.0),
        (1.19, 0.38, 2450.0),
        (2.11, 0.28, 2050.0),
        (2.19, 0.40, 2900.0),
    ):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.022 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        pop = biquad_bandpass(rng.standard_normal(m).astype(np.float32), freq, q=2.3)
        y[i0 : i0 + m] += amp * pop * np.exp(-s * 195.0)
        # Subtle dry woody resonance beneath each coal pop.
        snap = np.sin(2.0 * np.pi * (freq * 0.28) * s) * np.exp(-s * 170.0)
        y[i0 : i0 + m] += amp * 0.14 * snap

    return y


def slag_crack() -> np.ndarray:
    """Synthesize dry brittle slag cleaving off hot iron with tiny glassy shards."""
    rng = np.random.default_rng(713)
    dur = 0.36
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Tight, dry iron-backed tap with fast decay so it never sounds heavy or boomy.
    tap_f = 260.0 * np.exp(-t * 36.0) + 125.0
    tap = np.sin(2.0 * np.pi * np.cumsum(tap_f) / SR) * np.exp(-t * 70.0)
    y += 0.36 * tap

    # Crisp primary brittle fracture snap with balanced upper-mid cleavage bite.
    noise = rng.standard_normal(n).astype(np.float32)
    y += 1.05 * biquad_bandpass(noise, 1320.0, q=1.15) * np.exp(-t * 80.0)
    y += 1.18 * biquad_bandpass(noise, 2750.0, q=1.25) * np.exp(-t * 102.0)
    y += 0.78 * biquad_bandpass(noise, 4950.0, q=1.40) * np.exp(-t * 148.0)

    # Quick staggered cleavage tears bridging the main snap smoothly into the shard tail.
    for t0, amp, center_hz in (
        (0.019, 0.62, 3650.0),
        (0.036, 0.46, 2150.0),
        (0.059, 0.34, 4450.0),
    ):
        i_tear = int(t0 * SR)
        m_tear = min(n - i_tear, int(0.036 * SR))
        s_tear = np.arange(m_tear, dtype=np.float32) / SR
        tear = biquad_bandpass(
            rng.standard_normal(m_tear).astype(np.float32), center_hz, q=1.7
        )
        y[i_tear : i_tear + m_tear] += amp * tear * np.exp(-s_tear * 124.0)

    # Very short vitreous (glass-like) fracture pings characterizing silicate slag.
    for freq, amp, decay in (
        (2340.0, 0.24, 92.0),
        (3190.0, 0.26, 106.0),
        (4270.0, 0.20, 126.0),
        (5820.0, 0.14, 152.0),
    ):
        y += amp * np.sin(2.0 * np.pi * freq * t) * np.exp(-t * decay)

    # Irregular, organically clustered glassy slag shards tapering off after the crack.
    shard_events = (
        (0.074, 0.42, 3300.0, 3920.0),
        (0.089, 0.24, 5100.0, 5620.0),
        (0.118, 0.35, 2850.0, 3110.0),
        (0.131, 0.19, 6100.0, 4880.0),
        (0.173, 0.29, 3950.0, 2680.0),
        (0.191, 0.16, 4700.0, 6240.0),
        (0.242, 0.24, 3250.0, 3670.0),
        (0.293, 0.19, 5400.0, 4520.0),
        (0.329, 0.21, 3850.0, 3340.0),
    )
    for t0, amp, noise_hz, ping_hz in shard_events:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.025 * SR))
        if m <= 0:
            continue
        s = np.arange(m, dtype=np.float32) / SR
        chip_noise = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32), noise_hz, q=3.1
        )
        # Dual inharmonic micro-partials give each chip a brittle glassy tick, not a pure beep.
        ping = (
            0.65 * np.sin(2.0 * np.pi * ping_hz * s)
            + 0.35 * np.sin(2.0 * np.pi * (ping_hz * 1.43) * s)
        ) * np.exp(-s * 160.0)
        y[i0 : i0 + m] += amp * (chip_noise * np.exp(-s * 175.0) + 0.44 * ping)

    return one_pole_hp(y, 200.0)


def liquid_pour() -> np.ndarray:
    """Synthesize pouring a bucket of water into a half-full wooden barrel."""
    rng = np.random.default_rng(720)
    dur = 1.14
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Brisk "whoosh" splash entry followed by a sustained, surging water stream.
    stream_env = (
        np.clip(t / 0.05, 0.0, 1.0)
        * np.clip((dur - t) / 0.24, 0.0, 1.0)
        * (0.80 + 0.20 * np.sin(2.0 * np.pi * 5.2 * t + 0.4))
    )
    splash_hit = np.clip(t / 0.025, 0.0, 1.0) * np.exp(-(((t - 0.11) / 0.12) ** 2))
    noise_a = rng.standard_normal(n).astype(np.float32)
    noise_b = rng.standard_normal(n).astype(np.float32)
    churn = biquad_bandpass(noise_a, 340.0, q=0.95) * 0.90
    body = biquad_bandpass(noise_a, 820.0, q=1.05) * 0.56
    spray = biquad_bandpass(noise_b, 1980.0, q=0.85) * 0.28
    entry_burst = biquad_bandpass(noise_b, 1320.0, q=0.95) * 0.62 * splash_hit
    y += (churn + body + spray) * stream_env + entry_burst

    # Prominent hollow wooden barrel cavity resonance excited by the falling water.
    cav_env = np.clip(t / 0.035, 0.0, 1.0) * np.clip((dur - t) / 0.16, 0.0, 1.0)
    cavity_low = biquad_bandpass(noise_a, 162.0, q=4.0) * 1.95
    cavity_mid = biquad_bandpass(noise_a, 295.0, q=3.2) * 0.78
    y += (cavity_low + cavity_mid) * cav_env

    # Heavy mass of water slapping into the half-full barrel yields a low woody boom.
    thump_f = 136.0 * np.exp(-t * 12.0) + 86.0
    thump = np.sin(2.0 * np.pi * np.cumsum(thump_f) / SR) * np.exp(-t * 9.5)
    y += 0.52 * thump

    # Irregular organic glugs rising gently as the barrel fills with water.
    glugs = (
        (0.16, 0.62, 240.0, 0.088, 34.0),
        (0.29, 0.56, 295.0, 0.082, 38.0),
        (0.41, 0.72, 268.0, 0.090, 34.0),
        (0.57, 0.66, 335.0, 0.085, 36.0),
        (0.71, 0.74, 388.0, 0.084, 38.0),
        (0.84, 0.54, 465.0, 0.072, 44.0),
        (0.95, 0.44, 560.0, 0.064, 50.0),
    )
    for t0, amp, f0, g_dur, decay in glugs:
        i0 = int(t0 * SR)
        m = min(n - i0, int(g_dur * SR))
        s = np.arange(m, dtype=np.float32) / SR
        freq = f0 * (1.0 + 3.4 * s)
        ph = 2.0 * np.pi * np.cumsum(freq) / SR
        env = np.clip(s / 0.008, 0.0, 1.0) * np.exp(-s * decay)
        y[i0 : i0 + m] += amp * np.sin(ph) * env

    return one_pole_hp(one_pole_lp(one_pole_lp(y, 4000.0), 5000.0), 75.0)


def liquid_draw() -> np.ndarray:
    """Synthesize dipping a bucket into a barrel to draw water, ending in drips."""
    rng = np.random.default_rng(721)
    dur = 0.86
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Initial dunk ("gloop"): rounded displacement thump plus two overlapping hollow gulps.
    dunk_f = 158.0 * np.exp(-t * 16.0) + 92.0
    dunk_body = np.sin(2.0 * np.pi * np.cumsum(dunk_f) / SR) * np.exp(-t * 15.0)
    gulp_env = np.clip(t / 0.016, 0.0, 1.0) * np.exp(-(((t - 0.07) / 0.044) ** 2))
    gulp_f = 185.0 * (1.0 + 2.2 * np.clip(t / 0.14, 0.0, 1.0))
    gulp = np.sin(2.0 * np.pi * np.cumsum(gulp_f) / SR) * gulp_env
    y += 0.68 * dunk_body + 0.62 * gulp

    i_b = int(0.115 * SR)
    m_b = min(n - i_b, int(0.105 * SR))
    s_b = np.arange(m_b, dtype=np.float32) / SR
    f_b = 275.0 * (1.0 + 2.9 * s_b)
    y[i_b : i_b + m_b] += (
        0.48
        * np.sin(2.0 * np.pi * np.cumsum(f_b) / SR)
        * np.clip(s_b / 0.008, 0.0, 1.0)
        * np.exp(-s_b * 36.0)
    )

    # Engulfing dunk splash followed by a softer draining wash as the bucket lifts out.
    noise = rng.standard_normal(n).astype(np.float32)
    dunk_splash_env = np.clip(t / 0.02, 0.0, 1.0) * np.exp(
        -(((t - 0.085) / 0.085) ** 2)
    )
    lift_env = np.clip((t - 0.20) / 0.045, 0.0, 1.0) * np.exp(
        -(((t - 0.29) / 0.085) ** 2)
    )
    splash_low = biquad_bandpass(noise, 430.0, q=0.95) * 0.88
    splash_mid = biquad_bandpass(noise, 1080.0, q=0.95) * 0.72
    splash_hi = (
        biquad_bandpass(rng.standard_normal(n).astype(np.float32), 2150.0, q=0.9) * 0.28
    )
    y += (splash_low + splash_mid + splash_hi) * (
        1.05 * dunk_splash_env + 0.62 * lift_env
    )

    # Subtle barrel cavity resonance only during the dunk and lift-off.
    y += (
        biquad_bandpass(noise, 174.0, q=4.2)
        * 0.90
        * np.exp(-(((t - 0.10) / 0.13) ** 2))
    )

    # Crisp natural droplets falling back into the barrel at slowing, irregular gaps.
    drops = (
        (0.42, 0.46, 680.0, 72.0),
        (0.51, 0.40, 940.0, 82.0),
        (0.62, 0.44, 770.0, 76.0),
        (0.74, 0.40, 850.0, 74.0),
    )
    for t0, amp, f0, decay in drops:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.068 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        # Exponentially slowing bubble rise reads as a natural water drop, not a chirp.
        freq = f0 * (1.0 + 0.75 * (1.0 - np.exp(-s * 42.0)))
        ph = 2.0 * np.pi * np.cumsum(freq) / SR
        drop_tone = np.sin(ph) * np.clip(s / 0.003, 0.0, 1.0) * np.exp(-s * decay)
        tick = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32), f0 * 1.6, q=2.2
        ) * np.exp(-s * 155.0)
        y[i0 : i0 + m] += amp * (drop_tone + 0.22 * tick)

    return one_pole_hp(one_pole_lp(one_pole_lp(y, 4200.0), 5200.0), 75.0)


def barrel_lid() -> np.ndarray:
    """Synthesize sliding a wooden lid into a barrel rim followed by two dull tight knocks."""
    rng = np.random.default_rng(722)
    dur = 0.78
    n = int(dur * SR)
    y = np.zeros(n, dtype=np.float32)

    # Clear wood-on-wood friction scrape as the lid presses down into the stave groove.
    s_dur = 0.29
    m_s = int(s_dur * SR)
    s = np.arange(m_s, dtype=np.float32) / SR
    u = s / s_dur
    friction_env = (np.sin(np.pi * u) ** 1.15) * (
        0.74 + 0.26 * np.sin(2.0 * np.pi * 24.0 * s)
    )
    raw_s = rng.standard_normal(m_s).astype(np.float32)
    rub_low = biquad_bandpass(raw_s, 360.0, q=1.7) * 1.45
    rub_mid = biquad_bandpass(raw_s, 780.0, q=1.9) * 1.32
    rub_hi = biquad_bandpass(raw_s, 1380.0, q=2.1) * 0.58
    y[:m_s] += (rub_low + rub_mid + rub_hi) * friction_env

    # Soft woody seat bump as the lid bevel meets the inner shoulder.
    i_seat = int(0.24 * SR)
    m_seat = min(n - i_seat, int(0.08 * SR))
    s_seat = np.arange(m_seat, dtype=np.float32) / SR
    seat_body = np.sin(2.0 * np.pi * 155.0 * s_seat) * np.exp(-s_seat * 44.0)
    seat_tap = biquad_bandpass(
        rng.standard_normal(m_seat).astype(np.float32), 520.0, q=1.8
    ) * np.exp(-s_seat * 72.0)
    y[i_seat : i_seat + m_seat] += 0.22 * seat_body + 0.34 * seat_tap

    # Two dull, solid wooden knocks (fast-decaying body + rich mid wood contact).
    knocks = (
        (0.36, 0.88, 152.0, 295.0, 680.0),
        (0.58, 1.00, 168.0, 328.0, 790.0),
    )
    for t0, amp, f_body, f_mode, f_tap in knocks:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.19 * SR))
        sk = np.arange(m, dtype=np.float32) / SR
        pitch = f_body * (1.0 + 0.16 * np.exp(-sk * 52.0))
        ph = 2.0 * np.pi * np.cumsum(pitch) / SR
        body = np.sin(ph) * np.exp(-sk * 34.0) * 0.72
        mode = np.sin(2.0 * np.pi * f_mode * sk) * np.exp(-sk * 44.0) * 0.56
        upper = np.sin(2.0 * np.pi * (f_mode * 1.62) * sk) * np.exp(-sk * 62.0) * 0.26
        kn_noise = rng.standard_normal(m).astype(np.float32)
        wood_body = biquad_bandpass(kn_noise, 410.0, q=1.5) * np.exp(-sk * 58.0) * 1.15
        tap = biquad_bandpass(kn_noise, f_tap, q=1.5) * np.exp(-sk * 82.0) * 1.25
        clack = (
            biquad_bandpass(kn_noise, f_tap * 1.85, q=1.8) * np.exp(-sk * 110.0) * 0.55
        )
        y[i0 : i0 + m] += amp * (body + mode + upper + wood_body + tap + clack)

    return one_pole_hp(one_pole_lp(one_pole_lp(y, 2300.0), 3100.0), 75.0)


def hide_scrape() -> np.ndarray:
    """Synthesize a soft wet knife scrape along damp hide with a slight watery tail."""
    rng = np.random.default_rng(723)
    dur = 0.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Irregular tacky stick-slip ripple keeps the long stroke textured yet gentle on loops.
    pressure = np.clip(t / 0.055, 0.0, 1.0) * np.exp(
        -(((np.maximum(t - 0.19, 0.0)) / 0.21) ** 1.65)
    )
    slip_mod = (
        0.82
        + 0.11 * np.sin(2.0 * np.pi * 17.5 * t + 0.4)
        + 0.07 * np.sin(2.0 * np.pi * 31.0 * t + 1.3)
    )
    stroke_env = pressure * slip_mod
    noise_a = rng.standard_normal(n).astype(np.float32)
    noise_b = rng.standard_normal(n).astype(np.float32)

    # Warm damp drag + soft tacky grain; steep roll-off above 3 kHz prevents fatigue.
    leather_low = biquad_bandpass(noise_a, 420.0, q=1.15) * 0.88
    drag_mid = biquad_bandpass(noise_a, 960.0, q=1.25) * 0.72
    tacky_grain = biquad_bandpass(noise_b, 1620.0, q=1.55) * 0.46
    soft_air = biquad_bandpass(noise_b, 2280.0, q=1.65) * 0.17
    beam_back = biquad_bandpass(noise_a, 200.0, q=2.6) * 0.36
    y += (leather_low + drag_mid + tacky_grain + soft_air + beam_back) * stroke_env

    # Clearer gentle wet slick release as the blade clears the damp hide edge.
    tail_env = np.clip((t - 0.36) / 0.038, 0.0, 1.0) * np.exp(
        -(((t - 0.445) / 0.068) ** 2)
    )
    wet_noise = rng.standard_normal(n).astype(np.float32)
    wet_tail = (
        biquad_bandpass(wet_noise, 720.0, q=1.2) * 0.78
        + biquad_bandpass(wet_noise, 1480.0, q=1.35) * 0.56
    )
    y += wet_tail * tail_env

    # Soft wet bead flicks/pops in the trailing water film.
    for t0, amp, f0, decay in (
        (0.455, 0.30, 560.0, 74.0),
        (0.515, 0.24, 780.0, 84.0),
        (0.558, 0.16, 650.0, 90.0),
    ):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.052 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        freq = f0 * (1.0 + 0.8 * (1.0 - np.exp(-s * 45.0)))
        pop = (
            np.sin(2.0 * np.pi * np.cumsum(freq) / SR)
            * np.clip(s / 0.004, 0.0, 1.0)
            * np.exp(-s * decay)
        )
        y[i0 : i0 + m] += amp * pop

    return one_pole_hp(one_pole_lp(one_pole_lp(y, 2850.0), 3400.0), 115.0)


def belt_squeal() -> np.ndarray:
    """Synthesize a slipping leather belt: dry undulating squeal over friction rustle (loopable)."""
    rng = np.random.default_rng(730)
    dur = 1.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    u = t / dur

    # Two distinct uneven rising-and-falling squeal arches while keeping loop ends balanced.
    arch1 = np.exp(-(((u - 0.27) / 0.16) ** 2))
    arch2 = 0.88 * np.exp(-(((u - 0.74) / 0.15) ** 2))
    slip_swell = 0.18 + 0.82 * (arch1 + arch2)
    pitch_wave = (
        np.sin(2.0 * np.pi * 2.0 * u - 0.4)
        + 0.42 * np.sin(2.0 * np.pi * 3.0 * u)
        + 0.25 * np.sin(2.0 * np.pi * 5.0 * u)
    )

    # Stick-slip squeal modelled after shaft_creak, warmed and capped so it never pierces.
    jitter = one_pole_lp(rng.standard_normal(n).astype(np.float32), 28.0) * 16.0
    rate = 112.0 + 42.0 * pitch_wave + jitter
    ph = np.cumsum(np.maximum(62.0, rate)) / SR
    frac = ph % 1.0
    pulses = (np.exp(-frac * 9.5) - 0.16) * (
        0.84 + 0.16 * np.cos(2.0 * np.pi * 16.0 * u)
    )
    pulses_f32 = pulses.astype(np.float32)

    # Expressive dry belt cry sweeping ~720..1460 Hz with soft capped second harmonic.
    wobble = one_pole_lp(rng.standard_normal(n).astype(np.float32), 18.0) * 65.0
    cry_f = 1040.0 + 340.0 * np.tanh(pitch_wave * 0.85) + wobble
    cry_ph = 2.0 * np.pi * np.cumsum(np.maximum(520.0, cry_f)) / SR
    cry = (
        np.sin(cry_ph)
        + 0.34 * np.sin(1.98 * cry_ph + 0.3)
        + 0.10 * np.sin(3.01 * cry_ph)
    ) * (0.42 + 0.58 * np.clip(pulses_f32, 0.0, 1.0))

    squeal_core = (
        biquad_bandpass(pulses_f32, 820.0, q=3.0) * 0.72
        + biquad_bandpass(pulses_f32, 1260.0, q=3.4) * 0.88
        + biquad_bandpass(pulses_f32, 1780.0, q=3.2) * 0.36
        + biquad_bandpass(cry.astype(np.float32), 1120.0, q=2.0) * 0.96
    ) * slip_swell

    # Dry leather-on-pulley friction rustle running steadily underneath the undulating squeal.
    noise = rng.standard_normal(n).astype(np.float32)
    rub_env = 0.84 - 0.16 * np.cos(2.0 * np.pi * 2.0 * u)
    rub = (
        biquad_bandpass(noise, 680.0, q=1.3) * 0.42
        + biquad_bandpass(noise, 1380.0, q=1.3) * 0.48
        + biquad_bandpass(rng.standard_normal(n).astype(np.float32), 2180.0, q=1.4)
        * 0.24
    ) * rub_env

    # Double low-pass roll-off keeps the squeal dry and urgent without harsh whistle spikes.
    y = one_pole_hp(one_pole_lp(one_pole_lp(squeal_core + rub, 2600.0), 3200.0), 320.0)

    fade_n = int(0.12 * SR)
    env = np.ones(n, dtype=np.float32)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env[:fade_n] = 0.08 + 0.92 * ramp
    env[-fade_n:] = 0.08 + 0.92 * ramp[::-1]
    return y * env


def gear_shift() -> np.ndarray:
    """Synthesize shifting a wooden gearbox lever so gears clack firmly into mesh."""
    rng = np.random.default_rng(731)
    dur = 0.62
    n = int(dur * SR)
    y = np.zeros(n, dtype=np.float32)

    # Phase 1: wooden lever sliding forward through its notch (0.00..0.28 s).
    m_slide = int(0.28 * SR)
    s_slide = np.arange(m_slide, dtype=np.float32) / SR
    u_slide = s_slide / 0.28
    slide_env = (np.sin(np.pi * u_slide) ** 1.15) * (
        0.74 + 0.26 * np.sin(2.0 * np.pi * 20.0 * s_slide)
    )
    slide_n = rng.standard_normal(m_slide).astype(np.float32)
    slide = (
        biquad_bandpass(slide_n, 380.0, q=1.8) * 0.96
        + biquad_bandpass(slide_n, 860.0, q=2.1) * 0.76
        + biquad_bandpass(slide_n, 1520.0, q=2.3) * 0.34
    ) * slide_env
    y[:m_slide] += slide * 0.74

    # Phase 2: crisp double mechanical tooth catch and firm lock-in "ka-da" (0.29 s, 0.38 s).
    clicks = (
        (0.290, 0.74, 290.0, 1380.0, 2320.0, 50.0),
        (0.385, 1.00, 198.0, 1020.0, 1980.0, 38.0),
    )
    for t0, amp, f_body, f_clack, f_detent, decay in clicks:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.18 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        body = (
            np.sin(2.0 * np.pi * f_body * s)
            + 0.45 * np.sin(2.0 * np.pi * (f_body * 1.72) * s)
        ) * np.exp(-s * decay)
        noise = rng.standard_normal(m).astype(np.float32)
        clack = biquad_bandpass(noise, f_clack, q=2.2) * np.exp(-s * 70.0)
        detent = biquad_bandpass(noise, f_detent, q=2.8) * np.exp(-s * 105.0)
        y[i0 : i0 + m] += amp * (body * 0.60 + clack * 0.98 + detent * 0.72)

    # Brief muted hollow wooden housing settle at ~0.50 s bringing total length near 0.60 s.
    i_set = int(0.49 * SR)
    m_set = min(n - i_set, int(0.13 * SR))
    s_set = np.arange(m_set, dtype=np.float32) / SR
    settle = (
        np.sin(2.0 * np.pi * 158.0 * s_set) * np.exp(-s_set * 22.0) * 0.28
        + biquad_bandpass(rng.standard_normal(m_set).astype(np.float32), 680.0, q=2.4)
        * np.exp(-s_set * 48.0)
        * 0.24
    )
    y[i_set : i_set + m_set] += settle
    return one_pole_hp(one_pole_lp(y, 4000.0), 85.0)


def gear_strip() -> np.ndarray:
    """Synthesize wooden gear teeth stripping: rapid decelerating cracks ending in a dull jam."""
    rng = np.random.default_rng(732)
    dur = 0.94
    n = int(dur * SR)
    y = np.zeros(n, dtype=np.float32)

    # Eight hardwood tooth shear snaps starting frantic and clearly decelerating.
    snaps = (
        (0.010, 0.80, 1780.0, 3250.0),
        (0.044, 0.90, 1660.0, 3050.0),
        (0.086, 0.96, 1520.0, 2850.0),
        (0.138, 0.92, 1380.0, 2650.0),
        (0.204, 0.88, 1260.0, 2450.0),
        (0.288, 0.94, 1140.0, 2240.0),
        (0.396, 0.86, 980.0, 2020.0),
        (0.532, 0.78, 860.0, 1820.0),
    )
    for t0, amp, f_mid, f_hi in snaps:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.085 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        noise = rng.standard_normal(m).astype(np.float32)
        crack = (
            biquad_bandpass(noise, f_mid, q=1.5) * 1.05 * np.exp(-s * 68.0)
            + biquad_bandpass(noise, f_hi, q=1.8) * 0.85 * np.exp(-s * 100.0)
            + np.sin(2.0 * np.pi * (f_mid * 0.19) * s) * 0.28 * np.exp(-s * 62.0)
        )
        y[i0 : i0 + m] += amp * crack

    # Rough grinding scrape linking the sheared teeth as the gear loses purchase.
    t = np.arange(n, dtype=np.float32) / SR
    grind_env = np.clip(t / 0.03, 0.0, 1.0) * np.clip((0.69 - t) / 0.14, 0.0, 1.0)
    grind_n = rng.standard_normal(n).astype(np.float32)
    y += (
        biquad_bandpass(grind_n, 480.0, q=1.4) * 0.24
        + biquad_bandpass(grind_n, 1180.0, q=1.6) * 0.16
    ) * grind_env

    # Heavy dull final jam thud (clearly distinct from shaft-snap's bouncing wood pieces).
    i_thud = int(0.69 * SR)
    m_thud = n - i_thud
    s_thud = np.arange(m_thud, dtype=np.float32) / SR
    thud_f = 132.0 * np.exp(-s_thud * 16.0) + 58.0
    thud_body = np.sin(2.0 * np.pi * np.cumsum(thud_f) / SR) * np.exp(-s_thud * 14.0)
    thud_wood = biquad_bandpass(
        rng.standard_normal(m_thud).astype(np.float32), 290.0, q=1.3
    ) * np.exp(-s_thud * 20.0)
    y[i_thud:] += 0.94 * thud_body + 0.72 * thud_wood
    return one_pole_hp(one_pole_lp(y, 4000.0), 65.0)


def chain_snap() -> np.ndarray:
    """Synthesize a taut iron chain snapping and links cascading onto the floor."""
    rng = np.random.default_rng(733)
    dur = 1.04
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Crisp forged-iron link fracture snap + tense high metallic ping.
    noise = rng.standard_normal(n).astype(np.float32)
    y += 0.68 * biquad_bandpass(noise, 1850.0, q=1.3) * np.exp(-t * 68.0)
    y += 0.78 * biquad_bandpass(noise, 3450.0, q=1.5) * np.exp(-t * 88.0)
    y += 0.56 * biquad_bandpass(noise, 5600.0, q=1.6) * np.exp(-t * 135.0)
    # Short dry metallic ring partials characterizing a snapped iron link (fast decay).
    for freq, amp, decay in (
        (1460.0, 0.28, 22.0),
        (2310.0, 0.30, 28.0),
        (3490.0, 0.24, 38.0),
        (4820.0, 0.18, 52.0),
    ):
        for detune in (0.996, 1.004):
            y += (
                0.5 * amp * np.sin(2.0 * np.pi * freq * detune * t) * np.exp(-t * decay)
            )
    # Brief whip-down tension release right after the break.
    whip_f = 620.0 * np.exp(-t * 18.0) + 180.0
    y += 0.22 * np.sin(2.0 * np.pi * np.cumsum(whip_f) / SR) * np.exp(-t * 28.0)

    # Cascading clatter of iron chain links hitting the floor + trailing settles near 0.96 s.
    link_times = sorted(
        list(rng.uniform(0.15, 0.55, 19))
        + list(rng.uniform(0.55, 0.84, 9))
        + [0.875, 0.925, 0.965]
    )
    for t0 in link_times:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.068 * SR))
        if m <= 0:
            continue
        s = np.arange(m, dtype=np.float32) / SR
        p1 = float(rng.uniform(1950.0, 4100.0))
        p2 = p1 * float(rng.uniform(1.37, 1.69))
        p3 = p1 * float(rng.uniform(2.08, 2.41))
        ring = (
            0.52 * np.sin(2.0 * np.pi * p1 * s)
            + 0.32 * np.sin(2.0 * np.pi * p2 * s)
            + 0.16 * np.sin(2.0 * np.pi * p3 * s)
        ) * np.exp(-s * float(rng.uniform(48.0, 88.0)))
        tick = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32), p1 * 1.15, q=2.8
        ) * np.exp(-s * 135.0)
        falloff = math.exp(-max(0.0, t0 - 0.15) * 1.5)
        amp = float(rng.uniform(0.32, 0.64)) * falloff
        if t0 >= 0.86:
            amp = max(amp, 0.18)
        y[i0 : i0 + m] += amp * (ring * 0.78 + tick * 0.52)

    return one_pole_hp(y, 160.0)


def frame_saw() -> np.ndarray:
    """Synthesize a slow reciprocating frame saw: two coarse wood strokes over crank creaks."""
    rng = np.random.default_rng(734)
    dur = 1.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    u = t / dur

    # Two broad push-pull strokes over a soft continuous bed so loop length stays ~1.60 s.
    push_env = np.exp(-(((u - 0.25) / 0.175) ** 2))
    pull_env = 0.82 * np.exp(-(((u - 0.75) / 0.165) ** 2))
    stroke_env = 0.12 + 0.88 * (push_env + pull_env)

    # Coarser, slower saw-tooth bite ripple (~17 Hz vs mill_saw's 38 Hz).
    bite = 0.74 + 0.26 * np.sin(2.0 * np.pi * 17.0 * t)
    noise = rng.standard_normal(n).astype(np.float32)
    noise2 = rng.standard_normal(n).astype(np.float32)

    # Lower, rougher wood-cutting "cha-cha" band than the fast circular mill_saw.
    wood_low = biquad_bandpass(noise, 320.0, q=1.5) * 0.96
    wood_mid = biquad_bandpass(noise, 640.0, q=1.3) * 1.04
    rasp_hi = biquad_bandpass(noise2, 1220.0, q=1.5) * 0.58
    dust_air = biquad_bandpass(noise2, 1980.0, q=1.6) * 0.20
    saw = (
        wood_low * (0.85 + 0.30 * push_env)
        + wood_mid
        + rasp_hi * (0.76 + 0.34 * pull_env)
        + dust_air
    )
    saw = one_pole_lp(one_pole_lp(one_pole_hp(saw, 155.0), 2600.0), 3100.0)
    y = saw * stroke_env * bite

    # Clear subtle wooden crank creaks near the two stroke reversals (0.04 s and 0.82 s).
    for start_s, c_dur, amp, f_formant in (
        (0.02, 0.24, 0.86, 380.0),
        (0.80, 0.26, 0.78, 330.0),
    ):
        i0 = int(start_s * SR)
        m = min(n - i0, int(c_dur * SR))
        s = np.arange(m, dtype=np.float32) / SR
        uc = s / c_dur
        rate = 54.0 + 20.0 * np.sin(np.pi * uc)
        ph = np.cumsum(rate) / SR
        slip = (np.exp(-((ph % 1.0) * 8.5)) - 0.14).astype(np.float32)
        creak = (
            biquad_bandpass(slip, f_formant, q=3.8) * 0.92
            + biquad_bandpass(slip, f_formant * 1.85, q=4.2) * 0.50
        )
        c_env = np.sin(np.pi * uc) ** 1.25
        y[i0 : i0 + m] += amp * creak * c_env

    fade_n = int(0.10 * SR)
    env = np.ones(n, dtype=np.float32)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env[:fade_n] = 0.08 + 0.92 * ramp
    env[-fade_n:] = 0.08 + 0.92 * ramp[::-1]
    return y * env


def crusher() -> np.ndarray:
    """Synthesize a two-pestle ore crusher: alternating mortar thuds, stone cracks, and axle creak."""
    rng = np.random.default_rng(740)
    dur = 1.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Steady wood-and-stone mechanical bed keeps the full 1.60 s loop intact without trim gaps.
    bed_n = rng.standard_normal(n).astype(np.float32)
    bed = (
        biquad_bandpass(bed_n, 260.0, q=1.4) * 0.24
        + biquad_bandpass(bed_n, 740.0, q=1.5) * 0.14
        + biquad_bandpass(bed_n, 1480.0, q=1.6) * 0.06
    )
    bed *= 0.84 - 0.16 * np.cos(2.0 * np.pi * (2.0 / dur) * t)
    y += bed

    # Two alternating pestle lifts produce distinct wooden axle creaks ahead of each drop.
    for start_s, c_dur, amp, f_formant in (
        (0.04, 0.24, 0.82, 390.0),
        (0.84, 0.24, 0.78, 342.0),
    ):
        i0 = int(start_s * SR)
        m = min(n - i0, int(c_dur * SR))
        s = np.arange(m, dtype=np.float32) / SR
        uc = s / c_dur
        rate = 52.0 + 22.0 * np.sin(np.pi * uc)
        ph = np.cumsum(rate) / SR
        slip = (np.exp(-((ph % 1.0) * 9.0)) - 0.13).astype(np.float32)
        creak = (
            biquad_bandpass(slip, f_formant, q=3.8) * 1.05
            + biquad_bandpass(slip, f_formant * 1.9, q=4.2) * 0.58
        )
        c_env = np.sin(np.pi * uc) ** 1.3
        y[i0 : i0 + m] += amp * creak * c_env

    # Two heavy pestle drops evenly spaced at 0.30 s and 1.10 s for balanced 0.80 s cadence.
    for idx, (t0, amp, f_base, f_crack) in enumerate(
        (
            (0.30, 1.00, 134.0, 1780.0),
            (1.10, 0.94, 118.0, 1560.0),
        )
    ):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.46 * SR))
        s = np.arange(m, dtype=np.float32) / SR

        # Tighter stone mortar thud (less sub-boom) paired with damped wooden pestle knock.
        thud_f = f_base * np.exp(-s * 22.0) + 58.0
        thud = np.sin(2.0 * np.pi * np.cumsum(thud_f) / SR) * np.exp(-s * 18.0)
        mortar_ring = (
            np.sin(2.0 * np.pi * (f_base * 1.95) * s) * np.exp(-s * 26.0) * 0.32
        )
        wood_tap = (
            biquad_bandpass(rng.standard_normal(m).astype(np.float32), 480.0, q=1.5)
            * np.exp(-s * 44.0)
            * 0.88
        )

        # Prominent brittle stone crushing crunch embedded right inside each heavy drop.
        noise = rng.standard_normal(m).astype(np.float32)
        crush_low = biquad_bandpass(noise, f_crack * 0.56, q=1.2) * np.exp(-s * 38.0)
        crush_mid = biquad_bandpass(noise, f_crack, q=1.35) * np.exp(-s * 54.0)
        crush_hi = biquad_bandpass(noise, f_crack * 1.95, q=1.65) * np.exp(-s * 84.0)
        y[i0 : i0 + m] += amp * (
            0.70 * thud
            + mortar_ring
            + wood_tap
            + 0.98 * crush_low
            + 1.16 * crush_mid
            + 0.78 * crush_hi
        )

        # Staggered secondary fracture crunches and stone chips settling in the mortar.
        for dt, c_amp, c_hz in (
            (0.036, 0.68, f_crack * 1.28),
            (0.084, 0.48, f_crack * 1.68),
            (0.148, 0.32, f_crack * 2.12),
        ):
            ic = i0 + int(dt * SR)
            mc = min(n - ic, int(0.06 * SR))
            if mc <= 0:
                continue
            sc = np.arange(mc, dtype=np.float32) / SR
            snap = biquad_bandpass(
                rng.standard_normal(mc).astype(np.float32), c_hz, q=1.8
            )
            y[ic : ic + mc] += amp * c_amp * snap * np.exp(-sc * 82.0)

        # Fine crushed gravel ticks drifting off after each blow.
        chip_rng = np.random.default_rng(741 + idx)
        for dt in np.sort(chip_rng.uniform(0.11, 0.38, 10)):
            ic = i0 + int(float(dt) * SR)
            mc = min(n - ic, int(0.022 * SR))
            if mc <= 0:
                continue
            sc = np.arange(mc, dtype=np.float32) / SR
            tick = biquad_bandpass(
                chip_rng.standard_normal(mc).astype(np.float32),
                float(chip_rng.uniform(1800.0, 4200.0)),
                q=2.6,
            )
            y[ic : ic + mc] += (
                amp * float(chip_rng.uniform(0.22, 0.44)) * tick * np.exp(-sc * 165.0)
            )

    y = one_pole_hp(one_pole_lp(y, 4600.0), 72.0)
    # Symmetric cosine loop taper matches frame_saw so back-to-back playback stays smooth.
    fade_n = int(0.10 * SR)
    env = np.ones(n, dtype=np.float32)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env[:fade_n] = 0.14 + 0.86 * ramp
    env[-fade_n:] = 0.14 + 0.86 * ramp[::-1]
    return y * env


def quench() -> np.ndarray:
    """Synthesize plunging red-hot iron into water: fierce hiss thinning to final bubbles."""
    rng = np.random.default_rng(742)
    dur = 1.40
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Brief plunging water displacement thump at contact.
    plunge_f = 165.0 * np.exp(-t * 20.0) + 68.0
    plunge = np.sin(2.0 * np.pi * np.cumsum(plunge_f) / SR) * np.exp(-t * 18.0)
    y += 0.42 * plunge

    # Stage 1: explosive broadband steam burst as red-hot steel hits water.
    noise_a = rng.standard_normal(n).astype(np.float32)
    noise_b = rng.standard_normal(n).astype(np.float32)
    burst_env = np.clip(t / 0.014, 0.0, 1.0) * np.exp(-t * 6.0)
    roar = (
        biquad_bandpass(noise_a, 1150.0, q=0.8) * 0.72
        + biquad_bandpass(noise_a, 2850.0, q=0.9) * 1.12
        + biquad_bandpass(noise_b, 5600.0, q=0.95) * 0.96
    )
    y += roar * burst_env

    # Stage 2: rapidly thinning high sizzle as the vapor jacket collapses.
    thin_env = np.clip((t - 0.04) / 0.06, 0.0, 1.0) * np.exp(-t * 2.95)
    flutter = 0.84 + 0.16 * np.sin(2.0 * np.pi * (14.0 + 18.0 * t) * t)
    sizzle = (
        biquad_bandpass(noise_b, 4600.0, q=1.8) * 0.64
        + biquad_bandpass(rng.standard_normal(n).astype(np.float32), 7400.0, q=2.1)
        * 0.46
    )
    y += sizzle * thin_env * flutter

    # Subtle decaying boil rumble underneath the steam hiss.
    boil_env = np.clip(t / 0.05, 0.0, 1.0) * np.exp(-t * 4.2)
    boil = biquad_bandpass(noise_a, 320.0, q=1.3) * 0.34
    y += boil * boil_env

    # Stage 3: four soft, organic, irregularly spaced bubbles emerging as the fierce hiss dies.
    bubbles = (
        (0.62, 0.30, 360.0, 0.056, 54.0),
        (0.79, 0.34, 470.0, 0.054, 56.0),
        (0.99, 0.34, 415.0, 0.060, 52.0),
        (1.19, 0.40, 560.0, 0.068, 38.0),
    )
    for t0, amp, f0, b_dur, decay in bubbles:
        i0 = int(t0 * SR)
        m = min(n - i0, int(b_dur * SR))
        s = np.arange(m, dtype=np.float32) / SR
        # Gentle natural water-bubble rise avoids any synthetic laser-chirp sweep.
        freq = f0 * (1.0 + 0.85 * (1.0 - np.exp(-s * 42.0)))
        ph = 2.0 * np.pi * np.cumsum(freq) / SR
        pop = np.sin(ph) * np.clip(s / 0.004, 0.0, 1.0) * np.exp(-s * decay)
        splash = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32), f0 * 2.1, q=2.2
        ) * np.exp(-s * 130.0)
        y[i0 : i0 + m] += amp * (pop + 0.36 * splash)

    return one_pole_hp(y, 85.0)


def quench_crack() -> np.ndarray:
    """Synthesize quench cracking: brief starting hiss, sharp steel split, and few shards."""
    rng = np.random.default_rng(743)
    dur = 1.02
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Brief, restrained steam hiss that starts cleanly and drops right behind the thermal crack.
    noise_h = rng.standard_normal(n).astype(np.float32)
    hiss_env = np.clip(t / 0.015, 0.0, 1.0) * np.exp(
        -(((np.maximum(t - 0.15, 0.0)) / 0.15) ** 1.45)
    )
    hiss = (
        biquad_bandpass(noise_h, 2500.0, q=0.95) * 0.32
        + biquad_bandpass(noise_h, 5800.0, q=1.05) * 0.28
    )
    y += hiss * hiss_env

    # Dominant crisp high-tension steel split ("PING-CRACK!") at t = 0.16 s.
    i_crack = int(0.16 * SR)
    mc = n - i_crack
    sc = np.arange(mc, dtype=np.float32) / SR
    crack_n = rng.standard_normal(mc).astype(np.float32)
    crack_burst = (
        biquad_bandpass(crack_n, 2150.0, q=1.3) * 1.15 * np.exp(-sc * 92.0)
        + biquad_bandpass(crack_n, 4700.0, q=1.5) * 1.52 * np.exp(-sc * 118.0)
        + biquad_bandpass(crack_n, 7700.0, q=1.7) * 1.08 * np.exp(-sc * 158.0)
    )
    # High, cold, taut tempered-steel fracture ring (higher & cleaner than chain_snap).
    steel_ring = np.zeros(mc, dtype=np.float32)
    for freq, amp, decay in (
        (2680.0, 0.62, 19.0),
        (4020.0, 0.56, 25.0),
        (5740.0, 0.40, 35.0),
        (7480.0, 0.26, 46.0),
    ):
        for detune in (0.9975, 1.0025):
            steel_ring += (
                0.5
                * amp
                * np.sin(2.0 * np.pi * freq * detune * sc)
                * np.exp(-sc * decay)
            )
    y[i_crack:] += crack_burst + steel_ring

    # Sparse steel shards dropping onto wet stone/water (clearly NOT chain_snap's dense cascade).
    shards = (
        (0.38, 0.62, 2450.0, 1.48),
        (0.54, 0.54, 3380.0, 1.62),
        (0.69, 0.48, 2890.0, 1.41),
        (0.84, 0.52, 3920.0, 1.54),
    )
    for t0, amp, f0, ratio in shards:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.085 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        ping = (
            0.55 * np.sin(2.0 * np.pi * f0 * s)
            + 0.30 * np.sin(2.0 * np.pi * (f0 * ratio) * s)
            + 0.15 * np.sin(2.0 * np.pi * (f0 * ratio * 1.42) * s)
        ) * np.exp(-s * 48.0)
        tick = biquad_bandpass(
            rng.standard_normal(m).astype(np.float32), f0 * 1.25, q=2.6
        ) * np.exp(-s * 140.0)
        y[i0 : i0 + m] += amp * (ping * 0.72 + tick * 0.56)

    return one_pole_hp(y, 180.0)


def water_wheel() -> np.ndarray:
    """Synthesize a water wheel: falling water, four paddle slaps, and slow axle creaks (loop)."""
    rng = np.random.default_rng(750)
    dur = 1.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    u = t / dur
    xfade = 0.22
    n_xf = int(xfade * SR)

    # Circularly crossfaded rushing water bed so the loop seam stays completely flat.
    raw_a = rng.standard_normal(n + n_xf).astype(np.float32)
    raw_b = rng.standard_normal(n + n_xf).astype(np.float32)
    churn_ext = biquad_bandpass(raw_a, 340.0, q=0.9) * 0.88
    fall_ext = biquad_bandpass(raw_a, 880.0, q=0.95) * 0.72
    splash_ext = biquad_bandpass(raw_b, 1920.0, q=0.9) * 0.44
    spray_ext = biquad_bandpass(raw_b, 3250.0, q=0.95) * 0.16
    bed_ext = one_pole_hp(
        one_pole_lp(churn_ext + fall_ext + splash_ext + spray_ext, 4200.0), 85.0
    )
    w_in = np.sin(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    w_out = np.cos(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    bed = bed_ext[:n].copy()
    bed[:n_xf] = bed_ext[:n_xf] * w_in + bed_ext[n : n + n_xf] * w_out
    bed *= 0.90 - 0.10 * np.cos(2.0 * np.pi * 4.0 * u)
    y = bed

    # Four steady paddle slaps entering the tailrace (every 0.40 s, centered away from seam).
    for idx, t0 in enumerate((0.14, 0.54, 0.94, 1.34)):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.24 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        amp = 0.96 if idx % 2 == 0 else 0.86
        thump_f = 138.0 * np.exp(-s * 18.0) + 64.0
        thump = np.sin(2.0 * np.pi * np.cumsum(thump_f) / SR) * np.exp(-s * 16.0)
        sn = rng.standard_normal(m).astype(np.float32)
        slap_low = biquad_bandpass(sn, 560.0, q=1.0) * np.exp(-s * 18.0) * 0.82
        slap_mid = biquad_bandpass(sn, 1420.0, q=1.1) * np.exp(-s * 24.0) * 0.68
        slap_hi = biquad_bandpass(sn, 2650.0, q=1.2) * np.exp(-s * 34.0) * 0.36
        y[i0 : i0 + m] += amp * (0.48 * thump + slap_low + slap_mid + slap_hi)

        # Tiny bucket drop bubbling right behind each paddle splash.
        bd = i0 + int(0.11 * SR)
        mb = min(n - bd, int(0.065 * SR))
        if mb > 0:
            sb = np.arange(mb, dtype=np.float32) / SR
            bf = (390.0 + 55.0 * (idx % 2)) * (1.0 + 0.9 * (1.0 - np.exp(-sb * 42.0)))
            drop = np.sin(2.0 * np.pi * np.cumsum(bf) / SR) * np.exp(-sb * 58.0)
            y[bd : bd + mb] += 0.24 * drop

    # Two slow, audible wooden wheel-axle creaks underneath the rushing water.
    for start_s, c_dur, amp, f_formant in (
        (0.24, 0.44, 0.96, 365.0),
        (1.04, 0.42, 0.88, 332.0),
    ):
        i0 = int(start_s * SR)
        m = min(n - i0, int(c_dur * SR))
        s = np.arange(m, dtype=np.float32) / SR
        uc = s / c_dur
        rate = 44.0 + 18.0 * np.sin(np.pi * uc)
        ph = np.cumsum(rate) / SR
        slip = (np.exp(-((ph % 1.0) * 9.0)) - 0.14).astype(np.float32)
        arch_f = f_formant * (0.94 + 0.18 * np.sin(np.pi * uc))
        arch_ph = 2.0 * np.pi * np.cumsum(arch_f) / SR
        arch = (np.sin(arch_ph) + 0.35 * np.sin(2.0 * arch_ph)) * (
            0.52 + 0.48 * np.clip(slip * 1.4, -0.5, 1.0)
        )
        creak = (
            biquad_bandpass(slip, f_formant, q=3.8) * 1.05
            + biquad_bandpass(slip, f_formant * 1.9, q=4.2) * 0.56
            + biquad_bandpass(arch.astype(np.float32), f_formant * 1.05, q=3.2) * 0.30
        )
        c_env = np.sin(np.pi * uc) ** 1.25
        y[i0 : i0 + m] += amp * creak * c_env

    # Circular smooth floor preserves full 1.60 s while matching head and tail energy.
    fade_n = int(0.08 * SR)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env = np.ones(n, dtype=np.float32)
    env[:fade_n] = 0.35 + 0.65 * ramp
    env[-fade_n:] = 0.35 + 0.65 * ramp[::-1]
    return one_pole_hp(one_pole_lp(y * env, 4300.0), 75.0)


def screw_pump() -> np.ndarray:
    """Synthesize an Archimedes screw pump: steady enclosed wood-tube churn and gurgles (loop)."""
    rng = np.random.default_rng(751)
    dur = 1.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    u = t / dur
    xfade = 0.22
    n_xf = int(xfade * SR)

    # Wet wooden cylinder noise bed with circular crossfade for flat loop boundaries.
    raw_a = rng.standard_normal(n + n_xf).astype(np.float32)
    raw_b = rng.standard_normal(n + n_xf).astype(np.float32)
    tube_lo = biquad_bandpass(raw_a, 185.0, q=2.8) * 1.25
    tube_mid = biquad_bandpass(raw_a, 365.0, q=2.1) * 0.95
    slosh = biquad_bandpass(raw_b, 760.0, q=1.2) * 0.62
    auger_rub = biquad_bandpass(raw_b, 1280.0, q=1.7) * 0.22
    bed_ext = one_pole_hp(
        one_pole_lp(tube_lo + tube_mid + slosh + auger_rub, 2800.0), 82.0
    )
    w_in = np.sin(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    w_out = np.cos(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    bed = bed_ext[:n].copy()
    bed[:n_xf] = bed_ext[:n_xf] * w_in + bed_ext[n : n + n_xf] * w_out

    # Steady helical lift rhythm (4 evenly spaced turns per 1.60 s loop).
    helix_mod = 0.80 - 0.20 * np.cos(2.0 * np.pi * 4.0 * u)
    rub_pulse = 0.88 + 0.12 * np.cos(2.0 * np.pi * 8.0 * u)
    y = bed * helix_mod * rub_pulse

    # Soft periodic wet-wood screw hum reinforcing the steady mechanical cadence.
    hum_ph = 2.0 * np.pi * 80.0 * t
    hum = (np.sin(hum_ph) + 0.35 * np.sin(2.0 * hum_ph)) * 0.10 * helix_mod
    y += hum

    # Steady rising hollow gurgles ("gu-lu gu-lu") as water packets spill upward each turn.
    gurgles = (
        (0.09, 0.56, 225.0, 0.11, 30.0),
        (0.24, 0.44, 305.0, 0.09, 36.0),
        (0.49, 0.58, 240.0, 0.11, 29.0),
        (0.65, 0.46, 330.0, 0.09, 36.0),
        (0.89, 0.54, 218.0, 0.11, 31.0),
        (1.06, 0.45, 315.0, 0.09, 35.0),
        (1.29, 0.56, 236.0, 0.11, 30.0),
        (1.44, 0.42, 345.0, 0.085, 38.0),
    )
    for t0, amp, f0, g_dur, decay in gurgles:
        i0 = int(t0 * SR)
        m = min(n - i0, int(g_dur * SR))
        s = np.arange(m, dtype=np.float32) / SR
        freq = f0 * (1.0 + 1.15 * (1.0 - np.exp(-s * 26.0)))
        ph = 2.0 * np.pi * np.cumsum(freq) / SR
        env_g = np.clip(s / 0.010, 0.0, 1.0) * np.exp(-s * decay)
        glug = np.sin(ph) * env_g
        splash = (
            biquad_bandpass(rng.standard_normal(m).astype(np.float32), f0 * 2.2, q=2.0)
            * np.exp(-s * 52.0)
            * 0.25
        )
        y[i0 : i0 + m] += amp * (glug + splash)

    fade_n = int(0.08 * SR)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env = np.ones(n, dtype=np.float32)
    env[:fade_n] = 0.52 + 0.48 * ramp
    env[-fade_n:] = 0.52 + 0.48 * ramp[::-1]
    return one_pole_hp(one_pole_lp(y * env, 2900.0), 75.0)


def screw_press() -> np.ndarray:
    """Synthesize a wooden screw press: slow tightening creaks over thin trickling juice (loop)."""
    rng = np.random.default_rng(752)
    dur = 1.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    u = t / dur
    xfade = 0.20
    n_xf = int(xfade * SR)

    # Fine steady juice trickle flowing continuously beneath and between the screw turns.
    raw_t = rng.standard_normal(n + n_xf).astype(np.float32)
    trickle_mid = biquad_bandpass(raw_t, 1420.0, q=1.15) * 0.34
    trickle_hi = biquad_bandpass(raw_t, 2550.0, q=1.25) * 0.22
    trickle_air = biquad_bandpass(raw_t, 3650.0, q=1.45) * 0.08
    body_low = biquad_bandpass(raw_t, 310.0, q=1.4) * 0.28
    t_ext = one_pole_hp(
        one_pole_lp(trickle_mid + trickle_hi + trickle_air + body_low, 3850.0), 115.0
    )
    w_in = np.sin(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    w_out = np.cos(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    trickle = t_ext[:n].copy()
    trickle[:n_xf] = t_ext[:n_xf] * w_in + t_ext[n : n + n_xf] * w_out
    trickle *= 0.88 - 0.12 * np.cos(2.0 * np.pi * 2.0 * u)
    y = trickle

    # Delicate sparse juice drops plinking into the open barrel underneath.
    drops = (
        (0.06, 0.28, 760.0),
        (0.34, 0.24, 920.0),
        (0.67, 0.32, 810.0),
        (0.76, 0.22, 1080.0),
        (1.02, 0.25, 860.0),
        (1.38, 0.30, 740.0),
        (1.50, 0.24, 980.0),
    )
    for t0, amp, f0 in drops:
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.065 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        freq = f0 * (1.0 + 0.72 * (1.0 - np.exp(-s * 48.0)))
        drop = (
            np.sin(2.0 * np.pi * np.cumsum(freq) / SR)
            * np.clip(s / 0.003, 0.0, 1.0)
            * np.exp(-s * 70.0)
        )
        y[i0 : i0 + m] += amp * drop

    # Two slow, heavy wooden-screw tightening creaks (leading clearly over the juice trickle).
    for start_s, c_dur, amp, f0, f1, formant in (
        (0.11, 0.48, 1.32, 42.0, 68.0, 380.0),
        (0.91, 0.46, 1.24, 38.0, 62.0, 340.0),
    ):
        i0 = int(start_s * SR)
        m = min(n - i0, int(c_dur * SR))
        s = np.arange(m, dtype=np.float32) / SR
        uc = s / c_dur
        jitter = one_pole_lp(rng.standard_normal(m).astype(np.float32), 28.0) * 6.0
        rate = f0 + (f1 - f0) * np.sin(np.pi * uc) + jitter
        ph = np.cumsum(np.maximum(24.0, rate)) / SR
        slip = (np.exp(-((ph % 1.0) * 9.5)) - 0.14).astype(np.float32)
        groan_f = formant * (0.90 + 0.24 * np.sin(np.pi * uc))
        groan_ph = 2.0 * np.pi * np.cumsum(groan_f) / SR
        groan = (np.sin(groan_ph) + 0.36 * np.sin(2.0 * groan_ph)) * (
            0.48 + 0.52 * np.clip(slip, 0.0, 1.0)
        )
        wood = (
            biquad_bandpass(slip, 235.0, q=3.2) * 0.82
            + biquad_bandpass(slip, formant, q=4.0) * 1.12
            + biquad_bandpass(slip, formant * 2.05, q=4.3) * 0.52
            + biquad_bandpass(groan.astype(np.float32), formant * 1.05, q=3.0) * 0.28
        )
        c_env = (np.sin(np.pi * uc) ** 1.2) * (
            0.85 + 0.15 * np.sin(2.0 * np.pi * 5.0 * s)
        )
        y[i0 : i0 + m] += amp * wood * c_env

    fade_n = int(0.08 * SR)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env = np.ones(n, dtype=np.float32)
    env[:fade_n] = 0.28 + 0.72 * ramp
    env[-fade_n:] = 0.28 + 0.72 * ramp[::-1]
    return one_pole_hp(one_pole_lp(y * env, 4300.0), 90.0)


def mill_bellows() -> np.ndarray:
    """Synthesize a mechanical bellows: two steady hide-and-board puffs matching bellows-puff."""
    rng = np.random.default_rng(753)
    dur = 1.60
    n = int(dur * SR)
    y = np.zeros(n, dtype=np.float32)

    # Circularly crossfaded workshop draft keeps full 1.60 s and flat loop boundaries.
    xfade = 0.18
    n_xf = int(xfade * SR)
    air_ext = rng.standard_normal(n + n_xf).astype(np.float32)
    fl_ext = (
        biquad_bandpass(air_ext, 380.0, q=1.0) * 0.24
        + biquad_bandpass(air_ext, 780.0, q=1.1) * 0.11
    )
    w_in = np.sin(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    w_out = np.cos(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    floor = fl_ext[:n].copy()
    floor[:n_xf] = fl_ext[:n_xf] * w_in + fl_ext[n : n + n_xf] * w_out
    y += floor

    # Two balanced lift-and-press cycles (at 0.05 s and 0.85 s) sharing bellows_puff's timbre.
    for idx, (t0, amp, pitch_scale) in enumerate(
        (
            (0.05, 1.00, 1.00),
            (0.85, 0.95, 0.94),
        )
    ):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.68 * SR))
        s = np.arange(m, dtype=np.float32) / SR

        # Muffled wooden board press + folded leather hide flex opening the puff.
        board_f = (132.0 * pitch_scale) * np.exp(-s * 24.0) + 56.0 * pitch_scale
        board_thump = np.sin(2.0 * np.pi * np.cumsum(board_f) / SR) * np.exp(-s * 28.0)
        hide_n = rng.standard_normal(m).astype(np.float32)
        hide_flex = (
            biquad_bandpass(hide_n, 240.0 * pitch_scale, q=1.6) * 0.85
            + biquad_bandpass(hide_n, 520.0 * pitch_scale, q=1.9) * 0.44
        )
        hide_env = np.clip(s / 0.014, 0.0, 1.0) * np.exp(-(((s - 0.042) / 0.040) ** 2))
        y[i0 : i0 + m] += amp * (0.68 * board_thump + 0.78 * hide_flex * hide_env)

        # Pressurized rushing air jet ("hu——") blowing steadily through the tuyere.
        jet_env = (
            np.clip((s - 0.03) / 0.075, 0.0, 1.0)
            * np.exp(-(((np.maximum(s - 0.20, 0.0)) / 0.30) ** 1.5))
            * (0.92 + 0.08 * np.sin(2.0 * np.pi * 6.0 * s))
        )
        jet_n = rng.standard_normal(m).astype(np.float32)
        jet = (
            biquad_bandpass(jet_n, 430.0 * pitch_scale, q=0.95) * 0.96
            + biquad_bandpass(jet_n, 850.0 * pitch_scale, q=1.05) * 0.50
            + biquad_bandpass(jet_n, 1620.0 * pitch_scale, q=0.9) * 0.16
        )
        y[i0 : i0 + m] += amp * jet * jet_env

        # Soft wooden stop-knock and brief intake sigh as the paddle rebounds upward.
        i_up = i0 + int(0.46 * SR)
        mu = min(n - i_up, int(0.20 * SR))
        if mu > 0:
            su = np.arange(mu, dtype=np.float32) / SR
            clack_f = 158.0 * pitch_scale + (idx * 8.0)
            clack = (
                np.sin(2.0 * np.pi * clack_f * su) * np.exp(-su * 36.0) * 0.28
                + biquad_bandpass(
                    rng.standard_normal(mu).astype(np.float32), 480.0, q=1.8
                )
                * np.exp(-su * 52.0)
                * 0.26
            )
            inhale = (
                biquad_bandpass(
                    rng.standard_normal(mu).astype(np.float32), 620.0, q=1.2
                )
                * np.sin(np.pi * su / 0.20) ** 1.4
                * 0.26
            )
            y[i_up : i_up + mu] += amp * (clack + inhale)

    fade_n = int(0.07 * SR)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env = np.ones(n, dtype=np.float32)
    env[:fade_n] = 0.40 + 0.60 * ramp
    env[-fade_n:] = 0.40 + 0.60 * ramp[::-1]
    return one_pole_hp(one_pole_lp(one_pole_lp(y * env, 2600.0), 3300.0), 75.0)


def hopper() -> np.ndarray:
    """Synthesize items sliding briefly down a wooden hopper: soft rustle and one wood knock."""
    rng = np.random.default_rng(754)
    dur = 0.37
    n = int(dur * SR)
    y = np.zeros(n, dtype=np.float32)

    # Relaxed granular slide down the slanted wood boards (soft, non-fatiguing on repeats).
    slides = (
        (0.012, 0.48, 880.0, 0.088),
        (0.068, 0.60, 1180.0, 0.085),
        (0.128, 0.58, 1020.0, 0.082),
        (0.184, 0.48, 1340.0, 0.075),
    )
    for t0, amp, center_hz, s_dur in slides:
        i0 = int(t0 * SR)
        m = min(n - i0, int(s_dur * SR))
        s = np.arange(m, dtype=np.float32) / SR
        u = s / s_dur
        env_s = (np.sin(np.pi * u) ** 1.15) * (
            0.76 + 0.24 * np.sin(2.0 * np.pi * 24.0 * s)
        )
        sn = rng.standard_normal(m).astype(np.float32)
        rustle = (
            biquad_bandpass(sn, center_hz * 0.62, q=1.5) * 0.66
            + biquad_bandpass(sn, center_hz, q=1.7) * 0.68
            + biquad_bandpass(sn, center_hz * 1.48, q=2.0) * 0.24
        )
        y[i0 : i0 + m] += amp * rustle * env_s

    # One warm, dry hollow wooden knock as the last item drops through (woody noise-led body).
    i_kn = int(0.245 * SR)
    mk = n - i_kn
    sk = np.arange(mk, dtype=np.float32) / SR
    body_f = 228.0 * np.exp(-sk * 18.0) + 148.0
    body = (
        np.sin(2.0 * np.pi * np.cumsum(body_f) / SR) * np.exp(-sk * 34.0) * 0.44
        + np.sin(2.0 * np.pi * 384.0 * sk) * np.exp(-sk * 52.0) * 0.16
    )
    kn_n = rng.standard_normal(mk).astype(np.float32)
    wood_tap = (
        biquad_bandpass(kn_n, 430.0, q=1.6) * np.exp(-sk * 42.0) * 1.18
        + biquad_bandpass(kn_n, 860.0, q=1.8) * np.exp(-sk * 58.0) * 0.78
        + biquad_bandpass(kn_n, 1520.0, q=2.1) * np.exp(-sk * 84.0) * 0.30
    )
    y[i_kn:] += 0.96 * (body + wood_tap)
    return one_pole_hp(one_pole_lp(one_pole_lp(y, 2200.0), 2800.0), 95.0)


def grease() -> np.ndarray:
    """Synthesize greasing a bearing: one thick viscous smear followed by a smooth lubricated spin."""
    rng = np.random.default_rng(755)
    dur = 0.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    y = np.zeros(n, dtype=np.float32)

    # Phase 1 (0.00..0.28 s): thick tacky grease squelch packed into the bearing seat.
    m1 = int(0.28 * SR)
    s1 = np.arange(m1, dtype=np.float32) / SR
    u1 = s1 / 0.28
    squelch_env = (np.sin(np.pi * u1) ** 1.05) * (
        0.64 + 0.36 * np.sin(2.0 * np.pi * 17.5 * s1 + 0.5)
    )
    n1 = rng.standard_normal(m1).astype(np.float32)
    smear = (
        biquad_bandpass(n1, 250.0, q=1.4) * 1.15
        + biquad_bandpass(n1, 560.0, q=1.6) * 0.98
        + biquad_bandpass(n1, 1080.0, q=1.9) * 0.52
    )
    y[:m1] += smear * squelch_env

    # Two tiny sticky suction pops inside the grease smear.
    for t0, amp, f0 in ((0.09, 0.42, 260.0), (0.18, 0.48, 355.0)):
        i0 = int(t0 * SR)
        mp = min(n - i0, int(0.055 * SR))
        sp = np.arange(mp, dtype=np.float32) / SR
        fp = f0 * (1.0 + 1.05 * (1.0 - np.exp(-sp * 38.0)))
        pop = (
            np.sin(2.0 * np.pi * np.cumsum(fp) / SR)
            * np.clip(sp / 0.004, 0.0, 1.0)
            * np.exp(-sp * 58.0)
        )
        y[i0 : i0 + mp] += amp * pop

    # Phase 2 (0.27..0.59 s): one silky, hushed, squeak-free greased bearing turn.
    i2 = int(0.27 * SR)
    m2 = n - i2
    s2 = np.arange(m2, dtype=np.float32) / SR
    u2 = s2 / (m2 / SR)
    spin_env = (np.sin(np.pi * u2) ** 1.05) * (
        0.90 + 0.10 * np.sin(2.0 * np.pi * 3.5 * s2)
    )
    spin_f = 165.0 + 38.0 * np.sin(np.pi * u2)
    spin_ph = 2.0 * np.pi * np.cumsum(spin_f) / SR
    hum = (0.34 * np.sin(spin_ph) + 0.12 * np.sin(2.0 * spin_ph)) * spin_env
    n2 = rng.standard_normal(m2).astype(np.float32)
    glide = (
        biquad_bandpass(n2, 340.0, q=1.5) * 0.88
        + biquad_bandpass(n2, 680.0, q=1.35) * 0.72
        + biquad_bandpass(n2, 1220.0, q=1.5) * 0.32
    ) * spin_env
    y[i2:] += hum + glide

    # Subtle trailing oil-settle tick right as the axle settles smoothly at 0.56 s.
    _ = t
    return one_pole_hp(one_pole_lp(one_pole_lp(y, 2400.0), 3100.0), 80.0)


def power_loom() -> np.ndarray:
    """Synthesize a rhythmic power loom: sley slams, shuttle whoosh, and wooden shaft hum (loop)."""
    rng = np.random.default_rng(760)
    dur = 1.60
    n = int(dur * SR)
    t = np.arange(n, dtype=np.float32) / SR
    u = t / dur
    xfade = 0.18
    n_xf = int(xfade * SR)

    # Continuous oiled wooden shaft & gearing bed circularly crossfaded for flat loop edges.
    raw_a = rng.standard_normal(n + n_xf).astype(np.float32)
    raw_b = rng.standard_normal(n + n_xf).astype(np.float32)
    shaft_lo = biquad_bandpass(raw_a, 148.0, q=1.7) * 0.62
    shaft_wood = biquad_bandpass(raw_a, 310.0, q=1.5) * 0.52
    shaft_roll = biquad_bandpass(raw_b, 580.0, q=1.5) * 0.24
    bed_ext = one_pole_hp(one_pole_lp(shaft_lo + shaft_wood + shaft_roll, 1800.0), 75.0)
    w_in = np.sin(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    w_out = np.cos(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    bed = bed_ext[:n].copy()
    bed[:n_xf] = bed_ext[:n_xf] * w_in + bed_ext[n : n + n_xf] * w_out
    # Subtle four-cycle rotational pulse underneath the alternating beater beats.
    bed *= 0.84 - 0.16 * np.cos(2.0 * np.pi * 4.0 * u)
    shaft_hum = (
        np.sin(2.0 * np.pi * 65.0 * t) * 0.13
        + np.sin(2.0 * np.pi * 130.0 * t + 0.4) * 0.08
    ) * (0.85 + 0.15 * np.cos(2.0 * np.pi * 4.0 * u))
    y = bed + shaft_hum

    # Two alternating loom strokes per 1.60 s loop: shuttle zip followed by heavy sley slam.
    for idx, (shuttle_t, slam_t, pitch_scale) in enumerate(
        (
            (0.08, 0.44, 1.00),
            (0.88, 1.24, 0.94),
        )
    ):
        # Quick shuttle "shua" gliding across the warp threads.
        i_sh = int(shuttle_t * SR)
        m_sh = min(n - i_sh, int(0.24 * SR))
        ss = np.arange(m_sh, dtype=np.float32) / SR
        us = ss / 0.24
        zip_env = (np.sin(np.pi * us) ** 1.15) * (
            0.88 + 0.12 * np.sin(2.0 * np.pi * 12.0 * ss)
        )
        sn = rng.standard_normal(m_sh).astype(np.float32)
        shuttle_body = biquad_bandpass(sn, 780.0 * pitch_scale, q=1.2) * 0.85
        shuttle_air = biquad_bandpass(sn, 1560.0 * pitch_scale, q=1.35) * 0.78
        shuttle_silk = (
            biquad_bandpass(rng.standard_normal(m_sh).astype(np.float32), 2350.0, q=1.5)
            * 0.28
        )
        y[i_sh : i_sh + m_sh] += (
            (shuttle_body + shuttle_air + shuttle_silk) * zip_env * 1.05
        )

        # Soft wooden picker catch "tock" when the shuttle lands in the box.
        i_pk = i_sh + int(0.22 * SR)
        m_pk = min(n - i_pk, int(0.055 * SR))
        if m_pk > 0:
            sp = np.arange(m_pk, dtype=np.float32) / SR
            pick_body = np.sin(2.0 * np.pi * (340.0 * pitch_scale) * sp) * np.exp(
                -sp * 58.0
            )
            pick_tap = biquad_bandpass(
                rng.standard_normal(m_pk).astype(np.float32), 920.0, q=2.0
            ) * np.exp(-sp * 82.0)
            y[i_pk : i_pk + m_pk] += 0.36 * (pick_body * 0.55 + pick_tap * 0.72)

        # Heavy sley beater slamming forward: warm "kuang-dang" double wooden knock.
        i_sl = int(slam_t * SR)
        m_sl = min(n - i_sl, int(0.30 * SR))
        s = np.arange(m_sl, dtype=np.float32) / SR
        amp = 0.96 if idx == 0 else 0.88
        thump_f = (165.0 * pitch_scale) * np.exp(-s * 18.0) + 78.0 * pitch_scale
        thump = np.sin(2.0 * np.pi * np.cumsum(thump_f) / SR) * np.exp(-s * 16.0)
        batten_mode = (
            0.70 * np.sin(2.0 * np.pi * (285.0 * pitch_scale) * s)
            + 0.44 * np.sin(2.0 * np.pi * (470.0 * pitch_scale) * s)
        ) * np.exp(-s * 22.0)
        sn_sl = rng.standard_normal(m_sl).astype(np.float32)
        wood_clack = (
            biquad_bandpass(sn_sl, 510.0 * pitch_scale, q=1.5)
            * np.exp(-s * 32.0)
            * 1.15
            + biquad_bandpass(sn_sl, 1020.0 * pitch_scale, q=1.7)
            * np.exp(-s * 48.0)
            * 0.72
            + biquad_bandpass(sn_sl, 1520.0, q=2.1) * np.exp(-s * 76.0) * 0.26
        )
        y[i_sl : i_sl + m_sl] += amp * (0.60 * thump + 0.46 * batten_mode + wood_clack)

        # Clear softer return rebound knock ("dang") completing the rhythmic double-beat.
        i_rb = i_sl + int(0.115 * SR)
        m_rb = min(n - i_rb, int(0.16 * SR))
        if m_rb > 0:
            sr = np.arange(m_rb, dtype=np.float32) / SR
            rb_body = np.sin(2.0 * np.pi * (225.0 * pitch_scale) * sr) * np.exp(
                -sr * 24.0
            )
            rb_tap = biquad_bandpass(
                rng.standard_normal(m_rb).astype(np.float32),
                740.0 * pitch_scale,
                q=1.8,
            ) * np.exp(-sr * 40.0)
            y[i_rb : i_rb + m_rb] += amp * (0.48 * rb_body + 0.62 * rb_tap)

    # Soft saturation tames peak transients so shaft rumble and shuttle stay audible beside slams.
    y = np.tanh(y * 1.35)
    # Double low-pass softens high transients so prolonged weaving feels cozy, not piercing.
    y = one_pole_hp(one_pole_lp(one_pole_lp(y, 2600.0), 3400.0), 65.0)
    fade_n = int(0.08 * SR)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env = np.ones(n, dtype=np.float32)
    env[:fade_n] = 0.48 + 0.52 * ramp
    env[-fade_n:] = 0.48 + 0.52 * ramp[::-1]
    return y * env


def kiln_roar() -> np.ndarray:
    """Synthesize a deep distant beehive kiln fire heard through thick brick walls (loopable)."""
    rng = np.random.default_rng(761)
    dur = 1.60
    xfade = 0.26
    n = int(dur * SR)
    n_xf = int(xfade * SR)
    n_ext = n + n_xf

    # Build a heavily muffled low-frequency fire bed shifted lower than bloomery-roar.
    raw = rng.standard_normal(n_ext).astype(np.float32)
    raw2 = rng.standard_normal(n_ext).astype(np.float32)
    brick_sub = biquad_bandpass(raw, 82.0, q=1.25) * 1.45
    hearth_core = biquad_bandpass(raw, 152.0, q=1.05) * 1.25
    chamber_hum = biquad_bandpass(raw2, 248.0, q=1.20) * 0.65
    muffled_draft = biquad_bandpass(raw2, 410.0, q=1.00) * 0.16
    # Heavy cascaded low-pass imitates thick masonry attenuation of upper flame hiss.
    bed_ext = one_pole_hp(
        one_pole_lp(
            one_pole_lp(
                one_pole_lp(
                    brick_sub + hearth_core + chamber_hum + muffled_draft, 520.0
                ),
                680.0,
            ),
            880.0,
        ),
        48.0,
    )

    # Equal-power circular crossfade joins tail smoothly into the head.
    w_in = np.sin(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    w_out = np.cos(np.linspace(0.0, 0.5 * np.pi, n_xf, dtype=np.float32))
    bed = bed_ext[:n].copy()
    bed[:n_xf] = bed_ext[:n_xf] * w_in + bed_ext[n : n + n_xf] * w_out

    # Slow heavy breathing swell (integer cycles across 1.60 s keeps seam continuous).
    t = np.arange(n, dtype=np.float32) / SR
    u = t / dur
    swell = 0.92 - 0.05 * np.cos(2.0 * np.pi * u) + 0.03 * np.cos(2.0 * np.pi * 2.0 * u)
    y = bed * swell

    # Occasional distant muffled coal pops doubly low-passed to stay behind thick masonry.
    for t0, amp, freq in (
        (0.52, 0.36, 560.0),
        (1.18, 0.24, 460.0),
    ):
        i0 = int(t0 * SR)
        m = min(n - i0, int(0.050 * SR))
        s = np.arange(m, dtype=np.float32) / SR
        pop = biquad_bandpass(rng.standard_normal(m).astype(np.float32), freq, q=1.8)
        pop = one_pole_lp(one_pole_lp(pop, 680.0), 780.0)
        thump = np.sin(2.0 * np.pi * (freq * 0.24) * s) * np.exp(-s * 85.0)
        y[i0 : i0 + m] += amp * (pop * np.exp(-s * 105.0) + 0.26 * thump)

    # Gentle boundary equalization so head/tail RMS and endpoints join seamlessly.
    fade_n = int(0.06 * SR)
    ramp = np.sin(np.linspace(0.0, 0.5 * np.pi, fade_n, dtype=np.float32)) ** 2
    env = np.ones(n, dtype=np.float32)
    env[:fade_n] = 0.65 + 0.35 * ramp
    env[-fade_n:] = 0.65 + 0.35 * ramp[::-1]
    return y * env


# Every sound, with the length of its fade-out in milliseconds
SOUNDS: dict[str, tuple[Callable[[], np.ndarray], float]] = {
    "rabbit-alarm": (rabbit_alarm, 40.0),
    "pig-idle-1": (lambda: pig_idle(1), 40.0),
    "pig-idle-2": (lambda: pig_idle(2), 40.0),
    "pig-alarm": (pig_alarm, 40.0),
    "pig-hurt": (lambda: pig_squeal(0.58, 760.0, 520.0, 331), 40.0),
    "pig-death": (lambda: pig_squeal(1.12, 720.0, 260.0, 332), 240.0),
    "deer-alarm": (deer_alarm, 40.0),
    "wolf-idle": (wolf_idle, 40.0),
    "wolf-growl-1": (lambda: wolf_growl(1.25, 86.0, 411), 40.0),
    "wolf-growl-2": (lambda: wolf_growl(1.45, 74.0, 412), 40.0),
    "wolf-hurt": (wolf_hurt, 40.0),
    "wolf-death": (wolf_death, 240.0),
    "bow-shot": (bow_shot, 40.0),
    "arrow-hit": (arrow_hit, 40.0),
    "trap-shut": (trap_shut, 40.0),
    "tree-fall": (tree_fall, 240.0),
    "panning": (panning, 240.0),
    "hammer": (hammer, 120.0),
    "bell": (bell, 240.0),
    "pouring": (pouring, 160.0),
    "shearing": (shearing, 80.0),
    "crushing": (crushing, 80.0),
    "mill-grind": (mill_grind, 12.0),
    "mill-saw": (mill_saw, 12.0),
    "mill-turn": (mill_turn, 140.0),
    "shaft-creak": (shaft_creak, 60.0),
    "shaft-snap": (shaft_snap, 40.0),
    "bellows-puff": (bellows_puff, 140.0),
    "helve-thud": (helve_thud, 140.0),
    "bloomery-roar": (bloomery_roar, 12.0),
    "slag-crack": (slag_crack, 45.0),
    "liquid-pour": (liquid_pour, 110.0),
    "liquid-draw": (liquid_draw, 75.0),
    "barrel-lid": (barrel_lid, 65.0),
    "hide-scrape": (hide_scrape, 75.0),
    "belt-squeal": (belt_squeal, 12.0),
    "gear-shift": (gear_shift, 40.0),
    "gear-strip": (gear_strip, 45.0),
    "chain-snap": (chain_snap, 60.0),
    "frame-saw": (frame_saw, 12.0),
    "crusher": (crusher, 12.0),
    "quench": (quench, 35.0),
    "quench-crack": (quench_crack, 25.0),
    "water-wheel": (water_wheel, 12.0),
    "screw-pump": (screw_pump, 12.0),
    "screw-press": (screw_press, 12.0),
    "mill-bellows": (mill_bellows, 12.0),
    "hopper": (hopper, 35.0),
    "grease": (grease, 55.0),
    "power-loom": (power_loom, 12.0),
    "kiln-roar": (kiln_roar, 12.0),
}


def build(out: Output) -> None:
    """Collect every sound."""
    sounds = [finish(synthesize(), fade) for synthesize, fade in SOUNDS.values()]
    # Each encoder is a process of its own, so threads run them side by side.
    with ThreadPoolExecutor() as pool:
        for name, data in zip(SOUNDS, pool.map(encode, sounds)):
            out.add(f"{PACK}/sounds/{name}.ogg", data)
