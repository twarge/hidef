#!/bin/sh
# SPDX-FileCopyrightText: 2026 Twarge LLC
# SPDX-License-Identifier: Apache-2.0
#
# Reproduces the hdf5-pure spike: builds the Rust shim (Sources/HDF5Rust),
# writes the differential corpus with libhdf5, dumps every file through the C
# shim and through the Rust shim, diffs the two, and runs the smoke test
# against both. With --fuzz it runs damaged copies of the corpus through both
# shims and reports crashes and hangs. With --bench it also writes the ~2 GiB
# benchmark file and times both shims on it. See docs/hdf5-pure-spike.md.
#
# Environment:
#   HDF5_SLICE  macOS slice of the HDF5 XCFramework (libhdf5.a + Headers).
#               Default: Vendor/Build/HDF5.xcframework/macos-arm64_x86_64.
#   SPIKE_OUT   Directory for builds, the corpus and outputs (large with --bench).
#               Default: ${TMPDIR:-/tmp}/hidef-hdf5-spike.
#
# Nothing is downloaded; cargo runs with --offline.

set -eu

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
HDF5_SLICE=${HDF5_SLICE:-$ROOT/Vendor/Build/HDF5.xcframework/macos-arm64_x86_64}
OUT=${SPIKE_OUT:-${TMPDIR:-/tmp}/hidef-hdf5-spike}
OUT=${OUT%/}
BENCH=0
FUZZ=0
for argument in "$@"; do
    case "$argument" in
        --bench) BENCH=1 ;;
        --fuzz) FUZZ=1 ;;
        *) echo "usage: $0 [--fuzz] [--bench]" >&2; exit 2 ;;
    esac
done

if [ ! -f "$HDF5_SLICE/libhdf5.a" ] || [ ! -d "$HDF5_SLICE/Headers" ]; then
    echo "error: no libhdf5.a and Headers under $HDF5_SLICE; set HDF5_SLICE" >&2
    exit 1
fi

mkdir -p "$OUT/bin" "$OUT/corpus" "$OUT/out"
CC="xcrun clang"
CFLAGS="-std=c11 -O2 -Wall -Wextra"
SHIM_INCLUDE="$ROOT/Sources/HDF5Shim/include"
RUST_LIB="$OUT/target/release/libhidef_hdf5.a"

echo "== building the Rust shim (release, host target)"
(cd "$ROOT/Sources/HDF5Rust" && CARGO_TARGET_DIR="$OUT/target" cargo build --offline --release)

echo "== building the C tools"
$CC $CFLAGS -Wno-unused-parameter -I"$HDF5_SLICE/Headers" \
    "$ROOT/Tools/HDF5Spike/make-corpus.c" "$HDF5_SLICE/libhdf5.a" -lz -o "$OUT/bin/make-corpus"
$CC $CFLAGS -I"$SHIM_INCLUDE" -I"$HDF5_SLICE/Headers" \
    "$ROOT/Sources/HDF5Shim/HiDeFHDF5.c" "$ROOT/Tools/HDF5Spike/dump.c" \
    "$HDF5_SLICE/libhdf5.a" -lz -o "$OUT/bin/dump-c"
$CC $CFLAGS -I"$SHIM_INCLUDE" \
    "$ROOT/Tools/HDF5Spike/dump.c" "$RUST_LIB" -o "$OUT/bin/dump-rust"
# The smoke test writes its fixture with libhdf5, so both builds link it.
$CC $CFLAGS -I"$SHIM_INCLUDE" -I"$HDF5_SLICE/Headers" \
    "$ROOT/Sources/HDF5Shim/HiDeFHDF5.c" "$ROOT/Tests/Smoke/SmokeTest.c" \
    "$HDF5_SLICE/libhdf5.a" -lz -o "$OUT/bin/smoke-c"
$CC $CFLAGS -I"$SHIM_INCLUDE" -I"$HDF5_SLICE/Headers" \
    "$ROOT/Tests/Smoke/SmokeTest.c" "$RUST_LIB" "$HDF5_SLICE/libhdf5.a" -lz -o "$OUT/bin/smoke-rust"

echo "== writing the corpus"
rm -f "$OUT"/corpus/*.h5 "$OUT"/corpus/*.raw
"$OUT/bin/make-corpus" "$OUT/corpus"
cp "$ROOT/Resources/Demo/demo.h5" "$OUT/corpus/demo.h5"

echo "== dumping and diffing"
status=0
# libhdf5 looks for external raw storage (storage.raw) relative to the working
# directory, so dump from inside the corpus directory.
cd "$OUT/corpus"
for file in "$OUT"/corpus/*.h5; do
    name=$(basename "$file" .h5)
    # Link paths, probed directly as well as through the group listing.
    extra=""
    case "$name" in
        links) extra="/soft_absolute /data/soft_relative /soft_dangling /soft_to_group
                      /external_dataset /external_missing /ud_group/user_defined /ud_group/plain" ;;
        dense) extra="/dense_group/zz_soft" ;;
    esac
    # shellcheck disable=SC2086 # extra is a list of paths without spaces
    "$OUT/bin/dump-c" "$file" $extra >"$OUT/out/$name.c.txt" 2>"$OUT/out/$name.c.err" || true
    # shellcheck disable=SC2086
    "$OUT/bin/dump-rust" "$file" $extra >"$OUT/out/$name.rust.txt" 2>"$OUT/out/$name.rust.err" || true
    if diff -u "$OUT/out/$name.c.txt" "$OUT/out/$name.rust.txt" >"$OUT/out/$name.diff"; then
        printf '  %-10s identical (%s lines)\n' "$name" "$(wc -l <"$OUT/out/$name.c.txt" | tr -d ' ')"
        rm -f "$OUT/out/$name.diff"
    else
        changed=$(grep -c '^[-+][^-+]' "$OUT/out/$name.diff" || true)
        printf '  %-10s DIFFERS: %s changed lines, see %s\n' "$name" "$changed" "$OUT/out/$name.diff"
        status=1
    fi
done

echo "== smoke test, C shim"
"$OUT/bin/smoke-c" || status=1
echo "== smoke test, Rust shim"
"$OUT/bin/smoke-rust" || status=1
# The Rust shim has no dimension-scale x axis (docs/hdf5-pure-spike.md), so the
# smoke test stops at that check. Run a copy without those three checks to see
# whether everything after it passes.
sed -e 's/if (strcmp(scaled.xAxis[A-Za-z]*, "[^"]*") != 0)/if (0)/' \
    "$ROOT/Tests/Smoke/SmokeTest.c" >"$OUT/SmokeTestNoScale.c"
$CC $CFLAGS -Wno-unused-value -I"$SHIM_INCLUDE" -I"$HDF5_SLICE/Headers" \
    "$OUT/SmokeTestNoScale.c" "$RUST_LIB" "$HDF5_SLICE/libhdf5.a" -lz -o "$OUT/bin/smoke-rust-noscale"
echo "== smoke test without the dimension-scale checks, Rust shim"
"$OUT/bin/smoke-rust-noscale" || status=1

if [ "$FUZZ" = 1 ]; then
    echo "== damaged files (150 per corpus file; odd seeds flip bytes, even seeds truncate)"
    $CC $CFLAGS "$ROOT/Tools/HDF5Spike/mutate.c" -o "$OUT/bin/mutate"
    mkdir -p "$OUT/fuzz"
    : >"$OUT/out/fuzz.tsv"
    for name in demo layouts types dense links images; do
        seed=1
        while [ "$seed" -le 150 ]; do
            damaged="$OUT/fuzz/$name-$seed.h5"
            "$OUT/bin/mutate" "$OUT/corpus/$name.h5" "$damaged" "$seed"
            # A 20 s alarm turns a hang into exit status 142.
            c=0; r=0
            perl -e 'alarm 20; exec @ARGV' "$OUT/bin/dump-c" "$damaged" >/dev/null 2>&1 || c=$?
            perl -e 'alarm 20; exec @ARGV' "$OUT/bin/dump-rust" "$damaged" \
                >"$OUT/fuzz/$name-$seed.rust.txt" 2>&1 || r=$?
            printf '%s\t%s\t%s\t%s\n' "$name" "$seed" "$c" "$r" >>"$OUT/out/fuzz.tsv"
            seed=$((seed + 1))
        done
    done
    awk -F'\t' '{ total++; if ($3 != 0) c++; if ($4 != 0) r++ }
        END { printf "  %d files: C shim abnormal exits %d, Rust shim abnormal exits %d\n", total, c, r }' \
        "$OUT/out/fuzz.tsv"
    opened=$(grep -l '^open: ok' "$OUT"/fuzz/*.rust.txt | wc -l | tr -d ' ')
    panics=$(grep -l 'Internal error in the HDF5 reader' "$OUT"/fuzz/*.rust.txt | wc -l | tr -d ' ')
    echo "  Rust shim opened $opened of them; caught panics in $panics"
fi

if [ "$BENCH" = 1 ]; then
    echo "== benchmark"
    $CC $CFLAGS -I"$HDF5_SLICE/Headers" \
        "$ROOT/Tools/HDF5Spike/make-bench.c" "$HDF5_SLICE/libhdf5.a" -lz -o "$OUT/bin/make-bench"
    $CC $CFLAGS -I"$SHIM_INCLUDE" -I"$HDF5_SLICE/Headers" \
        "$ROOT/Sources/HDF5Shim/HiDeFHDF5.c" "$ROOT/Tools/HDF5Spike/bench.c" \
        "$HDF5_SLICE/libhdf5.a" -lz -o "$OUT/bin/bench-c"
    $CC $CFLAGS -I"$SHIM_INCLUDE" \
        "$ROOT/Tools/HDF5Spike/bench.c" "$RUST_LIB" -o "$OUT/bin/bench-rust"
    if [ ! -f "$OUT/bench.h5" ]; then
        "$OUT/bin/make-bench" "$OUT/bench.h5"
    fi
    ls -l "$OUT/bench.h5"
    for mode in plot plot1024 window children; do
        for impl in c rust; do
            # One warm-up run, then three timed runs with the file in the page cache.
            "$OUT/bin/bench-$impl" "$OUT/bench.h5" "$mode" >/dev/null 2>&1
            for run in 1 2 3; do
                /usr/bin/time -l "$OUT/bin/bench-$impl" "$OUT/bench.h5" "$mode" \
                    >"$OUT/out/bench-$mode-$impl.out" 2>"$OUT/out/bench-$mode-$impl.time"
                printf '  %-8s %-5s run %s ' "$mode" "$impl" "$run"
                awk '/^operation:/ {op = $2} /real/ {wall = $1} /maximum resident set size/ {rss = $1}
                    END {printf "%s s in process, %s s wall, %.1f MiB peak RSS", op, wall, rss / 1048576}' \
                    "$OUT/out/bench-$mode-$impl.time"
                echo
            done
        done
        if cmp -s "$OUT/out/bench-$mode-c.out" "$OUT/out/bench-$mode-rust.out"; then
            echo "  $mode: both shims returned the same result"
        else
            echo "  $mode: RESULTS DIFFER, see $OUT/out/bench-$mode-*.out"
            status=1
        fi
    done
fi

exit "$status"
