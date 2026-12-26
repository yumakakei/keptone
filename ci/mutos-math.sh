#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/mutos-math.sh [<a repository of MUTOS>]
#
# Asks whether crates/mutos-math is MUTOS's crate of that name at the commit pinned
# below, file by file (docs/DEPENDENCIES.md): from the repository that the crate's
# manifest names, in a fetch that is shallow, partial and sparse, or from one of the
# machine's own. A change to the crate is made there, and comes here with the commit
# that has it. Its clippy.toml alone is Keptone's. Run it from the top of the
# repository.
set -euo pipefail

commit=df7b9b69f6e8c72e2d0817c014724c4768192915273d34aa09ac08e1222f487c
crate=crates/mutos-math

there=$(mktemp -d)
trap 'rm -rf "$there"' EXIT
from=${1:-$(sed -n 's/^repository = "\(.*\)"$/\1/p' "$crate/Cargo.toml")}
# MUTOS's repository names its objects by SHA-256, and one in SHA-1 cannot fetch from it.
git -C "$there" -c init.defaultBranch=main init --quiet --object-format=sha256 --ref-format=reftable
git -C "$there" remote add origin "$from"
git -C "$there" sparse-checkout set --no-cone "/$crate/"
git -C "$there" fetch --no-tags --quiet --depth 1 --filter=blob:none origin "$commit"
git -C "$there" checkout --quiet --detach "$commit"
git -C "$there" log -1 --format='%H %cs'
if diff --recursive --exclude=clippy.toml "$there/$crate" "$crate"; then
    echo "$crate is MUTOS's at that commit"
else
    echo "error: $crate is not MUTOS's at that commit" >&2
    exit 1
fi
