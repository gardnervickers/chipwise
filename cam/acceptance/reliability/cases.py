"""Public machining requests. Dimensions are in millimetres and degrees."""


def cut(name, shape, xy, floor, size, **dimensions):
    return dict(name=name, shape=shape, xy=xy, floor=floor, size=size, **dimensions)


def operation(kind, tool, *features, index=None, **overrides):
    defaults = {"rpm": 6000, "feed": 600}
    if kind not in {"drilling", "parallel"}:
        defaults.update(leaveWalls=0, leaveFloors=0)
    return dict(kind=kind, tool=tool, features=features, index=index,
                params=defaults | overrides)


def job(name, family, blank, goal, features, operations, **options):
    return dict(id=name, family=family, blank=blank, goal=goal, features=features,
                operations=operations, **options)


def pocket(name, xy, floor, size, radius=4, **dimensions):
    return cut(name, "pocket", xy, floor, size, radius=radius, **dimensions)


def slot(name, xy, floor, length, width, angle, **dimensions):
    return cut(name, "slot", xy, floor, (length, width), angle=angle, **dimensions)


def bore(name, xy, floor, diameter, **dimensions):
    return cut(name, "bore", xy, floor, (diameter,), **dimensions)


def sector(name, x, radius, length, angle, sweep, **dimensions):
    return cut(name, "sector", (x, 0), radius, (length, sweep), angle=angle, **dimensions)


def indexed(name, blank, goal, features, operations, **options):
    return job(name, "indexed", blank, goal, features, operations, **options)


def wrapped(name, blank, goal, features, operations, **options):
    return job(name, "wrapped", blank, goal, features, operations, **options)


PUBLIC = [
    job("junction-plate", "prismatic", (62, 44, 10),
        "Mill an off-centre pocket and separate oblique key slot.",
        [pocket("seat", (20, 15), -3, (23, 17)),
         slot("key", (44, 31), -4, 21, 8, -24)],
        [operation("adaptive", "em4", "seat", leaveWalls=.2, leaveFloors=.15),
         operation("flatFinish", "em4", "seat"),
         operation("slot", "em4", "key")], wcs="G55", origin=(4, 3, 0)),
    job("eccentric-pad", "prismatic", (54, 40, 9),
        "Finish an oval seal seat while preserving a remote blind oil port.",
        [slot("seal", (23, 18), -3.5, 27, 13, 19),
         bore("oil-port", (44, 31), -5, 5)],
        [operation("adaptive", "em4", "seal", leaveWalls=.15, leaveFloors=.15),
         operation("flatFinish", "em4", "seal", stepover=.8)]),
    job("drilled-heel", "prismatic", (58, 39, 8),
        "Mill a shallow relieved heel and drill two off-pattern through bores.",
        [pocket("heel", (16, 14), -2.5, (19, 18), 3),
         bore("left", (33, 25), -8, 5), bore("right", (47, 13), -8, 5)],
        [operation("adaptive", "em4", "heel"),
         operation("drilling", "drill5", "left", "right")]),
    job("staggered-land", "prismatic", (62, 41, 11),
        "Clear two isolated depths in order, leaving the web between them.",
        [pocket("shallow", (18, 24), -2, (23, 19), 3.5),
         pocket("deep", (45, 17), -5, (18, 24), 4.5)],
        [operation("adaptive", "em4", "shallow", stepover=.7),
         operation("adaptive", "em4", "deep", stepdown=1.6)]),
    job("offset-counterseat", "prismatic", (52, 43, 11),
        "Finish the rectangular seat and deeper oblique slot behind its land.",
        [pocket("pad", (15, 15), -3.1, (19, 19), 4),
         slot("feeder", (35, 29), -6, 21, 8, 47)],
        [operation("adaptive", "em4", "pad", leaveWalls=.25, leaveFloors=.2),
         operation("slot", "em3", "feeder", stepdown=1.5),
         operation("flatFinish", "em4", "pad", stepover=.9)]),
    job("island-coupon", "tight", (72, 56, 12),
        "Preserve an eccentric boss while roughing and finishing its floor.",
        [pocket("well", (29, 29), -4, (36, 28), 5, islands=((34, 25, 3.25),))],
        [operation("adaptive", "em4", "well", leaveWalls=.2, leaveFloors=.15),
         operation("flatFinish", "em4", "well")]),
    job("deep-offset-moat", "tight", (52, 45, 19),
        "Clear a deep annular valley around an off-centre island.",
        [pocket("valley", (24, 22), -10, (30, 31), 7, islands=((28, 23, 6.5),))],
        [operation("adaptive", "em4", "valley", stepdown=2, leaveWalls=.2, leaveFloors=.15),
         operation("flatFinish", "em4", "valley", stepover=.6)]),
    job("forked-island", "tight", (53, 43, 12),
        "Reach both sides of a narrow channel between two staggered islands.",
        [pocket("bay", (25, 22), -5.5, (36, 28), 5,
                islands=((19, 23, 4.5), (31, 19, 4.5)))],
        [operation("adaptive", "em4", "bay", leaveWalls=.15, leaveFloors=.1),
         operation("flatFinish", "em4", "bay", stepover=.75)]),
    job("oblique-slot", "tight", (72, 56, 12),
        "Reach both ends of the oblique slot at the specified depth.",
        [slot("key", (29, 29), -5, 32, 11, 25)],
        [operation("slot", "em4", "key")]),
    job("too-wide-for-key", "tight", (48, 34, 10),
        "Reject a 4 mm cutter at a 3.2 mm slot with zero allowance.",
        [slot("key", (21, 18), -4, 25, 3.2, 17)],
        [operation("slot", "em4", "key")],
        refusal={"kind": "slot-fit", "cutter": 4, "width": 3.2}),
    job("lens-dish", "mold", (37, 33, 12),
        "Finish the central area of the offset spherical lens cavity.",
        [cut("lens", "dish", (15, 14), -3, (12,))],
        [operation("parallel", "bm3", "lens", stepover=.55)]),
    job("split-lens", "mold", (51, 35, 13),
        "Finish two spherical concavities of unequal radii, keeping their land.",
        [cut("large", "dish", (14, 15), -3.2, (12,)),
         cut("small", "dish", (36, 21), -2.7, (8,))],
        [operation("parallel", "bm3", "large", "small", stepover=.5)]),
    job("drafted-seat", "mold", (40, 33, 13),
        "Finish an inclined closed floor with a depth gradient along X.",
        [pocket("ramp", (18, 15), -4.5, (22, 17), 4, slope=(.19, 0))],
        [operation("parallel", "bm3", "ramp", stepover=.6)]),
    job("transverse-trough", "mold", (43, 40, 12),
        "Finish a cylindrical trough whose axis is oblique to the raster.",
        [cut("trough", "trough", (20, 20), -3.5, (25, 9), angle=18)],
        [operation("parallel", "bm3", "trough", stepover=.5)]),
    job("terraced-insert", "mold", (56, 41, 12),
        "Oblique inclined pad and a separate curved dish at a different depth.",
        [pocket("ramp", (16, 17), -3.6, (19, 19), 4, slope=(.12, -.10)),
         cut("dish", "dish", (40, 24), -4, (10,))],
        [operation("parallel", "bm3", "ramp", stepover=.6),
         operation("parallel", "bm3", "dish", stepover=.45)]),
    indexed("twin-side-ports", (36, 24, 20),
            "Drill two +Y side holes at A90, leaving a remote front bore intact.",
            [bore("inlet", (9, -4), 7, 5, index=90),
             bore("outlet", (25, 5), 7, 5, index=90),
             bore("other", (18, -1), 6, 6)],
            [operation("drilling", "drill5", "inlet", "outlet", index=90)]),
    indexed("cross-face-key", (39, 26, 24),
            "Machine a closed key seat on +Y and a shallower slot on +Z.",
            [pocket("side", (13, -2), 9.5, (17, 13), 3, index=90),
             slot("top", (29, 2), 9, 13, 7, -12)],
            [operation("adaptive", "em4", "side", index=90),
             operation("slot", "em3", "top", index=0)]),
    indexed("opposed-access", (42, 24, 22),
            "Index to opposite sides and mill both land-separated floors.",
            [pocket("near", (15, 2), 8, (18, 15), 4, index=90),
             pocket("far", (28, -2), 7, (16, 12), 3, index=-90)],
            [operation("adaptive", "em4", "near", index=90),
             operation("adaptive", "em4", "far", index=-90)]),
    indexed("fourth-axis-cap", (51, 25, 21),
            "Access the underside key without opening the deeper side seat.",
            [slot("under", (30, -2), 6.8, 22, 8, 15, index=180),
             pocket("keep", (11, 1), 7, (14, 14), 4, index=90)],
            [operation("slot", "em4", "under", index=180)]),
    indexed("indexed-divider", (47, 24, 24),
            "Clear an indexed island seat then drill the opposite face.",
            [pocket("seat", (21, -1), 8.5, (25, 17), 3.8, index=90,
                    islands=((24, -2, 2.5),)),
             bore("port", (37, 5), 7, 5, index=-90)],
            [operation("adaptive", "em3", "seat", index=90, leaveWalls=.15),
             operation("flatFinish", "em3", "seat", index=90, stepover=.6),
             operation("drilling", "drill5", "port", index=-90)]),
    wrapped("seam-sector", (52, 14), "Cut across the seam near A0 without splitting the floor.",
            [sector("window", 22, 11, 20, 11, 104)],
            [operation("wrapped_pocket", "em4", "window", stepdown=1.5, stepover=.8)]),
    wrapped("split-sectors", (62, 15), "Cut disjoint unequal sectors and preserve their axial web.",
            [sector("left", 16, 12, 15, 42, 105), sector("right", 42, 10.5, 19, 218, 88)],
            [operation("wrapped_pocket", "em4", "left", "right", stepdown=1.7, stepover=.8)]),
    wrapped("back-sector", (48, 13), "Reach the back sector but leave the similar forward recess untouched.",
            [sector("back", 23, 10, 22, 178, 116), sector("keep", 22, 11, 16, 0, 83)],
            [operation("wrapped_pocket", "em4", "back", stepdown=1.4, stepover=.8)]),
    wrapped("interrupted-shoulder", (59, 17),
            "Machine both axial shoulders at different radii and clocking without touching the tab between.",
            [sector("front", 19, 13.5, 26, -69, 121), sector("side", 43, 14.5, 14, 56, 77)],
            [operation("wrapped_pocket", "em4", "front", stepdown=2, stepover=.9),
             operation("wrapped_pocket", "em4", "side", stepdown=1.5, stepover=.8)]),
    wrapped("rotary-isthmus", (57, 15),
            "Clear two adjacent angular windows at the same station and preserve the narrow radial land.",
            [sector("lower", 31, 11, 25, -50, 74), sector("upper", 29, 12, 20, 46, 78)],
            [operation("wrapped_pocket", "em4", "lower", stepdown=2, stepover=.8),
             operation("wrapped_pocket", "em4", "upper", stepdown=1.5, stepover=.8)]),
]
