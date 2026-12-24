#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/clap.sh
#
# Fetches what the tests of keptone-clap take of CLAP (MIT): its headers, against
# which crates/keptone-clap/tests/layout.rs holds the declarations written by
# hand, and its license, at the commit that the submodule thirdparty/clap records
# (ci/submodule.sh, docs/DEPENDENCIES.md).
set -euo pipefail

bash ci/submodule.sh thirdparty/clap LICENSE include
