// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Memory that another process sees: a file that lies nowhere but there, which goes
//! with the last who has it open. One process writes to it, and whoever it hands the
//! file to has it in its own memory.

use std::ffi::{CStr, c_char, c_int, c_uint};
use std::fs::File;
use std::io::{Error, Result};
use std::os::fd::{FromRawFd, OwnedFd};

unsafe extern "C" {
    fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
}

/// That no program which this one starts has the file, `MFD_CLOEXEC`.
const ALONE: c_uint = 1;

/// A new one of so many bytes, all of them 0; the name is for whoever looks at the
/// process's files.
///
/// # Errors
///
/// Where the system has no file or no memory left.
pub fn file(name: &CStr, bytes: u64) -> Result<File> {
    // SAFETY: the name is a string that ends.
    let file = unsafe { memfd_create(name.as_ptr(), ALONE) };
    if file < 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: the system has opened it just now, for nobody else.
    let file = File::from(unsafe { OwnedFd::from_raw_fd(file) });
    file.set_len(bytes)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::file;
    use std::os::unix::fs::FileExt;

    #[test]
    fn a_file_in_memory_has_its_bytes() {
        let file = file(c"keptone-test", 10_000).unwrap();
        assert_eq!(file.metadata().unwrap().len(), 10_000);
        file.write_all_at(&[7; 5], 9995).unwrap();
        let mut bytes = [1; 10];
        file.read_exact_at(&mut bytes, 9990).unwrap();
        assert_eq!(bytes, [0, 0, 0, 0, 0, 7, 7, 7, 7, 7]);
        assert_eq!(file.metadata().unwrap().len(), 10_000);
    }
}
