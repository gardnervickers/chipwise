"""Open development channels, with overhanging material across all boundaries."""

import cmath
import sys
from math import cos, pi, sin
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parents[1] / "continuous-eval"))
import evaluate

write_level = evaluate.write_level


def channel(path, r, n, frame):
    rows = [frame(i / n) for i in range(n + 1)]

    def rails(d):
        pts = []
        for i, (p, t, a) in enumerate(rows):
            if i == 0:
                p -= d * t
            if i == n:
                p += d * t
            pts.append((p - (a + d) * 1j * t, p + (a + d) * 1j * t))
        return pts

    def ring(d):
        pairs = rails(d)
        return [
            (z.real, z.imag)
            for z in [a for a, b in pairs] + [b for a, b in reversed(pairs)]
        ]

    write_level(path, r, 0.3 * r, [ring(0)], [ring(r)])
    with Path(str(path) + ".rails").open("w") as out:
        for a, b in rails(0):
            print(a.real, a.imag, b.real, b.imag, file=out)


def main(root):
    root.mkdir(parents=True, exist_ok=True)
    for label, length, radius, room in [
        ("straight", 80, 3, 3.4),
        ("blind", 18, 3, 3.4),
        ("tight", 60, 3, 2.6),
        ("wide", 65, 3, 5.0),
        ("scale", 40, 1.5, 1.7),
    ]:
        channel(
            root / f"{label}.txt",
            radius,
            1,
            lambda u, length=length, room=room: (u * length, 1, room / 2),
        )
    for label, k, r in [("arc", 1, 3), ("reverse", -1, 3), ("small", 1, 2)]:

        def bend(u, k=k, r=r):
            t = cmath.exp(1j * (u * pi * k + 0.3))
            return -1j * t * k * 5 * r, t, 0.56 * r

        channel(root / f"{label}.txt", r, 192, bend)
    channel(root / "taper.txt", 4, 1, lambda u: (60 * u, 1, 1.8 + u))
    channel(
        root / "waist.txt", 3, 256, lambda u: (60 * u, 1, 1.8 + 0.4 * cos(4 * pi * u))
    )

    def wavy(u):
        t = cmath.exp(1j * (u * pi + 0.1))
        return -1j * t * 16, t, 1.8 + 0.35 * sin(4 * pi * u)

    channel(root / "wavy.txt", 3, 224, wavy)

    # Two semi-circular caps, straight parallel shoulders.
    def capsule(a):
        return [
            (z.real, z.imag)
            for z in [
                x + a * cmath.rect(1, i * pi / 64)
                for x, start in [(0, 32), (65, -32)]
                for i in range(start, start + 65)
            ]
        ]

    rounded = root / "rounded.txt"
    write_level(rounded, 3, 0.9, [capsule(1.7)], [capsule(4.7)])
    Path(str(rounded) + ".rails").write_text("0 -1.7 0 1.7\n65 -1.7 65 1.7\n")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
