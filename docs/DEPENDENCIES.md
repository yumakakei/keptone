<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright holder and its
license, in the machine-readable form of the REUSE specification: the GNU
Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

# Dependencies

Every dependency of Keptone, and every pinned tool its build and CI use: what it is, why it is used rather than written, its license, and its pinned version or commit. A dependency is added only with its entry here, in the same commit (`docs/DESIGN.md` §12.1). `docs/DESIGN.md` §12.2 lists the dependencies planned for later milestones; each moves here when it is added.

## Libraries

The workspace takes one crate from crates.io, Skrifa, and what that needs, for `keptone-ui` alone. `Cargo.lock` pins each of them, and cargo always runs with `--locked`:

| Crate | Version | License | Why |
| --- | --- | --- | --- |
| skrifa | 0.50.0, the latest on 2026-12-31, pinned exactly in `crates/keptone-ui/Cargo.toml` | MIT OR Apache-2.0 | Reading the editor's fonts, a variable one among them, and hinting their outlines (DESIGN §8.5). It forbids `unsafe` code. To write as much again would take a reader of a dozen of OpenType's tables and a hinter. |
| read-fonts, font-types | 0.47.0, 0.12.7 | MIT OR Apache-2.0 | Skrifa's own, of the same project: OpenType's tables, and the numbers in them. |
| bytemuck, smallvec, once_cell, foldhash, yoke, zerofrom, stable_deref_trait | 1.25.2, 1.16.7, 1.21.4, 0.2.0, 0.8.4, 0.1.8, 1.2.1 | MIT OR Apache-2.0, bytemuck also under Zlib; foldhash Zlib; yoke and zerofrom Unicode-3.0 | What these two need. |
| bytemuck_derive, yoke-derive, zerofrom-derive, proc-macro2, quote, syn, synstructure, unicode-ident | 1.12.1, 0.8.4, 0.1.8, 1.0.113, 1.0.47, 3.0.14, 0.14.0, 1.0.27 | MIT OR Apache-2.0, bytemuck_derive also under Zlib; yoke-derive and zerofrom-derive Unicode-3.0; synstructure MIT; unicode-ident also under Unicode-3.0 | The same as the crates are compiled; none is built into Keptone. |

One of the workspace's own crates is another project's:

| Crate | Commit | Where | License | Why |
| --- | --- | --- | --- | --- |
| mutos-math | [MUTOS](https://github.com/yumakakei/mutos)'s `df7b9b69f6e8c72e2d0817c014724c4768192915273d34aa09ac08e1222f487c`, the latest that changes the crate on 2026-12-31 | `crates/mutos-math`, a copy of the crate's folder | AGPL-3.0-or-later | The elementary functions of MATH §12: the sine and cosine of turns, $`2^z`$, $`2^z - 1`$ and the logarithms, each within 0.503 to 0.507 ulp of the exact value, and the sine of many values by kernels in assembly for AVX2, AVX-512 and NEON. MUTOS is a digital audio workstation in the making, whose signals go through the same functions: one crate, tested and fuzzed there, serves both. It depends on nothing. A change to it is made in MUTOS and comes here with the commit that has it; `ci/mutos-math.sh`, which the CI runs, names that commit and compares the copy with it, file by file. The folder's `clippy.toml` alone is Keptone's. |

The fuzz targets, a crate outside the workspace (`fuzz/libfuzzer`), take libfuzzer-sys and what it needs from crates.io; `fuzz/libfuzzer/Cargo.lock` pins each of them, and `ci/fuzz.sh` checks that it is up to date. None of these is built into Keptone.

| Crate | Version | License | Why |
| --- | --- | --- | --- |
| libfuzzer-sys | 0.4.13, the latest on 2026-12-31, pinned exactly in `fuzz/libfuzzer/Cargo.toml` | (MIT OR Apache-2.0) AND NCSA | LLVM's libFuzzer, which it compiles from the sources it carries, and the macro that makes a fuzz target of a function: the coverage-guided fuzzing of every parser (DESIGN §12.3). A fuzzer of the project's own would cost far more. |
| arbitrary | 1.5.0 | MIT OR Apache-2.0 | libfuzzer-sys's own, for targets that take structured inputs; Keptone's take bytes. |
| cc | 1.16.0 | MIT OR Apache-2.0 | libfuzzer-sys's build script compiles libFuzzer with it, by Clang (`ci/fuzz.sh`). |
| find-msvc-tools, jobserver, libc, shlex | 0.1.18, 0.1.36, 0.2.192, 2.0.1 | MIT OR Apache-2.0 | cc's own. |
| cfg-if, getrandom, r-efi | 1.0.5, 0.4.4, 7.2.0 | MIT OR Apache-2.0; r-efi MIT OR Apache-2.0 OR LGPL-2.1-or-later | In `Cargo.lock` for builds on other systems; none is built on Linux, where the fuzzing runs. |

## Files

What the repository has of another project's, as that has it:

| Files | Commit | Where | License | Why |
| --- | --- | --- | --- | --- |
| IBM Plex Sans, variable in weight and width, IBM Plex Mono in two weights and IBM Plex Sans JP, and their license | [google/fonts](https://github.com/google/fonts)'s `d50d12f162ef`, the latest on 2026-12-30: `ofl/ibmplexsans`, `ofl/ibmplexmono` and `ofl/ibmplexsansjp` | `assets/fonts`, as they are there; `keptone-ui` has them in its code | OFL-1.1, with the reserved font name Plex | The faces of the theme `membrane`, and the letters of Japanese for every theme (UI.md §6b.3). |
| Manrope, variable in weight, and DM Mono in two weights, and their licenses | [google/fonts](https://github.com/google/fonts)'s `d50d12f162ef`, the latest on 2026-12-31: `ofl/manrope` and `ofl/dmmono` | the same | OFL-1.1, with no reserved font name | The faces of the theme `city-night`. |
| Space Grotesk and JetBrains Mono, both variable in weight, and their licenses | the same commit: `ofl/spacegrotesk` and `ofl/jetbrainsmono` | the same | OFL-1.1, with no reserved font name | The faces of the theme `ideal-compute`. |
| Seven files of CORE-MATH and its license | [CORE-MATH](https://gitlab.inria.fr/core-math/core-math)'s `441f0ee772d5643ff21b223ebdaf320505302694`, the latest on 2026-12-31 | `thirdparty/core-math`, at their places there and as they are; the tests of `keptone-math` only | MIT | Its `cr_sinpi`, `cr_cospi`, `cr_exp2`, `cr_exp2m1`, `cr_log2` and `cr_log2p1` round correctly for every input, which makes them the reference that `sin2pi`, `cos2pi`, `exp2`, `exp2m1`, `log2` and `log2p1` are measured against (MATH §16). The tests compile its six files, with the header that `log2p1.c` includes, and a filter of the project's own, `crates/keptone-math/tests/oracle/core_math_oracle.c`, with Clang, and talk to the program through pipes, so that no Rust calls C. They are here, 230 KB of a repository of some 500 MB, so that the tests run whether or not its server answers. Nothing of it is built into Keptone. |

## Libraries of the system's

What is declared by hand and loaded by its name as an editor opens, and never linked with: a system that lacks one has the plugins without an editor of that kind.

| Library | Where | License | Why |
| --- | --- | --- | --- |
| libxcb and its extension Present: `libxcb.so.1`, `libxcb-present.so.0` | `keptone-platform` on Linux | MIT | The window on X11, its events and the display's word for the next frame (DESIGN §8.1, §8.4). The tests hold the declarations against the headers, and do what a user does by `libxcb-xtest.so.0`. |
| libwayland-client: `libwayland-client.so.0` | `keptone-platform` on Linux | MIT | The window on Wayland (DESIGN §8.1). It and no code of one's own speaks to the compositor, since a graphics processor's driver takes its objects. |
| libxkbcommon: `libxkbcommon.so.0`, `libxkbcommon-x11.so.0` | `keptone-platform` on Linux | MIT | What the user's keys write (DESIGN §8.1). It is loaded as a window first takes the keyboard, which the host keeps where it is missing. The tests hold the declarations against the headers. |
| Vulkan's loader: `libvulkan.so.1` | `keptone-render` on Linux | Apache-2.0 | The graphics processor's drivers (DESIGN §8.2, §8.3). The tests hold the declarations against Khronos' headers, and run under its validation layer where the system has it. |

## Submodules

| Dependency | Commit | Where | License | Why |
| --- | --- | --- | --- | --- |
| CLAP | `e0657772aac32bb40ab383d9bc2e342ee77aab6a`, the tag 1.2.11, the latest release on 2026-12-31 | `thirdparty/clap` (`.gitmodules`); the tests of `keptone-clap` only | MIT | Its headers say what a host and a plugin say to each other. `keptone-clap` declares by hand what it takes of them, and `crates/keptone-clap/tests/layout.rs` writes each structure's size, alignment and offsets, the types of its fields and of its functions, and every constant's value, as Rust has them, into a C23 program that Clang compiles against these headers (DESIGN §7). `ci/clap.sh` fetches the headers and the license alone, at the recorded commit, in a shallow, partial and sparse fetch (`ci/submodule.sh`); `git submodule update --init` fetches all of CLAP. Nothing of it is built into Keptone. |
| VST 3's C API | `93a116f7c6c52a317ec3aaee9b13789068b5234e`, the tag v3.8.1_build_84, the latest on 2026-12-31 | `thirdparty/vst3_c_api` (`.gitmodules`); the tests of `keptone-vst3` only | BSD-3-Clause | Its one header has every interface of VST 3 as a table of C functions. `keptone-vst3` declares by hand what it takes of it, and `crates/keptone-vst3/tests/layout.rs` holds these declarations, the identifiers of the interfaces among them, against the header as the test of `keptone-clap` does its own (DESIGN §7). `ci/vst3.sh` fetches the header and the license alone (`ci/submodule.sh`). Nothing of it is built into Keptone. |

## Scripts

The tools that `scripts/` runs to compute what the code and the tests take, which is checked in with the command that wrote it; neither the build nor the tests run them.

| Tool | Version | License | Why |
| --- | --- | --- | --- |
| Python | 3.14, the target of `ruff.toml` | PSF-2.0 | The language of `scripts/`. |
| mpmath | 1.4.1, Ubuntu's package `python3-mpmath` | BSD-3-Clause | Arithmetic of any precision. In `crates/keptone-math/`: `scripts/taylor.py` writes the coefficients of the two Taylor polynomials, π as the sum of two binary64, and how far each polynomial lies from its function at the most; `scripts/sinc_references.py`, `scripts/fft_references.py` and `scripts/kernel_references.py` write the references of sinc, of the discrete Fourier transforms, of a power of two and of any length, and of the output's kernel and its spreading; `scripts/panel_rule.py` the nodes and weights of a panel's rule, checked against mpmath's own rule; `scripts/spreading.py` the polynomials and the filter of the kernel's spreading; and `scripts/rounding_bounds.py` computes the constants of the rounding analyses in the documentation. In `crates/keptone-render/`: `scripts/srgb_curve.py` writes the polynomial by which light is coded as sRGB (DESIGN §8.2). In `crates/keptone-engine/tests/data/`: `scripts/pitch_references.py`, `scripts/tuning_references.py`, `scripts/level_references.py`, `scripts/eg_references.py` and `scripts/control_references.py` write the references of the laws of pitch, of the tunings of Scala's files, of level, of the envelope's rates and segments, whose attack it checks against mpmath's integration of its law, and of the controllers, the amplitude modulation and the bend; `scripts/envelope_references.py`, `scripts/peg_references.py`, `scripts/lfo_references.py`, `scripts/portamento_references.py`, `scripts/positions_references.py` and `scripts/keyed_references.py` those of the envelopes, of the LFO and its random source, of the portamento, of the controllers' positions on their way and of notes that go through a tuning's keys, which they run in exact arithmetic; `scripts/rate_references.py`, with `scripts/driven_envelope.py`, those of a voice's pitch and its operators' levels at four rates; `scripts/stretch_references.py` and `scripts/loop_references.py` the integrals of a graph's output over stretches of time, those of graphs with one feedback edge and with several, to 26 digits; and `scripts/signal_references.py` those of a part's output, whose constants mpmath gives. |
| NumPy | 2.5.5 | BSD-3-Clause | `scripts/signal_references.py` takes a part's laws at 32 nodes a step for thirteen variants of a scenario at once, in arrays of the processor's extended precision, 64 bits on x86-64, and solves the loops' linear equations. |

## Toolchain

| Tool | Version | Pinned in | License | Why |
| --- | --- | --- | --- | --- |
| Rust: rustc, cargo, clippy, rustfmt | the latest stable; `rust-version` 1.100, the stable release at the project's start | `rust-toolchain.toml`, `Cargo.toml` | MIT OR Apache-2.0 | The language of the workspace. `ci/fuzz.sh` and `ci/sanitizers.sh` add the standard libraries of `x86_64-unknown-linux-gnuasan` and `x86_64-unknown-linux-gnutsan`, Linux with LLVM's address or thread sanitizer in whatever is built for it. |
| LLVM: Clang, LLD | 23.1.7 on Windows and 23.1.5 on macOS, the latest releases on 2026-12-31 that have an archive for each; on Ubuntu what apt.llvm.org has of 23 | `ci/setup.sh`: the SHA-256 of the Windows and macOS release archives, and the fingerprint of apt.llvm.org's signing key on Ubuntu | Apache-2.0 WITH LLVM-exception | Clang drives the link and LLD links on every system (`.cargo/config.toml`); Clang compiles the CORE-MATH oracle of the tests of `keptone-math` and the C23 layout tests of `keptone-clap` and of `keptone-vst3`, and is to compile the Audio Unit's (DESIGN §7). |
| ruff | 0.17.8, the latest release on 2026-12-31 | `.github/workflows/ci.yml` | MIT | Checks the Python of `scripts/`. |
| REUSE tool | Ubuntu's package | — | GPL-3.0-or-later | Checks that every file names its copyright holder and license. |
| cargo-fuzz | 0.13.2, the latest release on 2026-12-31 | `ci/fuzz.sh` | MIT OR Apache-2.0 | Builds the fuzz targets for libFuzzer (`ci/fuzz.sh setup` installs it). |
| clap-validator | 0.4.1, the latest release on 2026-12-31 | `ci/setup.sh`: the SHA-256 of the archives for the three systems | MIT | Validates the CLAP plugin that `ci/plugins.sh` builds, as a host would use it, in the CI's plugins job; one of a machine's own is given to the script by its name. |
| pluginval | 2.0.0-beta3, the latest release on 2026-12-31: a preliminary one, since the stable one before it, 1.0.4, does not hold Steinberg's validator for VST3 | `ci/setup.sh`: the SHA-256 of the archives for the three systems | GPL-3.0 | Validates the VST3 plugin and the Audio Unit that `ci/plugins.sh` builds, at its highest strictness, the former with Steinberg's validator and the latter but for one test (DESIGN §13.2), in the CI's plugins job; one of a machine's own is given to the script by its name. |
| Intel's Software Development Emulator | 10.17.0, the latest release on 2026-12-31 | `ci/setup.sh`: the SHA-512 of the archive for Linux, which Intel gives on its download page | Intel Simplified Software License | Runs the tests as processors that no machine at hand is (`ci/emulated.sh`), once a day in the CI's workflow `levels.yml`. It is fetched for each run and nothing of it is handed on. |
| Weston and Xwayland | Ubuntu's packages | — | MIT | A desktop without a screen for the tests of the editor's windows (`ci/display.sh`). |
| DirectX Shader Compiler, `dxc` | 1.10.2611 in the CI | its release's archive, checked by its SHA-256 (`ci/setup.sh`) | NCSA, and Apache-2.0 WITH LLVM-exception | Compiles the programs that graphics processors run, `shaders/shapes.hlsl`, as `keptone-render` is built (its `build.rs`): the one on PATH, or that `KEPTONE_DXC` names. The repository has their source alone, and nothing of the compiler goes into a plugin. |
| Mesa's Vulkan drivers and Khronos' validation layer | Ubuntu's packages | — | MIT, and Apache-2.0 | A program that stands for a graphics processor, and what watches the tests' calls of Vulkan (`ci/display.sh`). |
| actions/upload-artifact | v7.0.2, commit `cf430e030ddbb5b0abf93d22962f4752f3646cd9`, the latest release on 2026-12-31 | `.github/workflows/ci.yml`, `.github/workflows/fuzz.yml` | MIT | GitHub's own action, and the only action the CI uses: it keeps a run's fuzzing corpora and the inputs that failed, for the next run to carry on from and to replay. |

The tools of later milestones are listed in `docs/DESIGN.md` §12.3.
