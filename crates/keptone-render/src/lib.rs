// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The scene that the editor builds, and the renderers that draw it
//! (docs/DESIGN.md §8.2–§8.4).
//!
//! A scene is a list of shapes in pixels of the display, each given by the few
//! numbers of its own formula, and masks for letters and icons. The CPU renderer
//! gives each pixel the light of the shapes by the share of it that they cover, on
//! every system; it is the reference that the graphics processors' renderers are
//! tested against, and what draws where they fail: `vulkan` on Linux, `d3d12` on
//! Windows, and `metal` on macOS. Unsafe code is allowed in those renderers' files
//! alone; the rest of the crate denies it.
#![deny(unsafe_code)]

/// One of the programs of shaders/shapes.hlsl, as the crate's build has compiled it (build.rs).
#[cfg(any(target_os = "linux", windows))]
macro_rules! program {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name))
    };
}

pub mod colour;
mod cover;
pub mod cpu;
mod curve;
#[cfg(windows)]
#[expect(unsafe_code, reason = "Direct3D's functions take pointers")]
pub mod d3d12;
pub mod damage;
pub mod gpu;
#[cfg(target_os = "macos")]
#[expect(unsafe_code, reason = "Metal's messages take pointers")]
pub mod metal;
pub mod outline;
pub mod scene;
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "Vulkan's functions take pointers")]
pub mod vulkan;
