#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/core-math.sh
#
# Fetches what the tests of keptone-math take of CORE-MATH (MIT): the files of
# the six correctly rounded functions that crates/keptone-math/tests/oracle.rs
# compiles and compares with, a header that one of them includes, and the
# license, at the commit that the submodule thirdparty/core-math records
# (ci/submodule.sh, docs/DEPENDENCIES.md): some hundreds of kilobytes where the
# whole checkout takes more than 500 MB.
set -euo pipefail

bash ci/submodule.sh thirdparty/core-math LICENSE src/binary64/sinpi/sinpi.c src/binary64/cospi/cospi.c \
    src/binary64/exp2/exp2.c src/binary64/exp2m1/exp2m1.c src/binary64/log2/log2.c src/binary64/log2p1/log2p1.c \
    src/binary64/log2p1/dint_log2p1.h
