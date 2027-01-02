// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What voices of a patch cost (docs/DESIGN.md §11.8): the arguments, the notes that are held, whose every one
//! sounds, a time that is one, and the level of instructions that it is of. How long it is depends on the machine, and
//! nothing here asks for that.

use std::ffi::OsString;
use std::process::Command;

use keptone_kernels::Level;
use keptone_model::syx::{self, Channel};
use keptone_model::voice::Voice;
use keptone_tools::bench::{self, COLUMNS, Load, Options};
use keptone_tools::loops;
use keptone_tools::render::{Blocks, Error, Input, Source};

/// The options that words give.
fn parse(words: &[&str]) -> Result<Options, String> {
    let words: Vec<OsString> = words.iter().map(OsString::from).collect();
    bench::parse(&words)
}

/// What a dump of VOICE INIT costs by some options, one round of a hundredth of a second.
fn measure(words: &[&str]) -> Result<Load, Error> {
    let channel = Channel::new(0).expect("a channel");
    let dump = syx::write_voice(&Voice::init(), channel, syx::Export::default()).0;
    let short = ["in.syx", "--seconds", "0.01", "--rounds", "1"];
    let options = parse(&[&short, words].concat()).expect("options");
    bench::measure(Source::Syx(&dump), &options)
}

#[test]
fn its_arguments_are_its_own_and_the_renderer_s() {
    let options = parse(&["in.syx"]).expect("options");
    assert_eq!((options.voices, options.rounds, options.table), (16, 5, false));
    assert_eq!((options.seconds, options.patch.note.get()), (1.0, 40));
    let words = [
        "--voices",
        "3",
        "--state",
        "a.json",
        "--rounds",
        "2",
        "--note",
        "60",
        "--seconds",
        "0.5",
    ];
    let more = ["--rate", "96000", "--blocks", "64", "--set", "voice.count=8"];
    let options = parse(&[&words[..], &more].concat()).expect("options");
    assert_eq!((options.voices, options.rounds, options.seconds), (3, 2, 0.5));
    assert_eq!(options.patch.input, Input::State("a.json".into()));
    assert_eq!((options.patch.note.get(), options.patch.rate), (60, 96_000.0));
    assert_eq!(
        (options.patch.blocks, options.patch.settings.len()),
        (Blocks::Fixed(64), 1)
    );
    let [table, loops] = ["--table", "--loops"].map(|asked| parse(&[asked, "--rounds", "2"]).expect("options"));
    assert!(table.table && !table.loops && loops.loops && !loops.table && loops.rounds == 2);
    let named = |words: &[&str], name: &str| parse(words).is_err_and(|message| message.contains(name));
    assert!(named(&["--table", "--rate", "0"], "--rate") && named(&["in.syx", "--table"], "--table"));
    for refused in [
        &["in.syx", "--voices", "0"][..],
        &["in.syx", "--voices"],
        &["in.syx", "--rounds", "0"],
        &["in.syx", "--seconds", "0"],
        &["in.syx", "--seconds", "nan"],
        &["in.syx", "-o", "out.wav"],
        &["in.syx", "--hold", "1"],
        &["in.syx", "--format", "f32"],
        &["in.syx", "--max-seconds", "1"],
        &["in.syx", "--nothing", "1"],
        &["in.syx", "--table"],
        &["--table", "--state", "a.json"],
        &["in.syx", "--loops"],
        &["--loops", "--table"],
        &["--table", "--rate", "0"],
        &[],
    ] {
        assert!(parse(refused).is_err(), "{refused:?}");
    }
}

#[test]
fn every_note_sounds_and_takes_some_time() {
    // As many as the setting's voices, more of them than that, and more than there are keys.
    for voices in [16, 40, 130] {
        let load = measure(&["--voices", &voices.to_string()]).expect("a load");
        assert_eq!(load.sounding, voices);
        assert!(
            load.mean > 0.0 && load.heaviest >= load.mean && load.heaviest.is_finite(),
            "{load:?}"
        );
    }
    // Blocks of any lengths, a rate of any size, and a patch that does not play.
    let load = measure(&["--blocks", "random:3:100", "--rate", "22050.5"]).expect("a load");
    assert!(load.heaviest > load.mean && load.mean > 0.0, "{load:?}");
    assert!(matches!(measure(&["--dump", "2"]), Err(Error::NoVoice(2))));
    assert!(matches!(
        measure(&["--set", "graph.operators=7"]),
        Err(Error::Refused(_))
    ));
}

#[test]
fn the_table_has_a_line_for_each_algorithm() {
    let options = parse(&["--table", "--seconds", "0.002", "--rounds", "1", "--voices", "2"]).expect("options");
    let lines: Vec<(u8, f64)> = bench::lines().collect();
    assert!((1..=32).all(|algorithm| lines.contains(&(algorithm, 1.0))));
    for line in [lines[31], lines[lines.len() - 1]] {
        let row = bench::row(line, &options).expect("a line");
        let cells: Vec<&str> = row.split('|').map(str::trim).collect();
        assert_eq!(cells.len(), COLUMNS.len() + 4, "{row}");
        assert_eq!(
            (cells[1], cells[2]),
            (&*line.0.to_string(), &*line.1.to_string()),
            "{row}"
        );
        assert!(
            cells[3..COLUMNS.len() + 3]
                .iter()
                .all(|cell| cell.parse::<u32>().is_ok()),
            "{row}"
        );
    }
    let head = bench::head();
    assert_eq!(head.lines().count(), 2);
    assert!(
        head.lines().all(|line| line.matches('|').count() == COLUMNS.len() + 3),
        "{head}"
    );
}

/// What a cell plays: as many voices as notes, by the algorithm, the levels and the ratio that it names. A stack whose
/// modulators go fourteen times as fast at the full level takes some more work than one at a level of 0, on any
/// machine.
#[test]
fn a_cell_plays_what_it_names() {
    let options = parse(&["--table", "--seconds", "0.02", "--rounds", "3", "--voices", "4"]).expect("options");
    let light = bench::cell((1, 1.0), (0.0, 0.0), &options).expect("a load");
    let deep = bench::cell((1, 14.0), (99.0, 7.0), &options).expect("a load");
    assert_eq!((light.sounding, deep.sounding), (4, 4));
    assert!(deep.mean > 3.0 * light.mean, "{deep:?} beside {light:?}");
}

/// The level whose kernels are timed stands after the times: the one that the environment names, and the processor's
/// best where it names none that this one has.
#[test]
fn the_level_that_is_timed_is_the_one_that_the_environment_names() {
    let channel = Channel::new(0).expect("a channel");
    let dump = syx::write_voice(&Voice::init(), channel, syx::Export::default()).0;
    let input = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("bench-test-voice.syx");
    std::fs::write(&input, dump).expect("a file");
    let best = Level::best().name();
    for (asked, level) in [("portable", "portable"), (best, best), ("none of these", best)] {
        let output = Command::new(env!("CARGO_BIN_EXE_keptone-tools"))
            .arg("bench")
            .arg(&input)
            .args(["--seconds", "0.01", "--rounds", "1", "--voices", "1"])
            .env("KEPTONE_ISA", asked)
            .output()
            .expect("the binary");
        let line = String::from_utf8(output.stdout).expect("text");
        assert!(line.trim_end().ends_with(&format!("({level})")), "{asked}: {line}");
    }
}

/// The inner loops' table has a line for each loop, with a time at every level of instructions.
#[test]
fn every_loop_has_a_time_at_every_level() {
    let table = loops::table(1);
    let cells = |line: &str| -> Vec<String> {
        line.trim_matches('|')
            .split('|')
            .map(|cell| cell.trim().to_owned())
            .collect()
    };
    let mut lines = table.lines();
    let levels: Vec<String> = Level::available().map(|level| level.name().to_owned()).collect();
    assert_eq!(cells(lines.next().expect("a head"))[1..], levels[..]);
    assert_eq!(cells(lines.next().expect("a rule")).len(), levels.len() + 1);
    let mut count = 0;
    for line in lines {
        let own = cells(line);
        assert!(
            own.len() == levels.len() + 1
                && own[1..]
                    .iter()
                    .all(|time| time.parse::<f64>().is_ok_and(|time| time > 0.0)),
            "{line}"
        );
        count += 1;
    }
    assert!(count > 0);
}
