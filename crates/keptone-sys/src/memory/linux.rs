// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Linux, which says it in a file of the kernel's: `MemAvailable`, its own estimate of what a
//! new program can take without swapping.

/// What /proc/meminfo says.
pub(super) fn available() -> Option<u64> {
    read(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// The line `MemAvailable:` of the file, whose number counts 1024 bytes.
fn read(file: &str) -> Option<u64> {
    let line = file.lines().find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let count: u64 = line.trim().strip_suffix("kB")?.trim_end().parse().ok()?;
    count.checked_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::read;

    #[test]
    fn the_line_of_the_memory_available_is_read() {
        let file =
            "MemTotal:       16037448 kB\nMemFree:          512 kB\nMemAvailable:    6291456 kB\nBuffers: 1 kB\n";
        assert_eq!(read(file), Some(6 << 30));
        for other in ["", "MemTotal: 5 kB\n", "MemAvailable: many kB\n", "MemAvailable: 5\n"] {
            assert_eq!(read(other), None, "{other}");
        }
    }
}
