// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone as an Audio Unit of version 2: the ABI declared by hand (docs/DESIGN.md §7.2).
//!
//! The `#[repr(C)]` structures and the types of the functions are written from the headers of macOS's
//! SDK, and on macOS a test has Clang check every offset, size and type of them against these
//! (docs/DESIGN.md §7).

pub mod abi;
