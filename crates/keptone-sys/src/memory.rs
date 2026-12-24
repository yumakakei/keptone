// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The memory that is there to be taken (docs/DESIGN.md §5).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod other;
#[cfg(windows)]
mod win32;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use other as system;
#[cfg(windows)]
use win32 as system;

/// The bytes of memory that programs can still take without the system having to take them from
/// others, as it says at the moment; none where it does not say. It may read a file, and is not
/// for the audio thread.
#[must_use]
pub fn available() -> Option<u64> {
    system::available()
}

#[cfg(test)]
mod tests {
    use super::available;

    #[test]
    fn a_machine_that_runs_the_tests_has_memory_left() {
        let bytes = available().expect("the system says");
        // From some megabytes to a petabyte.
        assert!((1 << 22..1 << 50).contains(&bytes), "{bytes}");
    }
}
