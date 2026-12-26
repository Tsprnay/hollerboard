"""Synthesizes the starter sounds in assets/sounds. Needs numpy and ffmpeg."""

import subprocess
from pathlib import Path

import numpy as np

RATE = 44_100
OUTPUT = Path(__file__).parent.parent / "assets" / "sounds"
random = np.random.default_rng(7)


def seconds(length):
    return np.arange(int(length * RATE)) / RATE


def phase(frequency, length):
    frequency = np.broadcast_to(frequency, int(length * RATE))
    return 2 * np.pi * np.cumsum(frequency) / RATE


def saw(angle, harmonics=18):
    return sum(np.sin(n * angle) / n for n in range(1, harmonics + 1)) * 0.6


def square(angle, harmonics=9):
    return sum(np.sin(n * angle) / n for n in range(1, 2 * harmonics, 2))


def envelope(length, attack=0.005, release=0.05):
    t = seconds(length)
    return np.clip(t / attack, 0, 1) * np.clip((length - t) / release, 0, 1)


def band(signal, low, high):
    spectrum = np.fft.rfft(signal)
    frequency = np.fft.rfftfreq(len(signal), 1 / RATE)
    shape = 1 / (1 + (low / np.maximum(frequency, 1)) ** 4) / (1 + (frequency / high) ** 4)
    return np.fft.irfft(spectrum * shape, len(signal))


def noise(length):
    return random.standard_normal(int(length * RATE)) * 0.3


def place(length, *parts):
    track = np.zeros(int(length * RATE))
    for start, sound in parts:
        first = int(start * RATE)
        sound = sound[: len(track) - first]
        track[first : first + len(sound)] += sound
    return track


def room(signal, amount=0.18, length=0.5):
    tail = noise(length) * np.exp(-seconds(length) * 9)
    size = len(signal) + len(tail)
    wet = np.fft.irfft(np.fft.rfft(signal, size) * np.fft.rfft(tail, size), size)
    wet *= amount * np.abs(signal).max() / np.abs(wet).max()
    wet[: len(signal)] += signal
    return wet


def drum(pitch, length=0.35):
    t = seconds(length)
    return np.sin(phase(pitch * (1 + 0.8 * np.exp(-t * 40)), length)) * np.exp(-t * 14)


def snare(length=0.22):
    t = seconds(length)
    return 0.5 * drum(190, length) + band(noise(length), 900, 9000) * np.exp(-t * 22) * 2


def cymbal(length=1.4):
    return band(noise(length), 5000, 15000) * np.exp(-seconds(length) * 3.2) * 1.6


def brass(pitch, length, vibrato=0.0, bend=0.0):
    t = seconds(length)
    wobble = 1 + vibrato * np.sin(2 * np.pi * 5.5 * t) * np.clip(t * 3, 0, 1)
    angle = phase(pitch * wobble * (1 - bend * (t / length) ** 2), length)
    bright = np.clip(t / 0.08, 0.2, 1)
    tone = sum(np.sin(n * angle) / n * bright ** (n / 3) for n in range(1, 14))
    return tone * envelope(length, 0.03, 0.08) * 0.5


def airhorn():
    def blast(length):
        t = seconds(length)
        pitch = 466 * (1 - 0.12 * np.exp(-t * 30))
        tone = sum(saw(phase(pitch * detune, length)) for detune in (1, 1.007, 1.26, 1.498))
        return np.tanh(tone * 1.2) * envelope(length, 0.008, 0.05)

    return room(place(1.75, (0, blast(0.14)), (0.19, blast(0.14)), (0.38, blast(0.14)), (0.57, blast(1.1))))


def rimshot():
    return room(place(2.0, (0, drum(170)), (0.17, drum(120)), (0.42, snare()), (0.42, cymbal())), 0.12)


def sad_trombone():
    notes = [(0, brass(233, 0.42)), (0.45, brass(220, 0.42)), (0.9, brass(208, 0.42))]
    return room(place(3.1, *notes, (1.35, brass(196, 1.7, vibrato=0.03, bend=0.06))))


def drum_roll():
    length, parts, time = 3.4, [], 0.0
    while time < 2.6:
        parts.append((time, snare(0.12) * (0.25 + 0.6 * time / 2.6) * random.uniform(0.85, 1.1)))
        time += 0.042 + random.uniform(-0.004, 0.004)
    return room(place(length, *parts, (2.7, drum(75, 0.6) * 1.5), (2.7, cymbal(0.7) * 1.3)))


def fanfare():
    parts = []
    for start, length, pitches in [
        (0.0, 0.16, (392, 494, 587)),
        (0.2, 0.16, (392, 494, 587)),
        (0.4, 0.3, (440, 554, 659)),
        (0.75, 1.5, (494, 587, 784)),
    ]:
        parts += [(start, brass(pitch, length, vibrato=0.006)) for pitch in pitches]
    return room(place(2.4, *parts, (0.75, cymbal(1.6) * 0.8)), 0.25)


def wrong():
    tone = square(phase(147, 0.85)) + square(phase(139, 0.85))
    return np.tanh(tone) * envelope(0.85, 0.005, 0.04)


def correct():
    def bell(pitch, length):
        t = seconds(length)
        partials = ((1, 1, 4), (2.76, 0.4, 7), (5.4, 0.15, 12))
        return sum(level * np.sin(phase(pitch * ratio, length)) * np.exp(-t * fade) for ratio, level, fade in partials)

    return room(place(1.5, (0, bell(988, 0.5)), (0.13, bell(1319, 1.3))), 0.1)


def level_up():
    notes = [523, 659, 784, 1047, 784, 1047, 1319]
    parts = [(i * 0.075, square(phase(p, 0.08), 6) * envelope(0.08, 0.002, 0.02)) for i, p in enumerate(notes)]
    last = square(phase(1568 * (1 + 0.006 * np.sin(2 * np.pi * 7 * seconds(0.6))), 0.6), 6)
    return place(1.2, *parts, (0.525, last * np.exp(-seconds(0.6) * 5) * envelope(0.6)))


def boing():
    t = seconds(1.1)
    pitch = 150 + 260 * (1 - np.exp(-t * 5)) + 70 * np.sin(2 * np.pi * 13 * t) * np.exp(-t * 2)
    angle = phase(pitch, 1.1)
    return (np.sin(angle) + 0.4 * np.sin(2 * angle) + 0.25 * np.sin(3 * angle)) * np.exp(-t * 3.5) * envelope(1.1)


def scratch():
    def stroke(length, start, end):
        t = seconds(length) / length
        sweep = start + (end - start) * np.sin(np.pi * t) ** 0.8
        grit = band(noise(length), 700, 7000) * 2.2
        return (np.tanh(saw(phase(sweep, length))) * 0.6 + grit) * np.sin(np.pi * t) ** 0.5

    return place(0.85, (0, stroke(0.2, 250, 1500)), (0.19, stroke(0.14, 400, 1100)), (0.34, stroke(0.45, 300, 2300)))


def crickets():
    parts = []
    for pitch, level, offset in ((4300, 1.0, 0.1), (4650, 0.45, 0.45)):
        for chirp in np.arange(offset, 4.4, 0.78):
            for pulse in range(4):
                tone = np.sin(phase(pitch, 0.032)) * np.hanning(int(0.032 * RATE)) * level
                parts.append((chirp + pulse * 0.05, tone))
    return room(place(4.8, *parts), 0.12, 0.3)


def applause():
    length, parts = 4.0, []
    for _ in range(1500):
        start = random.uniform(0, length - 0.1)
        loud = min(1, start / 0.4) * min(1, (length - start) / 1.6)
        low = random.uniform(500, 1400)
        clap = band(noise(0.03), low, low * 3.5) * np.exp(-seconds(0.03) * 160)
        parts.append((start, clap * loud * random.uniform(0.3, 1)))
    return room(place(length, *parts), 0.3)


def save(name, signal, level):
    signal = signal - signal.mean()
    loudness = np.sqrt(np.mean(signal[np.abs(signal) > 0.02 * np.abs(signal).max()] ** 2))
    signal = signal * min(level / loudness, 0.89 / np.abs(signal).max())
    fade = int(0.01 * RATE)
    signal[-fade:] *= np.linspace(1, 0, fade)
    samples = (signal * 32767).astype("<i2").tobytes()
    command = ["ffmpeg", "-y", "-loglevel", "error", "-f", "s16le", "-ar", str(RATE), "-ac", "1", "-i", "-"]
    command += ["-map_metadata", "-1", "-fflags", "+bitexact", "-flags:a", "+bitexact", "-compression_level", "12"]
    subprocess.run([*command, str(OUTPUT / f"{name}.flac")], input=samples, check=True)
    print(f"{name:14} {len(signal) / RATE:4.1f} s  peak {np.abs(signal).max():.2f}")


if __name__ == "__main__":
    OUTPUT.mkdir(parents=True, exist_ok=True)
    for sound in (
        airhorn, rimshot, sad_trombone, drum_roll, fanfare, applause,
        correct, wrong, level_up, boing, scratch, crickets,
    ):  # fmt: skip
        save(sound.__name__, sound(), 0.18)
