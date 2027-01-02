// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! `keptone-tools`, Keptone's command line: `render`, the offline renderer
//! (docs/DESIGN.md §11.5), which renders one note of a patch to a WAV file,
//! `rates`, how far such a render lies from the one at twice its rate (§11.6), and
//! `bench`, what voices of a patch cost on the processor at hand (§11.8).
//! The inspection and conversion of `.syx` files and the replay of
//! regressions come with the milestones that give them (§16).
//!
//! An error in the arguments exits with 2, after the usage; a file that does
//! not read or write, or a render that is not made, with 1.
#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::process::ExitCode;

use keptone_tools::bench;
use keptone_tools::loops;
use keptone_tools::rates;
use keptone_tools::render::{self, Input, Options, Source};

const USAGE: &str = "\
usage: keptone-tools <command> [options]

commands:
  render    one note of a patch rendered to a WAV file
  rates     how far such a render lies from one at twice its rate, its options without -o
  bench     the share of real time that voices of a patch take here

keptone-tools render --help gives its options.";

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    match arguments.split_first() {
        Some((command, rest)) if command == "render" => run_render(rest),
        Some((command, rest)) if command == "rates" => run_rates(rest),
        Some((command, rest)) if command == "bench" => run_bench(rest),
        Some((help, _)) if help == "--help" || help == "-h" || help == "help" => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// `keptone-tools render`: its arguments read, its input read, its note
/// rendered and its WAV file written.
fn run_render(arguments: &[OsString]) -> ExitCode {
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h")
    {
        println!("{}", render::USAGE);
        return ExitCode::SUCCESS;
    }
    let options = match render::parse(arguments) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("keptone-tools render: {message}\n\n{}", render::USAGE);
            return ExitCode::from(2);
        }
    };
    let path = match &options.input {
        Input::Syx(path) | Input::State(path) => path,
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("keptone-tools render: {}: {error}", path.to_string_lossy());
            return ExitCode::FAILURE;
        }
    };
    let source = match options.input {
        Input::Syx(_) => Source::Syx(&bytes),
        Input::State(_) => Source::State(&bytes),
    };
    let rendered = match render::render(source, &options) {
        Ok(rendered) => rendered,
        Err(error) => {
            eprintln!("keptone-tools render: {error}");
            return ExitCode::FAILURE;
        }
    };
    for finding in &rendered.findings {
        eprintln!("keptone-tools render: {}: {finding}", path.to_string_lossy());
    }
    if let Err(error) = std::fs::write(&options.output, &rendered.wav) {
        eprintln!("keptone-tools render: {}: {error}", options.output.to_string_lossy());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// The bytes of the options' input, or the message why they cannot be read.
fn input(options: &Options) -> Result<Vec<u8>, String> {
    let path = match &options.input {
        Input::Syx(path) | Input::State(path) => path,
    };
    std::fs::read(path).map_err(|error| format!("{}: {error}", path.to_string_lossy()))
}

/// `keptone-tools rates`: its arguments read, its input read, and its measure made.
fn run_rates(arguments: &[OsString]) -> ExitCode {
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h")
    {
        println!("{}", render::USAGE);
        return ExitCode::SUCCESS;
    }
    let options = match render::parse_options(arguments) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("keptone-tools rates: {message}\n\n{}", render::USAGE);
            return ExitCode::from(2);
        }
    };
    let bytes = match input(&options) {
        Ok(bytes) => bytes,
        Err(message) => {
            eprintln!("keptone-tools rates: {message}");
            return ExitCode::FAILURE;
        }
    };
    let source = match options.input {
        Input::Syx(_) => Source::Syx(&bytes),
        Input::State(_) => Source::State(&bytes),
    };
    let other = 2.0 * options.rate;
    match rates::measure(source, &options, other) {
        Ok(decibels) => {
            println!("{decibels} dB from the render at {other} Hz");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("keptone-tools rates: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `keptone-tools bench`: its arguments read, and its file's patch or the table timed.
fn run_bench(arguments: &[OsString]) -> ExitCode {
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h")
    {
        println!("{}", bench::USAGE);
        return ExitCode::SUCCESS;
    }
    let options = match bench::parse(arguments) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("keptone-tools bench: {message}\n\n{}", bench::USAGE);
            return ExitCode::from(2);
        }
    };
    let done = if options.loops {
        println!("{}", loops::table(options.rounds));
        Ok(())
    } else if options.table {
        timed_table(&options)
    } else {
        timed_patch(&options)
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("keptone-tools bench: {message}");
            ExitCode::FAILURE
        }
    }
}

/// What a file's patch costs, in per cent of real time.
fn timed_patch(options: &bench::Options) -> Result<(), String> {
    let bytes = input(&options.patch)?;
    let source = match options.patch.input {
        Input::Syx(_) => Source::Syx(&bytes),
        Input::State(_) => Source::State(&bytes),
    };
    let load = bench::measure(source, options).map_err(|error| error.to_string())?;
    println!(
        "{} voices at {} Hz: {:.1} % of real time, {:.1} % in the heaviest block ({})",
        load.sounding,
        options.patch.rate,
        100.0 * load.mean,
        100.0 * load.heaviest,
        keptone_kernels::level().name()
    );
    Ok(())
}

/// The table of the loads, line by line.
fn timed_table(options: &bench::Options) -> Result<(), String> {
    println!("{}", bench::head());
    for line in bench::lines() {
        println!("{}", bench::row(line, options).map_err(|error| error.to_string())?);
    }
    Ok(())
}
