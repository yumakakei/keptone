#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/targets.sh [test | bench [<argument of keptone-tools bench>...]]
#
# Builds the workspace for the levels of x86-64 offered beside the default one.
# The default build is for x86-64-v3 (.cargo/config.toml), which ci/rust.sh
# builds and tests; beside it there is a build for x86-64-v4 (docs/DESIGN.md
# §10.1), with vectors of 512 bits. LLVM keeps to 256 bits for x86-64-v4 unless
# told otherwise, which -prefer-256-bit turned off does: .cargo/config.toml turns
# it off for every build for x86-64, and this build adds only the target CPU to
# the flags there. rustc passes the feature to LLVM, and warns that it does not
# know it: such features are to become an error once their replacement,
# -Zllvm-target-feature, is stable with -Zbuild-std (rust-lang/rust#162235), and
# the builds will then take the replacement. The target is named, so that build
# scripts, which run here, are built for this processor; the builds go to
# target/targets/.
#
# With `test`, each build's tests run too, and with `bench` keptone-tools prints
# what voices cost by it as the plugins are built (docs/LOAD.md), and nothing
# else is built, where the processor has what the build needs: AVX-512 F, BW,
# CD, DQ and VL besides x86-64-v3's AVX2, FMA, BMI1, BMI2, F16C, LZCNT and
# MOVBE. Which of them it has, LLVM finds, as it finds them for -C
# target-cpu=native: from CPUID, and from XGETBV, which says whether the
# operating system keeps the registers that a feature needs. /proc/cpuinfo would
# not do: MSYS2's, on Windows, lists no LZCNT for an Intel processor, which has
# it (an Intel Xeon Platinum 8573C's, among them). Where the processor lacks one
# of them, nothing of the build runs, and the features that it lacks and the
# processor that LLVM names are printed.
set -euo pipefail

case "$(uname -s)" in
MINGW* | MSYS* | CYGWIN*) triple=x86_64-pc-windows-msvc ;;
Linux) triple=x86_64-unknown-linux-gnu ;;
*)
    echo "error: the builds for the levels of x86-64 are for x86-64 Windows and Linux" >&2
    exit 1
    ;;
esac

# The features of a list, by rustc's names, that the processor lacks, on one
# line: nothing where it has them all.
missing() {
    local features feature
    local absent=()
    features=$(rustc --print cfg -C target-cpu=native) || return
    for feature in "$@"; do
        grep -qxF -- "target_feature=\"$feature\"" <<<"$features" || absent+=("$feature")
    done
    echo "${absent[*]}"
}

builds=(
    'v4 ["-C", "target-cpu=x86-64-v4"] avx2 fma bmi1 bmi2 f16c lzcnt movbe avx512f avx512bw avx512cd avx512dq avx512vl'
)
for build in "${builds[@]}"; do
    name=${build%% *}
    rest=${build#* }
    flags=${rest%]*}]
    read -r -a needs <<<"${rest##*] }"
    arguments=(--locked --target "$triple" --target-dir target/targets
        --config "target.$triple.rustflags=$flags")
    echo "== x86-64-$name: $flags"
    if [[ "${1:-}" != bench ]]; then
        cargo build --release "${arguments[@]}" --workspace --all-targets
    fi
    if [[ -n "${1:-}" ]]; then
        lacking=$(missing "${needs[@]}")
        if [[ -n $lacking ]]; then
            echo "note: the processor lacks $lacking, of ${needs[*]}; nothing of the build runs"
            cpus=$(rustc --print target-cpus)
            grep -m 1 -w native <<<"$cpus" || echo "note: rustc names no host processor"
        elif [[ $1 == bench ]]; then
            cargo run --profile dist "${arguments[@]}" -p keptone-tools -- bench --table "${@:2}"
        else
            cargo test --release "${arguments[@]}" --workspace --no-fail-fast
        fi
    fi
done
