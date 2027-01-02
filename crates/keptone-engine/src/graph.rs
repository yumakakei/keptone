// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The graph of a voice's operators as the engine takes it (docs/MATH.md §8): any graph, whatever its
//! operators and its loops (§8.4); the DX7's algorithms are graphs like any other
//! (`keptone_model::graph`). [`evaluation`] evaluates it.

pub mod evaluation;
