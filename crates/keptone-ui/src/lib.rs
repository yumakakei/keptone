// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone's editor (docs/UI.md): its state, layout and widgets, the algorithm
//! graph editor, undo, themes and text.
//!
//! A frame is a pure function of the editor's state, a read-only view of the
//! model and the latest telemetry, and it builds a scene of `keptone-render`:
//! the editor never draws, nor touches a GPU. Fonts are read by Skrifa
//! (docs/DESIGN.md §8.5). Every colour and size comes from a theme, and the
//! built-in themes are files in `assets/themes/` read by the same parser as a
//! user's.
//!
//! It shows a patch's name, its algorithm, every value of its voice in the inspector, and the output yet,
//! and no more: the crate is filled from milestone M8a on (docs/DESIGN.md §16).
#![forbid(unsafe_code)]

pub mod about;
pub mod alive;
pub mod arrange;
mod axes;
mod backdrop;
pub mod canvas;
pub mod contrast;
pub mod course;
pub mod fields;
mod frame;
pub mod grid;
pub mod grip;
pub mod held;
pub mod inspector;
pub mod line;
pub mod live;
pub mod meaning;
pub mod members;
pub mod overview;
pub mod paint;
pub mod panel;
pub mod picker;
pub mod pictures;
pub mod places;
pub mod plot;
pub mod popover;
pub mod routes;
pub mod scope;
pub mod screen;
pub mod scroll;
pub mod settings;
pub mod spectrum;
pub mod store;
pub mod strip;
pub mod table;
pub mod text;
pub mod theme;
pub mod thread;
pub mod ticks;
pub mod tools;
pub mod ways;
pub mod wiring;
pub mod words;
pub mod writing;
