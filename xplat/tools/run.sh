#!/usr/bin/env bash
# usage: run.sh <binary> <outdir> <repo>
set -u
BIN=$1; OUT=$2; R=$3; G=$(dirname "$0")
mkdir -p "$OUT"
for s in bracket manifold mold; do
  for v in default all; do
    job=(); [ $v = all ] && job=(--job "$G/jobs/$s-all.json")
    "$BIN" plan "$R/cam/samples/$s.step" "${job[@]}" --out "$OUT/$s-$v-plan.json" 2> "$OUT/$s-$v-plan.err"; echo "$s $v plan rc=$?"
    mkdir -p "$OUT/$s-$v-post"
    "$BIN" post "$R/cam/samples/$s.step" "${job[@]}" --out "$OUT/$s-$v-post" 2> "$OUT/$s-$v-post.err"; echo "$s $v post rc=$?"
    python3 "$G/spans.py" "$OUT/$s-$v-plan.json" > "$OUT/$s-$v-spans.json"
  done
done
