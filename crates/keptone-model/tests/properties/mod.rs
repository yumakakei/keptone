// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a parser makes of any bytes, held to what it promises: a property of
//! an input of any bytes for each parser, which panics where the parser breaks
//! its promise. The mutation tests of keptone-model (`any_bytes.rs`) check them
//! on inputs changed at random, and the fuzz targets of fuzz/libfuzzer, which
//! take this file by its path, on what libFuzzer makes up: the two check the
//! same.

#![allow(dead_code, reason = "each fuzz target takes the property of its own parser")]

use std::fmt::Write as _;

use keptone_model::json::{self, DEFAULT_MAX_DEPTH, Value};
use keptone_model::scala::{self, Mapping, Pitch, Scale};
use keptone_model::state;
use keptone_model::syx::{
    self, Content, Dump, Export, ExportOutOfRange, Finding, Loss, Options, OutOfRange, ParameterChange,
    PerformanceLoss, Sysex,
};
use keptone_model::voice::Rounding;

/// How the writers write by default: `syx.export_out_of_range = keep`, a number
/// beyond its scale as far as its field holds it.
const KEEP: Export = Export {
    rounding: Rounding::Nearest,
    out_of_range: ExportOutOfRange::Keep,
};

/// How the writers write under `syx.export_out_of_range = clamp`, a number
/// beyond its scale as its scale's nearer end.
const CLAMP: Export = Export {
    rounding: Rounding::Nearest,
    out_of_range: ExportOutOfRange::Clamp,
};

/// A file read with every choice of the options. The messages lie in the file
/// one after another, and every message read, written again, is read back with
/// nothing to report and the same in every way: a dump with the same channel
/// and voices, a parameter change with the same channel and change, a request
/// with the same channel and request. A message read with nothing to report is
/// written back byte for byte as it was, a dump of more than 64 groups as
/// messages of 64 each, the last of those left, which are read back as one
/// dump (docs/MATH.md §16); a dump read under `clamp` or `reject`, whose numbers
/// all lie on their scales, is written alike whether the writers keep numbers
/// beyond their scales or clamp them. And under `keep` every message reads as
/// under `clamp` but for the numbers beyond their scales, which the writers
/// write back as they were read.
pub fn read_syx(input: &[u8]) {
    let strict = Options {
        accept_bad_checksum: false,
        out_of_range: OutOfRange::Reject,
    };
    for accept_bad_checksum in [true, false] {
        kept_as_clamped(input, accept_bad_checksum);
        for out_of_range in [OutOfRange::Clamp, OutOfRange::Reject] {
            let options = Options {
                accept_bad_checksum,
                out_of_range,
            };
            let mut end = 0;
            for message in syx::read(input, options) {
                assert!(message.offset >= end && message.length > 0);
                end = message.offset + message.length;
                assert!(end <= input.len());
                let Ok(sysex) = message.result else {
                    continue;
                };
                let (_, from) = input.split_at(message.offset);
                let (read, _) = from.split_at(message.length);
                match sysex {
                    Sysex::Dump(dump) => {
                        let written = written_again(&dump);
                        assert_eq!(self::written(&dump, CLAMP).0, written);
                        if dump.findings.is_empty() && groups(&dump.content) <= 64 {
                            assert_eq!(written, read);
                        }
                        let again = read_back(&written, strict);
                        assert_eq!(again.findings, []);
                        assert_eq!(again.channel, dump.channel);
                        assert_eq!(again.content, dump.content);
                    }
                    Sysex::Change(change) => {
                        let written = syx::write_change(change.channel, change.change);
                        if change.finding.is_none() {
                            assert_eq!(written, read);
                        }
                        let again = syx::decode(&written, strict);
                        let expected = ParameterChange {
                            finding: None,
                            ..change
                        };
                        assert_eq!(again, Ok(Sysex::Change(expected)));
                    }
                    Sysex::Request(request) => {
                        let written = syx::write_request(request.channel, request.requested);
                        assert_eq!(written, read);
                        assert_eq!(syx::decode(&written, strict), Ok(Sysex::Request(request)));
                    }
                }
            }
        }
    }
}

/// A file read under `keep`, message by message against the same file read
/// under `clamp`: each message refused alike, or read alike, with the same
/// findings. Each dump, whose numbers beyond their scales `keep` holds where
/// `clamp` holds their scales' ends, is written as the bytes of the dump read
/// under `clamp` where the writers clamp; where they keep, the default, it is
/// written as it was read, every value held exactly and read back so, and byte
/// for byte where every finding is of a number beyond its scale. Each parameter
/// change is the same but for a number's step beyond its scale, which `keep`
/// carries as it came, so that it is written back as it was read.
fn kept_as_clamped(input: &[u8], accept_bad_checksum: bool) {
    let options = |out_of_range| Options {
        accept_bad_checksum,
        out_of_range,
    };
    let read = |out_of_range| syx::read(input, options(out_of_range)).collect::<Vec<_>>();
    let (kept, clamped) = (read(OutOfRange::Keep), read(OutOfRange::Clamp));
    assert_eq!(kept.len(), clamped.len());
    for (kept, clamped) in kept.into_iter().zip(clamped) {
        assert_eq!((kept.offset, kept.length), (clamped.offset, clamped.length));
        let read = &input[kept.offset..kept.offset + kept.length];
        match (kept.result, clamped.result) {
            (Ok(Sysex::Dump(kept)), Ok(Sysex::Dump(clamped))) => {
                assert_eq!((kept.channel, &kept.findings), (clamped.channel, &clamped.findings));
                assert_eq!(written(&kept, CLAMP).0, written(&clamped, KEEP).0);
                let (again, exact) = written(&kept, KEEP);
                assert!(exact, "a dump read under keep is not written again as it was read");
                let back = read_back(&again, options(OutOfRange::Keep));
                assert!(back.findings.iter().all(kept_as_read));
                assert_eq!((back.channel, &back.content), (kept.channel, &kept.content));
                if kept.findings.iter().all(kept_as_read) && groups(&kept.content) <= 64 {
                    assert_eq!(again, read);
                }
            }
            (Ok(Sysex::Change(kept)), Ok(Sysex::Change(clamped))) => {
                assert_eq!((kept.channel, kept.finding), (clamped.channel, clamped.finding));
                if kept.change != clamped.change {
                    assert!(kept.finding.is_some());
                    assert_eq!(syx::write_change(kept.channel, kept.change), read);
                }
            }
            (kept, clamped) => assert_eq!(kept, clamped),
        }
    }
}

/// Whether a finding is of a number's step beyond its scale, which a message
/// read under `keep` holds as it came, and which the writers write back as it
/// was read where they keep numbers beyond their scales.
fn kept_as_read(finding: &Finding) -> bool {
    match *finding {
        Finding::OutOfRange { parameter, .. } => parameter.is_number(),
        Finding::FunctionOutOfRange { parameter, .. } => parameter.is_number(),
        Finding::PerformanceOutOfRange { parameter, .. } => parameter.is_number(),
        Finding::DxPerformanceOutOfRange { parameter, .. } => parameter.is_number(),
        Finding::SupplementOutOfRange { parameter, .. } => parameter.is_number(),
        Finding::Dx7iiPerformanceOutOfRange { parameter, .. } => parameter.is_number(),
        Finding::SystemOutOfRange { parameter, .. } => parameter.is_number(),
        Finding::Tx802PerformanceOutOfRange { parameter, .. } => parameter.is_number(),
        Finding::ScalingOutOfRange { parameter, .. } => parameter.group() != 0,
        Finding::MicroTuningOutOfRange { .. } => true,
        _ => false,
    }
}

/// The groups of a dump's universal bulk dump: one for each micro tuning,
/// fractional scaling or performance of the TX802's memory, and one for any
/// other dump.
fn groups(content: &Content) -> usize {
    match content {
        Content::MicroTunings(tunings) => tunings.len(),
        Content::FractionalScalings(scalings) => scalings.len(),
        Content::Tx802Performances(performances) => performances.len(),
        _ => 1,
    }
}

/// The dump that a dump's messages written again hold: each on the same
/// channel, every message but the last of a dump of several groups holding 64,
/// and the groups and the findings of them all one dump's.
fn read_back(written: &[u8], options: Options) -> Dump {
    let mut messages = syx::read(written, options).map(|message| match message.result {
        Ok(Sysex::Dump(dump)) => (message.offset, message.length, dump),
        _ => panic!("a dump written is not read back as one"),
    });
    let Some((0, mut end, mut whole)) = messages.next() else {
        panic!("a dump written is not read back as one");
    };
    for (offset, length, dump) in messages {
        assert_eq!((offset, dump.channel), (end, whole.channel));
        whole.findings.extend(dump.findings);
        assert_eq!(groups(&whole.content) % 64, 0);
        end = offset + length;
        match (&mut whole.content, dump.content) {
            (Content::MicroTunings(all), Content::MicroTunings(more)) => all.extend(more),
            (Content::FractionalScalings(all), Content::FractionalScalings(more)) => all.extend(more),
            (Content::Tx802Performances(all), Content::Tx802Performances(more)) => all.extend(more),
            _ => panic!("a dump of one group written as several messages"),
        }
    }
    assert_eq!(end, written.len());
    whole
}

/// A dump written again from what was read of it as `export` says, and whether
/// it holds what was read exactly.
fn written(dump: &Dump, export: Export) -> (Vec<u8>, bool) {
    let channel = dump.channel;
    match &dump.content {
        Content::Voice(voice) => {
            let (written, loss) = syx::write_voice(voice, channel, export);
            (written, loss == Loss::default())
        }
        Content::Bank(voices) => {
            let (written, loss) = syx::write_bank(voices, channel, export);
            (written, loss == Loss::default())
        }
        Content::Performance(performance) => {
            let (written, loss) = syx::write_performance(performance, channel, export);
            (written, loss == PerformanceLoss::default())
        }
        Content::Performances(performances) => {
            let (written, loss) = syx::write_performances(performances, channel, export);
            (written, loss == PerformanceLoss::default())
        }
        Content::Condition(condition) => (syx::write_condition(condition, channel), true),
        Content::Supplement(supplement) => {
            let (written, rounded) = syx::write_supplement(supplement, channel, export);
            (written, rounded.is_empty())
        }
        Content::Supplements(supplements) => {
            let (written, rounded) = syx::write_supplements(supplements, channel, export);
            (written, rounded.is_empty())
        }
        Content::Dx7iiPerformance(performance) => {
            let (written, rounded) = syx::write_dx7ii_performance(performance, channel, export);
            (written, rounded.is_empty())
        }
        Content::Dx7iiPerformances(performances) => {
            let (written, rounded) = syx::write_dx7ii_performances(performances, channel, export);
            (written, rounded.is_empty())
        }
        Content::SystemSetup(setup) => {
            let (written, rounded) = syx::write_system_setup(setup, channel, export);
            (written, rounded.is_empty())
        }
        Content::Dx7sSystemSetup(setup) => {
            let (written, lost) = syx::write_dx7s_system_setup(setup, channel, export);
            (written, lost.is_empty())
        }
        Content::MicroTuning(tuning) => {
            let (written, rounded) = syx::write_micro_tuning(tuning, channel, export);
            (written, rounded.is_empty())
        }
        Content::MicroTuningMemory { memory, tuning } => {
            let (written, rounded) = syx::write_micro_tuning_memory(*memory, tuning, channel, export);
            (written, rounded.is_empty())
        }
        Content::MicroTunings(tunings) => {
            let (written, rounded) = syx::write_micro_tunings(tunings, channel, export);
            (written, rounded.is_empty())
        }
        Content::FractionalScaling(scaling) => {
            let (written, rounded) = syx::write_fractional_scaling(scaling, channel, export);
            (written, rounded.is_empty())
        }
        Content::FractionalScalings(scalings) => {
            let (written, rounded) = syx::write_fractional_scalings(scalings, channel, export);
            (written, rounded.is_empty())
        }
        Content::Tx802Performance(performance) => {
            let (written, rounded) = syx::write_tx802_performance(performance, channel, export);
            (written, rounded.is_empty())
        }
        Content::Tx802Performances(performances) => {
            let (written, rounded) = syx::write_tx802_performances(performances, channel, export);
            (written, rounded.is_empty())
        }
        Content::Tx802SystemSetup(setup) => {
            let (written, rounded) = syx::write_tx802_system_setup(setup, channel, export);
            (written, rounded.is_empty())
        }
    }
}

/// A dump written again from what was read of it as the writers write by
/// default, which it holds exactly.
fn written_again(dump: &Dump) -> Vec<u8> {
    let (written, exact) = written(dump, KEEP);
    assert!(exact, "a dump read is not written again as it was read");
    written
}

/// A text read with no limit to its nesting, with the default limit and with
/// a limit of one level. Whatever reads within a limit reads the same with no
/// limit, and what does not read with no limit reads with none; a value
/// nests no deeper than its limit and gives no name twice in an object, and
/// is written in either form as a text that reads back as it; and an error
/// lies within the text.
pub fn read_json(input: &[u8]) {
    let unlimited = json::parse(input, usize::MAX);
    let limited = json::parse(input, DEFAULT_MAX_DEPTH);
    let flat = json::parse(input, 1);
    if let Ok(value) = &limited {
        assert!(depth(value) <= DEFAULT_MAX_DEPTH);
        assert!(names_once(value));
        assert_eq!(unlimited.as_ref().ok(), Some(value));
        // Written in lines, it reads back as itself; written canonically, as
        // a value whose canonical form is the same text. Only what nests no
        // deeper than the default is written in lines, whose text grows as the
        // square of the depth.
        let lines = json::write(value);
        assert_eq!(json::parse(lines.as_bytes(), DEFAULT_MAX_DEPTH).as_ref(), Ok(value));
        let canonical = json::write_canonical(value);
        let again = json::parse(canonical.as_bytes(), DEFAULT_MAX_DEPTH).expect("the canonical form, read");
        assert_eq!(json::write_canonical(&again), canonical);
    }
    if let Ok(value) = &flat {
        assert!(depth(value) <= 1);
        assert_eq!(limited.as_ref().ok(), Some(value));
    }
    if let Ok(value) = &unlimited {
        assert!(names_once(value));
    } else {
        assert!(limited.is_err() && flat.is_err());
    }
    for error in [&unlimited, &limited, &flat]
        .into_iter()
        .filter_map(|result| result.as_ref().err())
    {
        assert!(error.offset <= input.len() && error.line >= 1 && error.column >= 1);
    }
}

/// How deep a value's arrays and objects nest, counted without recursion.
fn depth(value: &Value) -> usize {
    let mut deepest = 0;
    let mut stack = vec![(value, 0)];
    while let Some((value, level)) = stack.pop() {
        let within: Vec<&Value> = match value {
            Value::Array(values) => values.iter().collect(),
            Value::Object(object) => object.iter().map(|(_, value)| value).collect(),
            _ => continue,
        };
        deepest = deepest.max(level + 1);
        stack.extend(within.into_iter().map(|value| (value, level + 1)));
    }
    deepest
}

/// Whether no object within a value gives a name twice, checked without
/// recursion.
fn names_once(value: &Value) -> bool {
    let mut stack = vec![value];
    while let Some(value) = stack.pop() {
        match value {
            Value::Array(values) => stack.extend(values),
            Value::Object(object) => {
                let mut names: Vec<&str> = object.iter().map(|(name, _)| name).collect();
                names.sort_unstable();
                if names.windows(2).any(|pair| pair[0] == pair[1]) {
                    return false;
                }
                stack.extend(object.iter().map(|(_, value)| value));
            }
            _ => {}
        }
    }
    true
}

/// A native state read, and, where it reads, written back and read again: the
/// same state, with nothing found, and then the same text written again
/// (docs/STATE-FORMAT.md). An error lies within the text after a byte order
/// mark at its start, and names a place in the state, as a JSON Pointer, unless
/// that text is not JSON or not an object.
pub fn read_state(input: &[u8]) {
    match state::read(input, DEFAULT_MAX_DEPTH) {
        Ok((read, _)) => {
            let written = state::write(&read);
            let (again, findings) =
                state::read(written.as_bytes(), DEFAULT_MAX_DEPTH).expect("a state written reads back");
            assert_eq!(findings, []);
            assert_eq!(again, read);
            assert_eq!(state::write(&again), written);
        }
        Err(error) => {
            // The text after a byte order mark at the start, which the reader
            // passes over (docs/STATE-FORMAT.md §1).
            let text = input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input);
            assert!(error.offset <= text.len() && error.line >= 1 && error.column >= 1);
            let object = json::parse(text, DEFAULT_MAX_DEPTH).is_ok_and(|value| value.as_object().is_some());
            assert_eq!(error.pointer.is_empty(), !object);
            assert!(error.pointer.is_empty() || error.pointer.starts_with('/'));
        }
    }
}

/// A scale file read, and, where it reads, the scale written again in the
/// plainest form the format has and read back the same; an error names a line
/// of the file, or the one after its last.
pub fn read_scl(input: &[u8]) {
    match scala::parse_scl(input) {
        Ok(scale) => {
            let again = scala::parse_scl(&write_scl(&scale)).expect("a scale written reads");
            assert_eq!(again, scale);
        }
        Err(error) => assert!(error.line >= 1 && error.line <= lines(input) + 1),
    }
}

/// A mapping file read, and, where it reads, the mapping written again in
/// the plainest form the format has and read back the same; an error names a
/// line of the file, or the one after its last.
pub fn read_kbm(input: &[u8]) {
    match scala::parse_kbm(input) {
        Ok(mapping) => {
            let size = mapping.size();
            assert!(!size.is_negative() && size.to_usize().is_none_or(|size| mapping.degrees().len() <= size));
            let again = scala::parse_kbm(&write_kbm(&mapping)).expect("a mapping written reads");
            assert_eq!(again, mapping);
        }
        Err(error) => assert!(error.line >= 1 && error.line <= lines(input) + 1),
    }
}

/// The number of lines in a file, as the Scala parsers count them.
fn lines(input: &[u8]) -> usize {
    let mut count = 0;
    let mut rest = input;
    while !rest.is_empty() {
        count += 1;
        let Some(end) = rest.iter().position(|&byte| byte == b'\n' || byte == b'\r') else {
            break;
        };
        let ending = if rest[end..].starts_with(b"\r\n") { 2 } else { 1 };
        rest = &rest[end + ending..];
    }
    count
}

/// A scale as a `.scl` file, its cents in fixed notation with a period, as
/// the format has them.
fn write_scl(scale: &Scale) -> Vec<u8> {
    let mut text = format!("{}\n{}\n", scale.description, scale.pitches.len());
    for pitch in &scale.pitches {
        match pitch {
            Pitch::Cents(cents) => {
                let mut value = cents.get().to_string();
                if !value.contains('.') {
                    value.push('.');
                }
                text += &value;
            }
            Pitch::Ratio(ratio) => text += &ratio_text(ratio.get()),
        }
        text.push('\n');
    }
    text.into_bytes()
}

/// A ratio as a `.scl` file writes one, of integers: the shortest decimal that
/// reads back as the binary64, as Rust writes it, its digits over the power of
/// ten that places its point, which the parser rounds back to the binary64.
fn ratio_text(ratio: f64) -> String {
    let decimal = ratio.to_string();
    match decimal.split_once('.') {
        Some((whole, fraction)) => {
            let digits = format!("{whole}{fraction}");
            format!("{}/1{}", digits.trim_start_matches('0'), "0".repeat(fraction.len()))
        }
        None => decimal,
    }
}

/// A mapping as a `.kbm` file.
fn write_kbm(mapping: &Mapping) -> Vec<u8> {
    let mut text = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
        mapping.size(),
        mapping.first().get(),
        mapping.last().get(),
        mapping.middle().get(),
        mapping.reference().get(),
        mapping.frequency().get(),
        mapping.octave()
    );
    for degree in mapping.degrees() {
        match degree {
            Some(degree) => writeln!(text, "{degree}").expect("a string takes any text"),
            None => text += "x\n",
        }
    }
    text.into_bytes()
}
