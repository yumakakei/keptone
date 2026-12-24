<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright holder and its
license, in the machine-readable form of the REUSE specification: the GNU
Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

# Dependencies

Every dependency of Keptone, and every pinned tool its build and CI use: what it is, why it is used rather than written, its license, and its pinned version or commit. A dependency is added only with its entry here, in the same commit (`docs/DESIGN.md` §12.1). `docs/DESIGN.md` §12.2 lists the dependencies planned for later milestones; each moves here when it is added.

## Libraries

None in the product. The workspace takes no crate from crates.io: `Cargo.lock` names the workspace's own crates only, and cargo always runs with `--locked`.

The fuzz targets, a crate outside the workspace (`fuzz/libfuzzer`), take libfuzzer-sys and what it needs from crates.io; `fuzz/libfuzzer/Cargo.lock` pins each of them, and `ci/fuzz.sh` checks that it is up to date. None of them is built into Keptone.

| Crate | Version | License | Why |
| --- | --- | --- | --- |
| libfuzzer-sys | 0.4.13, the latest on 2026-11-17, pinned exactly in `fuzz/libfuzzer/Cargo.toml` | (MIT OR Apache-2.0) AND NCSA | LLVM's libFuzzer, which it compiles from the sources it carries, and the macro that makes a fuzz target of a function: the coverage-guided fuzzing of every parser (DESIGN §12.3). A fuzzer of the project's own would cost far more. |
| arbitrary | 1.5.0 | MIT OR Apache-2.0 | libfuzzer-sys's own, for targets that take structured inputs; Keptone's take bytes. |
| cc | 1.11.2 | MIT OR Apache-2.0 | libfuzzer-sys's build script compiles libFuzzer with it, by Clang (`ci/fuzz.sh`). |
| find-msvc-tools, jobserver, libc, shlex | 0.1.15, 0.1.35, 0.2.191, 2.0.1 | MIT OR Apache-2.0 | cc's own. |
| cfg-if, getrandom, r-efi | 1.0.5, 0.4.3, 6.0.0 | MIT OR Apache-2.0; r-efi MIT OR Apache-2.0 OR LGPL-2.1-or-later | In `Cargo.lock` for builds on other systems; none is built on Linux, where the fuzzing runs. |

## Submodules

| Dependency | Commit | Where | License | Why |
| --- | --- | --- | --- | --- |
| CORE-MATH | `35c1dd0e08b9ea28a55dcf9378869806e4efe37f`, the latest on 2026-11-16 | `thirdparty/core-math` (`.gitmodules`); the tests of `keptone-math` only | MIT | Its `cr_sinpi`, `cr_cospi`, `cr_exp2`, `cr_exp2m1`, `cr_log2` and `cr_log2p1` round correctly for every input, which makes them the reference that `sin2pi`, `cos2pi`, `exp2`, `exp2m1`, `log2` and `log2p1` are measured against (MATH §16). The tests compile its six files, with the header that `log2p1.c` includes, and a filter of the project's own, `crates/keptone-math/tests/oracle/core_math_oracle.c`, with Clang, and talk to the program through pipes, so that no Rust calls C. `ci/core-math.sh` fetches those files and the license alone, at the recorded commit, in a shallow, partial and sparse fetch; `git submodule update --init` fetches all of CORE-MATH. Nothing of it is built into Keptone. |
| CLAP | `e0657772aac32bb40ab383d9bc2e342ee77aab6a`, the tag 1.2.11, the latest release on 2026-12-24 | `thirdparty/clap` (`.gitmodules`); the tests of `keptone-clap` only | MIT | Its headers say what a host and a plugin say to each other. `keptone-clap` declares by hand what it takes of them, and `crates/keptone-clap/tests/layout.rs` writes each structure's size, alignment and offsets, the types of its fields and of its functions, and every constant's value, as Rust has them, into a C23 program that Clang compiles against these headers (DESIGN §7). `ci/clap.sh` fetches the headers and the license alone, as `ci/core-math.sh` fetches CORE-MATH's files (`ci/submodule.sh`). Nothing of it is built into Keptone. |

## Scripts

The tools that `scripts/` runs to compute what the code and the tests take, which is checked in with the command that wrote it; neither the build nor the tests run them.

| Tool | Version | License | Why |
| --- | --- | --- | --- |
| Python | 3.14, the target of `ruff.toml` | PSF-2.0 | The language of `scripts/`. |
| Sollya | 8.0, Ubuntu's package | CeCILL-C | `scripts/minimax.sollya` designs the polynomials of `keptone-math` with `fpminimax`, their coefficients in binary64 and the leading one a double-double, and certifies their errors with `supnorm` (MATH §12); `scripts/minimax.py` runs it and writes `crates/keptone-math/src/coefficients.rs`, which says which Sollya wrote it. |
| mpmath | 1.4.1, Ubuntu's package `python3-mpmath` | BSD-3-Clause | Arithmetic of any precision: `scripts/sinc_references.py`, `scripts/adaa_references.py`, `scripts/kapteyn_references.py`, `scripts/fft_references.py`, `scripts/halfband_references.py`, `scripts/kaiser_references.py`, `scripts/droop_references.py` and `scripts/bandlimited_references.py` write the references of sinc and sinc′, of ADAA-1, of the triangular kernel, of the parts of a sample and of a feedback stage's sides, of the Kapteyn coefficients, of sums of sines, of the discrete Fourier transforms, of a power of two and of any length, and of the elliptic halfbands' nomes, orders, coefficients, delays, responses, stopbands' peaks and cascades' delays and responses, of the Kaiser-windowed halfbands' taps, stopbands and responses, and of the droop equaliser's target, the function it fits, the DCT-I of its fit, its taps, the sums of those left out and its response, and of the band-limited residuals of a discontinuity, alone and under Hann's window, in `crates/keptone-math/tests/data/`, `scripts/gauss_legendre.py` the nodes and weights of the Gauss–Legendre rules of 3 to 16 points in `crates/keptone-math/src/gauss_legendre.rs`, checked against mpmath's own rules, `scripts/pitch_references.py`, `scripts/tuning_references.py`, `scripts/phase_references.py`, `scripts/level_references.py` and `scripts/eg_references.py` write those of the laws of pitch, of the tunings of Scala's files, of the phase's increments, of level and of the envelope's rates and segments in `crates/keptone-engine/tests/data/`, the last after checking the attack's closed form against mpmath's integration of its law, `scripts/envelope_references.py` those of the envelope, which it runs in exact arithmetic, its level's slope and curvature and its corners among them, `scripts/crossing_references.py` those of the instants at which that envelope's level crosses an end level while changes ramp its offset, `scripts/bend_references.py` those of its corners where the pitch envelope and a glide move its rates' key, `scripts/peg_references.py` and `scripts/lfo_references.py` those of the pitch envelope and of the LFO and its random source, which they run so too, `scripts/control_references.py` those of the controllers, the amplitude modulation and the bend, `scripts/positions_references.py` those of what the controllers give a voice while their positions, the bend and the per-note pitch are on their way, `scripts/lowering_references.py` those of the amplitude modulation's lowering as a jet in time, whose derivatives it checks against mpmath's, `scripts/portamento_references.py` those of the portamento, whose glides it runs in exact arithmetic, `scripts/keyed_references.py` those of the phases of notes that go through a tuning's keys, `scripts/feedback_references.py` those of the feedback, Kepler's equation and the relaxation's substeps solved to 400 bits, `scripts/pieces_references.py` those of a sample's pieces, by mpmath's quadrature of their exact laws, with the fewest parts that each rule takes, `scripts/progress_references.py` those of an envelope segment's progress where its rates' key moves, the LFO's swing among what moves it, `scripts/drive_references.py` those of the envelope driven by it, which it runs in exact arithmetic, `scripts/evaluation_references.py` those of a voice's operators at a sample, its feedback's equations solved to 400 bits, `scripts/jet_references.py` those of a graph's jets, its operators' outputs and their first two derivatives in time, `scripts/rate_references.py` those of a voice's pitch and its operators' levels at four rates, which it runs in exact arithmetic with the laws of the scripts before it, `scripts/audio_references.py` those of a part's output and its voices' phases at four rates, the phases by mpmath's quadrature where a sine LFO moves the pitch, `scripts/signal_references.py` those of a part's output under everything that moves its voices, the LFO's delay, tremolos, the EG bias, glides, a pitch envelope that moves the envelopes' rates and notes that end among it, `scripts/resample_references.py` those of the decimators' running stages, which it runs at 60 digits, each elliptic stage both at its input's rate and as its two paths, with the bounds of their errors, `scripts/looped_references.py` those of a steady self-loop's averages under the kernels, its Kapteyn series weighted by the kernels' response, the Bessel functions by mpmath's besselj, `scripts/jump_references.py` those of a kernel's average across jumps of a gain, by mpmath's quadrature between the jumps, and of a self-loop's, by its Kapteyn series' harmonics integrated in closed form between the jumps, checked against the quadrature of sin Θ, and `scripts/rounding_bounds.py` computes the constants of the rounding analyses in the documentation of `keptone-math`. |

## Toolchain

| Tool | Version | Pinned in | License | Why |
| --- | --- | --- | --- | --- |
| Rust: rustc, cargo, clippy, rustfmt | the latest stable; `rust-version` 1.100, the stable release at the project's start | `rust-toolchain.toml`, `Cargo.toml` | MIT OR Apache-2.0 | The language of the workspace. |
| LLVM: Clang, LLD | 23.1.5, the latest release on 2026-11-16 | `ci/setup.sh`: the SHA-256 of the Windows and macOS release archives, and the fingerprint of apt.llvm.org's signing key on Ubuntu | Apache-2.0 WITH LLVM-exception | Clang drives the link and LLD links on every system (`.cargo/config.toml`); Clang compiles the CORE-MATH oracle of the tests of `keptone-math` and the C23 layout test of `keptone-clap`, and is to compile those of the other plugin formats (DESIGN §7). |
| ruff | 0.17.5, the latest release on 2026-11-16 | `.github/workflows/ci.yml` | MIT | Checks the Python of `scripts/`. |
| REUSE tool | Ubuntu's package | — | GPL-3.0-or-later | Checks that every file names its copyright holder and license. |
| Rust nightly | `nightly-2026-11-16`, the latest on 2026-11-17 | `ci/fuzz.sh` | MIT OR Apache-2.0 | cargo-fuzz builds the fuzz targets with options that only a nightly rustc takes, for the address sanitizer and the coverage that guides libFuzzer. The workspace is built by the stable toolchain alone. |
| cargo-fuzz | 0.13.2, the latest release on 2026-11-17 | `ci/fuzz.sh` | MIT OR Apache-2.0 | Builds the fuzz targets for libFuzzer (`ci/fuzz.sh setup` installs it). |
| actions/upload-artifact | v7.0.2, commit `cf430e030ddbb5b0abf93d22962f4752f3646cd9`, the latest release on 2026-11-17 | `.github/workflows/ci.yml`, `.github/workflows/fuzz.yml` | MIT | GitHub's own action, and the only action the CI uses: it keeps a run's fuzzing corpora and the inputs that failed, for the next run to carry on from and to replay. |

Not dependencies, and used on a machine of one's own: Intel's Software Development Emulator, for the tests at levels of x86-64 no machine at hand has (`ci/emulated.sh`). The tools of later milestones are listed in `docs/DESIGN.md` §12.3.
