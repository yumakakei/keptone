// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Compiles the programs by which a graphics processor draws a scene, those of
//! shaders/shapes.hlsl, as the crate is built (docs/DESIGN.md §8.3): by `dxc`, the
//! DirectX Shader Compiler, the one on PATH or that `KEPTONE_DXC` names.

use std::path::PathBuf;
use std::process::{Command, exit};
use std::{env, fs};

const SOURCE: &str = "shaders/shapes.hlsl";

/// Each program, by the name of its function, and the kind that it is to the compiler.
const PROGRAMS: [(&str, &str); 4] = [
    ("vertex", "vs_6_0"),
    ("solid", "ps_6_0"),
    ("mask", "ps_6_0"),
    ("formula", "ps_6_0"),
];

/// Ends the build and says why.
fn fail(why: &str) -> ! {
    println!("cargo::error={why}");
    exit(1);
}

fn main() {
    println!("cargo::rerun-if-changed={SOURCE}");
    println!("cargo::rerun-if-env-changed=KEPTONE_DXC");
    let options: &[&str] = match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        // SPIR-V, for Vulkan.
        Ok("linux") => &["-spirv", "-fspv-target-env=vulkan1.3"],
        // DXIL, for Direct3D 12, without what a debugger would want; it has no use for Vulkan's attributes.
        Ok("windows") => &["-Wno-ignored-attributes", "-Qstrip_debug", "-Qstrip_reflect"],
        _ => return,
    };
    let is_dxil = !options.contains(&"-spirv");
    let compiler = env::var_os("KEPTONE_DXC").unwrap_or_else(|| "dxc".into());
    let directory = PathBuf::from(env::var_os("OUT_DIR").unwrap_or_default());
    for (name, kind) in PROGRAMS {
        let output = directory.join(name);
        // Every warning is an error.
        let ran = Command::new(&compiler)
            .args(options)
            .args(["-HV", "2021", "-O3", "-WX", "-T", kind, "-E", name, "-Fo"])
            .args([output.as_os_str(), SOURCE.as_ref()])
            .status();
        match ran {
            Ok(status) if status.success() => {}
            Ok(_) => fail(&format!("`{name}` of {SOURCE} does not compile")),
            Err(failure) => fail(&format!(
                "{SOURCE} is compiled by `dxc`, the DirectX Shader Compiler, on PATH or named by KEPTONE_DXC: {}: {failure}",
                compiler.display()
            )),
        }
        // Direct3D takes none without the digest that the compiler's validator gives it, for which an old compiler needs a
        // library beside it.
        let code = fs::read(&output).unwrap_or_default();
        if is_dxil && code.get(4..20).is_none_or(|digest| digest == [0; 16]) {
            fail(&format!("{} has not signed `{name}` of {SOURCE}", compiler.display()));
        }
    }
}
