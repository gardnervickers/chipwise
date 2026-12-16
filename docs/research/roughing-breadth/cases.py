"""All geometry in mm. One level under the same flat 6 mm cutter."""

import json
from math import cos, pi, sin
from pathlib import Path


def box(a, b, c, d):
    return [[a, b], [c, b], [c, d], [a, d]]


def disk(x, y, r):
    return {"center": [x, y], "radius": r}


def rotate(ring, angle):
    a = angle * pi / 180
    return [
        [round(x * cos(a) - y * sin(a), 6), round(x * sin(a) + y * cos(a), 6)]
        for x, y in ring
    ]


def suite():
    cases = {}

    def add(group, name, rings, stock=None):
        if stock is None:
            outer = rings[0]
            if isinstance(outer, dict):
                x, y = outer["center"]
                r = outer["radius"]
                outer = box(x - r, y - r, x + r, y + r)
            xs, ys = zip(*outer)
            stock = box(min(xs) - 4, min(ys) - 4, max(xs) + 4, max(ys) + 4)
        cases[name] = {"family": group, "rings": rings, "stock": stock}

    add("basic", "rectangle", [box(0, 0, 32, 22)])
    add("basic", "round", [disk(0, 0, 14)])
    add("basic", "skew", [rotate(box(0, 0, 32, 22), 31)])
    add("basic", "taper", [[[0, 0], [42, 0], [36, 10], [8, 20], [0, 14]]])
    add("corners", "elbow", [[[0, 0], [34, 0], [34, 13], [14, 13], [14, 31], [0, 31]]])
    add(
        "corners",
        "stairs",
        [[[0, 0], [16, 0], [16, 4], [26, 4], [26, 9], [36, 9], [36, 21], [0, 21]]],
    )
    add("corners", "acute", [[[0, 0], [42, 0], [6, 23]]])
    add(
        "corners",
        "star",
        [
            [
                [
                    round((20 if i % 2 == 0 else 11) * cos(pi * i / 6), 6),
                    round((20 if i % 2 == 0 else 11) * sin(pi * i / 6), 6),
                ]
                for i in range(12)
            ]
        ],
    )
    for w in [6.2, 8, 10, 14]:
        add("channels", "slot" + str(int(w * 10)), [box(0, 0, 42, w)])
    for w in [5.8, 6.4, 9, 14]:
        a, b = 12 - w / 2, 12 + w / 2
        add(
            "branches",
            "neck" + str(int(w * 10)),
            [
                [
                    [0, 0],
                    [21, 0],
                    [21, a],
                    [32, a],
                    [32, 0],
                    [53, 0],
                    [53, 24],
                    [32, 24],
                    [32, b],
                    [21, b],
                    [21, 24],
                    [0, 24],
                ]
            ],
        )
    add(
        "branches",
        "fork",
        [
            [
                [0, 0],
                [38, 0],
                [38, 29],
                [28, 29],
                [28, 13],
                [23, 13],
                [23, 25],
                [15, 25],
                [15, 13],
                [10, 13],
                [10, 32],
                [0, 32],
            ]
        ],
    )
    add(
        "branches",
        "hairpin",
        [[[0, 0], [38, 0], [38, 28], [0, 28], [0, 18], [27, 18], [27, 10], [0, 10]]],
    )
    add("islands", "annulus", [disk(0, 0, 19), disk(0, 0, 7)])
    add("islands", "eccentric", [disk(0, 0, 19), disk(5, 0, 7)])
    add("islands", "frame", [box(0, 0, 40, 30), box(10, 9, 30, 21)])
    add("islands", "pair", [box(0, 0, 48, 26), disk(14, 13, 5), disk(34, 13, 5)])
    add("islands", "pinch", [box(0, 0, 40, 32), disk(20, 10, 5)])
    stock = box(0, 0, 40, 30)
    add("open", "shoulder", [box(-3, -3, 43, 11)], stock)
    add("open", "openend", [box(-3, 8, 32, 22)], stock)
    add("open", "through", [box(-3, 10, 43, 20)], stock)
    add("open", "corner", [box(-3, -3, 22, 18)], stock)
    add(
        "open",
        "notch",
        [[[-3, 9], [12, 9], [12, 4], [32, 4], [32, 26], [12, 26], [12, 21], [-3, 21]]],
        stock,
    )

    # The left fork is identical to the solo fork. Only its right wall opens.
    def gallery(w):
        return [
            [0, 0],
            [38, 0],
            [38, 6 - w / 2],
            [54, 6 - w / 2],
            [54, -10],
            [98, -10],
            [98, 28],
            [54, 28],
            [54, 6 + w / 2],
            [38, 6 + w / 2],
            [38, 29],
            [28, 29],
            [28, 13],
            [23, 13],
            [23, 25],
            [15, 25],
            [15, 13],
            [10, 13],
            [10, 32],
            [0, 32],
        ]

    island = disk(83, 9, 8)
    add("mixed", "gallery82", [gallery(8.2), island])
    add("mixed", "gallery100", [gallery(10), island])
    add("mixed", "gallerywide", [gallery(11.8), island])
    add("mixed", "gallerybare", [gallery(10)])
    add("mixed", "galleryflip", [[[-x, y] for x, y in gallery(10)], disk(-83, 9, 8)])
    add("mixed", "chamber", [box(54, -10, 98, 28), island])
    add("mixed", "galleryopen", [gallery(10), island], box(2, -14, 102, 36))
    return cases


if __name__ == "__main__":
    Path(__file__).with_name("cases.json").write_text(
        json.dumps(suite(), indent=2) + "\n"
    )
