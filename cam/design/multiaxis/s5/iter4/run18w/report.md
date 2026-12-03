# S5 run 18w stopped at b-convex-band

The clarified start rule lets the planner cut a full first lap on the symmetric coupon. The second lap continues through a certified tangential blend. The planner clears all independently measured reachable stock. After the contours open against the keep offset, the terminal moves cross earlier passes. Coupon b fails X, T and the visual gate. Coupon a passes its regression replay. [Coupon results](coupons.md)

![Coupon b wavefront machining view showing the two outside laps, crossing open fronts around the keep, and the final wall offset in yellow.](b-convex-band-wavefront.png)

## Where the replay fails

The first same-family intersection is at (9.009, 45.151) mm. Chord 1034, the first cutting chord of pass 7, crosses chord 947 inside pass 5. Both passes are open wavefronts. The new cut leaves a swept-clear rapid at (8.650, 45.217) and continues to (9.388, 45.082). The full replay reports 43 same-family crossings and 20 unexcepted tiny runs. For example, chords 1034–1057 form a 17.836 mm fed stretch, below the 36 mm tiny-run threshold. [Harmonic comparison](b-convex-band-harmonic.png)

The first two laps use the cleared collar and then the swept material of the preceding lap. The open traces approach the keep offset and their ends turn toward the wall. Trimming and rolling off those ends can produce legal climb chords that begin cutting while they cross a previously swept track. The engagement certificate permits that transition because the load stays within limit. The independent verifier measured a 50.0° maximum, zero wrong-direction length, zero protected overlap and zero uncleared travel chords.

The continuation used the existing chord certificate and stock stamp. Closed seams are ranked by distance from the live incoming pose when present. Without a pose, the seam comes from the section's principal frame, with signs resolved by sorted geometric signatures of the section boundaries. The lap is rebuilt from that seam, including its closing chord. The wall lap retains the vector wall vertices. The historical symmetry picture shows the first lap that previously went uncut. [Previous stop figure](b-convex-band-closed-start.svg)

Smoothing the sampled traces and correcting the level against the measured maximum reduced the number of short, lightly loaded passes. A shallower roll-off reduced crossings and still produced the witness above. The tests used the Neumann field and selected ends by current stock and chord certification. A geometry-only ending rule that passes b remains unresolved.

The conjugate-gradient solve averaged 0.090–0.092 ms over 39 solves. The complete plan took 3.610–3.839 s. The primary replay spent 2.466 s in engagement checks, including rejected trials. The comparison used the current harmonic planner on the same frozen input. Five focused spike tests passed. The proof stopped at b before enclosed-entry integration, channel validation, later coupons, twins or real levels.

## Reproduce

Run from the worktree root. The `compare` command writes the machinist picture and replay metrics. The plan JSON holds the solve timer and pass tags.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
unset S5_POST_MODEL
nix develop ~/src/github.com/gardnervickers/chipwise -c bash -eu -c '
  spike=cam/spikes/s5-front
  cargo build -j 8 --offline --release --manifest-path "$spike/Cargo.toml"
  s5="$spike/target/release/s5"
  out=$(mktemp -d /tmp/s5-run18w.XXXXXX)
  for coupon in b-convex-band a-straight-band; do
    input="$spike/coupons/run16/$coupon"
    for mode in wavefront harmonic-trial; do
      dir="$out/$coupon/$mode"
      "$s5" plan "$input" "$dir" --fronts "$mode"
      "$s5" compare "$input" "$dir" --levels 0
      "$s5" coupons reach "$input" "$dir"
    done
  done
  printf "%s\n" "$out"
'
```
