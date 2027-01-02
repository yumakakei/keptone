<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

# The design of Keptone

Keptone (the name: §14.1) is a six-operator FM synthesizer plugin. It asks what the DX series would be, made today as a plugin with none of its hardware's constraints: it imitates no hardware and is not limited to the DX7, yet it never strays from the clean sound of the DX series. It plays and edits Yamaha DX7 patches and computes them as an **ideal DX7**:

- The continuous-time signal the patch parameters describe, computed in binary64 at the host's sample rate.
- Antialiased.
- Free of the 1983 hardware's quantisation and noise.

It is to offer, in time, the features of the DX7's family as well: two voices layered or split, function data for each voice, supplements of voices, performances, pan, micro tunings, fractional scalings and more tone generators, from the DX1, the TX7, the DX7II, the DX7s and the TX802 (§6.4). It reproduces none of these instruments, the DX7 among them: it computes what their data means, and takes their features as its own.

`docs/MATH.md` defines that signal. This document defines the software around it. `docs/REFERENCES.md` lists the sources.

## 1. Goals and non-goals

### Goals

1. **Clean**: nothing of the signal folds back into the output's band (MATH §10), and what is left, the roundings of binary64 and a controller's steps, is bounded and measured (MATH §16).
2. **Faithful in meaning**: a DX7 patch keeps its envelopes, scaling, modulation, feedback character and algorithm. Hardware *artefacts* go; hardware *laws* stay (MATH §15).
3. **Free**: every behaviour-changing choice is a setting. The defaults suit the main use, playing DX7 patches. Nothing is a hard-coded limit: polyphony, operator count, the length of the output's filter, the work that a voice may take and table sizes are all configurable, bounded only by memory.
4. **Safe**: hostile input (patch files, SysEx, host state, tuning files, events) can never cause memory unsafety, undefined behaviour, a panic on the audio thread, or a non-finite output.
5. **Real-time**: the audio thread never allocates, frees, waits for a lock or makes a system call.
6. **Accurate**:
   - Every kernel meets a stated accuracy contract against a high-precision reference, in every form, whatever the block sizes and the thread timing (MATH §0.2–0.3).
   - No two ways of computing, builds, processors, versions or runs are asked for the same results: neither optimisation nor accuracy is tied to an order of operations, and the more accurate result is the more correct one.
7. **Portable**: Linux, Windows and macOS. CLAP, VST3 and AUv2, and a standalone program after them (§7.2). Linux is the primary platform.
8. **Family-wide**: the features the DX7's family adds to the DX7 (§6.4) are Keptone's own, at the family's level, all of them together if the user wishes. An instrument's data becomes Keptone's, and Keptone's becomes the instrument's again as far as its data can hold it.

### Non-goals

- Reproducing an instrument. Keptone is never a copy of the DX7 or of any of its family: not of their chips (the YM21280/YM21290) and firmware bit for bit, which VDX7 and Plogue OPS7 emulate and which is a different product, nor of their limits, such as their polyphony and their outputs.
- Bundling Yamaha ROMs or factory voices (§14).
- A sampler, effects suite or arpeggiator. Effects belong to the host.
- More outputs than a stereo pair, such as the TX802's individual ones: the host's tracks give them, each with an instance of its own (§6.4).

## 2. What is designed out

The project's analysis of Dexed 1.1.0 and AV Dexed found these classes of defect. Each line names the structural rule that removes it.

| Defect class (example) | Rule here |
| --- | --- |
| Range checks only on some input paths. Dexed clamps cartridge voices, but single-voice SysEx and the legacy state reach the engine raw; an algorithm number ≥ 32 indexes past `algorithms[32]`. | **Parse, don't validate.** Every input becomes a typed `keptone-model` value, whose fields are range types, at exactly one boundary per format. The engine accepts only a `CompiledPatch` built from those types. An out-of-range value cannot be represented. |
| Buffer over-reads. A size check of 156 bytes before reading 162; a legacy blob copied with no length check. | Safe Rust slices in all parsers (`#![forbid(unsafe_code)]` in `keptone-model`). Fuzzing and mutation tests on every format (§12.3). |
| Integer truncation. The parameter-change group bits are truncated to `uint8`, so function parameters land on voice parameters. | `as` conversions are denied by lint (`clippy::as_conversions`); only checked conversions are used. Function parameters are a separate decoded type. |
| Work on the audio thread. Host SysEx triggers some 150 parameter notifications and allocations in `processBlock`. | The audio thread decodes a message into values that are there already, in a time in proportion to its length, and allocates nothing. The main thread does whatever allocates, and tells the host of all that a message changed at once (§5). |
| Data race. The MIDI-input thread writes the active program while the audio thread reads it. | Exactly one writer per object. Ownership moves through queues; nothing is shared and mutable (§5). |
| Engine assumes sanitised data. | The `CompiledPatch` constructor is the only producer, and it is total: every typed input gives a valid compiled patch. |
| Block-rate control (64-sample EG/LFO/pitch steps), 1024-point sine table, Q24 arithmetic. | Per-sample closed forms in binary64 (MATH §0.3, §12). |

## 3. Repository layout

```
Cargo.toml  Cargo.lock  rust-toolchain.toml  rustfmt.toml  clippy.toml  ruff.toml  .cargo/config.toml
REUSE.toml  LICENSE  LICENSES/  README.md  README.ja.md  .gitignore  .gitattributes  .gitmodules
.github/workflows/ci.yml  fuzz.yml  levels.yml  # the CI jobs of §13.2 (fuzz.yml the daily fuzzing, levels.yml the daily
                    tests at every level of instructions), each running a script of ci/
crates/
  mutos-math/         MUTOS's elementary functions, a copy of its crate (docs/DEPENDENCIES.md)
  keptone-kernels/    the inner loops, each a portable form and its kernels in assembly, per architecture (§10)
  keptone-math/       these functions, Kepler, power series, the panels' rule, the output's kernel, the FFT
  keptone-model/      patches, function data, operator graphs, DX7 SysEx/.syx, state format, tuning files
  keptone-engine/     voices, envelopes, LFO, graph, feedback, the output
  keptone-rt/         the queues between the audio thread and the main thread (§5)
  keptone-host/       format-neutral processor: parameter table, event decoding, threads, state
  keptone-clap/       the CLAP plugin: the ABI declared by hand, the entry and the extensions (§7.1)
  keptone-vst3/       the VST 3 plugin, written in the same way (§7.2)
  keptone-auv2/       the Audio Unit, written in the same way, for macOS alone (§7.2)
  keptone-platform/   per-OS windows, input, DPI, surfaces, one file per system (§8.1)
  keptone-render/     scene renderers: cpu (reference), d3d11, metal, vulkan (§8.2)
  keptone-ui/         editor: state, layout, widgets, graph editor, text shaping (docs/UI.md)
  keptone-sys/        operating-system calls declared by hand (time, memory, thread hints, dlopen for MTS-ESP)
  keptone-tools/      CLI: render, rates, bench; to come: syx inspect/convert, replay
conformance/        the patches that the tests render at every rate (MATH §16)
fuzz/
  libfuzzer/        cargo-fuzz crate (outside the workspace)
  dict/  seeds/  regressions/<target>/
bench/baselines.toml
scripts/            Python (ruff-checked): mpmath references, fuzz seeds, conformance patches
ci/                 setup.sh  submodule.sh  clap.sh  vst3.sh  mutos-math.sh  rust.sh  targets.sh  emulated.sh  python.sh  plugins.sh  fuzz.sh  sanitizers.sh
thirdparty/         git submodules, pinned commits, and CORE-MATH's files (§12)
docs/               DESIGN.md  MATH.md  UI.md  REFERENCES.md  VERIFICATION.md  STATE-FORMAT.md  LOAD.md
                    DEPENDENCIES.md
  math/             MATH.md's sections, a file each
  mockups/          editor mockups (HTML, PNG) and their README
assets/themes/      the built-in themes (*.keptone-theme), embedded in keptone-ui
```

## 4. Crates

| Crate | Role | `unsafe` | Depends on |
| --- | --- | --- | --- |
| mutos-math | MUTOS's elementary functions (MATH §12), held here as MUTOS has them (`docs/DEPENDENCIES.md`): at one value in plain Rust, and at many by kernels in assembly, a module for each architecture. A level of instructions is a value that only a processor with it gives, so that who holds one may run its kernels. | where it asks for the processor's features, and in the kernels' modules | — |
| keptone-kernels | The inner loops of keptone-math and keptone-engine (§10.4): each in its portable form, and where a measurement shows that it gains by them, as kernels in assembly, a module for each architecture (§10.2); and the level of instructions in effect, the best that mutos-math finds on the processor at hand or the one that `KEPTONE_ISA` names. Each call into assembly is one `unsafe` block whose comment says what was checked. | in the kernels' modules | mutos-math |
| keptone-math | The numerical methods of MATH §9, §11 and §12 in plain Rust, binary64 with `mul_add`: mutos-math's functions, which the other crates take from here, sinc, the solver of Kepler's equation, power series, the panels' rule, the output's kernel and the discrete Fourier transforms; the lesser and the greater of two numbers (MATH §0.2); and the room that a preparation takes (§5). | forbid | mutos-math, keptone-kernels |
| keptone-model | Typed patch model, every number any finite binary64 (MATH §0.5); the operator graph, of any number of operators, with the DX7's 32 algorithms as graphs (MATH §8); DX7 codecs (1-voice, 32-voice packed, the DX7II's supplements, performances, system set-up, micro tunings and fractional scalings, the TX802's performances and system set-up, the DX1's and the TX7's performances, the performances and the system set-ups kept as their bytes came as well, what they give the parts and what the parts give back (§11.7), parameter change incl. function group 2, the DX7's panel switches, the DX7II's switch remote and supplements, and the TX7's changes, request messages); parts and patches as Keptone plays them, the settings of MATH §17, and the parameters' stable IDs and names (§7.4); native state (docs/STATE-FORMAT.md); `.scl` and `.kbm`. | forbid | keptone-math (checksums need nothing else) |
| keptone-engine | MATH §1–§14, parts among them (§6.4). Owns no threads and allocates only in `prepare()`. | forbid | keptone-math, keptone-kernels, keptone-model |
| keptone-rt | A bounded ring of one producer and one consumer, a bounded queue of any number of producers, and a mailbox in which the latest value wins, their slots allocated beforehand (§5). | forbid | std |
| keptone-host | The processor of every format's plugin: its main and its audio half (§5), the parameter table, event decoding (the formats' events, MIDI 1.0, MIDI 2.0 UMP, SysEx), the parts' channels, the family's performances and system set-ups as parts (§6.4), state save/load. | forbid | engine, math, model, rt, sys |
| keptone-clap | `#[repr(C)]` declarations of the CLAP structs and function tables, written by hand from `thirdparty/clap`; the entry, factory and extensions. | yes (FFI) | host, engine, model, rt |
| keptone-vst3 | The same for VST 3, from its C API in `thirdparty/vst3_c_api`: the factory, and one object that is the component, its processor and its controller. | yes (FFI) | host, engine, math, model, rt |
| keptone-auv2 | The same for Audio Units, from AudioToolbox's C API: the component's factory and its table of functions, the function of each selector, and an instance with its properties, its parameters' values and what waits before a render. A plugin on macOS alone, and tested on every system. | yes (FFI) | host, engine, math, model, rt, sys |
| keptone-platform | `win32.rs`, `appkit.rs`, `x11.rs`, `wayland.rs`: window creation as a child of the host's window (or floating), input, DPI, surfaces, timers. System functions are declared by hand. | yes (FFI) | sys |
| keptone-render | The scene type and one backend per file: `cpu.rs` (reference rasteriser), `d3d11.rs`, `metal.rs`, `vulkan.rs`; shaders per backend; device sharing and fallback (§8.2–8.4). | yes, in backend files only | platform |
| keptone-ui | Editor state, layout, widgets, the algorithm graph editor, undo, text via FreeType + HarfBuzz (C, submodules). Builds scenes; never touches a GPU API. | forbid except a `text` FFI module | render (scene type), host (read-only views) |
| keptone-sys | OS calls the others need, declared by hand (no `libc`, `windows-sys` or `objc2` crates), as in kiral-sys. | yes | std |
| keptone-tools | Offline renderer (WAV/f64), the measures between two rates' renders and of zipper noise, `.syx` tools, benchmarks, regression replay. | forbid | engine, math, model |

The lints follow kiral and JPEG-Unround exactly: `unsafe_op_in_unsafe_fn = forbid`, `missing_docs`, `missing_debug_implementations` and `unused_qualifications` denied, clippy `pedantic` denied, and `undocumented_unsafe_blocks`, `multiple_unsafe_ops_per_block`, `cast_lossless` and `as_conversions` denied. A crate that needs no `unsafe` forbids it in its root. In keptone-engine and keptone-tools, clippy's `disallowed-methods` refuses f64's elementary functions (`ln`, `log2`, `exp`, `exp2`, `powf`, `powi`, `sin`, `cos` and the rest), which call the system's libm: they take keptone-math's (MATH §12). In every crate it refuses f64's and f32's `min` and `max`, which may give either zero where +0 and −0 meet [RUST-F64]: a crate takes keptone-math's `MinMax`, which orders −0 below +0, or compares where it does not depend on keptone-math (MATH §0.2).

## 5. Threads and data flow

```
            main thread                                    audio thread (process)
  host ───► the state, its names and texts,                parameters, notes, MIDI and SysEx, ◄─── host
            the settings, engines prepared                 each applied at its own sample
  editor ─► commands ───────────── ring ─────────────────► taken at a block's first sample
            a state's values ───── mailbox ──────────────► the latest alone, exchanged there
                                                           for those in use
            answers to requests ── ring ─────────────────► sent to the host with a block
                                                           engine.render(..)
            values to show, to save ◄─ mailbox ─────────── the parts' values, the latest alone
            answers and reports ◄───── ring ────────────── the SysEx as it came
            dropped ◄───────────────── ring ────────────── the answers sent
```

- **Everything has one owner.** While the plugin is active, the audio thread owns what sounds: the engine, and the values of every part, typed (`keptone_model::part::Part`). The main thread owns the rest: the settings, the names, the tuning's files, the memories as they are saved. While the plugin is not active, the main thread owns it all. Ownership moves through the queues below, and nothing is shared and mutable.
- **What the host sends acts at its own sample.** Changes of parameters, notes, MIDI and system-exclusive messages reach the audio thread inside `process`. It decodes each there and applies it at its sample (MATH §0.3), allocating nothing and in a time in proportion to the event's length: it sets the value in the typed part and compiles the part again into room that is there already (§6.1), once for all that one sample changes. The dump of a voice acts so too. A host that renders offline passes seconds of music in the time that the main thread takes to answer, so that a dump decoded there would act late, and at another sample each time. What comes at a block's end, or in a call without samples, acts at the instant at which the next block begins.
- **What the main thread sends acts at a block's first sample.** An edit in the editor or a state that the host loads has no instant of its own in the music. The audio thread takes it at the first sample of the block in which it finds it, and that is the instant at which it enters the engine's input (MATH §0.3). An edit goes through a ring of commands. A state goes through a mailbox that keeps the latest alone, with its values and its tuning, both made on the main thread: the audio thread's next call, a block or a flush of parameters, takes it whatever else waits there, so that what comes with that call changes the state's values and is not lost with those before them. The values that it replaces stay in the mailbox's slot, over which the main thread writes the next state, freeing them there. An answer to a dump request goes through a ring, which only a block can empty, since only a block can give the host a message; its memory goes back through another to be freed on the main thread.
- **When the plugin sleeps.** A host that is told so calls it no more until there is a message for it. It is told so once nothing sounds, the engine has taken all that came, and every line on which a number goes to a new value (MATH §0.8, §7.1) has ended, so that the note that wakes the plugin finds everything where it was sent. A line that a flush of parameters starts has no samples to go along: until it has ended, the plugin asks for blocks (`clap_host.request_process`). The samples for which it slept go by in the engine as well, where the host counts them (`clap_process.steady_time`), so that the LFOs that no key starts anew, their random values, the oscillators and the glides of silent voices are where blocks of silence would have taken them, and the output is the same whether a host lets the plugin sleep or not.
- **What comes back.** At the end of a block in which a value changed, the audio thread leaves a copy of its values in a mailbox that keeps the latest alone, so that nothing is lost where the main thread seldom looks. Each state that the main thread gives comes with a mailbox of its own, whose slots have room for all that the state's memories may come to hold, so that a copy never is of values older than the state. The texts of the names stay with the main thread. What the audio thread keeps beside each patch says whose name it has, of those with which the values were given, and which characters messages have written over it, so that a program change and a dump take the names with them, as exactly as the values. System-exclusive messages come back through a ring as they came, for what the main thread makes of them: the answers to dump requests and the reports of §11.2. The ring has room for `syx.report_bytes`, and for one request whatever that says; where it is full, a message is passed over by the main thread, which says so, and what it did to the values stands. The messages that come in packets (§7.5) are put together in as much room, and one that finds none there is not read at all, which the main thread says too. The editor's view of what sounds, the voices, their levels and the meters, comes back as the values do (M8b).
- **The queues need no `unsafe`** (`keptone-rt`). Their slots are `Mutex`es, allocated beforehand, and atomics say which slots are whose, so that no two threads ever reach for the same slot. The audio thread takes a slot by `try_lock` alone, which so never fails, never waits and never calls the system; were it to fail, the slot would count as full, or as empty. A full queue is reported, never waited on. A host of Audio Units sends from any thread, the one that renders among them (§7.2), by a queue of many producers: each is given the number of its slot, or of several in a row, by one exchange of an atomic count, and the consumer stops at a slot that its producer has yet to fill.
- **A host that breaks the rules of threads** meets an error, never undefined behaviour. Each half of the processor lies in a `Mutex` of its own, which every call takes by `try_lock`: where two threads call the audio half at once, which no format allows, the second is refused. Of an Audio Unit a host may call most functions from any thread, and there the instance has its callers take turns, all but the render (§7.2).
- **What an activation fixes.** Every setting but the two that have host parameters (§7.4) is fixed while the plugin is active, those that size the engine's memory (the voices, the parts, the operators and their like), the one that fixes the output's kernel and with it its latency (MATH §11.1), and the rest as well, so that no law of MATH has to say how it goes on from one setting to another in the middle of a note. A change asks the host to deactivate the plugin and to activate it again (`clap_host.request_restart`), and holds from then on; an Audio Unit, which has no such word, does so by itself.
- **Preparing.** The main thread prepares an engine as the host activates the plugin, where every format lets a plugin allocate. Every table and voice takes its room in one place (`keptone_math::room`), which counts it against the memory that the system says is available (`keptone_sys::memory`), and the first of the voices shows what all of them would take. A configuration that needs more is so refused by name before it has written that memory, which some systems grant to whoever asks and then end the process that uses it: a state that asks for a million voices leaves the plugin silent and the host running.

## 6. The engine

### 6.1 Compile step

`CompiledPatch::new(&Patch, &Function, &Configuration) -> CompiledPatch` is total: a part's patch, its function data and the engine's configuration, the settings it takes typed, which the engine checks when it is prepared and refuses by name where M3 does not compute them (§16). A patch is what a part plays (§6.4): a DX7 voice, with the DX7II's supplement and fractional scaling where it has them. Each part's patch is compiled by itself, with the part's own parameters, so that a change to one part recompiles that part alone. The audio thread compiles a change where it arrives (§5), into room that the part was given when the engine was prepared, and allocates nothing: `compile::Compiler` holds the plan of each of the 32 algorithms, made then, so that a compile computes the numbers of a part and copies a plan, whatever has changed.

- What depends on the patch alone, a table's value or a law's, is resolved into binary64 coefficients; what depends on a note, its key and its velocity, at the note's key-on.
- The algorithm graph is reduced to SCCs and an evaluation order (MATH §8.2).

### 6.2 Render loop (audio thread)

The output is the integral of a signal in continuous time (MATH §11), and the engine takes the time in quanta of no more than `engine.quantum_s`, 0.8 ms by default, whatever the host's blocks: 32 samples at 44.1 and 48 kHz, and at a multiple of these rates as many times more (MATH §11.1), so that a higher rate asks for more nodes and more outputs, but not for the laws to be worked out more often. Until a quantum's last sample has come its events are taken as they come, each at its sample; then every voice is taken to the quantum's end and its outputs are given, as many as it has samples, that are whole from then on, a latency after the instants that they stand for.

Two voices have nothing to do with each other but the sum that they enter. So each is taken only as far as something asks for it: an event takes on to its instant the voices that it reaches, and an event that starts or steals a note takes all of them, as the allocation looks at them (MATH §13.2). Everything else waits for the quantum's end.

The events of a block come with it, each at its sample; or the engine asks its caller for those of the block's first sample, each once the one before it has acted (`engine::Player`). The processor renders so, a block from each sample at which a host's events lie to the next: it makes each event from the host's as it is asked for, so that nothing has to hold them, however many a host sends at one sample.

1. A voice is cut into **stretches**, each as far as none of its laws changes its form, and over a stretch each operator's phase and gain, each loop's κ and what scales the voice's output are power series in time (MATH §11.3). What moves the pitch is worked out once for the operators in the ratio mode and once for those in the fixed mode. A stretch in which nothing moves but the phases and the envelopes is what most of a note is made of, and costs a few series.
2. The stretch is cut into **panels** of 8 to 128 nodes, for each part of the graph that hears nothing of the others by itself, as long as a bound of what their rule leaves out allows (MATH §11.2): the voice keeps how many turns of its fastest carrier its last panels came over, and while its laws are at rest the panel itself. At a panel's nodes the operators are evaluated in the order of the graph's components, each at all of them at once, so that the values lie side by side in the processor's vectors, 4 of them on AVX2, 8 on AVX-512, 2 on NEON (§10.2); the operators on and above a loop that lags, that runs through several operators or that comes near to a gain of 1 come from its flow (MATH §9.5).
3. The carriers' sum at each node, scaled by the volumes, the fades and the output's gain, is spread onto one grid of 4 points a sample, which every voice adds to; voices whose panels are the same, as those of a quantum without a corner are, are spread together. The outputs are then sums over the grid, all of a quantum's taken together (MATH §12.9): their cost does not grow with the voices, and grows with the host's rate and not with its square.

What does not sound costs nothing (MATH §13.4). A slot whose voice's note has ended takes no part in the loop until an event changes it, so that the loop's work grows with the voices that sound and not with `voice.count`; and while no voice sounds and the grid holds 0, the loop passes over the samples up to the next event at once.

A panel's result meets its bounds of error whatever its length and wherever the events cut the time. At the nodes the vectors hold one voice and not several: one voice gains by them what sixteen do, and no voice waits for another's corner.

The steps of the loops' flow are the one thing that is worked out for several voices at once. Each term of a step's series waits for the one before it, so that over one loop the vectors would be all but idle, while those of eight loops fill them and take about twice as long together as one does. So up to eight voices are under way at a time, each with a desk (`voice::Desk`) that holds its stretch's laws and its flow's steps. A voice whose panels have come to where its steps end waits. Once every voice that is under way waits, all of them take steps side by side, those whose loops are alike together, each from its own instant, with its own pitches, gains and lag and as long as its own terms let it be (`graph::evaluation::flow::abreast`); and as soon as one of them has all that its stretch asks for, or that it has room for, it goes on with its panels. A voice that has come to where it is to go leaves its desk to the next. Those that asked for the most in the last quantum go first, so that the others fill the places beside them. In what order the voices' panels come to the grid is therefore not fixed; each order gives the sum within the same bound (MATH §14).

### 6.3 Determinism

Nothing in the engine reads time, thread identity or the address of an allocation, and everything it does happens at an instant that its input determines (MATH §0.3). Random values are SplitMix64's outputs read at counters, in streams of each part's own (MATH §6.3), so that a value needs no history and no part's values depend on another's.

### 6.4 Parts and the family

The DX7's family adds to the DX7 what a second voice, performances and more tone generators give. Keptone takes those of its features that suit a plugin, as its own: it never reproduces the instruments, and leaves to the host what a host does better, such as outputs beyond a stereo pair (§1). Its engine is built for them from the start: it plays **parts** (MATH §13.5).

- The family is the DX7's, of six operators: the DX7, the TX7, the DX1, the DX5, which has the DX1's two sides and its data, the DX7II, the DX7s and the TX802. The four-operator instruments of the time are not of it. The eight waveforms of the TX81Z and the instruments after it would leave the feedback's equation, which is the sine's (MATH §9). The envelopes of all of them, those of the DX21, the DX27 and the DX100, which have the sine alone, among them, follow a law of attack, two decays and release, not MATH §4's rates and levels. A graph of four operators remains the user's to make (MATH §8.4).
- A part plays one patch on the notes it takes: those of its MIDI channel, or of every channel, within its range of keys and through its key filter, shifted by its note shift. It has its own detune, volume, tuning (§11.4), note limit, alternate group and function data, whose place a supplement in its patch takes as the DX7II's does (MATH §13.5), and its pan, its place in the stereo output (MATH §14).
- Every part takes its voices from one pool of `voice.count` (MATH §13.1), into slots of its own that keep what its notes leave (MATH §13.2), each voice taken by itself between two events, whatever its part (§6.2). A note that two parts take starts a voice in each: the parts are layered.
- `part.count`, default 2, the A and B of the DX1 and the DX7II, is fixed at activation (§5). Two parts layer or split one performance within one instance, which parts alone can do; more instruments on more channels, as the TX802's, are another instance on another track, or a larger `part.count`. With the first part alone on, as it is by default, the engine is the DX7's as MATH writes it.
- Parts are Keptone's own, and the native state holds them, binary64 like every value (§11.1). An instrument's performance and system set-up are a way in and out, for compatibility, as `.syx` is for a voice (§11.2): they read into parts as far as Keptone's features take them, and what those do not take is kept with the parts as it came, so that the parts become the instrument's data again byte for byte; what parts hold that the instrument's data cannot is reported, as the writers of §11.2 report it. How they become parts and come back is §11.7. What each instrument's data have for the parts:

| Instrument | Parts | What its data gives them |
| --- | --- | --- |
| DX7 | one | the function data (MATH §7) |
| TX7 | one | the function data of each of its voices, and of those of a DX7 played with it, which its function memories hold [TX7-MANUAL] |
| DX1, DX5 | two, A and B | single, dual or split, the split point and the dual detune; each side's channel, function data, key shift, output attenuation, and sustain and portamento pedals; its outputs A, B and P, read as pans; and on the DX1 each operator's sensitivity to the pressure of a single key [DX1-MANUAL] [DX1-SERVICE] [DX5-FORMAT] |
| DX7II | two, A and B | single, dual or split, the split point, the dual detune, the balance and the total volume; each side's channel, note shift, sustain, foot switch and sliders; the micro tuning, the key filter and the pan; each voice's supplement and fractional scaling [DX7II-MANUAL] |
| DX7s | one | the DX7II's, for one voice [DX7S-MANUAL] |
| TX802 | one to eight | each instrument's tone generators, two notes each, as a note limit; its channel, keys, note shift, detune, volume, outputs I and II read as a pan, micro tuning, EG forced damp and alternate assign; the tables of program and control changes [TX802-MANUAL] [TX802-SYSEX] |

- What belongs to the whole of Keptone rather than to a part is its **system set-up**: the master tune (MATH §2.4), whether its memories are protected, what program changes select, and which block of the memory of voices a dump of 32 is for (§11.2, §11.7). It is Keptone's own, as the parts are, and an instrument's system set-up reads into it and into the parts as a performance reads into the parts.
- No setting ties Keptone to one instrument; what it does follows from the data. A message's format says whose data it holds, and a panel switch's number whose panel it presses. A performance becomes the parts that its own data say, and a program change selects what the system set-up says, on the channel that it says (§11.7). An instrument is named only where data leaves Keptone for it: a writer, or the librarian sending to an instrument connected to it (§11.2), is told which instrument's data to write. The one message whose meaning depends on its sender, the operator select, which the TX7 numbers from OP6 and the DX7II from OP1, is read only from an instrument the librarian knows to be connected, and is otherwise kept and passed over (§11.2).
- What the features do to the sound, a supplement's, a fractional scaling's and a pan's among them, is written in MATH as Keptone's own with the milestones that give it (§16), keeping what a voice's data means (§1). Until then a part plays its patch as a DX7 voice, its supplement and fractional scaling held but not heard.

## 7. Plugin formats

Every format is a crate of its own, in Rust, over one processor. `keptone-host` knows no format; each format's crate declares its ABI by hand (`#[repr(C)]`, `extern "C"`), following kiral's practice of declaring foreign functions itself, and carries what the host and the processor say to each other. One language and one toolchain build every format, and nothing stands between a host and the processor that would have to say one format in another's terms.

A test of each of these crates keeps its declarations true to the format's own headers: it writes the size, the alignment and the offsets of every structure, as Rust lays it out, into a C23 program of `static_assert`s, which Clang compiles against those headers. The two can never drift.

### 7.1 CLAP

`keptone-clap` declares the ABI of the headers in `thirdparty/clap` [CLAP]. The extensions implemented:

- params (with modulation per note), state, and note-ports (the dialects of CLAP, MIDI 1.0, MPE and MIDI 2.0), whose channels, MIDI 2.0's groups among them, reach the parts that receive them (§6.4);
- audio-ports with `CLAP_AUDIO_PORT_SUPPORTS_64BITS` and `CLAP_AUDIO_PORT_PREFERS_64BITS`: one output port, stereo, or mono as `output.channels` says (MATH §14);
- latency (the output's, $`N_{\mathrm{lat}}`$ host samples, MATH §11.1), tail, voice-info and thread-check; gui (§8), with timer-support and posix-fd-support where the platform layer needs them; and preset-load and state-context with the library (M8b).

Two extensions are left out. The mode of render tells a plugin whether the host renders in real time: Keptone computes its output by the same laws, within the same bounds of error, either way (MATH §0.2), and the extension's header asks a plugin that the mode does not change not to implement it [CLAP]. And note-name names keys, which Keptone does not.

### 7.2 VST3 and AUv2

`keptone-vst3` (M6a) takes its declarations from Steinberg's C API of VST 3 [VST3-C-API], one header that holds every interface as a table of functions, with its identifier and its structures. `keptone-auv2` (M6b) takes them from AudioToolbox's C API [AUDIO-UNIT], where a plugin is a table of three functions, the last of which gives the function of each selector. Both come after the CLAP plugin, over a processor that it has already put to the test, and make the same sound from the same state. What differs is what a host of each format can say, and how finely:

| | CLAP | VST3 | AUv2 |
| --- | --- | --- | --- |
| a parameter's value | binary64 on its scale | binary64 from 0 to 1 | binary32 on its scale |
| how it goes from one to the next | not said | straight lines | at once, or in straight lines |
| modulation of single notes | yes | no | no |
| expressions of single notes | yes | yes | as MPE or MIDI 2.0 |
| MIDI's controllers | as MIDI | as changes of parameters | as MIDI |
| the output | binary64 or binary32 | the same | the same |

What a format cannot say Keptone does not make up. Where one has less than binary64, it is rounded once, at the format's edge.

**VST3.**

- **One object** is the component, its processor and its controller. Steinberg's usual form has two, which a host may keep in two processes and which then tell each other of every value. Keptone's values move by its messages and its program changes too (§5), and with one object they have one owner in every format; a host that would part the two is not served.
- **A host's curve.** A parameter's automation comes as points, and the curve goes from each to the next in a straight line [VST3-CHANGES]. The engine takes every such line as it is, from one point's instant to the other's (MATH §0.8), so that a note follows the curve and not steps of it, however long the host's blocks are. The first line of a block begins at the last sample of the block before, which has been rendered by then: so the engine runs one sample behind the host, and the host is told of one sample more of latency. A jump of the curve is a new value that comes at once, and goes to the notes that sound over `control.glide_s` as any other; so does a knob that the user turns, which hosts send as such jumps. A jump is a line of one sample that is more than sixteen times as steep as the curve before it and after it. At a block's last sample, where the host has not said yet how the curve goes on, it is one that is so much steeper than what came before and goes at least 1/1024 of the parameter's way. A curve that a host gives sample by sample has lines as short, but they are as steep as each other. What takes whole values alone has each at its point.
- **Values.** A number goes from 0 to 1 as it goes from one end of its scale to the other, so that a line of the host's is one of the parameter's. The value $`n`$ of a parameter that takes the whole values 0 to $`N`$ is $`n/N`$ to the host, and a host's $`x`$ means $`\mathrm{min}(N, \lfloor x(N + 1)\rfloor)`$ [VST3-PARAMETERS]. A number of the host's that is the one that it was given changes nothing, so that no value moves by the rounding of the way there and back; and beyond the scale's end it is as §7.4 has it. The identifiers are those of §7.4, and a parameter's path becomes the units under which a host shows it.
- **MIDI's controllers** reach a VST3 plugin as changes of parameters, which the plugin names for each when the host asks. Each of the 16 channels so has one for each of the 128 controllers, for its pressure and for its bend, 2080 in the area 7 of the identifiers, which no host automates; and those that say what MIDI 2.0's registered controllers do have theirs as well. What comes goes to the decoder of §7.5 as a position in binary64, and along the host's lines where it comes in lines, so that nothing takes it back to steps of seven bits. The parts that receive the channel where a line begins follow it to its end, or to where another line begins that moves the same, such as one of a second channel that a part receives as well. Of the part's own parameter that it moves (§7.4) the host is told where the line reaches the value.
- **An exception for hosts that draw no curve.** The format has a host give a jump as two points, the value until then and the new one at the next sample, and a curve that rests a point where it begins to move, unless that is where a block begins [VST3-CHANGES]. Hosts made with JUCE, Ardour and the sample host of Steinberg's own SDK give a controller of MIDI's one point for each of its messages, at the message's sample, and none before it [JUCE-VST3] [ARDOUR-VST3] [VST3-AUDIOHOST]. Read as the format has it, that is a line from the block's start, which begins up to a whole block before the message came. So where a controller that rests has its first point in the midst of a block, at another value, the points that it has there are taken for messages: each is a new position at its own sample, to which the notes go as they do in the CLAP plugin. Everything else is read as the format has it. A curve that keeps to the format is taken for messages only where it begins to move exactly where a block does and turns within that block.
- **Programs.** Each channel has a parameter that selects one, which no host automates either [VST3-PARAMETERS], and whose list holds the names of the memory of voices, or of that of performances where `system.program_select` has a program change select from it (§11.7).
- **Notes** have their identifiers and their expressions (§7.3): volume, tuning, vibrato, expression and brightness by the standard's types, and pressure by the pressure of a note's key and by a type of Keptone's own. A keyboard that says where a finger is has its way across tune the note, its way up and down move the brightness, and its pressure the pressure. System-exclusive messages come and go as events, whose bytes some hosts give without the 0xF0 and the 0xF7 at their ends: Keptone reads them either way and sends them whole.
- **Asking for the main thread.** The audio half has news for the main one: values that a message has moved, a request to answer (§5). A VST3 plugin has no call that asks for the main thread. So the processor gives the host a change of a parameter of its own, which the host may only read; the host tells the controller of it on the main thread, and there the main half does what waits, as it does whenever the host gives it a value or a state there.
- **Audio and state.** One output, as the CLAP plugin has it, in binary64 or in binary32 as the host asks. Where a host has not called it for a while, its continuous count of samples says for how long, if it has one, and these go by in the engine (§5). The component's state is the native one (§11.1), and the controller has none of its own.
- VST 3 is under the MIT license since its version 3.8 [VST3-MIT], and the header of its C API under the terms of the BSD 3-clause license: both go with the AGPL.

**AUv2.** The Audio Unit is an instrument of version 2 of the interface [AUDIO-UNIT], for macOS alone. What needs the system, CoreFoundation's objects and what the host's listeners are told, lies in files of its own, so that everything else is tested on every system.

- **A value** is a binary32 on the parameter's scale. The host reads the nearest to the one that sounds, and giving it back changes nothing. It sets and reads values on any thread and at any time, and what it sets it reads at once, whether a render has taken it or not. So each parameter has a cell, one atomic word with the value and, until a render has taken it, the frame at which it acts. What the parameter has come to after a render, by the host's word or by a message, the render writes there itself. A state that is saved takes from the cells what no render has taken yet. One that is loaded replaces all of it. It has a number, in the cells as with the values that go to the audio thread, so that a value which the host sets over one of the new state's, while that is on its way, acts on it too. Of several values that the host sets for one parameter before a render, each at a later frame than the one before it, the earlier ones go to the render by the queue below. The identifiers are those of §7.4, and each path is a clump, under which a host shows its parameters.
- **A line.** The events of a ramp belong to one render: a host gives a ramp that goes on for longer again with each render, whole, with a start that lies before the render [AUDIO-UNIT]. Each render takes the piece that lies in it, from the value at its first frame there to the one at its last. The pieces make one line, however the host cuts its renders (MATH §0.8), which ends where the host gives no more of it. Where the parameter is elsewhere as a line begins, it goes to the line's first value as to any new one, while the line goes on. What takes whole values alone has a line's last value at the line's end.
- **What comes before a render.** An Audio Unit is given no list of events with a render. Messages of MIDI 1.0's, packets of MIDI 2.0's, system-exclusive messages, notes that the interface starts by a pitch with a fraction, and the word to forget what sounds come by calls of their own, on any thread, most of them with a frame of the next render. They wait in a queue of many producers (§5), which the render empties. A value that the host sets acts at its frame though the host is shown that one already, since a message of the same render may have moved it by then. Of what acts at one frame the values come first, then the lines, and then the rest in the order in which it was said. A caller for whose word there is no room is told so, and the next render forgets what sounds, as the end of a note may be among what was lost.
- **The threads.** What goes by the cells and by the queue waits for nobody, and nor does the render. Everything else that a host calls takes turns behind one lock, which nobody has while a function of the host's is called. The main thread takes the engine down or up once no render is under way, and a render that comes meanwhile gives silence.
- **Asking for the main thread.** An Audio Unit has no word for it either. A timer of the main thread's run loop looks thirty times a second at a flag that the render sets. Of what a message of MIDI's moves the host's listeners are told by the render itself, as the interface allows. The rest waits for the timer: the answers to requests, the word that a dump has changed many values, and properties that are others. Of a state that the host sets its listeners are told what else is another with it, such as the preset's name, and not that the values are: whoever sets a state reads them anew, as an Audio Unit made on Apple's own class says nothing of them either [AUDIO-UNIT-SDK]. A word that tells nothing new does harm there, since hosts made with JUCE keep the values by what they are told, on the main thread and after the fact, so that one which comes late takes the place of a later one [JUCE-AU]. Where a state has other settings of those that an activation fixes (§5), the instance takes its engine down and up by itself, and tells the host which of its properties have changed, such as the latency.
- **Audio, MIDI out and state.** One output, of a buffer for each channel, in binary32, or in binary64 where the host asks. Dumps go out during a render by the interface's output of MIDI, each whole. The whole of an instance is a dictionary, as the format has it: the component's codes, the preset's name, and under `keptone-state` the text of the native state (§11.1).

The CI validates both with pluginval [PLUGINVAL], which holds Steinberg's validator for VST3, and the Audio Unit with `auval`, as it does the CLAP plugin with clap-validator.

**Alternative (not taken):** [CLAP-WRAPPER], which makes both, and a standalone program, of a CLAP plugin. It handles the particularities of many hosts already, which the two crates have to find and handle themselves. It would also bring C++, CMake and two SDKs, and pass every event, parameter and message through a translation from one format into another.

A standalone program needs what a host gives a plugin, the audio and MIDI devices of each system and a window of its own, and comes later (M10).

LV2: not planned (CLAP and VST3 cover the Linux hosts in use). AAX: no. AUv3: only if iOS needs it. Its parameters are binary32 as AUv2's are, its unit is a class of Objective-C in an extension of an application, and macOS lets hosts of either version play a unit of the other.

### 7.3 Expression

- What is addressed to one note, the note expressions of the formats, the messages of an MPE zone's member channels and MIDI 2.0's per-note messages (§7.5), moves that note's own positions of the DX7's four controllers (MATH §7.1). The patch then says what a touch does to its sound, by the ranges and the assignments of its function data, as it does for the instrument's wheel and pedals, and no law is added to the DX7's:

| Expression | What it moves | Setting |
| --- | --- | --- |
| pressure | the note's aftertouch | `expression.pressure` |
| brightness | the note's foot controller | `expression.brightness` |
| vibrato | the note's modulation wheel | `expression.vibrato` |
| expression | the note's breath controller | `expression.expression` |
| modulation and breath, MIDI 2.0's | the note's modulation wheel and its breath controller | |
| tuning | the note's per-note pitch (MATH §2.1) | |
| pitch, MIDI 2.0's | the note's pitch in the place of its key's (MATH §2.1) | |
| volume | the note's volume, a factor of its voices' output (MATH §14) | |
| pan | the note's place in the output, with the parts' pans (M9b) | |

- Each of the four settings names the controller that its expression moves, one of the four or `none`; the positions that two of them give the same controller add.
- What a note has of its own, its expressions and the amounts of its modulation (§7.4), is kept from its start to its end (MATH §13.3), since a mono part may hold its key in silence and sound it later, for as many notes at once as `expression.notes` says. A note beyond them sounds, and has nothing of its own.
- Per-note pitch is a real number of semitones added to a note's pitch, or of keys added to its note before the tuning, as `tuning.modulation` says (MATH §2.1).
- A part that receives an MPE zone takes the notes of all of its channels (§6.4, §7.5).

### 7.4 Parameters

- **What has a host parameter.** Each part has one for each of its voice's parameters (151: the DX7's 145 and the six operators' switches), its function data's (22), its supplement's (50), its own (10, MATH §13.5) and where its controllers stand (9: the DX7's four, the bend, the two pedals, the volume and the expression, MATH §7.1, §14), so that a host moves in binary64 what the messages of a channel move in their steps: 242 (`keptone_model::id::PartParameter`). Three more belong to no part: the settings `output.gain` and `tuning.a4_hz`, and the master tune of the system set-up (MATH §2.4), three numbers that a player moves while notes sound. The other settings have none: a change of one asks the host to activate the plugin again, and the engine is prepared anew with it (§5). A voice's name, a fractional scaling's 246 bytes and a micro tuning's 128 keys are data, edited in the editor and by their parameter changes, not host parameters.
- **What the host is told of it.** A number's range is its scale, anywhere in which the host may set it; an integer is itself, an enumeration's names are counted from 0 in the order of docs/STATE-FORMAT.md, and a switch is 0 or 1. Where a number has no scale of an instrument's, the host is given a range that suits a control: 0 to 128 for `part.note_limit`, 0 to 2 for `output.gain`, 400 to 480 Hz for `tuning.a4_hz` and −100 to 100 cents for the master tune. A parameter has a path, its part and its place, and a name that says enough by itself, since some hosts show no path: `Part 1/OP6/EG` and `OP6 EG rate 1`, with the part's number before the name from the second part on, `2: OP6 EG rate 1`. Both are made of the words of the name that never changes. The parameters of a supplement are hidden where the part's patch has none: each then stands at the least of its values, and takes none.
- **Its text** is the value in the steps of its scale, with three decimals at most, or an enumeration's name; beside the number stands what the instruments' displays show in its place, where they do: a key's name for the break point, the transposition and the ends of a part's keys, `39 (C3)`, the detune about 0, `10 (+3)`, and a channel's number from 1, `0 (channel 1)`. A text is read as the number that it begins with, or as such a key's or an enumeration's name. A value's text reads back as a value of the same text.
- **Beyond the scale** (MATH §0.5) a host has no place for a value, and is given the scale's end nearer to it. While the value lies beyond that end, a change to the end itself is the host's own number come back, as some hosts write back what they were given when a project opens, and changes nothing; any other value that the host sets is taken. The editor and the state hold the value itself.
- **Whole values.** Of a number between two values of a parameter that takes whole ones alone, an enumeration, a switch, a channel or a key, a host means the integer part, as CLAP defines the value of a stepped parameter [CLAP]; the next one where the number falls at most 2⁻¹⁰ short of it, by which a host's own roundings may miss a whole number. The text of such a number is that of the value for which it is taken.
- **Modulation** adds to a number, and may take it beyond its scale. Where the host addresses it to the whole of a part, every note of the part takes it. Where it addresses it to notes, those take it in the place of the part's, which it includes, as CLAP has it [CLAP]: such a note plays a compiled patch of its own, the part's with the note's amounts added. A note can so take its own modulation of every number of its voice, the LFO's speed and delay among them where `lfo.scope = voice` gives it an LFO of its own (MATH §6.5). The numbers of the function data, of the part itself and of no part belong to every note, and are modulated as a whole. The engine asks for what a note has of its own, its patch, its per-note pitch, its positions and its volume (§7.3; `engine::Player`), as a voice begins to play it, so that what comes at the note's own sample belongs to its start (MATH §0.3), a mono part's keys among them that sound again; it asks for the patch again where an event says that it has changed and where the note's part takes a new patch; and it copies the patch into room that each voice's slot has had since the engine was prepared. The state keeps the values without their modulation.
- **A new value while notes sound.** A value that the host sets, that a message changes or that is modulated goes to the notes that sound in a straight line, and to those that start after it at once (MATH §0.8): the engine is given the part compiled again as new values of it, and with them, where a format has a host's curves come as lines, the samples over which each is reached, so that every note follows the curve (`engine::Event::over`). What the host sets or modulates at the sample of a note's start comes before the note, wherever the host has it among that sample's events, so that the note starts with it (MATH §0.3); only what follows a message that may change values itself keeps its place after that message, and a controller's position its own among the notes, as a pedal's. A program change, the dump of a voice, a performance and a state give it as another patch, with whatever else changes at the same sample, which those notes play at once.
- **What else changes a value**, MIDI, a system-exclusive message or the editor, the host is told: of one value, by an event at its sample, marked as not to be recorded where a message made it, since the host records the message already; of the many that a dump or a state brings, all at once, from the main thread.
- Every parameter that is a number takes any finite binary64 (`keptone_model::voice::Value`, MATH §0.5): a value on the instrument's scale, between its steps, or beyond its ends, held as itself. The enumerations (the algorithm, the curves of keyboard scaling, the oscillator mode, the LFO's wave) and the switches take only the DX7's steps. The display shows the DX7 grid, and the scale is the range that the editor's controls and the host's parameters show. Exporting to `.syx` writes a value between two steps as the nearest one, halfway to the even one, and a number beyond its scale by `syx.export_out_of_range = keep | clamp`, default `keep`: under `keep` as far as the message's field holds it, which holds the scale and may hold more, as a byte of seven bits holds 0 to 127 of a rate's 0 to 99 and a packed voice's four bits 0 to 15 of the detune's 0 to 14, and beyond that as the largest step the field holds, so that a number read under `syx.out_of_range = keep` is written back as it was read (§11.2); under `clamp` as the scale's nearer end, so that a message holds only the steps of the instrument's scales, as an instrument that is sent it takes them. A value below 0 is written as 0 either way. The export warns when that loses information, as it does for an operator switched off, which no dump holds.
- Parameter IDs are stable from Keptone's first release on (`keptone_model::id::ParameterId`). An ID is 32 bits: an area in bits 31 to 28 (the settings 0, the voice 1, the function data 2, the supplement 3, the part's own 4, the system set-up's 5, its controllers' 6), a part's index in bits 27 to 12, 0 where it belongs to none, and a number within the area in bits 11 to 0, so that a part's parameters keep their IDs whatever `part.count` is. The voice's numbers are the DX7's, 0 to 144 [DEXED-SYSEX], with the operators' switches at 155 to 160; the other areas number their parameters in the order of the model's fields, and the settings in the order of MATH §17. Each parameter has a name that never changes either, by which the native state writes it (§11.1): its area's and its place in the model, as `voice.op6.eg.rate.1`, `function.modulation_wheel.assign.pitch`, `part.lowest_key`, `controller.bend` and `system.master_tune`, and a setting's its own. From that release on, a number or a name once given is never given to another parameter. The host sees those of `part.count` parts, and rescans them after the restart that changing the count asks for (§5). They are documented in `docs/STATE-FORMAT.md`.

### 7.5 MIDI

`keptone_host::midi` decodes the messages of MIDI 1.0 [MIDI-1.0] and of MIDI 2.0 [UMP], and MPE's zones among their channels [MPE], on the audio thread, at their own sample, allocating nothing (§5). A message of a channel reaches the parts that receive it (§6.4). One that sets a parameter does what the host's own change of it does, and the host is told (§7.4).

- **Resolution.** A value is taken with all that the standard gives it. A controller that a second one refines, 0 to 31 by 32 to 63, stands at $`\mathrm{min}(1, (m + l/128)/127)`$ for its two bytes $`m`$ and $`l`$, the second 0 again whenever the first comes [MIDI-1.0]: 127 is the far end from a sender of seven bits as from one of fourteen. The bend has 14 bits (MATH §2.4).
- **What a message of a channel does:**

| Message | What it does |
| --- | --- |
| note on, note off | starts a note, and releases the notes of the key; a velocity of 0 releases, and a release's own velocity says nothing, as on the DX7 |
| a key's pressure | moves the own position of the key's notes that `expression.pressure` names (§7.3) |
| the channel's pressure | moves the aftertouch of the parts |
| the bend | moves the parts' bend |
| controllers 1, 2 and 4 | the modulation wheel, the breath controller and the foot controller of the parts |
| controller 5 | the function data's portamento time, 99 at the far end |
| controllers 7 and 11 | the parts' volume and expression (MATH §14) |
| controllers 64 and 65 | the sustain pedal and the portamento's foot switch, down from 64 on [MIDI-1.0] |
| controllers 0 and 32, and a program change | the bank, which changes nothing by itself, and a program of it from the memory of voices, for the first part that is on and receives the channel (§11.2), or from that of performances, for all the parts (§11.7) |
| controller 120 | chokes the channel's notes (MATH §13.3) |
| controller 121 | puts to rest what the channel's messages move while it plays: the four controllers and the notes' own pressures, the bend, both pedals and the expression, but not the volume, the bank or the numbers of the function data [MIDI-CC-PROFILE] |
| controllers 123 to 127 | release the channel's notes, which the sustain pedal holds as it holds any key; and 124 and 125 have a part take its own channel alone or every one, 126 and 127 have it play mono or poly, in the parts alone whose own channel it is |
| registered parameter 0 | the function data's pitch bend range, in semitones and hundredths |
| registered parameter 6 | an MPE zone |

- **MPE.** Registered parameter 6 on the first channel or on the last makes a zone of the channels beside it, as many as it says, and takes them from the other zone where that has them; none ends the zone. The channel is the zone's manager, and what comes on it reaches the parts as on any other. A note of a member channel is one of the manager's channel, and what comes on the member channel moves its own notes alone: the bend, over a range of 48 semitones until registered parameter 0 on a member gives them all another, the pressure and controller 74, through `expression.pressure` and `expression.brightness`. A note takes what its channel has as it begins, and keeps what it had as its key comes up. The manager's and the member's bends add, and so do their positions of a controller (MATH §7.1). On the manager's channel, controller 74 moves the parts' position of the controller that `expression.brightness` names. Of the modes, a zone has 123 and 124, on its manager's channel for all of its notes and on a member's for that channel's own, and 120 on a member's: the standard has the others say nothing there. The channels that enter a zone or leave one have their notes choked and their controllers put to rest, and the zone's bend ranges are 2 and 48 semitones again.
- **MIDI 2.0** comes in the packets of the Universal MIDI Packet format [UMP], whose group is the one of its channel. A message of a channel does what MIDI 1.0's does, with all of its bits: a velocity $`w`$ of 16 bits is $`127w/65535`$, and 0 starts a note as any other does; a controller and a pressure of 32 bits stand at their value over $`2^{32} - 1`$, and a switch is down from $`2^{31}`$ on; the bend has 32 bits (MATH §2.4). A registered controller says in one message what a registered parameter does, and a program comes with its bank where it has one, so that controllers 0, 6, 32, 38 and 98 to 101 say nothing there, as the standard asks. A controller of 33 to 63 still refines the one that it belongs to, by its seven highest bits, as a translator sends it.
- **What a per-note message does.** It belongs to a key of a channel, and holds for the notes that the key has started and for those that it starts later:

| Message | What it does |
| --- | --- |
| registered per-note controllers 1 and 2 | the notes' modulation wheel and breath controller (§7.3) |
| 11, 74 and 77, and the key's pressure | the notes' expression, brightness, vibrato and pressure |
| 7 | the notes' volume, the square of its position, as controller 7's is a part's (MATH §14) |
| the key's bend | the notes' per-note pitch, over the range that registered controller 7 gives the keys of its channel, those that are bent already among them, and over 48 semitones either way until one comes: the standard names none to start with, and a member of an MPE zone starts with as much |
| 3, a pitch | the notes' pitch in the place of their key's, in semitones of 12-TET with A4 at 440 Hz whatever the tuning, whose bend then goes from it (MATH §2.1) |
| a pitch as the attribute of a note's start | the same for that note, in the place of what controller 3 has said |
| management | detached, the notes that sound keep what they have and answer no more of these messages; reset, the key's messages are at rest for its notes to come and for those that still answer, but that these keep their pitch, for which the standard names no rest |

- A key's number so becomes a name alone where its notes have pitches of their own, and a sender may give each note another. Controller 121 puts the pressures to rest and leaves the others [UMP]. On an MPE zone's member channel, whose own controllers are its notes', these messages say nothing.
- **System-exclusive messages** come whole, or in packets of six bytes, which are put together group by group; a message acts at the sample of its last packet. Another message of its group between them, but a real-time one, ends it unread, as the standard has it.
- **The zones that Keptone starts with** are the first group's, `midi.mpe_lower` and `midi.mpe_upper` member channels, none by default: a host that sends MPE without saying so needs them set.
- **What is passed over**: the pan and the fine and coarse tuning of a channel until a part has laws for them (M9b); every other controller, registered or not, relative or not, which names nothing that Keptone has; and MIDI 2.0's system-exclusive messages of eight bits, its flex data and the messages of its streams.

### 7.6 Names and places

A host finds a plugin again by the identifier that it has kept in a project, and a user finds a folder by its name. So these are the same wherever Keptone is known by them, and never change:

| What | Name |
| --- | --- |
| The plugin | Keptone |
| Its maker, where a person reads the name, as in a host's list and in the Start menu of Windows, whose folder it names | Yuma Kakei |
| The maker in a path | `yumakakei` |
| CLAP's identifier | `jp.yumakakei.keptone` |
| VST3's class | `84895621-bf18-524d-be03-f9a08f1781b8`, the UUID of version 5 [RFC-9562] of `keptone.yumakakei.jp` among the domain names |
| The Audio Unit's type, subtype and manufacturer | `aumu` `Kptn` `YmKk`, the last the same in each of the maker's Audio Units |
| The bundles on macOS | `jp.yumakakei.keptone`, with `.clap`, `.vst3` or `.component` after it |

What a project needs lies in the project (§11.1). What is a user's whatever the project lies in one folder, inside the maker's, where each system keeps such files:

| System | Folder |
| --- | --- |
| Windows | `%APPDATA%\yumakakei\Keptone` |
| macOS | `~/Library/Application Support/yumakakei/Keptone` |
| Linux | `$XDG_CONFIG_HOME/yumakakei/Keptone`, with `~/.config` where the variable is not set or names no absolute path [XDG-BASEDIR] |

`settings.json` there has the settings of the editor, in the JSON subset of §11.1, and `themes/` the themes that the user has imported (UI.md §6b). The main thread alone reads and writes them. The folder is made once there is something to keep in it, and where a host is kept from it by the system, every setting has its default.

## 8. Editor (GUI) and rendering

What the editor shows and how it behaves is specified in `docs/UI.md`. This section fixes the architecture underneath it.

### 8.1 Windows: one file per windowing system

`keptone-platform` creates the editor's window, takes input and DPI changes, and hands the renderer a surface:

| File | Window | Surfaces it can offer |
| --- | --- | --- |
| `win32.rs` | a child `HWND` of the host's window, used **only** by us | DXGI swap chain (flip model), GDI blit |
| `appkit.rs` | an `NSView` subclass, layer-backed, created through the Objective-C runtime declared by hand | `CAMetalLayer`, `CGImage` blit |
| `x11.rs` | a child of the host's XID via XCB, declared by hand | `VK_KHR_xcb_surface`, MIT-SHM blit |
| `wayland.rs` | CLAP floating window only (`xdg_toplevel`) | `VK_KHR_wayland_surface`, `wl_shm` |

Why no toolkit:

1. Plugins must embed into the host's window, and only Win32, Cocoa and X11 allow that. Native Wayland has no embedding; CLAP's Wayland API is for floating windows [CLAP-WAYLAND].
2. A desktop toolkit inside a host process conflicts with the host's copy of the same toolkit [QT-IN-PLUGINS]. WinUI 3 needs the Windows App SDK runtime and XAML islands in a foreign `HWND`, which a plugin cannot assume.
3. MUTOS (Wayland-only, plugins out of process) uses the floating Wayland window. Other Linux hosts use X11 through XWayland.

The child `HWND` is ours alone: flip-model presentation to a child window is supported as long as no blt-model presentation shares that `HWND` [MS-FLIP-CHILD].

### 8.2 Scene and renderers (`keptone-render`)

`keptone-ui` never draws. It builds a **scene**: a display list of filled and stroked paths (rectangles, rounded rectangles, circles, polylines, quadratic and cubic Béziers), glyph runs (glyph IDs and positions from HarfBuzz), images, clips, transforms and opacity layers. Geometry is binary32 in logical pixels, because GPUs work in binary32. This is the one sanctioned exception to binary64, since no audio passes through it. The renderer turns the scene into pixels.

One file per backend, behind one trait:

| Backend | Systems | Role |
| --- | --- | --- |
| `cpu.rs` | all | **Reference and fallback.** Analytic-coverage scanline rasteriser, premultiplied linear-light blending, sRGB output. Always available, and the oracle the GPU backends are tested against. |
| `d3d11.rs` | Windows | Direct3D 11 is enough for 2-D UI, is on every Windows 10/11 machine, and has the simplest device and swap-chain model. |
| `metal.rs` | macOS | Apple deprecated OpenGL on macOS [APPLE-GL-DEPRECATED], so Metal is the only first-class GPU API there. |
| `vulkan.rs` | Linux (X11 and Wayland) | No global "current context", so no conflict with a host that draws with OpenGL. |

Not planned:

- **OpenGL.** Machines that meet the x86-64-v3 baseline have Vulkan drivers in practice, and every other case falls back to `cpu.rs`. The one notable gap: Intel Haswell and Broadwell graphics on Linux have Vulkan only through Mesa's separate `intel_hasvk` driver, split out of ANV in Mesa 22.3, which a distribution may not build [MESA-HASVK]. Those machines get `cpu.rs`. Dropping GL also removes the save-and-restore of the host's current context that a GL plugin needs [GL-IN-PLUGINS].
- **Vulkan on Windows.** D3D11 covers every Windows machine. A second Windows backend doubles the testing for nothing.
- **Direct3D 12.** It adds explicit memory, barrier and descriptor management and gains nothing for a 2-D editor that draws a few thousand primitives. Revisit only if profiling ever shows D3D11 driver overhead to matter.

The API functions are declared by hand, as for the rest of the system interface:

- D3D11/DXGI COM vtables;
- Vulkan through `vkGetInstanceProcAddr`;
- Metal through `objc_msgSend`.

Only the subset used is declared. `unsafe` stays inside each backend file.

### 8.3 GPU drawing method

- **Shapes:** each primitive is a quad. Its fragment shader computes coverage analytically from a signed-distance function: rounded rectangles, circles, and line segments with round or butt caps. Béziers are flattened on the CPU to segments within ¼ device pixel. There is no MSAA. Edges match the CPU rasteriser's analytic coverage.
- **Text:** FreeType rasterises glyph coverage on the CPU into an R8 atlas, which the GPU samples with gamma-correct blending. Glyphs are positioned at subpixel offsets; there is no LCD subpixel antialiasing.
- **Plots** (EG, scaling, spectrum, scope): polylines from the UI's evaluation of the engine's closed forms. The scope and spectrum read the telemetry ring.
- **Shaders:** four programs (shape, glyph, image, composite), written once per backend and kept in that backend's directory:
  - HLSL SM 5.0, compiled offline with `fxc`, bytecode embedded;
  - MSL, compiled offline to a `.metallib`;
  - GLSL 4.50 compiled to SPIR-V with glslang (pinned).

  At this size three hand-written variants are cheaper and clearer than a cross-compiler dependency. Reconsider at about 10 programs.
- **Equivalence:** a test renders a fixed set of scenes with every available backend and compares each with `cpu.rs`. The tolerance is ≤ 2/255 per channel away from edges, and edge pixels within the coverage error of ¼ px. CI runs the CPU, Vulkan-on-lavapipe and (where the runner has a GPU) native backends.

### 8.4 Devices, threads and frames

- **One device per process per backend**, created lazily when the first editor opens, shared by every plugin instance in that process (reference-counted), released when the last editor closes. Each editor owns its own swap chain or surface.
- **All rendering runs on the host's UI thread.** It never runs on the audio thread, and the GPU never touches audio. GPU submission has millisecond-scale and unbounded latency and is not real-time. The offline reference renderer (MATH §16) may gain a GPU compute path later. It is not planned.
- **Frames are drawn only when something changed:** a parameter, telemetry, an animation or a resize. Damage rectangles limit the redraw. Animation frames come from the host's timer (CLAP `timer-support` / `posix-fd-support`) or the platform's display link, at most at the display's refresh rate. An idle editor uses no GPU time.
- **HiDPI:** scale sources per system, the device-pixel grid and the tests are specified in `docs/UI.md` §2.5.
- **Failure:** if device creation fails, the device is lost (`DXGI_ERROR_DEVICE_REMOVED`, `VK_ERROR_DEVICE_LOST`, a Metal command buffer error) or a backend is denylisted, the editor switches to `cpu.rs` without closing and says so in the status bar.
- **Choice:** `ui.renderer = auto | cpu | d3d11 | metal | vulkan`. `auto` tries d3d11 → cpu on Windows, metal → cpu on macOS, and vulkan → cpu on Linux. The setting is the user's, not a project's (§7.6).

The editor is optional to the processor. The host's generic parameter UI works from milestone M5 on.

## 9. Real-time safety and numerics

### 9.1 The audio thread

The audio thread: a format's `process` and everything it calls; and of an Audio Unit the functions that a host may call on the thread that renders, such as those that set a parameter or give a message.

- No allocation or deallocation.
- No lock but by `try_lock` (§5), and no waiting for one.
- No system calls, no I/O, no unbounded loops.
- Every loop is bounded by the block length, the length of the events that come with the block, the voice count, the part count or a number fixed at activation, as the panels that a voice may take in a quantum (MATH §11.2), but for the searches of a root, each of which ends within its bracket (MATH §9.4, §9.6).

### 9.2 Checking it

- RealtimeSanitizer [RTSAN] watches random sessions of a host simulator, which drives the plugin through its ABI. The functions of the audio thread, `process` among them, are marked as real-time contexts by rustc's `#[sanitize(realtime = "nonblocking")]`, an unstable attribute, which only the build for the sanitizer has (`cfg(keptone_rtsan)`, `ci/sanitizers.sh`); `RUSTC_BOOTSTRAP` has the stable toolchain take it there.
- An allocator of the tests' own passes every call on to the system's, and aborts where the audio thread allocates or frees. The simulator always runs with it, on every system, Windows, which has no RealtimeSanitizer, among them, and in the fuzz targets of the plugins, `plugin` of the CLAP one, `vst3` of the VST3 one and `auv2` of the Audio Unit, whose inputs are the calls of a host with their events, states and streams: for any bytes every sample is finite, what the plugin gives a host beside them lies in the block and is of its format, a plugin that says that it sleeps gives silence, the host sees values within their ranges, and a state that is saved loads as itself.
- A canary that allocates inside `process` must be reported by each of the two, as ADLplug-Next's `tests/sanitizers/realtime_canary.cc` is, so that the silence of the real run means something.

### 9.3 No panics on the audio thread

- Arithmetic is binary64, so it cannot overflow.
- Indexing uses `get` with explicit fallbacks, or iterators.
- `debug_assert!` documents invariants. Release builds do not unwind: `panic = "abort"` in the release profile and in that of the plugins (§13.1), so a bug shows as a crash, never as unwinding through C frames.

### 9.4 Subnormals

The floating-point environment is never changed (MATH §0.2). Subnormals are avoided structurally (MATH §13.4). A test feeds every recursive state adversarial small values and asserts that none keeps a subnormal from one sample to the next, and that where the gains lie on the scales no gain and no operator's output is subnormal (MATH §16).

## 10. Assembly and vector code

### 10.1 Baselines

- **x86-64:** builds target x86-64-v3 (AVX2, FMA, BMI2), as ADLplug-Next's do. FMA in hardware makes the portable form's `mul_add` fast. Every x86-64 machine a DAW runs on in 2026 has it. An x86-64-v4 build (AVX-512, all 512 bits) is offered as well. Runtime dispatch picks AVX-512 forms in the v3 build too when the processor has them. Wherever Rust code is compiled for AVX-512, it takes vectors of 512 bits: every x86-64 build turns LLVM's `prefer-256-bit` tuning off (`.cargo/config.toml`), which x86-64-v4 and Intel's processors otherwise imply, and rustc's warning that it does not know that feature is expected.
- **AArch64:** NEON, which has FMA. The builds for macOS are for macOS 27.0 and later, which every Mac with Apple silicon can run [APPLE-MACOS-27].

### 10.2 The forms of a loop

The engine's time goes into a few inner loops (§10.4). Each has a **portable form** in plain Rust, which says what the loop computes and runs wherever no other does. It is written for every processor alike: over runs of a fixed number of values that do not wait for one another, without a branch on any of them, so that a compiler can lay them into vectors of any width, and with nothing in it by which one set of instructions alone gains.

What a set of instructions has of its own, the number and the width of its registers, its masks, its ways to look into tables and to put lanes in another order, is for **kernels** in assembly, for AVX2, for AVX-512 and for NEON. Measurement decides where one is written: a loop has a kernel for a set of instructions wherever that takes less time than what the compiler makes of the portable form, takes fewer instructions, or errs less, and no gain is too small to count. Where the compiler's code is as good, the loop stays in Rust there, since a kernel that gains nothing has to be kept all the same. What a kernel gains is recorded in its comment, with how many values it was given, the processor and its clock.

A kernel is held to its loop's contract against the high-precision references that the portable form is held to (MATH §0.2), at every level that a processor has, and under Intel's SDE for those that no runner has (`ci/emulated.sh`).

Which kernels run is a matter of the **level** of instructions, a value of mutos-math's that only a processor with these instructions gives, so that whoever holds one may run its kernels. The engine takes the best one once, as it is prepared, and hands it to every loop; for a measurement or a test `KEPTONE_ISA` names another one that the processor has, `portable` among them. No setting of MATH §17 chooses, as every form meets the contract.

### 10.3 How assembly is written

kiral and ADLplug-Next keep assembly in `.S` files assembled by Clang through a preprocessor header that papers over ELF, Mach-O and COFF. Rust now offers a better tool for that job: **naked functions** (`#[unsafe(naked)]` with `naked_asm!`, stable since Rust 1.88) [RUST-ASM]. The compiler turns a naked function into global assembly and emits the symbol, section, visibility and mangling right for each object format. So:

- **Kernels:** naked functions, one Rust file per architecture and instruction level, for example `keptone-kernels/src/x86_64/avx2.rs` or `aarch64/neon.rs`, or one that writes two levels of one architecture from the same text where they differ in the width of a vector alone, as mutos-math's kernels for AVX2 and AVX-512 are written. Each is declared `extern "sysv64"` on x86-64 on every system, as kiral's kernels are, so one ABI holds on Linux, macOS and Windows; and `extern "C"` on AArch64. AArch64 kernels never touch `x18`, the platform register on Apple and Windows. The architecture is still isolated by file: `#[cfg(target_arch)]` appears only on `mod` declarations, never inside a function. This removes `build.rs`, the external `clang`/`llvm-ar`/`llvm-nm` steps and the `common.h` macros. Where an instruction needs the assembler's permission (AArch64 extensions), the kernel states it with `.arch_extension` inside the template, not with `#[target_feature]` on the naked function. If indirect-branch tracking is ever enabled for x86-64 builds, kernels begin with `endbr64`; the constant that writes it lives in one place, as kiral's `KIRAL_BRANCH_TARGET` does.
- **`asm!` inside ordinary functions:** only for small things the compiler cannot express, of which there is none so far. It is **never** used to change MXCSR/FPCR outside a block that restores them, because that is undefined behaviour in Rust [RUST-SETCSR].
- **Intrinsics (`core::arch`)** are not used: the portable form leaves it to the compiler what runs, and a kernel says it exactly, which registers hold what among it.
- **`.S` files** remain allowed where a naked function cannot do the job (none is known). They would follow kiral's `build.rs` pattern.

### 10.4 The inner loops

Where the modulation is deep, most of a voice's time goes into the operators at the nodes of its panels and into the spreading of these onto the grid; where a graph has a loop through several operators, into the power series of that loop; and in ordinary voices into the laws of each stretch. These are the loops, and what each has beside its portable form:

| Loop | MATH | Kernels |
| --- | --- | --- |
| The sine and the cosine of many phases, and powers of 2 and logarithms of many values | §12.1, §12.3, §12.4 | mutos-math's, for AVX2, AVX-512 and NEON |
| An operator at a panel's nodes: its phase, what it hears, its sine, its gain | §12.1 | AVX2, AVX-512, NEON |
| The sine that hears itself, at many phases | §9.4 | none: the compiler fills AVX2's vectors with the portable form |
| The spreading of a panel's nodes: into the cells of the grid | §12.9 | AVX2, AVX-512, NEON |
| The cells onto the grid's points | §12.9 | none: the compiler fills AVX2's vectors with the portable form |
| The output's sum over the grid | §12.9 | none: it waits for the memory at high rates, and takes little at low ones |
| The power series of a loop's operators, for four voices or eight side by side | §9.5 | AVX2, AVX-512, NEON |
| What these give at a panel's nodes | §9.5 | none: the compiler fills AVX2's vectors with the portable form |
| The bound of what a panel's rule leaves out | §11.2 | none: the compiler fills AVX2's vectors with the portable form |
| The power series of the laws over a stretch | §12.10 | none: their time is spread over many short functions |

## 11. Data formats

### 11.1 Native state

Specified in `docs/STATE-FORMAT.md`, and read and written by `keptone_model::state`.

- A text document in a **subset of JSON** [RFC8259], as planned for ADLplug-Next's successor: UTF-8, no duplicate keys, numbers as decimal binary64 written shortest-round-trip, as ECMAScript writes them [ECMA-262], no NaN or Inf, a nesting depth limit set by the parser (`json.max_depth`, default 64).
- A format name and version; every setting, by its name; the tuning's Scala files, kept as their texts; the system set-up (§6.4); every part, with what it has of its own, where its controllers stand, its function data and its patch (a voice with its supplement and fractional scaling); the memory of voices, patches from which program changes select (§11.2); and the performance and the system set-up that are kept and the memory of performances, each by its format's name and its bytes in hexadecimal digits (§11.7); each parameter by its stable name, beside which `docs/STATE-FORMAT.md` gives its ID (§7.4). Each patch carries the SHA-256 [FIPS-180-4] of its members in the canonical form of RFC 8785 [RFC8785], which identifies it whatever order its members are in and however its numbers are written. The micro tunings that the parts play in enter the state with the milestone that gives them their meaning (M9a).
- The parser and writer are written by hand, in kiral's practice; there is no serde. The parser, `keptone_model::json`, is kiral's, made to keep the arrays and objects it is in on a stack of its own, so that no depth the limit allows takes the thread's stack, and to give the line and the column of an error; it keeps a number's text beside its binary64, so that a 64-bit integer such as `lfo.seed` reads exactly, and where an object and each of its members' names begin, so that what the state refuses can be placed. `keptone_model::sha256` is kiral's SHA-256.
- Unknown keys are kept at every level and written back after the known ones, so newer versions round-trip through older ones; a later version adds members and changes none.
- A state is read whole or refused whole, with the line, the column and the JSON Pointer [RFC6901] of what it refuses: a member that its version has and it lacks, or a value of another kind than its member's or one that its member does not take, as a number that is not finite (a number beyond its scale is taken, MATH §0.5). A host state that is refused leaves the plugin unchanged and is reported. A patch's digest that is not its members' is reported, and the state is written with theirs.

### 11.2 Voices, banks and other messages

- Keptone's own format is the native state (§11.1), binary64 throughout. `.syx` and the other data of the DX7's family are formats of compatibility: for exchanging data with the instruments, and for reading the patches found elsewhere.
- Keptone is upward compatible with the DX7 rather than a copy of it: it reads every message the DX7 reads, and those of its family that the DX7 does not, the DX1's, the TX7's and the DX7II's, and what the DX7's own manual documents where its firmware differs, wherever they mean nothing that conflicts with what the DX7 takes.
- DX7 `.syx` 1-voice and 32-voice dumps are read and written exactly [DEXED-SYSEX] (`keptone_model::syx`). A voice's name, which the native state holds as any text, is held in a dump as ten codes of seven bits: its first ten characters, each below U+0080 as its code and any other as `?`, and spaces after a shorter name; the writer reports a name that does not come back as it was, as it reports a value that it rounds. Concatenated and garbage-prefixed files are scanned for every well-formed message, not only the first. A message cut short, by another status byte or by the end of the file, is reported, and the scan goes on from the byte that cut it.
- Checksum mismatches are reported. The data is loaded only if `syx.accept_bad_checksum` (default `true`) allows it.
- The DX7II's supplements of voices (`keptone_model::supplement`), the additional parameters of its ACED and AMEM formats, are read and written exactly [DX7II-MANUAL] [DX7S-MANUAL]: the dump of one, 49 bytes, under format 5, the dump of 32, packed into 35 bytes each, under 6, and the parameter changes of group 6 with the group byte's low bits 0. What each parameter does to the sound is for Keptone to say, keeping what the data means (§6.4). The pitch envelope's range, which the data give as one of eight, four, one and half an octave, is held as a binary64 in octaves, the span between the pitches of the envelope's lowest level and its highest (MATH §0.5): 0 holds the pitch still, and a range below 0 turns the envelope upside down. A range between the four or beyond them is written as the nearest one: the nearest, of two as near the even step, or the widest at or below it, and half an octave for a range below that.
- The DX7II's universal bulk dumps (`keptone_model::dx7ii`) are read and written exactly [DX7II-MANUAL] [DX7S-MANUAL]: a group of a byte count, which counts the names, the classification name `LM  ` and a data format name, the data and the checksum of the names and the data, as many groups as a message holds. Read are a group of the performance edit buffer, `8973PE`, 51 bytes; of 32 performances, `8973PM`, one after another; of the system set-up, `8973S `, 102 bytes, of which the master tune is set by the DX performance parameter change's number 64, or the DX7s's 85, which has no place for the 17 bytes of the DX7II's that have no name and keeps the memory protect's byte as a reserved one; of a micro tuning, the edit buffer's, `MCRYE `, or one of the two in memory, `MCRYM` and the memory's number as a byte, two bytes for each of the 128 keys, a step from 0 to 10794 in its high seven bits and its low seven; of a fractional scaling, `FKSYE `, the offset and the levels of 40 groups of keys of each operator from OP6, each a byte sent as two, its high four bits and then its low four, each 0x30 above them [DX7S-MANUAL]; and of a cartridge's micro tunings, `MCRYC `, 64 from the DX7II and 63 from the DX7s, or fractional scalings, `FKSYC `, 32, a group each, as many as a message holds; they are written 64 to a message, as many as a cartridge holds, the last message holding those left, so that an instrument takes each. The parameter changes of group 6 with the group byte's low bits 1 set a performance's parameters, numbers 0–50, and the system set-up's, 64–83; those with the low bits 0 and the numbers 126 and 127 set a key of the micro tuning, with three bytes of data, and a parameter of the fractional scaling, with four. The offset's byte holds the offset, −128 to +127, in two's complement, as [DX7II-MANUAL] has it in the parameter change (p. Add-3) and as the dumps of DX7II banks bear out: they hold 0x00 in the offset of every operator in fractional mode, and 0x00 to 0x74 or 0xFF in the others, 0x00 the most [DX7II-DUMPS], which two's complement reads as −1 to +116, mostly no offset, where 128 above the offset would read them as mostly −128, the far end. The offset is held as a binary64 on its scale of −128 to +127 or beyond it, as the levels are on theirs of 0 to 255 (MATH §0.5): a byte read gives an integer, written back as the same byte, and an offset between the integers or beyond the scale is written as the nearest one. Where the DX7II's manual and the DX7s's give a parameter different ranges, both are taken. The DX7s's system reset, the switch remote's number 46, is read with its data, which the DX7s ignores.
- The performances of the DX1, the DX5 and the TX7 (`keptone_model::performance`) are read and written exactly [DX1-SERVICE] [DX5-FORMAT] [TX7-MANUAL]: the dump of one, 94 bytes, under format 1, and under 2 as [DX7-MANUAL] prints it, which is reported and written under 1; and the dump of 64, packed into 64 bytes each, under 2. The DX7's firmware 1.8 takes format 1 and passes a dump under 2 over [AJXS-ROM]. A performance holds two sides, A and B, each with the number of its voice; its source select, 0 for the instrument's own keyboard or the channel that it receives, 1 to 16; the function data, its controllers' sensitivities 0–15 where the DX7's ranges are 0–99 (MATH §7.4); whether the portamento's pedal and knob act on it, and whether the sustain pedal does; the DX1's sensitivities to the pressure of a single key, the instrument's and each operator's, with their rates of decay and release; an attenuation; whether it goes to the program output; and a key shift. It holds which side an instrument that plays one takes, the key assign mode, the dual mode's detune, the split point and a name. The TX7's condition acknowledge (format 125) is read and written as well. The DX7 takes the dump of one as the A side of a DX1's [DX7-MANUAL]: it selects the voice that the first byte numbers and takes the function data, passing the rest over [AJXS-ROM]; the TX7 plays the side that the voice select names in the single mode, and A in the others [TX7-MANUAL].
- What the manuals leave unnamed of it, the DX7's firmware and the dumps tell. A side's first byte is the number of its voice [AJXS-ROM]. The packed dump has it in that byte's low six bits, 0 to 31 for the voices that the DX1 keeps for A and 32 to 63 for those of B, as its program changes count them [DX1-SERVICE], and says in bit 6 of the side's fifteenth byte that the voice is a cartridge's, whose number is then 64 more; bits 3 and 4 there are the program output and the sustain pedal, which follow the attenuation in the dump of one too [DX5-DUMPS]. The ninth to the fourteenth packed byte of a side, in which the DX1 has its sensitivities to single keys, and what is left of the fifteenth are kept as they come. So a performance comes back from either dump as it came. What one dump holds and the other has no place for, those sensitivities, and a source select of 16, for which the packed dump draws four bits, is read there as the initial performance has it [DX1-MANUAL], and reported where a writer leaves it out.
- The other messages of the DX7 and its family are read and written by the same module: parameter changes of the voice group (0, parameters 0–155, the number's high bits in the group byte, 156, the operator select of the TX7, the DX5 and the DX7II, of which the last numbers the operators in the opposite order and whose step is kept as it comes, to be read as the instrument that sent it numbers them, where that is known (§6.4), and 157 to 159, the DX5's switches of its edit, function and store modes [DX5-FORMAT]) and of the function group (2, parameters 64–77) [DEXED-SYSEX] [DX7-MANUAL] [TX7-MANUAL] [DX7II-MANUAL]; the DX7's panel switch messages, group 2 with numbers 0–41, a button pressed or released [AJXS-ROM]; the DX7II's switch remote, group byte 0x1B with switches 0–45 [DX7II-MANUAL]; the performance parameter change of the DX1, the DX5 and the TX7, group 1, whose numbers 1 to 29 are a side's, 30 to 63 the performance's and 64 the master tune [DX1-SERVICE] [DX5-FORMAT] [TX7-MANUAL]; the TX7's TX function parameter change, group 4 with the group byte's low bits 1 [TX7-MANUAL]; and dump requests of formats 0, 1, 2, 5, 6, 9 and 125, and of a universal bulk dump by its names [DX7II-MANUAL] [TX7-MANUAL]. Every other message is reported as one of a kind not read.
- Keptone answers a dump request of a voice, of 32 voices or of the DX7II's other data with that data [DX7II-MANUAL]; the DX7 itself answers none [AJXS-ROM]. Panel switch messages, the DX7's [AJXS-ROM] and the switch remotes of the DX7II [DX7II-MANUAL] and the TX802 [TX802-SYSEX], press the buttons of the front panels (UI.md §2.6). The librarian makes a hardware DX7 dump what it holds by sending it panel switch messages: with SYS INFO AVAIL, a voice button sends that voice, and FUNCTION, button 8 to MIDI transmit and YES send the bank [AJXS-ROM]. `keptone-model` decodes and encodes these messages (M2), and the host answers and acts on them (M5).
- **Whom a message reaches.** A message names one channel, the low four bits of the byte after Yamaha's number, which the family's later instruments call the device number. What is for a part, the first that is on and receives that channel takes, and no other: parts that share a channel are layered, and a voice that all of them took would leave one voice where there were several. A program change that selects a voice reaches a part in the same way. What is for the whole of Keptone, a dump for one of its memories, a performance or a system set-up, a change of a parameter of these that is no side's, and a request for them, is taken whatever channel it names, and whatever the parts receive: a bank in a file names the channel of the instrument that sent it, which says nothing of the parts, and a performance gives the parts channels of their own, where an instrument sends its dumps on the first, as the DX1 does, or under its device number, so that no part would take the next.
- **What it does** there, at its own sample (§5), without allocating (`keptone_model::syx::Overlay`, `keptone_host::sysex`):

| Message | What it does |
| --- | --- |
| the dump of a voice | gives the part the voice. The part keeps its supplement and its fractional scaling only where their own dumps were the messages that it took just before the voice's: the DX7II's banks hold them before the voices to which they belong [DX7II-DUMPS], and a voice that comes alone is a DX7's, which has neither |
| the dump of a supplement or of a fractional scaling | gives it to the part, at once |
| the dump of 32 voices | gives them to a block of the memory of voices (§11.7), the first at first, their supplements and fractional scalings kept by the same rule |
| the dump of 32 supplements, or of a cartridge's fractional scalings | gives them to the voices of the block, and to those of the dump of voices that comes next |
| a parameter change of the voice, the supplement, the fractional scaling or the function data | changes the part's, a supplement's or a fractional scaling's where the part has one |
| a change of the master tune, number 64 of the DX performance parameter changes | changes the system set-up's (MATH §2.4) |
| a dump request | is answered with the part's data, or the memory's, on the channel that it names, written as the `syx` settings say (§7.4) |
| the dump of a performance | becomes the parts (§11.7) |
| the dump of many performances | gives them to the memory of performances (§11.7) |
| the dump of a system set-up | becomes Keptone's own, and gives the parts what it has of them (§11.7) |
| a parameter change of a performance or of a system set-up, or of the TX7's own functions | changes what it names of the parts and of the system set-up (§11.7) |
| a micro tuning | changes nothing until parts can play in it (M9a) |
| a panel switch, a switch of the DX5's modes, an operator select | is for the front panels (UI.md §2.6, M8b) |

- **The memory of voices** holds as many patches as the user puts there, none at first, and is saved with the state. A program change on a part's channel, unless it selects a performance (§11.7), gives the part the memory's voice $`128b + p`$, $`p`$ the program from 0 and $`b`$ the bank that the channel's last bank select named, 0 without one; the part's function data and what it has of its own stay. A program beyond the memory's last voice changes nothing. The system set-up can turn program changes off, and can protect the memory, which then takes no dump: it does neither by default, where the instruments protect theirs, the one copy that they have.
- Out-of-range bytes are reported: a step outside its parameter's range, a packed byte that sets bits its format leaves unused, and a switch's data that is neither 0 (released) nor 127 (pressed). They are mapped by an explicit, documented policy (`syx.out_of_range = clamp | reject | keep`, default `keep`), not by the ad-hoc scaling Dexed uses: `clamp` takes a step outside the range as the range's nearer end, ignores unused bits and takes a switch's data other than 0 as pressed, as the DX7's firmware does [AJXS-ROM]; `reject` refuses the message; `keep` takes a step of a number beyond its scale as the number's value, beyond the scale too, as the native state holds a number beyond its scale (MATH §0.5): a dump's number takes it, and a parameter change carries it as it came, to be written back byte for byte; the rest it takes as `clamp` does, a step of an enumeration, a switch, unused bits and a switch's data. Under `syx.export_out_of_range = keep`, the default, such a number is written back as it was read, in a dump of the same format and in a parameter change, so that a message whose findings are all such numbers comes back byte for byte; under `clamp` it is written as its scale's nearer end, which the writer reports, as it does any value beyond a scale (§7.4). A message is loaded or refused whole.
- The TX802's own data (`keptone_model::tx802`) is read and written exactly [TX802-SYSEX]: its performance edit buffer, `8952PE`, the twelve parameters of each of its eight tone generators and a name, 116 bytes, each sent as two hexadecimal digits, '0' to '9' and 'A' to 'F'; the performances of its memory, `8952PM`, 64, a group each of 84 packed bytes so sent, as many as a message holds and written 64 to a message, the detune in bits 6–3 as the TX802's dumps hold it [TX802-DUMPS], where Yamaha's table draws three bits; and its system set-up, `8952S `, 263 bytes of seven bits. A performance's group counts its data alone, the names not counted, unlike every other universal bulk dump's, and its checksum is of the names and the data. A byte that is no hexadecimal digit is reported, and taken as the digit it most likely stands for. The parameter changes of group 6 with the group byte's low bits 2 set a performance's parameters, numbers 0–115, the voice's and the micro tuning table's with two bytes of data; the switch remote's numbers 64–96 are the TX802's panel switches. Its voices, supplements, micro tunings and fractional scalings are the DX7II's.
- Later: user graphs in the native format.

### 11.3 Themes

`.keptone-theme` files: the JSON subset of §11.1, data only, specified in `docs/UI.md` §6b. The built-in themes are files of the same format embedded in the binary.

### 11.4 Tuning

`.scl` and `.kbm` parsers in `keptone-model` (`keptone_model::scala`; total, fuzzed); MTS-ESP behind a feature and a setting. Where [SCALA-SCL] and [SCALA-KBM] leave things open, the parsers:

- end a line at a line feed, a carriage return or both together, and take a line that begins with `!` as a comment;
- take a scale's description as its first line that is not a comment, whole and possibly empty, as UTF-8 where its bytes are UTF-8 and as ISO 8859-1 where they are not, and pass over blank lines after it, and throughout a mapping;
- take a value as the first run of characters on its line that are not spaces or tabs, and pass over the rest of the line, as the format says of a pitch;
- read a pitch that holds a period as cents, `-?[0-9]+\.[0-9]*`, and any other as a ratio, `[0-9]+(/[0-9]+)?`, both parts above 0 and of any length, a ratio alone over 1, rounded once to binary64, to nearest and to even at a tie, and refused where it so rounds to 0 or lies beyond binary64's largest finite number, as cents beyond binary64 are;
- read a scale's count of notes as a count of any length, which its pitches must reach, so that one beyond any number of lines that a file can hold is refused as one that its pitches fall short of;
- take a mapping's four keys as MIDI's, 0 to 127, its frequency as `[0-9]+(\.[0-9]*)?` above 0, its size, a count, the degree of its formal octave and its entries, degrees or `x`, as integers `-?[0-9]+` of any length, held exactly, so that a degree's quotient and remainder by the scale's count are those of the integer that the file writes, and the keys of its pattern after the last entry as unmapped; refuse a mapping that leaves its reference key unmapped, as the format says; and, of a size beyond any number of entries that a file can list, take each key from the middle key up as playing the entry of its distance from it and each key below as playing an entry after the last, unmapped;
- pass over what follows a scale's last pitch or the last entry that a mapping's size allows, and allocate only as they read, never because a count in the file says so.

A part plays in the tuning that `tuning.source` gives (MATH §2.1), or in a micro tuning of the DX7II's and the TX802's, a step from 0 to 10794 for each of the 128 keys (§11.2). Their eleven preset tunings, equal temperament, pure major and pure minor, mean tone, Pythagorean, Werckmeister, Kirnberger, Vallotti and Young, the equal temperament shifted by a quarter tone, the quarter tone and the eighth tone, the second to the fifth of them in any key [DX7II-MANUAL] [TX802-MANUAL], are computed from the ratios and temperaments they name and checked against the cents that [TX802-MANUAL] prints (its p. 28), never copied from an instrument's memory (§14).

### 11.5 The offline renderer

`keptone-tools render` renders one note of a patch to a WAV file, offline, through the engine that the plugin runs (§6), with the values that the engine computes of the settings that it does not compute yet (§16) unless `--set` gives others.

- Its input is a `.syx` file, whose Nth dump of a voice or of a bank of 32 it plays, `--dump N`, 1 by default, every other message passed over, `--voice N` choosing the bank's Nth, 1 to 32, the file read as `syx.accept_bad_checksum` and `syx.out_of_range` say (§11.2); or, with `--state FILE`, a native state (§11.1), its settings, its parts and, under `tuning.source = scala`, the tuning of its Scala files (MATH §2.1), read to the depth of `json.max_depth`. A voice plays as the first part, the others as they start (MATH §13.5).
- Its note: `--note K`, 60 by default, at `--velocity V`, 100, a binary64 on the scale of 0 to 127, on `--channel C`, 0 by default, from 0 to 255: sixteen for each of MIDI 2.0's groups before the note's own, then its channel within its group, as a part's `part.group` and `part.channel` name the channel that it receives (MATH §13.5), from the render's first sample, and released `--hold S` seconds later, 1, at the first sample at or after that instant.
- Its settings: every setting at its default, or the state's, then each `--set NAME=VALUE` in its order: a switch `true` or `false`, a choice by its name, a number in binary64, `auto` for a number that MATH gives as a formula, and an integer in decimal (MATH §17). The engine refuses at its preparation what it does not compute yet (§16) and what it cannot take (MATH §11.1), and the render ends there, naming the setting.
- Its rate: `--rate HZ`, a number of samples a second above 0, 48 000 by default; a WAV file's field of the rate takes a whole number from 1 to 2³² − 1, and a render to one at any other rate is refused before it renders.
- Its blocks: `--blocks N`, blocks of N samples, 512 by default, or `--blocks random:SEED:LONGEST`, blocks of 1 to LONGEST samples, 4096 where it is not given, that SplitMix64 draws from the seed (MATH §6.3). However they split it, a render lies within the same bounds (MATH §0.3).
- Its length: from the output's host sample $`N_{\mathrm{lat}}`$, the one that stands for the input's first sample (MATH §11.1), until every voice has ended (MATH §13.3), once the key has been released, and the last of what it gave has gone through the output's kernel (MATH §13.4), `--max-seconds S` at most, 60 by default, and then without the frames at its end that are 0 in every channel.
- Its output, `-o FILE`: a WAV file of IEEE floating-point samples (format tag 3), of 64 bits by default and of 32 with `--format f32`, each binary64 rounded to the nearest binary32 then and one beyond binary32's largest number taken at it with its sign, as MATH §0.5 takes binary64's, little-endian; of two channels under `output.channels = stereo` and of one under `mono`; with a `fmt ` chunk of 18 bytes and no extension, a `fact` chunk that gives the count of frames and the `data` chunk, and nothing else. A render whose chunks would not fit RIFF's 32-bit sizes is refused.

### 11.6 The measure between two rates

`keptone-tools rates` tells how far a render of a patch's note lies from the one at twice its rate, by the measure of MATH §16.1: the input, the note, the settings, the rate, the blocks and `--max-seconds` as `keptone-tools render` takes them (§11.5), without `-o` and `--format`; as it writes no WAV file, its renders are as long as their memory holds. It prints the decibels, the shortest decimal that reads back as their binary64. It gives no measure, and exits with 1 naming why, where a render is not made or is cut by `--max-seconds`, where a rate is no whole multiple of 300 Hz, and where the render at twice the rate holds nothing in the band; arguments that do not read exit with 2 after the usage, as `render`'s do.

### 11.7 Performances and system set-ups

A performance of an instrument of the family becomes parts (§6.4), and its system set-up becomes Keptone's own; and what the parts and Keptone's set-up hold becomes the instrument's data again. The formats are §11.2's.

- **What is kept.** Beside its parts Keptone keeps the performance that they were given last and the system set-up that an instrument sent last, and it has a memory of performances. Each is kept as its bytes came, or as `syx.out_of_range = clamp` takes them (§11.2), under the name of its format, and is saved with the state (§11.1). They hold what Keptone's features do not take, the voices that a performance means, and its name. What plays is the parts and Keptone's own set-up, which count wherever they differ from what is kept.
- **What a performance gives the parts**, at the sample at which it comes, by its dump or from the memory by a program change: from the first part on, everything that a part has of its own (`part.*`). That is what the performance's data say, by the table below; what they leave to the system set-up of their instrument, where the one that is kept is that instrument's; and otherwise the value with which a part starts (MATH §13.5). So a performance gives the same parts, whatever they were before. The function data come with the performances that hold them, those of the DX1's format, and stay with the others, whose voices have supplements; and where a part's controllers stand stays. A part's patch is the voice at the place of the memory of voices that the performance's number counts, from 0, with its supplement and its fractional scaling; a number that counts no voice there leaves the part its patch, and is reported where the part is on. A part that the performance does not give is switched off, and keeps the rest. What a performance gives beyond `part.count` stays in what is kept, and is reported.

| What a part has | DX1, DX5, TX7 | DX7II, DX7s | TX802 |
| --- | --- | --- | --- |
| which part it is | the first is side A, the second side B | the first is voice A, the second voice B | the instruments in their order, each a tone generator whose voice channel offset names itself, with those linked to it, whose offsets name it |
| `part.on` | in the single mode the side that the voice select names, otherwise both | in the single mode A, otherwise both; but not a voice whose channel, as below, is off | yes |
| `part.omni`, `part.channel` | the source select, 0 for every channel | the set-up's: every channel in its omni mode, and otherwise A's receive channel for both in the single and the dual mode, and each its own in the split mode | the receive channel, 16 for every channel |
| `part.lowest_key`, `part.highest_key` | in the split mode B's lowest key is the split point, the step s being the key s + 21, and A's highest the one below; otherwise every key | in the split mode, where both receive the same channels, A's highest key is the split point, and B's lowest the one above; otherwise every key | the note limits |
| `part.key_filter` | every key | the set-up's, of the notes that it takes | the set-up's, of the notes that it receives |
| `part.note_shift` | the side's key shift less 24 | the voice's note shift less 24, in the dual mode too | the note shift less 24 |
| `part.note_limit` | none | none | two notes for each tone generator of the instrument |
| `part.alternate` | no | no | the key assign group |
| the function data | the side's, its sensitivities taken to ranges in proportion (MATH §7.4) | as they are | as they are |

- A channel that a performance names is of the first group. With a `part.count` of 1, the part is the side that the TX7 would play (§11.2), or the voice A. The split point's key is B's on the DX5 [DX5-MANUAL] and A's on the DX7II, as its manual draws it [DX7II-MANUAL]; one at 127 there leaves B no key, its lowest then above its highest.
- A performance of the DX1's format in which everything that [TX7-MANUAL] leaves unnamed but the voices' numbers is 0 is taken for one of the TX7's, which has none of it: it gives the parts no shift, where a DX1's would shift both sides by −24. In the memory it means the voice of its own place, as each of the TX7's function memories belongs to the voice of its number [TX7-MANUAL]. Where the parts or a change of one parameter write into it what the TX7 has no name for, it becomes one of the DX1's, and both of its sides are then written what a DX1's says of them and a TX7's does not: no shift, and the number of the voice that it meant.
- **What waits for its law** (§16) is kept, and changes nothing yet: the detunes, the attenuations, the volumes and the balance, the outputs and the pan, what the pedals, the foot switch and the sliders act on, the EG forced damp, the micro tunings, and the DX1's sensitivities to the pressure of a single key.
- **What the parts give back** is the performance that is kept, where it is of the format's instrument, and otherwise that instrument's initial one [DX1-MANUAL] [DX7II-MANUAL] [TX802-MANUAL], with everything that the parts have otherwise than it gives it written in its place; and a system set-up in the same way. So data that nothing has changed come back byte for byte, in the format in which they came, and a change touches nothing else in them. A value that is no step of its parameter, or that lies beyond its scale, is written as §7.4 says and reported. The number of a part's voice is the one that is kept, or the place from which a program change has given the part a voice since. The mode is read from the parts of A and B: one on is the single mode, with the voice select that names it; two are the split mode where A's highest key lies below B's lowest, on the DX7II also where they receive different channels or B has no key, and the dual mode otherwise. Voice B's receive channel is written in the DX7II's split mode alone, where it has one of its own.
- **What is reported** is what these data, read again, do not give the parts as they are, but of a part that is off nothing more than that it is. Of the parts that are on it is what the format has no place for: a key filter, a note limit or an alternate group that its data do not give; a channel of another group than the first; keys that are neither every key nor the two sides of a split; on the DX7II a B alone, since its single mode plays A, and every channel for one voice but not for the other; filters that differ from part to part, in a system set-up; and a part beyond those of the data, as the TX802's instruments keep the tone generators that they have. Of Keptone's own set-up it is a block beyond the instrument's second, which is written as the second, and a channel of another group that selects performances. Reported as well is that no part is on, and, with a `part.count` of 1, that the part is off or has other keys than the data give it: the mode then stays as the data have it.
- **A change of one parameter**, of a performance's or of a system set-up's, and a system set-up's dump, which changes all of its own, is a change of what the parts and Keptone's set-up give back at that moment. These data are read with the change and without it, and what differs goes to the parts and to the set-up; and the performance, or the set-up, whichever the change is of, is with the change the one that is kept from then on. So it changes what it names alone, and leaves a value elsewhere that lies between two steps as it is. A change of a side of the DX1's reaches the side of the part that takes the message (§11.2), the first part's A and the second's B. The TX7's note limits, numbers 5 and 6 of its own function parameters, are the lowest and the highest key of the part that takes them.
- **The memory of performances** holds as many as the user puts there, of whatever instruments, none at first. A dump of many gives its performances to the places from the first on, as far as there is room for them, which there is for 64 at the least. `system.memory_protect` keeps the two memories and Keptone's own set-up from dumps, as the DX7II's protect does [DX7II-MANUAL]. A dump that a memory does not take, since it is protected or since there is no memory for the block that is to receive it, is reported.
- **What a program change selects** Keptone's set-up says. `system.program_select` is `voice`, the default, or `performance`, for the two modes that the DX1 and the DX7II have [DX1-SERVICE] [DX7II-MANUAL]. Under `performance`, `system.performance_channel` is the channel whose program changes select performances, 1 to 256, 16 to each group of MIDI 2.0, or 0, the default, for every channel, as the TX802 has a channel for them [TX802-MANUAL]; it is a channel of Keptone's, whatever the parts receive. A program change on it gives the parts the performance at the memory's place $`128b + p`$, counted as a voice's is (§11.2), and changes nothing where there is none; one on another channel selects a voice, as before.
- **The blocks of the memory of voices.** A dump of 32 voices or supplements, or of a cartridge's fractional scalings, gives them to the places from 32 times `system.receive_block` on, and a request for them is answered with those from 32 times `system.transmit_block` on, both 0 at first. The DX7II and the TX802 have two such blocks, and a bank of the DX7II's begins with the change that says which it is for [DX7II-DUMPS]. The places before a block that hold no voice yet then hold VOICE INIT.
- **What a system set-up has** for Keptone's own and for the parts:

| | DX7II, DX7s | TX802 |
| --- | --- | --- |
| `system.master_tune` | the master tune (MATH §2.4) | the master tune |
| `system.receive_block` | the receive block | the voice block |
| `system.transmit_block` | the transmit block | |
| `system.memory_protect` | the internal memory's protect, by its parameter change alone | |
| `system.program_change` | | whether it receives program changes at all |
| `system.program_select`, `system.performance_channel` | | the channel that selects performances, 0 for none, 1 to 16, or 17 for every one |
| the first two parts' channels, and with them whether they are on and whether a split divides their keys, as the first table has it | the omni mode and the receive channels | |
| every part's `part.key_filter` | the notes that it takes | the notes that it receives |

- The rest of a set-up is kept. The protect comes by its parameter change alone since the DX7s and the TX802 leave it out of their dumps [DX7S-MANUAL] [TX802-SYSEX], and since a file that holds a set-up would otherwise close the memories to the next. The DX7II's table of 64 program changes is that of those it sends; the TX802's tables of control and program changes, and its switches of what it receives on which channel, wait for M9b.
- **A request** for a performance or a system set-up is answered with what the parts and Keptone's set-up give back, and a request for the performances of a memory with those of Keptone's from the first place on, as many as the format has: an initial one where the place holds none of the format's instrument, which is reported. The initial system set-up is the DX7II's own [DX7II-MANUAL]; the TX802's, which no document gives, has every message received on the channels of its performance, its tables at what they name themselves and the performances' table off.

### 11.8 What voices cost

`keptone-tools bench` tells the share of real time that voices take on the processor at hand, on one thread. The patch, the velocity, the channel, the settings, the rate and the blocks are given as `keptone-tools render` takes them (§11.5). It holds `--voices N` notes, 16 by default, from the first sample on, each two keys above the one before from `--note K` on, 40 by default, and from the first again after the highest, `voice.count` being raised to as many. `--seconds S` of them, 1 by default, are rendered `--rounds N` times, 5 by default, each block timed by itself, and of its times the least counts, so that what else the machine does in a round is not taken for the engine's. Printed are how many voices sound at the end, the sum of the blocks' times over the time that they last, and the largest share that one block takes of its own time, since a host has to have each block in time.

`--table`, in the place of a file, times VOICE INIT by each of the 32 algorithms at six depths of modulation, and by two of them with faster modulators: the table of [LOAD.md](LOAD.md), which says what it means and on which processor it was made. `--loops` times the inner loops of §10.4 by themselves, each at every level of instructions that the processor has, its portable form first, on values like those that it is given where it takes the most of a voice's time: the nanoseconds that a value takes, the least of the rounds. By these a loop has a kernel at a level or has none (§10.2). How fast a machine is decides no test.

## 12. Dependencies

### 12.1 Policy

Dependencies are kept to the minimum for their own sake, not banned. Each one is justified in `docs/DEPENDENCIES.md`: what it does, why writing it would cost more, its license and its pinned version or commit.

- crates.io crates are allowed when justified. `cargo --locked` always.
- Git submodules are pinned commits.

### 12.2 Current list

| Dependency | Kind | Where | License | Why |
| --- | --- | --- | --- | --- |
| CLAP headers | submodule | keptone-clap's layout test, for which `ci/clap.sh` fetches them | MIT | the ABI's source of truth |
| VST 3 C API | submodule | keptone-vst3's layout test, for which `ci/vst3.sh` fetches its header | BSD-3-Clause | the same for VST 3 |
| FreeType, HarfBuzz | submodules | keptone-ui | FreeType (FTL or GPLv2), HarfBuzz (Old MIT) | text. Record which FreeType license option is taken, and why, in DEPENDENCIES.md |
| CORE-MATH | the few files that the tests compile, as they are at a pinned commit | tests only | MIT | correctly rounded oracle |
| MTS-ESP client | submodule | optional feature | 0BSD | dynamic tuning (loads the user's `libMTS`) |
| libfuzzer-sys | crates.io | fuzz/libfuzzer only | (MIT OR Apache-2.0) AND NCSA | coverage-guided fuzzing |
| Python: mpmath, numpy, scipy | pip | scripts/ only | BSD | high-precision references, filter checks |

### 12.3 Testing tools

These are not dependencies of the product: clap-validator, pluginval, auval, Intel SDE, Miri, and cargo-fuzz.

## 13. Build, toolchain and CI

### 13.1 Toolchain

As kiral and JPEG-Unround:

- Rust latest stable; edition 2024; `rust-version` set to the stable release at project start.
- `rustfmt` with 120 columns.
- LLD on every system: `lld-link` on Windows; Clang as the linker driver with `-fuse-ld=lld` elsewhere.
- LLVM pinned in `ci/setup.sh` (LLVM 23.1.x as in kiral, checked by SHA-256).
- The plugins are built in a profile of their own, `dist`, the release's with the code of all crates compiled as one (`lto = "fat"`, `codegen-units = 1`): voices of moderate depth then take a sixteenth less of a processor, and the build half a minute more. The tests take the release's, since each of some ninety test programs would take that half a minute.
- C23 with Clang, extensions off, for the project's C, which only its tests compile: the oracle of CORE-MATH and the layout tests (§7). The project has no C++ of its own.
- Every signal and every coefficient is computed in Rust, which never contracts floating-point operations on its own: its FMAs are those of explicit `mul_add`s and of the assembly kernels (§10). The tests' oracle compiles CORE-MATH's files with contraction off (`-ffp-contract=off`), one of the two settings that its README allows.

### 13.2 CI jobs

GitHub Actions, plain git checkout, no third-party actions:

1. **rust** (Linux, Windows, macOS): `cargo fmt --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`; the documentation with every rustdoc warning an error; tests in the dev profile, which checks arithmetic for overflow and holds the debug assertions at the first level of optimization, and in the release's, at every level the runner has, with the headers of CLAP and of VST 3 that `ci/clap.sh` and `ci/vst3.sh` fetch for them and, on macOS, those of the Audio Unit in the system's SDK, and in the release's the note of every conformance patch at four rates against its render at twice each (MATH §16.1), and the zipper noise of every destination against its baselines in `bench/baselines.toml` (MATH §16.2).
2. **targets**: the x86-64-v4 build, tested where the runner has AVX-512. The v3 build is the default one (§10.1), which the rust job builds and tests. **emulated**, daily (`.github/workflows/levels.yml`): the tests under Intel's SDE (`ci/emulated.sh`) as the first processors with all of x86-64-v3 and of x86-64-v4, a later one without AVX-512 and two later ones with it, at each of which the kernels for its level run. **loads**, with it: what voices cost on each system's runner, by either build, and what the inner loops take there at each level (§11.8), printed and asked for nothing.
3. **plugins** (`ci/plugins.sh`): each format's plugin built in the `dist` profile (§13.1) and put into its bundle on the systems that have the format, and validated there: the CLAP plugin with clap-validator (M5a), the VST3 one with pluginval at strictness 10 (M6a), and the AUv2 one with that and with auval (M6b). The Audio Unit is spared one of pluginval's tests, "Discrete parameter state restoration", whose outcome its host leaves to chance: whenever JUCE, by which pluginval hosts Audio Units, has set a state, it tells itself of every parameter's value, hears of them later, on another thread and as they were when it told, and takes one that comes late for the parameter's in the place of the one that it has read since. The tests of `keptone-auv2` ask the same of every parameter, on every system.
4. **sanitizers** (`ci/sanitizers.sh`), on Ubuntu:
   - RTSan on a host simulator that drives a plugin's `process` through its ABI with random events;
   - ASan and TSan on the same simulator, which calls the plugin from the threads that a host uses, by the stable toolchain's two platforms that have the one or the other in whatever is built for them, the standard library among it;
   - Miri on the simulator over short sessions, for the `unsafe` of `keptone-clap`.
5. **fuzz**: on push, every libFuzzer target for a minute; daily, for thirty minutes each (`.github/workflows/fuzz.yml`), carrying on from the corpus the last daily run kept as an artifact. Earlier crashes are replayed first (ADLplug-Next's `ci/fuzz.sh` behaviour). cargo-fuzz builds the targets with the address sanitizer, for the same platform as the sanitizers job, and with overflow checks and debug assertions; each target holds its parser to the same property as the parser's mutation tests.
6. **reuse**: `reuse lint`. **python**: `ruff`.

## 14. Legal hygiene

- AGPL-3.0-or-later; REUSE with SPDX headers on every file. Keptone may also be used over a network, by a service that renders notes or a host that runs on another machine, and the AGPL asks whoever offers a modified version in that way to offer its users the source of it too (its section 13), where the GPL asks this only of those who convey copies.
- No Yamaha firmware, ROM tables or factory voices in the repository or the packages. The project's own original bank is made later.
- Tables taken from MSFA (Apache-2.0) are cited where they are used.
- Firmware behaviour is learned from [AJXS-ROM] and written independently. Never translate its code: algorithms are not copyrightable, but a line-by-line translation could be a derivative of Yamaha's firmware. A law that the firmware computes from a table of its ROM is written in a form of Keptone's own that behaves as it does, never as a copy of the table (MATH §0.4).
- [VDX7] needs a ROM the user owns. It may be used locally to measure timings, never in CI or the product.
- "DX7", "Yamaha" and the names of the other instruments appear only descriptively ("compatible with DX7 SysEx"), as text: never in the product name, and never as a logo, the front panels (UI.md §2.6) included. "VST" is used per Steinberg's rules if at all.

(This is engineering hygiene, not legal advice.)

### 14.1 The name

**Keptone**: Kepler + tone. The feedback operator is solved through Kepler's equation (MATH §9). Spelling and casing:

- "Keptone" in prose;
- `keptone` for the repository, crates (`keptone-*`), file extensions (`.keptone-theme`) and identifiers;
- `KEPTONE_` for environment variables.

Checks made on 2026-11-16, before choosing:

| Where | Result |
| --- | --- |
| crates.io | `keptone` not taken |
| GitHub | no repository named `keptone` |
| Web (products, synths, plugins) | nothing named Keptone |
| USPTO trademark search (wordmark) | no records |
| J-PlatPat (JPO), mark text KEPTONE / ケプトーン | no records |
| J-PlatPat, phonetic-similarity search ケプトーン, class 9 | 5 live registrations, none identical: CEPTON and §C∞CEPTON (セプトン; lidar company, classes 9/37/42), SEPTON (セプトン), REPTON (リプトン/レプトン), F-tone (エフトーン). The nearest differ in the first sound and the long vowel. |

Not checked: EUIPO, WIPO Madrid. A registration, if ever wanted, needs a proper clearance search by a professional first.

The earlier working name SIXOP was dropped: it is an anagram of Korg's *opsix*, a six-operator FM synthesizer, in the same class of goods.

## 15. Open decisions

These are recorded here and settled by the author (and GRØVeN where it is their use):

1. ~~The product name~~ — **decided: Keptone** (2026-11-16; §14.1).
2. ~~The law for β ≥ 1~~ — **decided: the lag alone** (2026-12-24; MATH §9.5). The DX7's recurrence at the engine's rate gives a signal that follows that rate and, at FB 7 and full level, one that the last place of its numbers decides after some hundred samples at most notes (MATH §9.1); and a loop gain held below 1 leaves another signal wherever β passes it, from FB 5 on at full level, as far from the lag's as the signal is large.
3. **EG clock** 49 096 vs 44 100 (MATH §4.1), by verification.
4. ~~The default AA preset~~ — **decided: none** (2026-12-24; MATH §10). The output is the integral of the signal and folds nothing. At 48 kHz the conformance patches' notes lie −277 to −307 dB from their renders at twice the rate; as samples at 96 kHz, with their discontinuities band-limited over 16 of them and a filter that decimated them, they had lain −36 to −150 dB from the ideal in the passband.
5. **GRØVeN's priorities**: which DAW (Logic → AUv2 first?), and whether the librarian or the sound engine matters more to him first.
6. **GUI**: confirm §8 (renderer architecture) and `docs/UI.md` §9 (its open questions).
7. ~~Dump requests and panel switches~~ — **decided** (2026-11-17; §11.2, UI.md §2.6).
8. ~~The DX1's performance~~ — **decided** (2026-11-17; §6.4, §11.2).
9. ~~The DX7II's data~~ — **decided** (2026-11-17; §11.2, §16).
10. ~~The fractional scaling's offset~~ — **decided: two's complement** (2026-11-17; §11.2).
11. ~~How far the family reaches~~ — **decided: the DX7's six-operator family** (2026-11-17; §6.4).
12. ~~How many parts by default~~ — **decided: 2** (2026-11-17; §6.4).
13. ~~The function data or the supplement~~ — **decided: the supplement, as the DX7II** (2026-11-17; MATH §13.5).
14. ~~How each law continues beyond its scale~~ — **decided: its formula as written, its table along its end steps, a limit of the instrument acting on the parameters on their scales** (2026-11-19; MATH §0.5, §0.7).
15. **Parameter IDs for more parts and operators** (§7.4): an ID gives a part's index 16 bits and a number 12, so that a part past the 65 536th has no IDs, and the voice's numbers, the DX7's for six operators, leave no room for an operator past some 185 once `graph.operators` exceeds 6. To be designed again with M8b, where the count of operators grows.
16. ~~Antiderivative antialiasing of any order~~ — **decided: none** (2026-12-24; item 18).
17. ~~Oversampling by factors other than powers of two~~ — **decided: no oversampling** (2026-12-24; MATH §10).
18. ~~Antiderivative antialiasing~~ — **decided: none** (2026-12-24; MATH §10). It averages an operator's output over a kernel in time, a box of a sample or a tent of two, in closed form where the phase is linear within a sample [PARKER-ADAA, BILBAO-ADAA], and a modulator or the relaxation's lag bends it there. Measured at 48 kHz against renders at 64 times the rate and more, each note held 0.2 s, the conformance patches `pair`, `layered`, `feedback` and `loop2` at M = 2 lie at −68.7, −56.0, −17.0 and −40.6 dB under the tent, against −120.0, −118.4, −40.4 and −75.2 dB as point samples, and a self-loop at FB 6 under the relaxation's lag, OP6 alone at OL 99 on algorithm 32 at M = 1, at −28.8 dB against −74.3 dB; the kernels leave less only where the phase is linear, in a self-loop solved without lag, −52.7 dB against −38.3 dB at FB 7 with its loop gain held below 1, and cost 20 to 35 % more. They lower a modulator's index besides, by 3.5 % at 10 kHz under the tent at an engine rate of 96 kHz, which no equaliser of the output undoes.
19. ~~The plugin's identifier~~ — **decided: `jp.yumakakei.keptone`** (2026-12-23; §7.6).
20. **The standalone program** (§7.2): whether the audio and MIDI devices of each system are reached through functions declared by hand, as the other functions of the systems are, or through a library. After M9.
21. **The pressure of single keys on the DX1** (§11.7): whether M9b gives a law to each operator's sensitivity to it, with the rates at which its effect decays and releases [DX1-SERVICE].

## 16. Milestones

Each milestone ends with its tests green in CI and its docs updated. An item tagged **verify** in MATH that a milestone uses is resolved in `docs/VERIFICATION.md` before the milestone closes: decided, or provisional where no independent source can settle it (MATH §0.4).

| M | Content | Exit criteria |
| --- | --- | --- |
| M0 | Scaffold: workspace, lints, toolchain files, REUSE, CI skeleton, docs in place. | CI green on three OSes with empty crates. |
| M1 | `keptone-math`: sin2pi, cos2pi, sinc, sinc′, exp2; Kepler solver; Kapteyn DFT tables and bounds. `scripts/` reference vectors. | MATH §16 rows for these pass. |
| M2 | `keptone-model`: typed patch and function data, `.syx` codecs of the DX7's and its family's data (§11.2), parameter-change and request messages, native state format with docs/STATE-FORMAT.md, `.scl`/`.kbm`. Fuzz targets and mutation tests with regressions. | Round trips byte-identical; fuzzing clean for a CI day. |
| M3 | `keptone-engine` headless, at the host's rate (M = 1): pitch, levels, EG, PEG, LFO, controllers, graph, implicit feedback, voices, parts: the notes a part takes and its note limit (MATH §13.5). `keptone-tools render`. The engine refuses at activation, by name, a setting whose value it does not compute, so that no render differs silently from MATH: `tuning.source` other than `12-tet`, and `graph.operators` other than 6. | Rate and block independence; EG tests; algorithm-data test of three sources; a part's output, with voices to spare, the same whatever the other parts play. |
| M4 | Antialiasing of a sampled signal: oversampling with halfbands of linear phase, band-limited residuals of the output's discontinuities, a self-loop's Fourier series cut at the Nyquist frequency, and an alias metric against a reference renderer. M5c puts the integral of the signal in the place of all of it. | The metric's baselines recorded at four rates; block independence and finiteness. |
| M5a | `keptone-rt`, `keptone-host` and `keptone-clap`, a plugin that plays: the parameters, with modulation per note, the state, notes by their identifiers, note expressions, MIDI 1.0 and 2.0 and MPE, the system-exclusive messages of voices and function data, Scala tunings, a memory of voices from which program changes select, 64-bit audio, latency, tail and voice-info, and the parts' channels (§6.4). The engine made real-time: what it computes anew at every sample without need is kept, its results within the same bounds of error (MATH §0.2). The engine plays in the tunings of Scala's files (MATH §2.1), and refuses, by name, `tuning.source = mts-esp`. It moves the controllers' positions, the bend, the per-note pitch, a note's volume and the feedback in lines (MATH §7.1). | clap-validator clean on the three systems; RTSan clean on random sessions; block independence and reproducibility (MATH §0) through the plugin's ABI; at the defaults and 48 kHz, sixteen voices of six sounding operators take at most half the time of one performance core of an i7-1360P. |
| M5b | The family's performances and system set-ups as parts and as Keptone's own set-up, a memory of performances, what program changes select, the blocks of the memory of voices, and the answers to the requests for them (§11.7). | They become parts and come back byte for byte, and a change of one parameter changes what it names alone. |
| M5c | The output as an integral of the continuous signal against a low-pass kernel, in place of samples at a multiple of the host's rate that a filter decimates. The laws of a voice are evaluated between the instants at which one of them changes its form, at the nodes of Gauss–Legendre panels whose lengths a bound of their error sets; the feedback's lag is solved by Taylor's method of order 24; and the nodes are spread onto one grid, on which one filter gives the host's samples. The oversampling, the residuals of the discontinuities and the band-limited form of the feedback go. Parameters move in straight lines between the instants that a host gives, and every law is computed along them. | Renders of steady notes and of notes whose laws all move lie within stated bounds of the exact signal, up to the edge of the output's band, at 44.1 to 768 kHz, at the level of binary64's roundings; clap-validator and RTSan clean; at the defaults and 48 kHz, sixteen voices of six sounding operators, eight of whose parameters move, take at most half the time of one performance core of an i7-1360P. |
| M6a | `keptone-vst3` (§7.2): the plugin as one object, a host's curves as they are drawn, MIDI's controllers in binary64, the memories' names as lists of programs, note expressions and system-exclusive messages. | pluginval at strictness 10 passes on the three systems, Steinberg's validator in it; RTSan, ASan and TSan clean on random sessions through its ABI; a curve that a host cuts into blocks of any lengths sounds as the engine's own line does, within the same bounds of error (MATH §0.2). |
| M6b | `keptone-auv2` (§7.2): an instance that a host calls from any thread, its parameters' values in cells, what it says before a render in a queue of many producers, its ramps as the lines that they are, notes that start by a pitch with a fraction, MIDI 2.0's packets, dumps, and the state as a preset's dictionary. | auval, and pluginval at strictness 10 but for one test (§13.2), pass on macOS; RTSan, ASan and TSan clean on random sessions through its ABI; a ramp that a host cuts into renders of any lengths sounds as the engine's own line does, within the same bounds of error (MATH §0.2). |
| M7 | Less work for each voice, above all where the modulation is deep, and `keptone-kernels`: kernels in assembly for AVX2, AVX-512 and NEON wherever they gain over the portable form in time, in instructions or in error (§10.2). The tests at every level of a processor's instructions (§13.2), and a report of what voices cost (`docs/LOAD.md`). | Contracts met at every level, and the engine's renders within their bounds at each; every loop of §10.4 measured at each level, and what its kernels gain recorded. |
| M8a | `keptone-platform` + `keptone-render`: windows on four systems; `cpu.rs`, then `d3d11.rs`, `metal.rs`, `vulkan.rs`; device sharing, loss and fallback. | Scene-equivalence tests pass against `cpu.rs`; a test editor opens in Bitwig, REAPER, Logic and Ardour (X11) and as a Wayland floating window; an idle editor draws no frames. |
| M8b | `keptone-ui`: the editor of `docs/UI.md`, including the graph editor, user graphs (MATH §8.4) with the law of the components that MATH §9.6 leaves silent, and the front panels of the family (UI.md §2.6). | UI.md §8 tests pass; event-sequence fuzzing clean; no RTSan reports with the editor open. |
| M9a | Voices of the family: what a voice's supplement does (amplitude modulation sensitivity 0–7, the pitch EG's range, velocity switch and rate scaling, the LFO's key trigger, unison and its detune, random pitch, the pitch bend's modes, portamento's steps, the controllers and their biases), fractional scaling and micro tuning, each a law of Keptone's own that keeps what a voice's data means (§6.4). | Every law in MATH with its source, its verify items resolved in `docs/VERIFICATION.md`. |
| M9b | Parts at the family's level: detune, volume, pan and what moves it, EG forced damp, alternate groups, the foot switch's functions, and the tables of program and control changes. | Every law in MATH; the family's performances and system set-ups play through parts as far as Keptone's features take them. |
| M10 | Extensions: MTS-ESP, per-voice algorithms, the standalone program (§7.2). | Each behind its setting, with tests. |
