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
}


def build(out: Output) -> None:
    """Collect every sound."""
    sounds = [finish(synthesize(), fade) for synthesize, fade in SOUNDS.values()]
    # Each encoder is a process of its own, so threads run them side by side.
    with ThreadPoolExecutor() as pool:
        for name, data in zip(SOUNDS, pool.map(encode, sounds)):
            out.add(f"{PACK}/sounds/{name}.ogg", data)
