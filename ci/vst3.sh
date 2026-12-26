#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/vst3.sh
#
# Fetches what the tests of keptone-vst3 take of Steinberg's C API of VST 3 (BSD
# 3-clause): its header, against which crates/keptone-vst3/tests/layout.rs holds
# the declarations written by hand, and its license, at the commit that the
# submodule thirdparty/vst3_c_api records (ci/submodule.sh, docs/DEPENDENCIES.md).
set -euo pipefail

bash ci/submodule.sh thirdparty/vst3_c_api LICENSE.txt vst3_c_api.h
