#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/conformance.sh
#
# Measures the alias metric of each conformance patch that bench/baselines.toml
# measures, at each of its rates, against its baseline there (docs/MATH.md §16),
# and compares the patch's spectra across those rates (§16.2), with the latest
# stable toolchain, which rust-toolchain.toml names: the test of keptone-tools
# that every other run of the tests leaves out for its minutes
# (tests/conformance.rs), in the release profile. It fails where a metric lies
# more than its tolerance above its baseline or a patch's spectra beyond their
# bounds, and prints the metrics that lie as far below theirs, to which the
# baselines may be lowered. Nothing
# is fetched from crates.io (--locked keeps it that way).
set -euo pipefail

rustc --version
cargo --version
cargo test --release --locked -p keptone-tools --test conformance -- --ignored --show-output
