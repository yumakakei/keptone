<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright holder and its
license, in the machine-readable form of the REUSE specification: the GNU
Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

# Keptone
A six-operator FM synthesizer plugin in the making. It asks what the DX series would be, made today as a plugin with none of its hardware's constraints: it imitates no hardware and is not limited to the DX7, yet it never strays from the clean sound of the DX series. It plays and edits Yamaha DX7 patches and computes them as an *ideal DX7*: the continuous-time signal that a patch's parameters describe, computed in binary64 at the host's sample rate, antialiased, and without the quantisation and noise of the 1983 hardware. CLAP, VST3 and AUv2, each written in Rust to the format's own ABI. Linux, Windows and macOS.

English | [日本語](README.ja.md)

![The editor as designed, in the default theme: the algorithm graph in the middle, the selected operator in the inspector on the right, a row for each operator below, and the output's scope and spectrum at the bottom](docs/mockups/editor-membrane.png)

*The editor as designed ([docs/UI.md](docs/UI.md), [docs/mockups/](docs/mockups/README.md)). None of it is built yet.*

## What it is to be

- **Faithful in meaning.** A DX7 patch keeps its envelopes, keyboard scaling, modulation, feedback and algorithm: the DX7's laws and tables stay, and its hardware artefacts go -- the 12-bit DAC, the quantisation of the log-sine and exponential ROMs, the clocked increments of the envelopes, the finite phase accumulator, and the sampling at 49,096 Hz with its aliasing ([docs/MATH.md §15](docs/math/15-removed.md)).
- **Clean.** Nothing folds back into the band. Each sample of the output is the integral of the signal, as the laws give it in continuous time, with the response of a low-pass filter, so that aliasing has nowhere to come from, at any sample rate and any depth of modulation (MATH §10, §11). What is left, binary64's roundings and the steps of a MIDI controller, is bounded and measured.
- **The feedback operator solved.** For loop gains below 1, the DX7's delayed feedback loop tends, as the sample rate grows, to the solution of Kepler's equation, Θ − β sin Θ = Φ, which is how Tomisawa's patent ([US 4,249,447](https://patents.google.com/patent/US4249447A/en)) states the operator. Keptone solves it wherever it takes the signal. Gains of 1 and above have no delay-free limit: from just below 1 on, what is fed back lags, by the time that the hardware's loop takes and at every sample rate the same (MATH §9). Hence the name: Kepler and tone.
- **Free.** Every choice that changes behaviour is a setting with a documented default (MATH §17). Polyphony, the number of operators, the length of the output's filter and table sizes are bounded only by memory.
- **The DX7's family.** What the DX1, the TX7, the DX7II, the DX7s and the TX802 added to the DX7 -- two voices layered or split, function data for each voice, supplements of voices, performances, pan, micro tunings, fractional scalings and more tone generators -- is to be Keptone's as well, as its own features: Keptone never reproduces an instrument. It plays parts, as many as the user sets, and reads each instrument's data into them ([docs/DESIGN.md](docs/DESIGN.md) §6.4).
- **Safe and real-time.** Patch files, SysEx, the host's state and tuning files are parsed into typed values by parsers that give a value or an error for any bytes, so that hostile input can never cause memory unsafety, a panic on the audio thread or a non-finite output. The audio thread never allocates, frees, waits for a lock or makes a system call.
- **Accurate.** Every kernel meets a stated accuracy contract against a high-precision reference, in every form and however the host splits time into blocks (MATH §0).

## Where it stands

Milestones M0 to M6b of the plan ([docs/DESIGN.md](docs/DESIGN.md) §16) are done. Keptone builds as a CLAP plugin, as a VST3 one and, on macOS, as an Audio Unit ([below](#building-and-testing)), without an editor of its own so far, and `keptone-tools render` renders a patch's notes offline (DESIGN §11.5).

- **M0**, the workspace: thirteen crates under the project's lints, the toolchains, the CI on Windows, Ubuntu and macOS, and the specification.
- **M1**, `keptone-math`: the sine and cosine of a phase in turns, the exponential of base 2, sinc and the solver of Kepler's equation, tested against CORE-MATH's correctly rounded functions and against mpmath.
- **M2**, `keptone-model`: the data of the DX7 and of its family, every number of it any finite binary64; their system-exclusive messages, read from `.syx` files and written back byte for byte; the native state ([docs/STATE-FORMAT.md](docs/STATE-FORMAT.md)) with its subset of JSON, SHA-256, the settings and the parameters' stable IDs; and Scala's tunings. Every parser is fuzzed with libFuzzer in the CI.
- **M3**, `keptone-engine`: the laws of pitch and phase, level, the operator and pitch envelopes, the LFO, the controllers, the portamento and feedback; voices; and the parts that take notes into them, poly or mono, and new patches while they play. Each law is tested against its exact value, and the voices' control values likewise at four sample rates, on each of the CI's systems.
- **M4**, antialiasing of a voice taken in samples: a multiple of the host's rate inside, jumps and corners band-limited, and a self-loop's harmonics cut at the Nyquist frequency. M5c has put an integral in the place of all of it.
- **M5a**, `keptone-host` and `keptone-clap`: a CLAP plugin that plays, and the processor behind it, which knows no plugin format. It takes notes by their identifiers, note expressions, MIDI 1.0, MIDI 2.0 and MPE, and the system-exclusive messages of voices; its parameters move by automation and by modulation, for a part or for a single note; and its state holds a memory of voices, from which program changes select. What it runs on the audio thread allocates nothing and waits for nothing: on every push the CI watches that with LLVM's RealtimeSanitizer, and has clap-validator validate the plugin on the three systems.
- **M5b**, the DX7's family: the performances and the system set-ups of the DX1, the DX5, the TX7, the DX7II, the DX7s and the TX802 become Keptone's parts and its own set-up. A memory of performances stands beside that of voices, and a program change selects from either; a change of one parameter changes what it names alone; and what nothing has changed goes back to an instrument byte for byte (DESIGN §11.7).
- **M5c**, the output as an integral of the continuous signal. A voice is cut into stretches in which none of its laws changes its form, each stretch into panels as long as a bound of their error allows, and one filter takes what every voice gives there to the host's samples (MATH §11): nothing folds back into the band, however deep the modulation is and whatever the sample rate. What a player, a host or a message changes goes in a straight line, on which every law follows it: the controllers, the bend, and every number of a patch while its notes sound (MATH §0.8). In 153 scenarios at 44.1 to 768 kHz in which everything that can move a voice does, the output lies within 1.3·10⁻¹³ of its exact value; and the notes of the conformance patches lie −276 dB or less from their renders at twice the rate.
- **M6a**, `keptone-vst3`: a VST3 plugin, written in Rust as the CLAP one is, its interface declared by hand and held against Steinberg's headers in the tests. A host's automation sounds as the lines that the host draws, sample by sample and in whatever blocks they come; MIDI's controllers reach the parts in binary64; and the memories of voices and of performances are the host's lists of programs (DESIGN §7.2). The CI has pluginval at its highest strictness, and Steinberg's own validator within it, check the plugin on the three systems.
- **M6b**, `keptone-auv2`: an Audio Unit for macOS. A host may call it from any thread, and no render waits for that; it plays a host's ramps as the lines that they are, MIDI 2.0's packets, and notes that lie between the keys. The CI has macOS's `auval` and pluginval check it.

**M7** comes next: less work for each voice, above all where the modulation is deep; code for each level of a processor's instructions; and a table of how many voices a processor plays (DESIGN §16). A standalone program comes later.

| Crate | What it is to hold | Milestone |
| --- | --- | --- |
| `mutos-math` | The elementary functions of [MUTOS](https://github.com/yumakakei/mutos), a copy of its crate: the sine of a phase in turns, the exponential and the logarithm, each within 0.51 ulp of the exact value | M5 |
| `keptone-math` | The numerical methods in binary64: sinc, the solver of Kepler's equation, power series with a bound of their rest, the rules of a panel and the output's kernel | M1, M3, M5 |
| `keptone-model` | The typed patch model, the operator graph and the DX7's algorithms, and the parsers of DX7 SysEx and `.syx` files, the native state and Scala tunings | M2, M3 |
| `keptone-engine` | Voices, envelopes, the LFO, the operator graph, feedback and the output | M3, M5 |
| `keptone-tools` | The command line: offline rendering, the measures of how far two rates' renders lie apart and of zipper noise, `.syx` tools, benchmarks | M3 on |
| `keptone-rt` | The queues between the audio thread and the others | M5, M6b |
| `keptone-host` | The processor, independent of the plugin format: parameters, events, threads, state | M5 |
| `keptone-clap` | The CLAP plugin, its ABI declared by hand | M5 |
| `keptone-vst3` | The VST3 plugin, its ABI declared by hand | M6a |
| `keptone-auv2` | The Audio Unit, its ABI declared by hand | M6b |
| `keptone-cpu` | The processor's features, and the level of the kernels in effect | M7 |
| `keptone-kernels` | Vector forms of the inner loops, in assembly, per architecture and level | M7 |
| `keptone-sys` | The operating systems' functions, declared by hand | as needed |
| `keptone-platform` | The editor's window on Win32, AppKit, X11 and Wayland | M8a |
| `keptone-render` | The editor's scene, and its renderers: CPU (the reference), Direct3D 12, Metal, Vulkan | M8a |
| `keptone-ui` | The editor | M8a–M8e |

## The specification

- [docs/MATH.md](docs/MATH.md): the model and its numerical methods, the only statement of them. The code follows it, and a change of behaviour is made there first.
- [docs/DESIGN.md](docs/DESIGN.md): the architecture, crates, threads, formats and policies, the milestones and the open decisions.
- [docs/UI.md](docs/UI.md): the editor. [docs/mockups/](docs/mockups/README.md) shows it, and [assets/themes/](assets/themes/) holds its three built-in themes.
- [docs/REFERENCES.md](docs/REFERENCES.md): the sources, which the documents and the code cite by key, such as [LEVIEN-EG].
- [docs/VERIFICATION.md](docs/VERIFICATION.md): the values taken provisionally, each to be checked against an independent source before the milestone that uses it closes.
- [docs/LOAD.md](docs/LOAD.md): how much of a processor's core voices take, by algorithm and by depth of modulation.
- [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md): what Keptone depends on, why, under which license, and at which version.

## Building and testing

The latest stable Rust, and Clang and LLD: Clang drives the link and LLD links on every system (`.cargo/config.toml`). On Linux and Windows the build compiles the editor's shaders with `dxc`, the DirectX Shader Compiler, the one on PATH or that `KEPTONE_DXC` names. The CI takes LLVM 23 and `dxc`, at the releases that `ci/setup.sh` pins. The builds for x86-64 are for x86-64-v3 (AVX2, FMA, BMI2), and wherever they compile code for AVX-512, it takes vectors of 512 bits. The builds for macOS are for Apple silicon and macOS 27 and later.

```bash
cargo build --release --locked
```

```bash
bash ci/clap.sh
bash ci/vst3.sh
```

```bash
bash ci/rust.sh
```

`bash ci/plugins.sh` builds the plugins and puts each into the form in which hosts look for it on the system, in `target/plugins/`. The CLAP plugin, `Keptone.clap`, goes into `~/.clap/` on Linux, `~/Library/Audio/Plug-Ins/CLAP/` on macOS, and `%LOCALAPPDATA%\Programs\Common\CLAP\` on Windows. The VST3 plugin, `Keptone.vst3`, a directory on every system, goes into `~/.vst3/` on Linux, `~/Library/Audio/Plug-Ins/VST3/` on macOS, and `%LOCALAPPDATA%\Programs\Common\VST3\` on Windows. The Audio Unit, `Keptone.component`, which there is on macOS alone, goes into `~/Library/Audio/Plug-Ins/Components/`. Given [clap-validator](https://github.com/free-audio/clap-validator) and [pluginval](https://github.com/Tracktion/pluginval), `bash ci/plugins.sh <clap-validator> <pluginval>` has them validate the plugins as well, and on macOS its `auval` the Audio Unit, which is put into that folder first. The CI builds and validates them on the three systems on every push, and keeps them for two weeks with the run.

`ci/clap.sh` and `ci/vst3.sh` fetch the headers of CLAP and of VST 3's C API, against which tests of `keptone-clap` and `keptone-vst3` hold their declarations, each at the commit that its submodule in `thirdparty/` records; `git submodule update --init` fetches all of both instead. On macOS a test holds those of `keptone-auv2` against the headers of the system's SDK. `bash ci/mutos-math.sh` compares `crates/mutos-math` with MUTOS's crate at the commit from which it comes. `ci/rust.sh` checks the layout, clippy with every warning an error, and the documentation, and runs the tests in the dev and the release profile. `bash ci/targets.sh test` builds the workspace for x86-64-v4 with vectors of 512 bits, and tests it where the processor has AVX-512. `bash ci/emulated.sh <sde64>` runs the tests under [Intel SDE](https://www.intel.com/content/www/us/en/developer/articles/tool/software-development-emulator.html) as Haswell, Alder Lake, Arrow Lake, Skylake-SP, Ice Lake-SP and Sapphire Rapids. `bash ci/python.sh` checks `scripts/` with ruff, and `reuse lint` the licensing of every file. `bash ci/fuzz.sh setup` installs what the fuzzing needs, the cargo-fuzz that it pins and a standard library that has the address sanitizer in it, and `bash ci/fuzz.sh <seconds> <corpora> <crashes>` fuzzes each parser of `keptone-model`, each decoder of `keptone-host` and the plugins as a host calls them with libFuzzer for that many seconds, on x86-64 Linux, as the CI does for a minute on every push and for half an hour every day. `bash ci/sanitizers.sh` runs the tests that drive the plugins as a host does under LLVM's sanitizers of real-time contexts, of addresses and of threads, on the same system; `bash ci/sanitizers.sh setup` installs the standard libraries that two of them need.

## License

Keptone is free software under the GNU Affero General Public License, version 3 or any later version (`LICENSES/AGPL-3.0-or-later.txt`). Each file names its copyright holder and license in the form of the [REUSE](https://reuse.software/) specification, which `reuse lint` checks.

The repository holds no Yamaha firmware, ROM tables or factory voices (docs/DESIGN.md §14). Yamaha and DX7 are trademarks or registered trademarks of Yamaha Corporation, named here only to say which patches Keptone plays; Keptone is not affiliated with Yamaha. VST is a registered trademark of Steinberg Media Technologies GmbH.
