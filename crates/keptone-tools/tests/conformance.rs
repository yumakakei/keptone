// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! The conformance renders (docs/MATH.md §0.2, §16): every render that
//! bench/baselines.toml names, a native state of conformance/patches/ that
//! `keptone-tools render` plays with its arguments, writes the WAV file whose
//! SHA-256 the baseline gives, bit for bit, on every system, processor and
//! build that runs the tests; every patch plays in a render; and the binary
//! renders one of them in two processes, in blocks of two kinds, to those
//! bytes.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use keptone_model::sha256;
use keptone_tools::render::{self, Source};

/// A render that bench/baselines.toml names.
#[derive(Debug, Default)]
struct Case {
    /// Its name, after `render.`.
    name: String,
    /// The state that it plays, in conformance/patches/.
    state: String,
    /// The arguments that it takes beside `--state` and `-o`.
    arguments: Vec<String>,
    /// The SHA-256 of its WAV file, in lowercase hexadecimal.
    sha256: String,
}

/// The repository's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A string of the baselines' TOML, `"…"` without escapes.
fn string(text: &str, line: usize) -> String {
    let inner = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or_else(|| panic!("line {line}: a string wanted, {text}"));
    assert!(
        !inner.contains(['"', '\\']),
        "line {line}: a string without escapes wanted, {text}"
    );
    inner.to_owned()
}

/// The renders of bench/baselines.toml, read in the subset of TOML that it is
/// written in: comments, `[render.NAME]` tables, and in each `state` and
/// `sha256` strings and an `arguments` array of strings on one line, each
/// string without escapes; anything else is refused.
fn cases() -> Vec<Case> {
    let text = std::fs::read_to_string(root().join("bench/baselines.toml")).expect("the baselines");
    let mut cases: Vec<Case> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let (number, line) = (index + 1, line.trim());
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix("[render.").and_then(|rest| rest.strip_suffix(']')) {
            assert!(
                cases.iter().all(|case| case.name != name),
                "line {number}: render.{name} again"
            );
            cases.push(Case {
                name: name.to_owned(),
                ..Case::default()
            });
            continue;
        }
        let (key, value) = line
            .split_once(" = ")
            .unwrap_or_else(|| panic!("line {number}: a key and a value wanted"));
        let case = cases
            .last_mut()
            .unwrap_or_else(|| panic!("line {number}: a value before any table"));
        match key {
            "state" => case.state = string(value, number),
            "sha256" => case.sha256 = string(value, number),
            "arguments" => {
                let inner = value
                    .strip_prefix('[')
                    .and_then(|rest| rest.strip_suffix(']'))
                    .unwrap_or_else(|| panic!("line {number}: an array wanted"));
                case.arguments = if inner.is_empty() {
                    Vec::new()
                } else {
                    inner.split(", ").map(|each| string(each, number)).collect()
                };
            }
            _ => panic!("line {number}: no key {key}"),
        }
    }
    for case in &cases {
        assert!(!case.state.is_empty(), "render.{} plays no state", case.name);
        assert!(
            case.sha256.len() == 64
                && case
                    .sha256
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
            "render.{}: a SHA-256 in lowercase hexadecimal wanted",
            case.name
        );
    }
    cases
}

/// A digest in lowercase hexadecimal.
fn hex(digest: &[u8; 32]) -> String {
    digest.iter().fold(String::new(), |mut text, byte| {
        write!(text, "{byte:02x}").expect("a string");
        text
    })
}

/// The path of a conformance patch.
fn patch(state: &str) -> PathBuf {
    root().join("conformance/patches").join(state)
}

#[test]
fn every_render_writes_the_bytes_of_its_baseline() {
    // A render that differs gives the digest that it wrote, to put in the
    // baselines where the change to the sound is meant.
    let cases = cases();
    assert!(!cases.is_empty());
    let mut differing = String::new();
    for case in &cases {
        let path = patch(&case.state);
        let bytes = std::fs::read(&path).expect("a patch");
        let mut words = vec![
            OsString::from("--state"),
            path.into_os_string(),
            OsString::from("-o"),
            OsString::from("out.wav"),
        ];
        words.extend(case.arguments.iter().map(OsString::from));
        let options = render::parse(&words).expect("its arguments");
        let rendered = render::render(Source::State(&bytes), &options).expect("a render");
        assert!(
            rendered.findings.is_empty(),
            "render.{}: {:?}",
            case.name,
            rendered.findings
        );
        let digest = hex(&sha256::digest(&rendered.wav));
        if digest != case.sha256 {
            writeln!(differing, "[render.{}] sha256 = \"{digest}\"", case.name).expect("a string");
        }
    }
    assert!(
        differing.is_empty(),
        "renders whose bytes are not their baselines':\n{differing}"
    );
}

#[test]
fn every_patch_plays_in_a_render() {
    let cases = cases();
    let directory = root().join("conformance/patches");
    let mut patches: Vec<String> = std::fs::read_dir(&directory)
        .expect("the patches")
        .map(|entry| entry.expect("a patch").file_name().into_string().expect("a name"))
        .collect();
    patches.sort();
    for name in &patches {
        assert!(
            cases.iter().any(|case| case.state == *name),
            "{name} plays in no render"
        );
    }
    for case in &cases {
        assert!(
            patches.contains(&case.state),
            "render.{} plays {}, which is not there",
            case.name,
            case.state
        );
    }
}

#[test]
fn a_render_in_two_processes_writes_the_same_bytes() {
    // The engine runs on the thread that calls it, with none of its own: two
    // processes, the second in blocks drawn at random, and the bytes of the
    // render in this one, the table of the Kapteyn coefficients built in each.
    let case = cases()
        .into_iter()
        .find(|case| case.name == "feedback-series")
        .expect("render.feedback-series");
    let binary = env!("CARGO_BIN_EXE_keptone-tools");
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    for (blocks, file) in [("512", "conformance-512.wav"), ("random:11", "conformance-random.wav")] {
        let output = directory.join(file);
        let status = Command::new(binary)
            .arg("render")
            .arg("--state")
            .arg(patch(&case.state))
            .arg("-o")
            .arg(&output)
            .args(&case.arguments)
            .args(["--blocks", blocks])
            .status()
            .expect("the binary");
        assert!(status.success(), "blocks {blocks}: {status}");
        let digest = hex(&sha256::digest(&std::fs::read(&output).expect("the file")));
        assert_eq!(digest, case.sha256, "blocks {blocks}");
    }
}
