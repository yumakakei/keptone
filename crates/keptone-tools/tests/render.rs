// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The offline renderer (docs/DESIGN.md §11.5): a voice's note rendered to a
//! WAV file against the engine's own render of it, and whatever its
//! blocks; the header's every field; the 32-bit samples, one
//! channel under mono, a bank's voice, a state's parts, the settings and the
//! engine's refusals; the arguments that do not read; and the binary's exit
//! codes, the file that it writes and the findings that it reports.

use std::ffi::OsString;

use keptone_engine::engine::{Engine, Event, Key, Kind, Notes};
use keptone_model::dx7ii::Index;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::state::{self, ScalaFile, State};
use keptone_model::syx::{self, Channel};
use keptone_model::voice::{Value as Parameter, Voice};
use keptone_tools::render::{self, Blocks, Error, Options, Source, UNCOMPUTED};
use keptone_tools::wav::{self, Format};

/// Arguments as the binary takes them.
fn arguments(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// The options of a render of `in.syx` to `out.wav`, with more arguments.
fn options(more: &[&str]) -> Options {
    render::parse(&arguments(&[&["in.syx", "-o", "out.wav"], more].concat())).expect("options")
}

/// A single voice's dump.
fn single(voice: &Voice) -> Vec<u8> {
    syx::write_voice(voice, Channel::new(0).expect("a channel"), syx::Export::default()).0
}

/// VOICE INIT, every operator audible at OL 70, so that the note is heard
/// through its modulators, and sensitive to the velocity at KVS 3, so that the
/// note's velocity is heard too.
fn voice() -> Voice {
    let mut voice = Voice::init();
    for operator in &mut voice.operators {
        operator.output_level = Parameter::new(70.0).expect("a value");
        operator.velocity_sensitivity = Parameter::new(3.0).expect("a value");
    }
    voice
}

/// A render of a source, as options say.
fn rendered(source: Source<'_>, options: &Options) -> Vec<u8> {
    render::render(source, options).expect("a render").wav
}

/// A WAV file read back, every field of its header checked against the others
/// and against its length: its channels, rate, width and samples.
struct Wav {
    channels: u16,
    rate: u32,
    bits: u16,
    samples: Vec<f64>,
}

/// A little-endian u16 and u32 at an offset of bytes.
fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().expect("two bytes"))
}

/// A little-endian u32 at an offset of bytes.
fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

/// A u32 as a usize.
fn size(value: u32) -> usize {
    usize::try_from(value).expect("a size")
}

/// The fields of a WAV file that `crate::wav` writes, checked.
fn read(bytes: &[u8]) -> Wav {
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(size(u32_at(bytes, 4)), bytes.len() - 8);
    assert_eq!(&bytes[8..16], b"WAVEfmt ");
    assert_eq!(u32_at(bytes, 16), 18);
    assert_eq!(u16_at(bytes, 20), 3);
    let (channels, rate) = (u16_at(bytes, 22), u32_at(bytes, 24));
    let (block, bits) = (u16_at(bytes, 32), u16_at(bytes, 34));
    assert_eq!(u32_at(bytes, 28), rate * u32::from(block));
    assert_eq!(block, channels * bits / 8);
    assert_eq!(u16_at(bytes, 36), 0);
    assert_eq!(&bytes[38..42], b"fact");
    assert_eq!(u32_at(bytes, 42), 4);
    let frames = u32_at(bytes, 46);
    assert_eq!(&bytes[50..54], b"data");
    assert_eq!(u32_at(bytes, 54), frames * u32::from(block));
    assert_eq!(bytes.len(), 58 + size(frames) * usize::from(block));
    let samples = bytes[58..]
        .chunks_exact(usize::from(bits / 8))
        .map(|sample| match bits {
            64 => f64::from_le_bytes(sample.try_into().expect("eight bytes")),
            _ => f64::from(f32::from_le_bytes(sample.try_into().expect("four bytes"))),
        })
        .collect();
    Wav {
        channels,
        rate,
        bits,
        samples,
    }
}

/// The engine's render of the options' note in one block of so many samples,
/// in settings with the values that the engine computes of what it does not
/// compute yet and those of `--set`, its parts given, both channels
/// interleaved from the output's host sample Nₗₐₜ, and its frames at the end
/// that are 0 in both left out.
fn reference(parts: &[Part], options: &Options, samples: u64) -> Vec<f64> {
    let (frames, latency) = everything(parts, options, samples);
    frames[2 * latency..].to_vec()
}

/// The engine's render as [`reference`] renders it, but from the output's
/// first host sample, and its latency Nₗₐₜ.
fn everything(parts: &[Part], options: &Options, samples: u64) -> (Vec<f64>, usize) {
    let mut settings = Settings::new();
    for (name, value) in UNCOMPUTED {
        assert!(settings.set(settings::number_of(name).expect("a setting"), value));
    }
    for &(number, value) in &options.settings {
        assert!(settings.set(number, value));
    }
    let mut engine = Engine::new(&settings, options.rate, parts).expect("an engine");
    let length = usize::try_from(samples).expect("a length");
    let (mut left, mut right) = (vec![0.0; length], vec![0.0; length]);
    let key = options.note;
    let events = [
        Event {
            offset: 0,
            kind: Kind::NoteOn {
                channel: 0,
                key,
                velocity: options.velocity,
                id: None,
            },
        },
        Event {
            offset: hold_samples(options),
            kind: Kind::NoteOff {
                notes: Notes::on(0, key),
            },
        },
    ];
    engine.render(&events, &mut [], &mut [&mut left, &mut right]);
    let latency = usize::try_from(engine.latency()).expect("a latency");
    let mut frames: Vec<f64> = left.iter().zip(&right).flat_map(|(&l, &r)| [l, r]).collect();
    while frames.len() >= 2 && frames[frames.len() - 2..].iter().all(|&sample| sample == 0.0) {
        frames.truncate(frames.len() - 2);
    }
    (frames, latency)
}

/// The sample of the options' release: the first at or after `--hold`, whole
/// here.
fn hold_samples(options: &Options) -> u32 {
    let samples = options.hold * options.rate;
    assert_eq!(samples.fract(), 0.0, "a hold of whole samples");
    let mut whole = 0_u32;
    while f64::from(whole) < samples {
        whole += 1;
    }
    whole
}

/// The first part playing a voice, the others as they start.
fn played(voice: &Voice) -> Vec<Part> {
    let mut part = Part::initial(true);
    part.patch.voice = voice.clone();
    vec![part]
}

/// How far apart two renders of the test's voice may lie, each within its roundings of
/// one signal: some 10⁻⁹ of each operator's gain, 0.2 at output level 70, which a chain
/// of four such operators takes up by less than 10.
const RENDERS: f64 = 1e-8;

/// Asserts that two renders are of one signal.
#[track_caller]
fn assert_renders(actual: &[f64], expected: &[f64], label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}");
    for (n, (a, b)) in actual.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= RENDERS, "{label}, sample {n}: {a:e} against {b:e}");
    }
}

/// Whether two files hold renders of one signal: the same format, and samples no
/// further apart than two renders' roundings, a frame that only one of them has, their
/// silent ends left out, as silent as that.
fn alike(a: &[u8], b: &[u8]) -> bool {
    let (a, b) = (read(a), read(b));
    let shared = a.samples.len().min(b.samples.len());
    let mut pairs = a.samples.iter().zip(&b.samples);
    (a.channels, a.rate, a.bits) == (b.channels, b.rate, b.bits)
        && pairs.all(|(a, b)| (a - b).abs() <= RENDERS)
        && a.samples[shared..]
            .iter()
            .chain(&b.samples[shared..])
            .all(|x| x.abs() <= RENDERS)
}

#[test]
fn a_voice_renders_as_the_engine_renders_its_note() {
    // A held note of half a second, its release ending it: the file's frames
    // the engine's render in one block, up to its last frame that
    // is not 0, which the file's last frame is.
    let soft = options(&["--hold", "0.5", "--note", "57", "--velocity", "90"]);
    let wav = read(&rendered(Source::Syx(&single(&voice())), &soft));
    assert_eq!((wav.channels, wav.rate, wav.bits), (2, 48_000, 64));
    let expected = reference(&played(&voice()), &soft, 96_000);
    assert!(expected.len() > 2 * 24_000 && expected.len() < 2 * 96_000);
    assert_renders(&wav.samples, &expected, "the note");
    assert!(wav.samples[wav.samples.len() - 2..].iter().any(|&sample| sample != 0.0));
    // The velocity is heard: at 100, the default, the note is another.
    let louder = read(&rendered(
        Source::Syx(&single(&voice())),
        &options(&["--hold", "0.5", "--note", "57"]),
    ));
    assert_ne!(louder.samples, wav.samples);
}

#[test]
fn the_frames_begin_before_the_latency() {
    // At M = 2 under both filters: a render's frames are the engine's from its
    // first host sample, the first Nₗₐₜ of them before the input's first
    // sample, where the windowed filters ring already and the elliptic ones
    // respond, and the file holds them from Nₗₐₜ on.
    for filter in ["iir", "fir"] {
        let set = format!("resample.filter={filter}");
        let options = options(&["--hold", "0.05", "--set", &set]);
        let source = single(&voice());
        let frames = render::frames(Source::Syx(&source), &options).expect("frames");
        let (expected, latency) = everything(&played(&voice()), &options, 48_000);
        assert_eq!(frames.latency, latency, "{filter}");
        assert!(latency > 0, "{filter}");
        assert_renders(&frames.samples, &expected, filter);
        assert!(
            frames.samples[..2 * latency].iter().any(|&sample| sample != 0.0),
            "{filter}"
        );
        let wav = read(&rendered(Source::Syx(&source), &options));
        assert_renders(&wav.samples, &frames.samples[2 * latency..], filter);
    }
}

#[test]
fn a_wav_file_takes_a_whole_rate_below_2_32() {
    // Any rate above 0 renders frames; a WAV file's field takes a whole
    // number of samples a second from 1 to 2³² − 1, and the render to one
    // refuses any other before it renders.
    let source = single(&voice());
    let at = |rate: &str| options(&["--rate", rate, "--hold", "0.01", "--max-seconds", "0.05"]);
    let frames = render::frames(Source::Syx(&source), &at("44100.5")).expect("frames");
    assert!(frames.samples.len() > 1000, "{} samples", frames.samples.len());
    assert_eq!(wav::rate(4_294_967_295.0), Ok(u32::MAX));
    assert_eq!(wav::rate(1.0), Ok(1));
    for rate in [4_294_967_296.0, 0.0, 44_100.5, -1.0, f64::INFINITY, f64::NAN] {
        assert_eq!(wav::rate(rate), Err(wav::Error::Rate), "{rate}");
    }
    for rate in ["44100.5", "4294967296", "0.5"] {
        assert!(
            matches!(
                render::render(Source::Syx(&source), &at(rate)),
                Err(Error::Wav(wav::Error::Rate))
            ),
            "{rate}"
        );
    }
    let wav = read(&rendered(Source::Syx(&source), &at("44100")));
    assert_eq!(wav.rate, 44_100);
}

#[test]
fn the_blocks_do_not_change_what_a_file_holds() {
    let source = single(&voice());
    let whole = rendered(Source::Syx(&source), &options(&["--hold", "0.2"]));
    for blocks in [
        "1",
        "7",
        "4096",
        "random:1",
        "random:2",
        "random:3:2",
        "random:4:100000",
    ] {
        let split = rendered(Source::Syx(&source), &options(&["--hold", "0.2", "--blocks", blocks]));
        assert!(alike(&split, &whole), "--blocks {blocks}");
    }
    assert_eq!(
        options(&["--blocks", "random:9"]).blocks,
        Blocks::Random { seed: 9, longest: 4096 }
    );
    assert_eq!(
        options(&["--blocks", "random:9:17"]).blocks,
        Blocks::Random { seed: 9, longest: 17 }
    );
    // A random block is 1 more than SplitMix64's output's remainder by the
    // longest (MATH §6.3), from 1 to the longest.
    for longest in [1, 2, 17, 4096, u64::MAX] {
        let blocks = Blocks::Random { seed: 5, longest };
        assert_eq!(blocks.longest(), longest);
        for block in 0..256 {
            let length = blocks.length(block);
            assert_eq!(length, 1 + keptone_engine::random::value(5, block + 1) % longest);
            assert!((1..=longest).contains(&length));
        }
    }
    assert_eq!((Blocks::Fixed(7).length(3), Blocks::Fixed(7).longest()), (7, 7));
}

/// A binary64 rounded to the nearest binary32, as the renderer rounds it.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "Rust's conversion rounds to the nearest binary32, ties to even"
)]
fn narrowed(value: f64) -> f32 {
    value as f32
}

#[test]
fn the_formats_and_the_channels_follow_the_options() {
    // 32-bit samples, each the 64-bit one rounded to the nearest; one channel
    // under output.channels = mono, the stereo render's first; and output.gain
    // at 0.25, half its default, halving every sample.
    let source = single(&voice());
    let wide = read(&rendered(Source::Syx(&source), &options(&["--hold", "0.2"])));
    let narrow = read(&rendered(
        Source::Syx(&source),
        &options(&["--hold", "0.2", "--format", "f32"]),
    ));
    assert_eq!(narrow.bits, 32);
    assert_eq!(narrow.samples.len(), wide.samples.len());
    for (a, b) in narrow.samples.iter().zip(&wide.samples) {
        // Each a binary32, half a unit in its last place from the wide one at the most
        // but for what the two renders differ by.
        assert_eq!(*a, f64::from(narrowed(*a)));
        assert!((a - b).abs() <= f64::from(f32::EPSILON) / 2.0 * b.abs() + RENDERS);
    }
    let mono = read(&rendered(
        Source::Syx(&source),
        &options(&["--hold", "0.2", "--set", "output.channels=mono"]),
    ));
    assert_eq!(mono.channels, 1);
    let left: Vec<f64> = wide.samples.as_chunks::<2>().0.iter().map(|frame| frame[0]).collect();
    assert_renders(&mono.samples, &left, "one channel");
    let half = read(&rendered(
        Source::Syx(&source),
        &options(&["--hold", "0.2", "--set", "output.gain=0.25"]),
    ));
    let halves: Vec<f64> = wide.samples.iter().map(|x| 0.5 * x).collect();
    assert_renders(&half.samples, &halves, "half the gain");
    // A sample beyond binary32's largest is taken at it, with its sign.
    let saturated = wav::write(&[f64::MAX, -f64::MAX], 2, 1, Format::F32).expect("a file");
    assert_eq!(
        &saturated[58..],
        [f32::MAX.to_le_bytes(), (-f32::MAX).to_le_bytes()].concat()
    );
}

#[test]
fn a_bank_s_voice_and_a_state_s_parts_play() {
    // The fifth voice of a bank, its voices told apart by OP1's level, renders
    // as that voice's own dump does; a state whose first part plays the voice
    // renders as the voice's dump does, and its settings with it.
    let voices: [Voice; 32] = core::array::from_fn(|place| {
        let mut voice = voice();
        voice.operators[0].output_level =
            Parameter::new(60.0 + f64::from(u8::try_from(place).expect("a place"))).expect("a value");
        voice
    });
    let bank = syx::write_bank(&voices, Channel::new(0).expect("a channel"), syx::Export::default()).0;
    let fifth = rendered(Source::Syx(&bank), &options(&["--hold", "0.2", "--voice", "5"]));
    let alone = rendered(Source::Syx(&single(&voices[4])), &options(&["--hold", "0.2"]));
    assert!(alike(&fifth, &alone));
    assert!(fifth != rendered(Source::Syx(&bank), &options(&["--hold", "0.2"])));
    let mut state = State::new();
    state.parts_mut()[0].patch.voice = voice();
    let text = state::write(&state);
    let of_state = rendered(Source::State(text.as_bytes()), &options(&["--hold", "0.2"]));
    let of_dump = rendered(Source::Syx(&single(&voice())), &options(&["--hold", "0.2"]));
    assert!(alike(&of_state, &of_dump));
    let mono = settings::number_of("output.channels").expect("a setting");
    assert!(state.set_setting(mono, Value::Choice(1)));
    let text = state::write(&state);
    assert_eq!(
        read(&rendered(Source::State(text.as_bytes()), &options(&["--hold", "0.2"]))).channels,
        1
    );
    // A state's `adaa.order` or `control.glide_s` above 0, which the engine
    // refuses, is taken at 0, the one value of it that the engine computes
    // (DESIGN §11.5).
    for (name, value) in [
        ("adaa.order", Value::Choice(2)),
        ("control.glide_s", Value::Number(0.01)),
    ] {
        let mut refused = State::new();
        refused.parts_mut()[0].patch.voice = voice();
        let number = settings::number_of(name).expect("a setting");
        assert!(refused.set_setting(number, value));
        let text = state::write(&refused);
        assert!(
            alike(
                &rendered(Source::State(text.as_bytes()), &options(&["--hold", "0.2"])),
                &of_state
            ),
            "{name}"
        );
    }
}

#[test]
fn a_state_s_scala_files_tune_its_note() {
    // Quarter tones, twenty-four to an octave, key 67 at 440 Hz by the mapping: key 69 has
    // the pitch of 12-TET's key 70, and sounds as it, no scaling of the voice taking the
    // key. The files of a state whose `tuning.source` is `12-tet` tune nothing.
    let steps: Vec<String> = (1..=24).map(|step| format!("{}.0", 50 * step)).collect();
    let scale = format!("quarter tones\n24\n{}\n", steps.join("\n"));
    let mapping = "0\n0\n127\n69\n67\n440.0\n0\n";
    let mut state = State::new();
    state.parts_mut()[0].patch.voice = voice();
    state.tuning.scale = Some(ScalaFile::scale(scale).expect("a scale"));
    state.tuning.keyboard_mapping = Some(ScalaFile::keyboard_mapping(mapping.to_owned()).expect("a mapping"));
    let of = |state: &State, note: &str| {
        let text = state::write(state);
        let options = options(&["--hold", "0.2", "--note", note]);
        rendered(Source::State(text.as_bytes()), &options)
    };
    let equal = state.clone();
    let source = settings::number_of("tuning.source").expect("a setting");
    assert!(state.set_setting(source, Value::Choice(1)));
    assert!(alike(&of(&state, "69"), &of(&equal, "70")));
    assert!(alike(&of(&state, "67"), &of(&equal, "69")));
    assert!(!alike(&of(&state, "69"), &of(&equal, "69")));
}

#[test]
fn a_held_note_ends_at_the_longest_render() {
    // Held for ten seconds, rendered for a tenth: 4800 frames.
    let options = options(&["--hold", "10", "--max-seconds", "0.1"]);
    let wav = read(&rendered(Source::Syx(&single(&voice())), &options));
    assert_eq!(wav.samples.len(), 2 * 4800);
}

#[test]
fn what_cannot_render_is_refused() {
    // The engine refuses what it does not compute yet, and a passband at or
    // above half the host's rate where there are decimators; a file without a
    // voice, and a voice that the dump does not hold, give no render; a state
    // that does not read neither.
    let source = single(&voice());
    let refused = |more: &[&str]| render::render(Source::Syx(&source), &options(more)).err();
    assert!(matches!(
        refused(&["--set", "adaa.order=1"]),
        Some(Error::Refused(keptone_engine::configuration::Refusal::Setting {
            name: "adaa.order",
            ..
        }))
    ));
    assert!(matches!(
        refused(&["--set", "control.glide_s=0.01"]),
        Some(Error::Refused(keptone_engine::configuration::Refusal::Setting {
            name: "control.glide_s",
            ..
        }))
    ));
    assert!(matches!(
        refused(&["--set", "engine.oversampling=2", "--set", "output.passband_hz=24000"]),
        Some(Error::Refused(keptone_engine::configuration::Refusal::Setting {
            name: "output.passband_hz",
            ..
        }))
    ));
    assert!(matches!(
        refused(&["--set", "tuning.source=mts-esp"]),
        Some(Error::Refused(_))
    ));
    assert_eq!(refused(&["--voice", "2"]), Some(Error::Single(2)));
    assert_eq!(
        render::render(Source::Syx(&[0xF0, 0x43, 0x00, 0x7F, 0xF7]), &options(&[])).err(),
        Some(Error::NoVoice(1))
    );
    assert!(matches!(
        render::render(Source::State(b"{\"format\": 1}"), &options(&[])).err(),
        Some(Error::State(_))
    ));
    assert_ne!(Error::NoVoice(1).to_string(), Error::NoVoice(2).to_string());
    for error in [
        Error::NoVoice(1),
        Error::NoVoice(2),
        Error::Single(3),
        Error::Memory,
        Error::Wav(wav::Error::Size),
    ] {
        assert_ne!(error.to_string(), "");
    }
    assert_eq!(wav::write(&[0.0; 3], 2, 48_000, Format::F64), Err(wav::Error::Channels));
    assert_eq!(wav::write(&[], 0, 48_000, Format::F64), Err(wav::Error::Channels));
    assert_eq!(wav::write(&[0.0; 2], 2, u32::MAX, Format::F64), Err(wav::Error::Size));
}

#[test]
fn the_arguments_that_do_not_read_are_refused() {
    let refused = |words: &[&str]| render::parse(&arguments(words)).is_err();
    for words in [
        &["in.syx"][..],
        &["-o", "out.wav"],
        &["a.syx", "b.syx", "-o", "out.wav"],
        &["in.syx", "--state", "s.json", "-o", "out.wav"],
        &["in.syx", "-o", "a.wav", "-o", "b.wav"],
        &["in.syx", "-o"],
        &["in.syx", "-o", "out.wav", "--bogus"],
        &["in.syx", "-o", "out.wav", "--note", "128"],
        &["in.syx", "-o", "out.wav", "--note", "-1"],
        &["in.syx", "-o", "out.wav", "--voice", "0"],
        &["in.syx", "-o", "out.wav", "--voice", "33"],
        &["in.syx", "-o", "out.wav", "--velocity", "inf"],
        &["in.syx", "-o", "out.wav", "--hold", "-1"],
        &["in.syx", "-o", "out.wav", "--max-seconds", "0"],
        &["in.syx", "-o", "out.wav", "--rate", "0"],
        &["in.syx", "-o", "out.wav", "--rate", "-48000"],
        &["in.syx", "-o", "out.wav", "--rate", "inf"],
        &["in.syx", "-o", "out.wav", "--set", "output.gain"],
        &["in.syx", "-o", "out.wav", "--set", "no.such=1"],
        &["in.syx", "-o", "out.wav", "--set", "output.channels=quad"],
        &["in.syx", "-o", "out.wav", "--set", "feedback.beta_clamp=1.5"],
        &["in.syx", "-o", "out.wav", "--set", "voice.count=+3"],
        &["in.syx", "-o", "out.wav", "--blocks", "0"],
        &["in.syx", "-o", "out.wav", "--blocks", "random:x"],
        &["in.syx", "-o", "out.wav", "--blocks", "random:9:0"],
        &["in.syx", "-o", "out.wav", "--blocks", "random:9:"],
        &["in.syx", "-o", "out.wav", "--blocks", "random:9:x"],
        &["in.syx", "-o", "out.wav", "--blocks", "random::5"],
        &["in.syx", "-o", "out.wav", "--blocks", "random:9:5:1"],
        &["in.syx", "-o", "out.wav", "--channel", "256"],
        &["in.syx", "-o", "out.wav", "--channel", "-1"],
        &["in.syx", "-o", "out.wav", "--dump", "0"],
        &["in.syx", "-o", "out.wav", "--dump", "x"],
        &["in.syx", "-o", "out.wav", "--format", "f16"],
    ] {
        assert!(refused(words), "{words:?}");
    }
    // What reads: every option at once.
    let all = options(&[
        "--dump",
        "2",
        "--channel",
        "18",
        "--voice",
        "3",
        "--note",
        "0",
        "--velocity",
        "-5",
        "--hold",
        "0",
        "--rate",
        "96000",
        "--max-seconds",
        "2",
        "--set",
        "voice.count=8",
        "--set",
        "syx.accept_bad_checksum=false",
        "--set",
        "output.passband_hz=auto",
        "--blocks",
        "64",
        "--format",
        "f32",
    ]);
    assert_eq!((all.dump, all.channel, all.voice), (2, 18, 3));
    assert_eq!((options(&[]).dump, options(&[]).channel), (1, 0));
    assert_eq!(all.note, Key::new(0).expect("a key"));
    assert_eq!(
        (all.velocity, all.hold, all.rate, all.max_seconds),
        (-5.0, 0.0, 96_000.0, 2.0)
    );
    let number = |name| settings::number_of(name).expect("a setting");
    assert_eq!(
        all.settings,
        [
            (number("voice.count"), Value::Integer(8)),
            (number("syx.accept_bad_checksum"), Value::Switch(false)),
            (number("output.passband_hz"), Value::Automatic),
        ]
    );
    assert_eq!((all.blocks, all.format), (Blocks::Fixed(64), Format::F32));
}

#[test]
fn the_binary_writes_the_file_and_exits_as_it_says() {
    // Its usage exits with 2, its help with 0, a render with 0, the file of the
    // library's bytes written and what reading the patch found on the standard
    // error; a missing input, a render that is not made and a file that is not
    // written with 1.
    let binary = env!("CARGO_BIN_EXE_keptone-tools");
    let directory = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let input = directory.join("render-test-voice.syx");
    let output = directory.join("render-test-voice.wav");
    std::fs::write(&input, single(&voice())).expect("a file");
    let output_of = |words: &[&OsString]| {
        std::process::Command::new(binary)
            .args(words)
            .output()
            .expect("the binary")
    };
    let run = |words: &[&OsString]| output_of(words).status.code();
    let word = OsString::from;
    assert_eq!(run(&[]), Some(2));
    assert_eq!(run(&[&word("--help")]), Some(0));
    assert_eq!(run(&[&word("render"), &word("--help")]), Some(0));
    assert_eq!(run(&[&word("render"), &word("--bogus")]), Some(2));
    let (input_word, output_word) = (input.clone().into_os_string(), output.clone().into_os_string());
    let hold = [word("--hold"), word("0.2")];
    assert_eq!(
        run(&[
            &word("render"),
            &input_word,
            &word("-o"),
            &output_word,
            &hold[0],
            &hold[1]
        ]),
        Some(0)
    );
    let written = std::fs::read(&output).expect("the file");
    let expected = rendered(Source::Syx(&single(&voice())), &options(&["--hold", "0.2"]));
    assert!(alike(&written, &expected));
    let missing = directory.join("render-test-missing.syx").into_os_string();
    assert_eq!(run(&[&word("render"), &missing, &word("-o"), &output_word]), Some(1));
    let voice_2 = [word("--voice"), word("2")];
    assert_eq!(
        run(&[
            &word("render"),
            &input_word,
            &word("-o"),
            &output_word,
            &voice_2[0],
            &voice_2[1]
        ]),
        Some(1)
    );
    let nowhere = directory
        .join("render-test-no-such-directory")
        .join("out.wav")
        .into_os_string();
    assert_eq!(run(&[&word("render"), &input_word, &word("-o"), &nowhere]), Some(1));
    // A dump whose checksum is wrong: each finding on a line of its own, after
    // the file's name.
    let mut bad = single(&voice());
    let checksum = bad.len() - 2;
    bad[checksum] ^= 1;
    let bad_input = directory.join("render-test-bad.syx");
    std::fs::write(&bad_input, &bad).expect("a file");
    let reported = output_of(&[
        &word("render"),
        &bad_input.clone().into_os_string(),
        &word("-o"),
        &output_word,
        &hold[0],
        &hold[1],
    ]);
    assert_eq!(reported.status.code(), Some(0));
    let findings = render::render(Source::Syx(&bad), &options(&["--hold", "0.2"]))
        .expect("a render")
        .findings;
    assert_ne!(findings.len(), 0);
    let lines = String::from_utf8(reported.stderr).expect("text");
    let expected: Vec<String> = findings
        .iter()
        .map(|finding| format!("keptone-tools render: {}: {finding}", bad_input.to_string_lossy()))
        .collect();
    assert_eq!(lines.lines().collect::<Vec<_>>(), expected);
}

#[test]
fn the_syx_settings_and_the_release_s_sample_hold() {
    // A dump whose checksum is wrong renders, the finding reported, unless
    // syx.accept_bad_checksum is false; one whose first byte lies beyond its
    // range renders, the step kept beyond the scale as syx.out_of_range's
    // default, keep, has it, clamped where it is clamp, and not where it is
    // reject.
    let good = single(&voice());
    let mut bad = good.clone();
    let checksum = bad.len() - 2;
    bad[checksum] ^= 1;
    let render = render::render(Source::Syx(&bad), &options(&["--hold", "0.1"])).expect("a render");
    assert_ne!(render.findings.len(), 0);
    let strict = options(&["--hold", "0.1", "--set", "syx.accept_bad_checksum=false"]);
    assert_eq!(
        render::render(Source::Syx(&bad), &strict).err(),
        Some(Error::NoVoice(1))
    );
    // The settings of --set are taken in their order, the last of a name
    // counting.
    let again = options(&[
        "--hold",
        "0.1",
        "--set",
        "syx.accept_bad_checksum=false",
        "--set",
        "syx.accept_bad_checksum=true",
    ]);
    assert!(render::render(Source::Syx(&bad), &again).is_ok());
    let mut wide = good.clone();
    wide[6] = 127;
    let render = render::render(Source::Syx(&wide), &options(&["--hold", "0.1"])).expect("a render");
    assert_ne!(render.findings.len(), 0);
    let reject = options(&["--hold", "0.1", "--set", "syx.out_of_range=reject"]);
    assert_eq!(
        render::render(Source::Syx(&wide), &reject).err(),
        Some(Error::NoVoice(1))
    );
    let clamp = options(&["--hold", "0.1", "--set", "syx.out_of_range=clamp"]);
    let clamped = render::render(Source::Syx(&wide), &clamp).expect("a render");
    assert_eq!(clamped.findings, render.findings);
    let kept = rendered(Source::Syx(&wide), &options(&["--hold", "0.1"]));
    assert!(!alike(&rendered(Source::Syx(&wide), &clamp), &kept));
    // The release falls at the first sample at or after --hold: 0.48 and
    // 0.99 of a sample at 48 kHz both give sample 1, and 0 gives sample 0.
    let at = |hold: &str| rendered(Source::Syx(&good), &options(&["--hold", hold]));
    assert!(alike(&at("0.00001"), &at("0.0000206")));
    assert!(!alike(&at("0.00001"), &at("0")));
}

#[test]
fn a_file_plays_the_dump_that_dump_names() {
    // --dump counts a .syx file's dumps of a voice or of a bank alone: a
    // parameter change and a supplement's dump before them are passed over.
    let mut first = voice();
    first.operators[0].output_level = Parameter::new(80.0).expect("a value");
    let second = voice();
    let voices: [Voice; 32] = core::array::from_fn(|place| {
        let mut voice = voice();
        voice.operators[0].output_level =
            Parameter::new(50.0 + f64::from(u8::try_from(place).expect("a place"))).expect("a value");
        voice
    });
    let bank = syx::write_bank(&voices, Channel::new(0).expect("a channel"), syx::Export::default()).0;
    let change = [0xF0, 0x43, 0x10, 0x00, 0x05, 0x10, 0xF7];
    let supplement = [&[0xF0, 0x43, 0x00, 0x05, 0x00, 0x31][..], &[0; 49], &[0x00, 0xF7]].concat();
    let file = [&change[..], &supplement, &single(&first), &bank, &single(&second)].concat();
    let hold = ["--hold", "0.2"];
    let dump = |words: &[&str]| rendered(Source::Syx(&file), &options(&[&hold[..], words].concat()));
    let alone = |voice: &Voice| rendered(Source::Syx(&single(voice)), &options(&hold));
    assert!(alike(&dump(&[]), &alone(&first)));
    assert!(alike(&dump(&["--dump", "1"]), &alone(&first)));
    assert!(alike(&dump(&["--dump", "2", "--voice", "5"]), &alone(&voices[4])));
    assert!(alike(&dump(&["--dump", "3"]), &alone(&second)));
    assert!(dump(&["--dump", "1"]) != dump(&["--dump", "3"]));
    let refused = |words: &[&str]| render::render(Source::Syx(&file), &options(words)).err();
    assert_eq!(refused(&["--dump", "4"]), Some(Error::NoVoice(4)));
    assert_eq!(refused(&["--dump", "3", "--voice", "2"]), Some(Error::Single(2)));
}

#[test]
fn a_note_sounds_on_the_channel_that_channel_names() {
    // A part that receives group 1's channel 2 alone, the engine's channel
    // 18, plays the note there as a part that receives every channel plays
    // it, and takes no note on channel 2; a part of every channel takes the
    // note on any.
    let mut state = State::new();
    state.parts_mut()[0].patch.voice = voice();
    let omni = state::write(&state);
    let part = &mut state.parts_mut()[0];
    part.omni = false;
    part.group = Index::new(1).expect("a group");
    part.channel = Index::new(2).expect("a channel");
    let one = state::write(&state);
    let at = |text: &str, channel: &str| {
        let words = ["--hold", "0.2", "--max-seconds", "2", "--channel", channel];
        rendered(Source::State(text.as_bytes()), &options(&words))
    };
    let plain = at(&omni, "0");
    assert_ne!(read(&plain).samples.len(), 0);
    assert!(alike(&at(&one, "18"), &plain));
    assert_eq!(read(&at(&one, "2")).samples.len(), 0);
    assert_eq!(read(&at(&one, "0")).samples.len(), 0);
    assert!(alike(&at(&omni, "200"), &plain));
}
