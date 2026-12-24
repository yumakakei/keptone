// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! `keptone-tools`, Keptone's command line, as a library that its binary and
//! its tests share: the offline renderer, `render` (docs/DESIGN.md §11.5), and
//! the WAV files that it writes; the alias metric, `alias` (docs/MATH.md
//! §16.1, DESIGN §11.6), with its reference renders; the spectra across
//! rates of those renders, `spectra` (MATH §16.2); and the zipper noise of a
//! controller's steps, `zipper` (MATH §16.3). The inspection and
//! conversion of `.syx` files, benchmarks and the replay of regressions come
//! with the milestones that give them (docs/DESIGN.md §16).
#![forbid(unsafe_code)]

pub mod alias;
pub mod render;
pub mod spectra;
pub mod wav;
pub mod zipper;
