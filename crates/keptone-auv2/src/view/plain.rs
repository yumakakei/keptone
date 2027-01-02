// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What stands in the place of the editor where there is none, as there is no host for it.

use crate::abi::AudioUnitCocoaViewInfo;

/// Whether there is an editor.
pub(crate) const IS_THERE: bool = false;

/// What a host is told of it.
pub(crate) const fn info() -> Option<AudioUnitCocoaViewInfo> {
    None
}
