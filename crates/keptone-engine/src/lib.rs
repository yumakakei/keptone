// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone's synthesizer: voices, envelopes, the LFO, the operator graph, feedback and
//! the output (docs/MATH.md §1–§14).
//!
//! The engine accepts only patches compiled from `keptone-model`'s typed values, and
//! compiles them on the main thread. It owns no threads, and allocates only when it is
//! prepared for a sample rate and a set of settings. What it plays is a signal in
//! continuous time, and its output that signal's integral with a low-pass filter's
//! response at each host sample (§11): so an output lies within the same bounds of
//! the ideal one however the host splits time into blocks, and at every rate it holds
//! what that rate's band holds of the one signal (§0.3).
//!
//! - [`compile`]: a part's compiled patch, what its voices play, its patch and function
//!   data as the laws take them;
//! - [`configuration`]: the settings that the engine takes, typed, and those whose values
//!   it does not compute yet, which it refuses;
//! - [`control`]: the controllers' depths, the depths of the LFO's modulations, the EG
//!   bias, the amplitude that an operator keeps and the level by which that lowers it,
//!   the LFO's pitch, and the bend;
//! - [`eg`]: the operator envelope, the laws of its rates and segments, the rate and its
//!   speed, the attack and the jump that starts it, and the wait, and in
//!   [`eg::envelope`] the envelope that runs its segments by them, timed as the DX7's,
//!   through its key events, holds and live changes;
//! - [`engine`]: the engine, its parts and their slots, the stream of timed events that is
//!   its input, and its output, rendered in quanta of 16 samples;
//! - [`feedback`]: the feedback's strength κ, and the delay-free solution of a loop through
//!   several operators;
//! - [`graph`]: the order in which a voice evaluates its operators, a graph's strongly
//!   connected components, for any graph, and in [`graph::evaluation`] their evaluation
//!   over a stretch of time, in panels of 32 nodes, with the lag of what loops feed back;
//! - [`keyed`]: a note's way through the keys of a tuning, along which its bend, its own
//!   pitch and its portamento take it;
//! - [`level`]: the level curve, an operator's offset from its output level, its keyboard
//!   level scaling and the key's velocity, the envelope's part of an operator's total
//!   level, the total level and its gain;
//! - [`lfo`]: the LFO, its frequency, phase, waves, sample-and-hold values and the fade of
//!   its delay;
//! - [`moves`]: what moves a voice's pitch and its tremolo over a stretch of time, and how
//!   far each of these laws keeps its form;
//! - [`peg`]: the pitch envelope, its levels and speeds from the DX7's tables and the
//!   envelope that moves a voice's pitch through them;
//! - [`portamento`]: the portamento's speed, and a voice's glide toward its target, with
//!   glissando or without;
//! - [`pitch`]: the laws of pitch and frequency, from the key after transposition and
//!   12-TET to an operator's ratio, detune and fixed pitch;
//! - [`positions`]: the controllers' positions on their way from one value to the next, and
//!   what they give a voice meanwhile: the depths of the LFO's modulations, the EG bias,
//!   the bend and the per-note pitch;
//! - [`random`]: the random source, `SplitMix64` read at counters, and a part's streams;
//! - [`time`]: the instants at which segments start and from which they count their time,
//!   and the places in a quantum;
//! - [`tuning`]: the pitches that 12-TET or the tuning of Scala's files gives the keys, and
//!   what lies some keys or some octaves from a key;
//! - [`voice`]: one voice, the note it plays and its operators' phases, envelopes, offsets
//!   and switches, taken over time in stretches in which none of its laws changes its form.
#![forbid(unsafe_code)]

mod binary64;
pub mod compile;
pub mod configuration;
pub mod control;
pub mod eg;
pub mod engine;
pub mod feedback;
pub mod graph;
pub mod keyed;
pub mod level;
pub mod lfo;
pub mod moves;
pub mod peg;
pub mod pitch;
pub mod portamento;
pub mod positions;
pub mod random;
mod steps;
pub mod time;
pub mod tuning;
pub mod voice;
