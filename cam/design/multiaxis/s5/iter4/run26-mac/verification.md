Fresh runs from `0cb1307c` reproduced all six sets of measurements in `closed.md`. **Manifold failed the overall production camcheck on posted non-cutting time**, as the report records. It reproduced all six zero safety and coverage measurements. The source worktree remained clean.

I regenerated the sample inputs with the verified cached production executable and built S5 and the coupon kernel replay from this checkout. The run 25 Bracket arrays served as the byte-comparison reference.

## 1. Production camcheck

The six measurements are fed-link stock contact in mm, wrong-direction cutting in mm, rapid collisions, entry violations, omitted cut chords, and omitted entry chords, in that order.

| Check | Claimed | Reproduced | Result |
|---|---|---|---|
| Production sources and run 15d models | Match `4605c8c2` | No diff | MATCH |
| Cached executable SHA-256 | `c99bad6e…6acc3` | Full digest matched | MATCH |
| Mold, 18 levels | `0 / 0 / 0 / 0 / 0 / 0`, pass | `0 / 0 / 0 / 0 / 0 / 0`, exit 0 | MATCH |
| Manifold, 12 levels | `0 / 0 / 0 / 0 / 0 / 0` | `0 / 0 / 0 / 0 / 0 / 0` | MATCH |
| Manifold overall, per `closed.md` | Fail on non-cutting time | Exit 101 on non-cutting time | MATCH |
| Manifold overall, per request wording | Pass | Exit 101 on non-cutting time | MISMATCH |
| Bracket, 7 levels | `0 / 0 / 0 / 0 / 0 / 0`, pass | `0 / 0 / 0 / 0 / 0 / 0`, exit 0 | MATCH |

[Executable hash and source diff](/private/tmp/s5-verify26-out/provenance.log) · [Manifold camcheck log](/private/tmp/s5-verify26-out/manifold/camcheck.log)

## 2. Mold omissions and posted floor cutting

| Check | Claimed | Reproduced | Result |
|---|---:|---:|---|
| L11 omitted cut chords | 0 | 0 | MATCH |
| L12 omitted cut chords | 0 | 0 | MATCH |
| L7 horizontal floor cut, mm | 19.755 | 19.755 | MATCH |
| L10 horizontal floor cut, mm | 6.699 | 6.699 | MATCH |
| L14 horizontal floor cut, mm | 19.382 | 19.382 | MATCH |

## 3. Manifold whole schedule

| Check | Claimed wavefront / kernel | Reproduced wavefront / kernel | Result |
|---|---:|---:|---|
| L0 residue, mm² | 56.646 / 40.289 | 56.646 / 40.289 | MATCH |
| L1 residue, mm² | 0.000 / 2.549 | 0.000 / 2.549 | MATCH |
| L2 residue, mm² | 238.447 / 184.535 | 238.447 / 184.535 | MATCH |
| L3 residue, mm² | 255.401 / 190.696 | 255.401 / 190.696 | MATCH |
| L4 residue, mm² | 27.079 / 22.931 | 27.079 / 22.931 | MATCH |
| L5 residue, mm² | 193.377 / 154.793 | 193.377 / 154.793 | MATCH |
| L6 residue, mm² | 189.844 / 188.288 | 189.844 / 188.288 | MATCH |
| L7 residue, mm² | 184.737 / 170.367 | 184.737 / 170.367 | MATCH |
| L8 residue, mm² | 0.044 / 0.000 | 0.044 / 0.000 | MATCH |
| L9 residue, mm² | 0.044 / 0.000 | 0.044 / 0.000 | MATCH |
| L10 residue, mm² | 0.044 / 0.000 | 0.044 / 0.000 | MATCH |
| L11 residue, mm² | 0.044 / 0.000 | 0.044 / 0.000 | MATCH |
| **Total residue, mm²** | **1,145.707 / 954.448** | **1,145.707 / 954.448** | MATCH |
| Independent planar floor-link contacts | 0 | 0 | MATCH |
| Posted non-cutting time, s | 903.617 / 844.841 | 903.617 / 844.841 | MATCH |

## 4. Bracket after-paths against run 25

| Check | Claimed | Reproduced | Result |
|---|---|---|---|
| L0–L6 serialized `after_path` arrays | All byte-identical | 7/7 byte-identical against `/private/tmp/s5-run25/frozen-bracket` | MATCH |

## 5. Coupon twins and spot checks

All 24 r, d, and f variants passed the geometry and replay gates. Each had zero planar contacts, zero wrong-direction mm, zero failed rapid chords, and `X = 0`. I regenerated the kernel limits for r and f and checked d against its ideal-reach limit and normalized twin spread.

| Coupon | Claimed residue / limit, mm² | Reproduced residue / limit, mm² | Result |
|---|---:|---:|---|
| r base | 53.991 / 54.870 | 53.991 / 54.870 | MATCH |
| r rotate | 53.991 / 62.587 | 53.991 / 62.587 | MATCH |
| r shift | 53.991 / 71.191 | 53.991 / 71.191 | MATCH |
| r mirror | 57.621 / 87.003 | 57.621 / 87.003 | MATCH |
| r double | 215.965 / 220.148 | 215.965 / 220.148 | MATCH |
| r wall-plus | 47.065 / 75.568 | 47.065 / 75.568 | MATCH |
| r wall-minus | 48.059 / 48.401 | 48.059 / 48.401 | MATCH |
| r dump | 48.709 / 51.812 | 48.709 / 51.812 | MATCH |
| d base | 1.230 / 6.553 | 1.230 / 6.553 | MATCH |
| d rotate | 1.230 / 6.553 | 1.230 / 6.553 | MATCH |
| d shift | 1.230 / 6.553 | 1.230 / 6.553 | MATCH |
| d mirror | 1.230 / 6.553 | 1.230 / 6.553 | MATCH |
| d double | 4.922 / 26.214 | 4.922 / 26.214 | MATCH |
| d wall-plus | 1.266 / 6.553 | 1.266 / 6.553 | MATCH |
| d wall-minus | 1.863 / 6.553 | 1.863 / 6.553 | MATCH |
| d dump | 1.556 / 6.553 | 1.556 / 6.553 | MATCH |
| f base | 25.866 / 43.945 | 25.866 / 43.945 | MATCH |
| f rotate | 25.866 / 46.397 | 25.866 / 46.397 | MATCH |
| f shift | 25.866 / 46.301 | 25.866 / 46.301 | MATCH |
| f mirror | 27.396 / 52.330 | 27.396 / 52.330 | MATCH |
| f double | 103.465 / 215.262 | 103.465 / 215.262 | MATCH |
| f wall-plus | 26.596 / 43.444 | 26.596 / 43.444 | MATCH |
| f wall-minus | 33.170 / 42.891 | 33.170 / 42.891 | MATCH |
| f dump | 29.461 / 39.243 | 29.461 / 39.243 | MATCH |
| e base, residue only | 93.568 | 93.568 | MATCH |
| o base, residue only | 154.644 | 154.644 | MATCH |

## 6. Mold determinism

| Check | Claimed | Reproduced | Result |
|---|---|---|---|
| Serialized `after_path` arrays across two fresh plans | All byte-identical | 18/18 byte-identical | MATCH |

## Commands used

```sh
cd /private/tmp/s5-verify26
out=/private/tmp/s5-verify26-out

XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache RAYON_NUM_THREADS=1 \
  CARGO_TARGET_DIR="$out/target" nix develop --offline -c \
  cargo build --release --offline -j 6 --manifest-path cam/spikes/s5-front/Cargo.toml

bash "$out/samples.sh" dump
bash "$out/samples.sh" replay mold mold
bash "$out/samples.sh" replay mold mold-repeat
bash "$out/samples.sh" replay manifold manifold
bash "$out/samples.sh" replay bracket bracket

RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1 PYTHONDONTWRITEBYTECODE=1 \
  python3 cam/spikes/s5-front/run16.py coupon-twins --fronts wavefront \
  --bin "$out/target/release/s5" --out "$out/coupons" \
  --coupon r-boss-wall-corner --coupon d-off-centre-rectangle --coupon f-two-bosses

XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache RAYON_NUM_THREADS=1 \
  CARGO_TARGET_DIR="$out/kernel-replay/target" nix develop --offline -c \
  cargo build --release --offline -j 6 --manifest-path "$out/kernel-replay/Cargo.toml"
bash "$out/kernel-coupons.sh"

python3 "$out/summarize.py" > "$out/verification.md"
git status --porcelain=v1
```

The command record includes the e/o spot checks and the expanded planner, camcheck, and comparison commands. [Exact command record](/private/tmp/s5-verify26-out/commands.md) · [Verification tables](/private/tmp/s5-verify26-out/verification.md) · [After-path SHA-256 hashes](/private/tmp/s5-verify26-out/after-path-sha256.txt)