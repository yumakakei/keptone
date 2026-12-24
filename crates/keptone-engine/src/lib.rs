// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone's synthesizer: voices, envelopes, the LFO, the operator graph,
//! feedback, oversampling and the mix (docs/MATH.md §1–§14).
//!
//! The engine accepts only patches compiled from `keptone-model`'s typed values,
//! and compiles them on the main thread. It owns no threads, and allocates only
//! when it is prepared for a sample rate and a set of settings. Its output lies
//! within the same bounds of the ideal signal however the host splits time into
//! blocks, and agrees in the audible band at every sample rate (MATH §0.3).
//!
//! It is filled in milestones M3 and M4 (docs/DESIGN.md §16). So far:
//!
//! - [`compile`]: a part's compiled patch, what its voices play, its patch and
//!   function data as the laws take them;
//! - [`configuration`]: the settings that the engine takes, typed, and those
//!   whose values it does not compute yet, which it refuses;
//! - [`control`]: the controllers' depths, the depths of the LFO's
//!   modulations, the EG bias, the amplitude that an operator keeps and the
//!   level by which that lowers it, the LFO's pitch, and the bend;
//! - [`eg`]: the operator envelope, the laws of its rates and segments, the
//!   rate and its speed, the attack and the jump that starts it, and the wait,
//!   and in [`eg::envelope`] the envelope that runs its segments by them, timed
//!   as the DX7's, through its key events, holds and live changes, and in
//!   [`eg::progress`] a segment's progress over a piece of a sample on which
//!   its rates' key moves;
//! - [`engine`]: the engine, its parts and their slots, the stream of timed
//!   events that is its input, and its output, rendered an engine sample at a
//!   time;
//! - [`equaliser`]: each part's equaliser of the kernels' droop, its design
//!   for a configuration and the filter that runs it;
//! - [`feedback`]: an operator's feedback, the scale of FB and the loop gain,
//!   the delay-free point solution and the models for a loop gain of 1 and
//!   more: relaxation, the DX7's recurrence and clamp;
//! - [`graph`]: the order in which a voice evaluates its operators, a graph's
//!   strongly connected components, for any graph, and the instants at which
//!   it evaluates them under the kernels of antialiasing;
//! - [`jet`]: a quantity's value, slope and curvature in time at an instant,
//!   which the jumps of a voice's output at a discontinuity take;
//! - [`keyed`]: a note's way through the keys of a tuning, along which its bend, its
//!   own pitch and its portamento take it;
//! - [`level`]: the level curve, an operator's offset from its output level,
//!   its keyboard level scaling and the key's velocity, the envelope's part of
//!   an operator's total level, the total level and its gain;
//! - [`lfo`]: the LFO, its frequency, phase, waves, sample-and-hold values and
//!   the fade of its delay;
//! - [`peg`]: the pitch envelope, its levels and speeds from the DX7's tables
//!   and the envelope that moves a voice's pitch through them;
//! - [`pieces`]: the pieces of a sample, the signals that move a voice's
//!   pitch within it split at their corners and jumps, and the parts on which
//!   each operator's increment is integrated;
//! - [`portamento`]: the portamento's speed, and a voice's glide toward its
//!   target, with glissando or without;
//! - [`pitch`]: the laws of pitch and frequency, from the key after
//!   transposition and 12-TET to an operator's ratio, detune and fixed pitch,
//!   and in [`pitch::phase`] the phase that the frequency advances;
//! - [`positions`]: the controllers' positions on their way from one value to
//!   the next, and what they give a voice meanwhile: the depths of the LFO's
//!   modulations, the EG bias, the bend and the per-note pitch;
//! - [`random`]: the random source, `SplitMix64` read at counters, and a part's
//!   streams;
//! - [`resample`]: a part's decimators, the halfband stages that take its sum
//!   from the engine's rate down to the host's, and the design of a part's
//!   output filters, with the output's latency and response;
//! - [`slide`]: how an operator's offset moves over a sample with the key of its
//!   level's scaling, where that key moves with the pitch;
//! - [`time`]: the instants at which segments start and from which they count
//!   their time;
//! - [`tuning`]: the pitches that 12-TET or the tuning of Scala's files gives the
//!   keys, and what lies some keys or some octaves from a key;
//! - [`voice`]: one voice, the note it plays and its operators' phases,
//!   envelopes, offsets and switches, integrated over each engine sample and
//!   evaluated through its graph at the sample's instant.
#![forbid(unsafe_code)]

mod binary64;
pub mod compile;
pub mod configuration;
pub mod control;
pub mod eg;
pub mod engine;
pub mod equaliser;
pub mod feedback;
pub mod graph;
pub mod jet;
pub mod keyed;
pub mod level;
pub mod lfo;
pub mod peg;
pub mod pieces;
pub mod pitch;
pub mod portamento;
pub mod positions;
pub mod random;
pub mod resample;
pub mod slide;
mod steps;
pub mod time;
pub mod tuning;
pub mod voice;
