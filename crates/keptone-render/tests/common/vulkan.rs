// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Vulkan, by the names that the tests of every system's graphics processors have for it.

pub use keptone_render::vulkan::{Device, Vulkan as System};

/// How far a graphics processor's codes may lie from their light, of a code: the
/// half of the nearest, and a tenth for how its hardware codes \[D3D-CODES\].
pub const CODED: f64 = 0.6;

/// Says that there is none to test, which fails where the run is to have one
/// (ci/display.sh).
pub fn missing(why: &str) {
    assert!(std::env::var_os("KEPTONE_VULKAN").is_none(), "no Vulkan to test: {why}");
    eprintln!("no Vulkan to test: {why}");
}

/// Khronos' validation layer, which the CI has (ci/display.sh), has to have nothing to
/// say.
pub fn assert_valid() {
    if let Some(file) = std::env::var_os("VK_LAYER_LOG_FILENAME") {
        let said = std::fs::read_to_string(file).unwrap_or_default();
        assert!(!said.contains("Validation Error"), "{said}");
    }
}
