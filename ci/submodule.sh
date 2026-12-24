#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/submodule.sh <path> <pattern>...
#
# Fetches what Keptone's tests take of a submodule: the files that the patterns
# name, those of a sparse checkout anchored at its top, from the repository that
# .gitmodules names and at the commit that the index records
# (docs/DEPENDENCIES.md), in a fetch that is shallow, partial and sparse: that
# commit alone, and the contents of these files alone. Run it from the top of
# the repository. A checkout already there, such as
# `git submodule update --init` leaves, is kept if it is at the recorded commit.
#
# The repository it makes names its two formats, whose defaults Git 3.0 is to
# change (Git's Documentation/BreakingChanges.adoc), as the checkouts of CI do
# (.github/workflows/ci.yml). Its objects are in the format of Keptone's
# repository, in which the index names the commit as the submodule's repository
# does, SHA-1: a repository in SHA-256, Git 3.0's default, cannot fetch from
# one in SHA-1. Its refs are in the reftable format, Git 3.0's default as well.
set -euo pipefail

path=$1
shift
commit=$(git ls-files --stage -- "$path" | awk '$1 == "160000" { print $2 }')
if [[ -z $commit ]]; then
    echo "error: the index records no commit for $path" >&2
    exit 1
fi
url=$(git config --file .gitmodules "submodule.$path.url")

if [[ -e $path/.git ]]; then
    have=$(git -C "$path" rev-parse HEAD)
    if [[ $have != "$commit" ]]; then
        echo "error: $path is at $have, not at the recorded $commit" >&2
        exit 1
    fi
    echo "$path is already at $commit"
    exit 0
fi

mkdir -p "$path"
format=$(git rev-parse --show-object-format)
git -C "$path" -c init.defaultBranch=main init --quiet --object-format="$format" --ref-format=reftable
git -C "$path" remote add origin "$url"
# The patterns go to git on its standard input: on Windows, MSYS2's bash would
# rewrite an argument that begins with / into a path of its own, so that a
# caller gives them without it.
printf '/%s\n' "$@" | git -C "$path" sparse-checkout set --no-cone --stdin
git -C "$path" fetch --no-tags --quiet --depth 1 --filter=blob:none origin "$commit"
git -C "$path" checkout --quiet --detach "$commit"
git -C "$path" log -1 --format='%H %cs %s'
for file in "$@"; do
    [[ -e $path/$file ]] || {
        echo "error: $path/$file is missing" >&2
        exit 1
    }
done
