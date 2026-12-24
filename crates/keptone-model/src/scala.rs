// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Scala's tuning files, read by hand: a scale, `.scl` \[SCALA-SCL\], and a
//! keyboard mapping, `.kbm` \[SCALA-KBM\], which together give the tuning of
//! docs/MATH.md §2.1.
//!
//! The two formats are written for people, and their pages leave some things
//! open. What this reader does there, docs/DESIGN.md §11.4 says too:
//!
//! - A file is lines of bytes. A line ends at a line feed, a carriage return or
//!   the two together, so that files of every system read alike.
//! - A line whose first byte is `!` is a comment, and is passed over.
//! - A scale's description is its first line that is not a comment, whole, and
//!   may be empty. Its bytes are taken as UTF-8 where they are UTF-8, and as ISO
//!   8859-1 where they are not, as the scale archive keeps its files.
//! - After the description, and throughout a mapping, a line of nothing but
//!   spaces and tabs is passed over as a comment is.
//! - A value is the first run of characters on its line that are not spaces or
//!   tabs; what follows it on the line is passed over, as the format says of a
//!   pitch. A pitch holding a period is in cents, `-?[0-9]+\.[0-9]*`; any other
//!   is a ratio, `[0-9]+(/[0-9]+)?`, neither part 0 and each of any length, a
//!   ratio alone over 1, rounded once to binary64, to nearest and to even at a
//!   tie \[IEEE-754\], and within binary64's range: neither 0 so rounded nor
//!   beyond its largest finite number, as cents beyond binary64 are refused.
//!   Integers are `-?[0-9]+`, of any length, and a frequency
//!   `[0-9]+(\.[0-9]*)?`, above 0.
//! - A scale's count of notes is a count of any length, which its pitches must
//!   reach: one beyond any that a file can list is refused as one that its
//!   pitches fall short of.
//! - A mapping's four keys are MIDI's, 0 to 127. Its size, a count, the degree
//!   of its formal octave and its entries, degrees of the scale or `x` for a
//!   key left unmapped, are integers of any length, held exactly
//!   ([`Integer`]); keys of the pattern after its last entry are unmapped, and
//!   the reference key may not be, as the format says.
//! - What follows a scale's last pitch, or the last entry that a mapping's
//!   size allows, is passed over.
//!
//! The parsers take any bytes and give a value or an error that names its
//! line, never a panic. They allocate as they read, never because a count in
//! the file says so, so that what they allocate is in proportion to the file.

use std::cmp::Ordering;
use std::fmt;
use std::num::NonZeroUsize;

/// A pitch of a scale above its 1/1, which the files leave out, as a `.scl`
/// file writes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pitch {
    /// In cents.
    Cents(Cents),
    /// As a ratio.
    Ratio(Ratio),
}

/// A pitch in cents: a finite binary64, below 0 too.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Cents(f64);

impl Cents {
    /// The cents, if they are finite.
    #[must_use]
    pub fn new(cents: f64) -> Option<Self> {
        cents.is_finite().then_some(Self(cents))
    }

    /// The cents.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// A pitch as a ratio of two integers above 0, rounded once to binary64: a
/// finite number above 0.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Ratio(f64);

impl Ratio {
    /// The ratio, if it is finite and above 0.
    #[must_use]
    pub fn new(ratio: f64) -> Option<Self> {
        (ratio.is_finite() && ratio > 0.0).then_some(Self(ratio))
    }

    /// The ratio.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// A scale, as a `.scl` file gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Scale {
    /// The description.
    pub description: String,
    /// The pitches above 1/1, in the order of the file. The last is the formal
    /// octave: the interval after which the scale repeats.
    pub pitches: Vec<Pitch>,
}

/// A MIDI key, 0 to 127.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(u8);

impl Key {
    /// The key of a number, if it is below 128.
    #[must_use]
    pub fn new(key: u8) -> Option<Self> {
        (key < 128).then_some(Self(key))
    }

    /// Its number.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

/// A frequency in hertz: a finite binary64 above 0.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Frequency(f64);

impl Frequency {
    /// The frequency, if it is finite and above 0.
    #[must_use]
    pub fn new(hertz: f64) -> Option<Self> {
        (hertz.is_finite() && hertz > 0.0).then_some(Self(hertz))
    }

    /// The frequency in hertz.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// An integer of any length, held exactly, as a `.kbm` file writes its size,
/// the degree of its formal octave and its entries: a degree's quotient and
/// remainder by the scale's count of notes give the pitch it plays
/// (docs/MATH.md §2.1), whatever its length.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Integer {
    /// Whether it lies below 0, never for 0.
    negative: bool,
    /// Its magnitude, as limbs of 32 bits, the least significant first,
    /// without high limbs of 0: none for 0.
    limbs: Vec<u32>,
}

impl Integer {
    /// The integer that a token writes, `-?[0-9]+`, if it writes one. It
    /// allocates as the digits ask, a limb for every 9.6 of them.
    fn of(token: &[u8]) -> Option<Self> {
        let (negative, unsigned) = match token.strip_prefix(b"-") {
            Some(unsigned) => (true, unsigned),
            None => (false, token),
        };
        if !digits(unsigned) {
            return None;
        }
        let limbs = natural(unsigned);
        Some(Self {
            negative: negative && !limbs.is_empty(),
            limbs,
        })
    }

    /// Whether it lies below 0.
    #[must_use]
    pub const fn is_negative(&self) -> bool {
        self.negative
    }

    /// Whether it is 0.
    #[must_use]
    pub const fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    /// Its magnitude, if 64 bits hold it.
    fn magnitude(&self) -> Option<u64> {
        match *self.limbs {
            [] => Some(0),
            [low] => Some(u64::from(low)),
            [low, high] => Some(u64::from(high) << 32 | u64::from(low)),
            _ => None,
        }
    }

    /// It as an `i64`, if one holds it.
    #[must_use]
    pub fn to_i64(&self) -> Option<i64> {
        let magnitude = self.magnitude()?;
        if self.negative {
            0_i64.checked_sub_unsigned(magnitude)
        } else {
            i64::try_from(magnitude).ok()
        }
    }

    /// It as a `usize`, if it lies from 0 to the largest `usize`.
    #[must_use]
    pub fn to_usize(&self) -> Option<usize> {
        if self.negative {
            return None;
        }
        self.magnitude().and_then(|magnitude| usize::try_from(magnitude).ok())
    }

    /// The binary64 nearest to it, ties to even \[IEEE-754\], or binary64's largest
    /// finite number with its sign where it lies beyond that.
    #[must_use]
    pub fn to_f64(&self) -> f64 {
        let magnitude = if self.is_zero() {
            0.0
        } else {
            quotient(&self.limbs, &[1]).unwrap_or(f64::MAX)
        };
        if self.negative { -magnitude } else { magnitude }
    }

    /// The integer that a magnitude is.
    fn above(magnitude: u64) -> Self {
        let limbs = [low(magnitude), low(magnitude >> 32)];
        let length = limbs.iter().rposition(|&limb| limb != 0).map_or(0, |top| top + 1);
        let (limbs, _) = limbs.split_at(length);
        Self {
            negative: false,
            limbs: limbs.to_vec(),
        }
    }

    /// It less another.
    #[must_use]
    pub fn minus(&self, other: &Self) -> Self {
        self.plus(&Self {
            negative: !other.negative && !other.is_zero(),
            limbs: other.limbs.clone(),
        })
    }

    /// It and another.
    fn plus(&self, other: &Self) -> Self {
        // Of two of different signs, the one of the larger magnitude has the sum's.
        let (large, small) = match less(&self.limbs, &other.limbs) {
            Ordering::Less => (other, self),
            Ordering::Equal | Ordering::Greater => (self, other),
        };
        let mut limbs = large.limbs.clone();
        if self.negative == other.negative {
            add(&mut limbs, &small.limbs);
        } else {
            subtract(&mut limbs, &small.limbs);
        }
        Self {
            negative: large.negative && !limbs.is_empty(),
            limbs,
        }
    }

    /// It times a number.
    fn times(&self, factor: i64) -> Self {
        let mut limbs = Vec::new();
        let mut carry = 0_u128;
        if factor != 0 {
            for &limb in &self.limbs {
                carry += u128::from(limb) * u128::from(factor.unsigned_abs());
                limbs.push(low_of(carry));
                carry >>= 32;
            }
            while carry != 0 {
                limbs.push(low_of(carry));
                carry >>= 32;
            }
        }
        Self {
            negative: self.negative != (factor < 0) && !limbs.is_empty(),
            limbs,
        }
    }

    /// Its quotient by a count, rounded down, and what that leaves of it, from 0 to below
    /// the count.
    fn divided(&self, by: NonZeroUsize) -> (Self, usize) {
        let divisor = u128::try_from(by.get()).unwrap_or(u128::MAX);
        let mut limbs = self.limbs.clone();
        let mut remainder = 0_u128;
        for limb in limbs.iter_mut().rev() {
            // Below the divisor, of 64 bits at most, times 2³², and a limb.
            let value = remainder << 32 | u128::from(*limb);
            *limb = low_of(value / divisor);
            remainder = value % divisor;
        }
        while limbs.last() == Some(&0) {
            limbs.pop();
        }
        if self.negative && remainder != 0 {
            add(&mut limbs, &[1]);
            remainder = divisor - remainder;
        }
        let quotient = Self {
            negative: self.negative && !limbs.is_empty(),
            limbs,
        };
        (quotient, usize::try_from(remainder).unwrap_or(usize::MAX))
    }
}

/// Where a key lies in a scale (docs/MATH.md §2.1): its degree g, which may be any
/// integer, by the scale's count N of notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Degree {
    /// ⌊g/N⌋, the scale's whole periods below it.
    pub periods: Integer,
    /// g mod N, its step within a period, 0 for 1/1.
    pub step: usize,
}

impl From<i64> for Integer {
    fn from(integer: i64) -> Self {
        Self {
            negative: integer < 0,
            ..Self::above(integer.unsigned_abs())
        }
    }
}

impl fmt::Display for Integer {
    /// Its decimal digits, `-?[0-9]+`, without leading zeros: as the file
    /// wrote it but for those.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Groups of nine digits, the least significant first, by division of
        // the magnitude by 10⁹: each remainder below 10⁹, so that a limb with
        // the remainder above it lies below 10⁹ · 2³², and its quotient below
        // 2³².
        const GROUP: u64 = 1_000_000_000;
        let mut magnitude = self.limbs.clone();
        let mut groups = Vec::new();
        while !magnitude.is_empty() {
            let mut remainder = 0;
            for limb in magnitude.iter_mut().rev() {
                let value = remainder << 32 | u64::from(*limb);
                *limb = low(value / GROUP);
                remainder = value % GROUP;
            }
            while magnitude.last() == Some(&0) {
                magnitude.pop();
            }
            groups.push(remainder);
        }
        if self.negative {
            formatter.write_str("-")?;
        }
        let mut groups = groups.iter().rev();
        write!(formatter, "{}", groups.next().copied().unwrap_or(0))?;
        for group in groups {
            write!(formatter, "{group:09}")?;
        }
        Ok(())
    }
}

/// A keyboard mapping, as a `.kbm` file gives it: which degree of the scale
/// each key plays, and the frequency of one key.
#[derive(Debug, Clone, PartialEq)]
pub struct Mapping {
    /// How many keys the pattern takes before it repeats a formal octave
    /// higher, a count; 0 for a linear mapping, each key the next degree of
    /// the scale.
    size: Integer,
    /// The first key retuned.
    first: Key,
    /// The last key retuned.
    last: Key,
    /// The key that the pattern's first entry is mapped to.
    middle: Key,
    /// The key whose frequency is given.
    reference: Key,
    /// That key's frequency.
    frequency: Frequency,
    /// The degree of the scale that is the formal octave; 0 for the last.
    octave: Integer,
    /// The degree each key of the pattern plays, from the middle key up, or
    /// none for a key left unmapped; no more than the size.
    degrees: Vec<Option<Integer>>,
}

impl Mapping {
    /// The mapping of a scale that comes without one (docs/MATH.md §2.1): each of MIDI's
    /// keys the next degree, 1/1 at key 60, from key 69 at 440 Hz.
    #[must_use]
    pub fn linear() -> Self {
        Self {
            size: Integer::default(),
            first: Key(0),
            last: Key(127),
            middle: Key(60),
            reference: Key(69),
            frequency: Frequency(440.0),
            octave: Integer::default(),
            degrees: Vec::new(),
        }
    }

    /// How many keys the pattern takes before it repeats a formal octave
    /// higher, a count of any length; 0 for a linear mapping, each key the
    /// next degree of the scale. Of a size beyond any number of entries that
    /// a file can list, each key from the middle key up plays the entry of its
    /// distance from it, and each key below plays an entry after the last,
    /// and is unmapped.
    #[must_use]
    pub const fn size(&self) -> &Integer {
        &self.size
    }

    /// The first key retuned.
    #[must_use]
    pub const fn first(&self) -> Key {
        self.first
    }

    /// The last key retuned. A last key below the first retunes none.
    #[must_use]
    pub const fn last(&self) -> Key {
        self.last
    }

    /// The key that the pattern's first entry is mapped to.
    #[must_use]
    pub const fn middle(&self) -> Key {
        self.middle
    }

    /// The key whose frequency is given, which the mapping does not leave
    /// unmapped.
    #[must_use]
    pub const fn reference(&self) -> Key {
        self.reference
    }

    /// The reference key's frequency.
    #[must_use]
    pub const fn frequency(&self) -> Frequency {
        self.frequency
    }

    /// The degree of the scale that is the formal octave: the difference in
    /// pitch between one repetition of the pattern and the next. 0 stands for
    /// the scale's last pitch.
    #[must_use]
    pub const fn octave(&self) -> &Integer {
        &self.octave
    }

    /// The degree that each key of the pattern plays, from the middle key up,
    /// or none for a key left unmapped: no more than [`Mapping::size`] of them,
    /// the keys of the pattern after the last unmapped.
    #[must_use]
    pub fn degrees(&self) -> &[Option<Integer>] {
        &self.degrees
    }

    /// The degree that a key plays of a scale of so many notes (docs/MATH.md §2.1),
    /// whether the mapping retunes it or not ([`Mapping::first`], [`Mapping::last`]):
    /// its entry's in the pattern, a formal octave higher or lower for each time that the
    /// pattern repeats between the middle key and it; or, of a linear mapping, its
    /// distance from the middle key. None for a key left unmapped.
    #[must_use]
    pub fn degree(&self, key: Key, count: NonZeroUsize) -> Option<Degree> {
        let offset = i64::from(key.get()) - i64::from(self.middle.get());
        let degree = if self.size.is_zero() {
            Integer::from(offset)
        } else {
            // Of a size beyond any number of entries, no key repeats the pattern, and one
            // below the middle key plays an entry after the last.
            let size = self.size.to_usize().and_then(|size| i64::try_from(size).ok());
            let (entry, repeats) = size.map_or((offset, 0), |size| (offset.rem_euclid(size), offset.div_euclid(size)));
            let entry = self.degrees.get(usize::try_from(entry).ok()?)?.as_ref()?;
            let octave = if self.octave.is_zero() {
                &Integer::above(u64::try_from(count.get()).unwrap_or(u64::MAX))
            } else {
                &self.octave
            };
            entry.plus(&octave.times(repeats))
        };
        let (periods, step) = degree.divided(count);
        Some(Degree { periods, step })
    }
}

/// Why bytes are not a scale or a mapping, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Error {
    /// The line, counted from 1; one past the last where the file ended too
    /// soon.
    pub line: usize,
    /// What was wrong there.
    pub message: &'static str,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} at line {}", self.message, self.line)
    }
}

impl std::error::Error for Error {}

/// The scale a `.scl` file holds.
///
/// # Errors
///
/// Where the file has no description or no count of notes, its count is not
/// a count, a pitch is neither cents nor a ratio of integers above 0 within
/// binary64's range, or fewer pitches follow than the count says.
pub fn parse_scl(bytes: &[u8]) -> Result<Scale, Error> {
    let mut lines = Lines::new(bytes);
    let description = lines
        .next_value(false)
        .ok_or_else(|| lines.end("a file without a description"))?;
    let count = lines
        .next_value(true)
        .ok_or_else(|| lines.end("a file without its count of notes"))?;
    let count = Integer::of(token(count))
        .filter(|count| !count.is_negative())
        .ok_or_else(|| lines.error("a count of notes that is not a number"))?;
    // A count beyond the largest usize is beyond any number of pitches that a
    // file can list: its pitches fall short of it, as they fall short of that.
    let count = count.to_usize().unwrap_or(usize::MAX);
    let mut pitches = Vec::new();
    while pitches.len() < count {
        let line = lines
            .next_value(true)
            .ok_or_else(|| lines.end("fewer pitches than the count of notes"))?;
        pitches.push(pitch(token(line)).map_err(|message| lines.error(message))?);
    }
    Ok(Scale {
        description: text(description),
        pitches,
    })
}

/// The keyboard mapping a `.kbm` file holds.
///
/// # Errors
///
/// Where a line of the header is missing or is not what it should be, an
/// entry is neither an integer nor `x`, or the reference key is left unmapped.
pub fn parse_kbm(bytes: &[u8]) -> Result<Mapping, Error> {
    let mut lines = Lines::new(bytes);
    let mut header = |what: &'static str| -> Result<&[u8], Error> {
        lines.next_value(true).map(token).ok_or_else(|| lines.end(what))
    };
    let size = header("a file without its size of map")?;
    let first = header("a file without its first key")?;
    let last = header("a file without its last key")?;
    let middle = header("a file without its middle key")?;
    let reference = header("a file without its reference key")?;
    let frequency = header("a file without its reference frequency")?;
    let octave = header("a file without its degree of the formal octave")?;
    // The header's values, checked in its order: the line of each is the
    // header's first and the six after it, comments and blank lines aside.
    let numbers = lines.numbers.clone();
    let size = check(
        Integer::of(size).filter(|size| !size.is_negative()),
        numbers[0],
        "a size of map that is not a count",
    )?;
    let first = check(key(first), numbers[1], "a first key that is not one of 0 to 127")?;
    let last = check(key(last), numbers[2], "a last key that is not one of 0 to 127")?;
    let middle = check(key(middle), numbers[3], "a middle key that is not one of 0 to 127")?;
    let reference = check(
        key(reference),
        numbers[4],
        "a reference key that is not one of 0 to 127",
    )?;
    let frequency = check(
        frequency_of(frequency),
        numbers[5],
        "a reference frequency that is not a number above 0",
    )?;
    let octave = check(
        Integer::of(octave),
        numbers[6],
        "a degree of the formal octave that is not an integer",
    )?;
    // The entries that the size allows: of a size beyond the largest usize,
    // every one that the file lists.
    let room = size.to_usize().unwrap_or(usize::MAX);
    let mut degrees = Vec::new();
    while degrees.len() < room {
        let Some(line) = lines.next_value(true) else {
            break;
        };
        let entry = token(line);
        let degree = if entry == b"x" {
            None
        } else {
            Some(Integer::of(entry).ok_or_else(|| lines.error("an entry that is neither a degree nor x"))?)
        };
        degrees.push(degree);
    }
    // The entry that the reference key plays: none for a linear mapping, which
    // maps every key. Of a size beyond the largest usize, a key below the
    // middle key plays an entry after any that a file can list.
    if !size.is_zero() {
        let offset = i64::from(reference.get()) - i64::from(middle.get());
        let entry = match size.to_usize() {
            Some(size) => usize::try_from(offset.rem_euclid(i64::try_from(size).unwrap_or(i64::MAX))).ok(),
            None => usize::try_from(offset).ok(),
        };
        if entry.and_then(|entry| degrees.get(entry)).is_none_or(Option::is_none) {
            return Err(Error {
                line: numbers[4],
                message: "a reference key that the mapping leaves unmapped",
            });
        }
    }
    Ok(Mapping {
        size,
        first,
        last,
        middle,
        reference,
        frequency,
        octave,
        degrees,
    })
}

/// A value of a mapping's header, or the error of a message at its line.
fn check<T>(value: Option<T>, line: usize, message: &'static str) -> Result<T, Error> {
    value.ok_or(Error { line, message })
}

/// The lines of a file, and the numbers of those read.
struct Lines<'a> {
    /// The bytes not yet read.
    rest: &'a [u8],
    /// The number of the last line read, 0 before any.
    number: usize,
    /// The numbers of the lines that [`Lines::next_value`] gave, in order.
    numbers: Vec<usize>,
}

impl<'a> Lines<'a> {
    /// The lines of a file.
    const fn new(bytes: &'a [u8]) -> Self {
        Self {
            rest: bytes,
            number: 0,
            numbers: Vec::new(),
        }
    }

    /// The next line, without its end: none at the end of the file. A line
    /// ends at a line feed, a carriage return, or a carriage return and a line
    /// feed; an end of a line at the end of the file starts no line after it.
    fn next_line(&mut self) -> Option<&'a [u8]> {
        if self.rest.is_empty() {
            return None;
        }
        self.number += 1;
        let end = self.rest.iter().position(|&byte| byte == b'\n' || byte == b'\r');
        let (line, rest) = match end {
            Some(end) => {
                let (line, rest) = self.rest.split_at(end);
                let ending = if rest.starts_with(b"\r\n") { 2 } else { 1 };
                (line, rest.get(ending..).unwrap_or_default())
            }
            None => (self.rest, &[][..]),
        };
        self.rest = rest;
        Some(line)
    }

    /// The next line that is not a comment, nor, if `skip_blank`, blank: none
    /// at the end of the file.
    fn next_value(&mut self, skip_blank: bool) -> Option<&'a [u8]> {
        loop {
            let line = self.next_line()?;
            if line.starts_with(b"!") || (skip_blank && line.iter().all(|&byte| byte == b' ' || byte == b'\t')) {
                continue;
            }
            self.numbers.push(self.number);
            return Some(line);
        }
    }

    /// The error of a message at the last line read.
    const fn error(&self, message: &'static str) -> Error {
        Error {
            line: self.number,
            message,
        }
    }

    /// The error of a message at the end of the file, the line after its last.
    const fn end(&self, message: &'static str) -> Error {
        Error {
            line: self.number + 1,
            message,
        }
    }
}

/// The first run of a line's bytes that are not spaces or tabs.
fn token(line: &[u8]) -> &[u8] {
    let start = line
        .iter()
        .position(|&byte| byte != b' ' && byte != b'\t')
        .unwrap_or(line.len());
    let (_, line) = line.split_at(start);
    let end = line
        .iter()
        .position(|&byte| byte == b' ' || byte == b'\t')
        .unwrap_or(line.len());
    let (token, _) = line.split_at(end);
    token
}

/// The bytes as text: UTF-8 where they are, and otherwise ISO 8859-1, whose
/// every byte is the character of its code.
fn text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&byte| char::from(byte)).collect(),
    }
}

/// Whether bytes are decimal digits, one at least.
fn digits(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.iter().all(u8::is_ascii_digit)
}

/// An integer's text, `-?[0-9]+`, if the token is one.
fn integer(token: &[u8]) -> Option<&str> {
    let unsigned = token.strip_prefix(b"-").unwrap_or(token);
    digits(unsigned).then(|| std::str::from_utf8(token).ok()).flatten()
}

/// A key of 0 to 127, if the token is one.
fn key(token: &[u8]) -> Option<Key> {
    integer(token).and_then(|key| key.parse().ok()).and_then(Key::new)
}

/// A frequency, `[0-9]+(\.[0-9]*)?` and above 0, if the token is one.
fn frequency_of(token: &[u8]) -> Option<Frequency> {
    let (whole, fraction) = match token.iter().position(|&byte| byte == b'.') {
        Some(point) => {
            let (whole, fraction) = token.split_at(point);
            (whole, fraction.get(1..).unwrap_or_default())
        }
        None => (token, &[][..]),
    };
    if !digits(whole) || !fraction.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(token)
        .ok()
        .and_then(|text| text.parse().ok())
        .and_then(Frequency::new)
}

/// The pitch a token writes, or why it writes none.
fn pitch(token: &[u8]) -> Result<Pitch, &'static str> {
    if let Some(point) = token.iter().position(|&byte| byte == b'.') {
        let (whole, fraction) = token.split_at(point);
        let fraction = fraction.get(1..).unwrap_or_default();
        let unsigned = whole.strip_prefix(b"-").unwrap_or(whole);
        if !digits(unsigned) || !fraction.iter().all(u8::is_ascii_digit) {
            return Err("a pitch in cents that is not -?[0-9]+.[0-9]*");
        }
        let cents = std::str::from_utf8(token)
            .ok()
            .and_then(|text| text.parse().ok())
            .and_then(Cents::new)
            .ok_or("a pitch in cents beyond binary64")?;
        return Ok(Pitch::Cents(cents));
    }
    if token.starts_with(b"-") {
        return Err("a negative ratio");
    }
    let (numerator, denominator) = match token.iter().position(|&byte| byte == b'/') {
        Some(slash) => {
            let (numerator, denominator) = token.split_at(slash);
            (numerator, denominator.get(1..).unwrap_or_default())
        }
        None => (token, &b"1"[..]),
    };
    if !digits(numerator) || !digits(denominator) {
        return Err("a pitch that is neither cents nor a ratio of integers");
    }
    let (numerator, denominator) = (natural(numerator), natural(denominator));
    if numerator.is_empty() || denominator.is_empty() {
        return Err("a ratio with a part of 0");
    }
    quotient(&numerator, &denominator)
        .and_then(Ratio::new)
        .map(Pitch::Ratio)
        .ok_or("a ratio outside binary64's range")
}

/// The natural number that decimal digits write, as limbs of 32 bits, the
/// least significant first, without high limbs of 0: none for 0. It
/// allocates as the digits ask, a limb for every 9.6 of them.
fn natural(digits: &[u8]) -> Vec<u32> {
    let mut limbs = Vec::new();
    for chunk in digits.chunks(9) {
        // Nine digits at most: below 10⁹, as is their scale, so that no sum
        // below passes 2⁶³.
        let (mut scale, mut carry) = (1_u64, 0_u64);
        for &digit in chunk {
            scale *= 10;
            carry = carry * 10 + u64::from(digit.saturating_sub(b'0'));
        }
        for limb in &mut limbs {
            let product = u64::from(*limb) * scale + carry;
            *limb = low(product);
            carry = product >> 32;
        }
        if carry != 0 {
            limbs.push(low(carry));
        }
    }
    limbs
}

/// The low 32 bits of a number of 128.
fn low_of(number: u128) -> u32 {
    u32::try_from(number & u128::from(u32::MAX)).unwrap_or(u32::MAX)
}

/// The low 32 bits of a number.
fn low(number: u64) -> u32 {
    u32::try_from(number & u64::from(u32::MAX)).unwrap_or(u32::MAX)
}

/// The number of bits of a natural number without high limbs of 0.
fn bits(limbs: &[u32]) -> u128 {
    let Some(&high) = limbs.last() else {
        return 0;
    };
    let length = u128::try_from(limbs.len()).unwrap_or(u128::MAX);
    length * 32 - u128::from(high.leading_zeros())
}

/// The quotient of two natural numbers above 0, each without high limbs of
/// 0, rounded once to binary64, to nearest and to even at a tie
/// \[IEEE-754\]: 0 where it lies at or below half binary64's least positive
/// number, none beyond its largest finite number.
fn quotient(numerator: &[u32], denominator: &[u32]) -> Option<f64> {
    // The two shifted to one length, so that their quotient lies in (1/2, 2)
    // and the ratio is it times 2^shift. The shift is no longer than the
    // longer of the two, which memory holds, so that a usize counts its limbs.
    let shift = bits(numerator).cast_signed() - bits(denominator).cast_signed();
    let (mut remainder, divisor) = if shift >= 0 {
        (numerator.to_vec(), shifted(denominator, shift.unsigned_abs())?)
    } else {
        (shifted(numerator, shift.unsigned_abs())?, denominator.to_vec())
    };
    // The quotient's first 55 bits by long division, the first worth 1: so 54
    // at least from its leading 1, a rounding bit past the 53 kept, with what
    // remains as the sticky bit below it.
    let mut first = 0_u64;
    for _ in 0..55 {
        first <<= 1;
        if less(&remainder, &divisor) == Ordering::Less {
            double(&mut remainder);
            continue;
        }
        subtract(&mut remainder, &divisor);
        first |= 1;
        double(&mut remainder);
    }
    rounded(first, !remainder.is_empty(), shift - 54)
}

/// The binary64 nearest to (m + δ)·2^scale, ties to even \[IEEE-754\], where m
/// has 54 or 55 bits and δ lies in (0, 1) if `sticky` and is 0 if not: none
/// beyond binary64's largest finite number.
fn rounded(m: u64, sticky: bool, scale: i128) -> Option<f64> {
    let length = i128::from(64 - m.leading_zeros());
    // The number lies in [2^exponent, 2^(exponent + 1)).
    let exponent = scale + length - 1;
    if exponent > 1023 {
        return None;
    }
    // The bits kept: 53 for a normal number, and below binary64's least normal
    // number those down to the least subnormal's place, 2^−1074.
    let kept_bits = if exponent >= -1022 { 53 } else { exponent + 1075 };
    if kept_bits < 0 {
        return Some(0.0);
    }
    let dropped = u32::try_from(length - kept_bits).ok()?;
    let half = 1_u64 << (dropped - 1);
    let kept = m >> dropped;
    let up = m & half != 0 && (sticky || m & (half - 1) != 0 || kept & 1 == 1);
    // A normal number's leading 1 adds one to its field of the exponent, so
    // that the field is one less, and a carry of the rounding moves into it.
    let field = u64::try_from(exponent + 1022).unwrap_or(0);
    let number = (field << 52) + kept + u64::from(up);
    (number < f64::INFINITY.to_bits()).then(|| f64::from_bits(number))
}

/// A natural number times 2^shift, or none where its limbs pass a usize.
fn shifted(number: &[u32], shift: u128) -> Option<Vec<u32>> {
    let whole = usize::try_from(shift / 32).ok()?;
    let part = u32::try_from(shift % 32).ok()?;
    let mut result = vec![0; whole];
    let mut carry = 0_u32;
    for &limb in number {
        if part == 0 {
            result.push(limb);
        } else {
            result.push(limb << part | carry);
            carry = limb >> (32 - part);
        }
    }
    if carry != 0 {
        result.push(carry);
    }
    Some(result)
}

/// How two natural numbers without high limbs of 0 compare.
fn less(left: &[u32], right: &[u32]) -> Ordering {
    left.len()
        .cmp(&right.len())
        .then_with(|| left.iter().rev().cmp(right.iter().rev()))
}

/// A natural number less another, no greater, with its high limbs of 0
/// removed.
fn subtract(minuend: &mut Vec<u32>, subtrahend: &[u32]) {
    let mut borrow = false;
    for (place, limb) in minuend.iter_mut().enumerate() {
        let (difference, first) = limb.overflowing_sub(subtrahend.get(place).copied().unwrap_or(0));
        let (difference, second) = difference.overflowing_sub(u32::from(borrow));
        *limb = difference;
        borrow = first || second;
    }
    while minuend.last() == Some(&0) {
        minuend.pop();
    }
}

/// Another natural number added to a natural number.
fn add(sum: &mut Vec<u32>, addend: &[u32]) {
    if sum.len() < addend.len() {
        sum.resize(addend.len(), 0);
    }
    let mut carry = 0;
    for (place, limb) in sum.iter_mut().enumerate() {
        let value = u64::from(*limb) + u64::from(addend.get(place).copied().unwrap_or(0)) + carry;
        *limb = low(value);
        carry = value >> 32;
    }
    if carry != 0 {
        sum.push(low(carry));
    }
}

/// A natural number doubled.
fn double(number: &mut Vec<u32>) {
    let mut carry = 0;
    for limb in number.iter_mut() {
        let high = *limb >> 31;
        *limb = *limb << 1 | carry;
        carry = high;
    }
    if carry != 0 {
        number.push(carry);
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::{Degree, Error, Integer, Key, Lines, Pitch, Ratio, parse_kbm, parse_scl, token};

    #[test]
    fn lines_end_every_way() {
        let mut lines = Lines::new(b"a\nb\r\nc\rd\n\n");
        let mut read = Vec::new();
        while let Some(line) = lines.next_line() {
            read.push((lines.number, line.to_vec()));
        }
        let expected: Vec<(usize, Vec<u8>)> = vec![
            (1, b"a".to_vec()),
            (2, b"b".to_vec()),
            (3, b"c".to_vec()),
            (4, b"d".to_vec()),
            (5, Vec::new()),
        ];
        assert_eq!(read, expected);
        assert_eq!(token(b" \t 5/4 \tE\\"), b"5/4");
        assert_eq!(token(b"   "), b"");
    }

    #[test]
    fn scales_are_read() {
        let scale = parse_scl(
            b"! a comment\r\n\
              A scale of the tests\r\n\
              ! another\r\n\
               5\r\n\
              \r\n\
              81/64\r\n\
              408.0 cents\r\n\
              408.\r\n\
               5   E\\\r\n\
              -5.0\r\n\
              trailing lines are passed over",
        )
        .expect("a scale");
        assert_eq!(scale.description, "A scale of the tests");
        let pitches: Vec<String> = scale.pitches.iter().map(|pitch| format!("{pitch:?}")).collect();
        assert_eq!(
            pitches,
            [
                "Ratio(Ratio(1.265625))",
                "Cents(Cents(408.0))",
                "Cents(Cents(408.0))",
                "Ratio(Ratio(5.0))",
                "Cents(Cents(-5.0))",
            ]
        );
        // An empty description, no notes, and a description of ISO 8859-1.
        let empty = parse_scl(b"\n0\n").expect("a scale");
        assert_eq!((empty.description.as_str(), empty.pitches.len()), ("", 0));
        let latin = parse_scl(b"Caf\xe9\n1\n2/1\n").expect("a scale");
        assert_eq!(latin.description, "Café");
        let utf8 = parse_scl("Café\n1\n2/1\n".as_bytes()).expect("a scale");
        assert_eq!(utf8.description, "Café");
        // Ratios of parts of any length, each rounded once, 10/20 as 1/2.
        let long = format!(
            "\n3\n10/20\n18446744073709551617/1\n{}/{}\n",
            "3".repeat(500),
            "1".repeat(500)
        );
        let ratios = parse_scl(long.as_bytes()).expect("a scale").pitches;
        let expected = [0.5, 18_446_744_073_709_551_616.0, 3.0].map(|ratio| Pitch::Ratio(Ratio(ratio)));
        assert_eq!(ratios, expected);
    }

    #[test]
    fn what_is_not_a_scale_is_refused() {
        let cases: [(&[u8], usize, &str); 13] = [
            (b"", 1, "a file without a description"),
            (b"! only a comment\n", 2, "a file without a description"),
            (b"description\n", 2, "a file without its count of notes"),
            (b"description\nfive\n", 2, "a count of notes that is not a number"),
            (b"description\n2 notes\n", 3, "fewer pitches than the count of notes"),
            (b"description\n2\n100.0\n", 4, "fewer pitches than the count of notes"),
            (
                b"description\n1\n.5\n",
                3,
                "a pitch in cents that is not -?[0-9]+.[0-9]*",
            ),
            (b"description\n1\n-5/4\n", 3, "a negative ratio"),
            (b"description\n1\n0/1\n", 3, "a ratio with a part of 0"),
            (b"description\n1\n3/0\n", 3, "a ratio with a part of 0"),
            (b"description\n1\n0000/1\n", 3, "a ratio with a part of 0"),
            (b"description\n1\n1/0000\n", 3, "a ratio with a part of 0"),
            (
                b"description\n1\n1/2/3\n",
                3,
                "a pitch that is neither cents nor a ratio of integers",
            ),
        ];
        for (bytes, line, message) in cases {
            assert_eq!(
                parse_scl(bytes),
                Err(Error { line, message }),
                "{:?}",
                String::from_utf8_lossy(bytes)
            );
        }
        let huge = format!("description\n1\n{}.0\n", "9".repeat(400));
        assert_eq!(
            parse_scl(huge.as_bytes()),
            Err(Error {
                line: 3,
                message: "a pitch in cents beyond binary64"
            })
        );
        // A ratio beyond binary64's largest finite number, and one that it
        // holds as 0.
        for ratio in [format!("1{}", "0".repeat(309)), format!("1/1{}", "0".repeat(400))] {
            assert_eq!(
                parse_scl(format!("description\n1\n{ratio}\n").as_bytes()),
                Err(Error {
                    line: 3,
                    message: "a ratio outside binary64's range"
                })
            );
        }
        // A count beyond what the file holds asks for no allocation; one of
        // any length is a count, which the pitches fall short of, and one below
        // 0 none.
        for count in ["18446744073709551615", "18446744073709551616", &"9".repeat(40)] {
            assert_eq!(
                parse_scl(format!("description\n{count}\n1/1\n").as_bytes()),
                Err(Error {
                    line: 4,
                    message: "fewer pitches than the count of notes"
                })
            );
        }
        assert_eq!(parse_scl(b"description\n-0\n").map(|scale| scale.pitches.len()), Ok(0));
        assert_eq!(
            parse_scl(b"description\n-1\n"),
            Err(Error {
                line: 2,
                message: "a count of notes that is not a number"
            })
        );
    }

    #[test]
    fn mappings_are_read() {
        let mapping = parse_kbm(
            b"! a mapping of twelve keys\n\
              12\n0\n127\n60\n69\n440.0\n12\n\
              ! the entries\n\
              0\n1\n2\n3\nx\n5\n6\n7\n8\n9\n10\n11\n\
              more lines are passed over\n",
        )
        .expect("a mapping");
        assert_eq!(mapping.size().to_usize(), Some(12));
        assert_eq!(
            (mapping.first().get(), mapping.last().get(), mapping.middle().get()),
            (0, 127, 60)
        );
        assert_eq!(mapping.reference().get(), 69);
        assert_eq!(mapping.frequency().get().to_bits(), 440.0_f64.to_bits());
        assert_eq!(mapping.octave(), &Integer::from(12));
        assert_eq!(mapping.degrees().len(), 12);
        assert_eq!(mapping.degrees()[4], None);
        assert_eq!(mapping.degrees()[9], Some(Integer::from(9)));
        // A linear mapping, and one whose entries stop short of its size, with
        // negative degrees.
        let linear = parse_kbm(b"0\n0\n127\n60\n60\n261.6255653\n0\n").expect("a mapping");
        assert!(linear.size().is_zero() && linear.degrees().is_empty());
        let short = parse_kbm(b"7\n0\n127\n60\n61\n440\n-7\n-1\n-2\n").expect("a mapping");
        assert_eq!(short.degrees(), [Some(Integer::from(-1)), Some(Integer::from(-2))]);
        assert_eq!(short.octave(), &Integer::from(-7));
    }

    #[test]
    fn integers_of_any_length() {
        // A size of 2⁶⁴ + 3, a formal octave of -(10³⁰ + 7), and entries of
        // -2⁷⁰ and 3⁶⁰, held exactly; leading zeros and a 0 below 0 written as
        // the integers they are.
        let mapping = parse_kbm(
            b"18446744073709551619\n0\n127\n60\n61\n440\n-1000000000000000000000000000007\n\
              -0\n-1180591620717411303424\n00042391158275216203514294433201\nx\n",
        )
        .expect("a mapping");
        let written = |integer: Option<&Integer>| integer.map(Integer::to_string);
        assert_eq!(mapping.size().to_string(), "18446744073709551619");
        assert_eq!(mapping.octave().to_string(), "-1000000000000000000000000000007");
        let degrees: Vec<_> = mapping
            .degrees()
            .iter()
            .map(|degree| written(degree.as_ref()))
            .collect();
        assert_eq!(
            degrees,
            [
                Some("0".to_owned()),
                Some("-1180591620717411303424".to_owned()),
                Some("42391158275216203514294433201".to_owned()),
                None
            ]
        );
        let zero = mapping.degrees()[0].as_ref().expect("a degree");
        assert!(zero.is_zero() && !zero.is_negative());
        assert_eq!(zero, &Integer::default());
        assert!(mapping.octave().is_negative());
        assert_eq!((mapping.size().to_usize(), mapping.octave().to_i64()), (None, None));
        // Every group of nine digits, zeros within and the highest's leading
        // ones left out.
        for digits in [
            "1",
            "999999999",
            "1000000000",
            "100000000000000000001",
            "4294967295",
            "4294967296",
            "340282366920938463463374607431768211456",
            "1000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
        ] {
            for sign in ["", "-"] {
                let text = format!("{sign}{digits}");
                let integer = Integer::of(text.as_bytes()).expect("an integer");
                assert_eq!(integer.to_string(), text);
                assert_eq!(integer.is_negative(), sign == "-");
            }
        }
        // An i64 and a usize where one holds it, and none beyond.
        for integer in [
            0,
            1,
            -1,
            4_294_967_295,
            4_294_967_296,
            -4_294_967_296,
            i64::MAX,
            i64::MIN,
        ] {
            let held = Integer::from(integer);
            assert_eq!(held.to_string(), integer.to_string());
            assert_eq!(Integer::of(integer.to_string().as_bytes()), Some(held.clone()));
            assert_eq!(held.to_i64(), Some(integer));
            assert_eq!(held.to_usize(), usize::try_from(integer).ok());
        }
        for (text, i64, usize) in [
            ("9223372036854775808", None, usize::try_from(1_u64 << 63).ok()),
            ("-9223372036854775809", None, None),
            ("18446744073709551615", None, usize::try_from(u64::MAX).ok()),
            ("18446744073709551616", None, None),
        ] {
            let integer = Integer::of(text.as_bytes()).expect("an integer");
            assert_eq!((integer.to_i64(), integer.to_usize()), (i64, usize), "{text}");
        }
        for token in [&b""[..], b"-", b"--1", b"+1", b"1.0", b"1e3", b"x", b" 1"] {
            assert_eq!(Integer::of(token), None, "{:?}", String::from_utf8_lossy(token));
        }
        // Of a size beyond every usize, a reference key below the middle key
        // plays an entry after any that a file can list, and is unmapped.
        assert_eq!(
            parse_kbm(b"18446744073709551619\n0\n127\n60\n59\n440\n12\n0\n1\n"),
            Err(Error {
                line: 5,
                message: "a reference key that the mapping leaves unmapped"
            })
        );
        let mut wide = format!("{}\n0\n127\n0\n127\n440\n12\n", "9".repeat(30));
        for degree in 0..300 {
            wide += &degree.to_string();
            wide.push('\n');
        }
        let wide = parse_kbm(wide.as_bytes()).expect("a mapping");
        assert_eq!(wide.degrees().len(), 300);
    }

    /// The outputs of a `SplitMix64` generator, one after another.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        /// An integer of any number of bits up to 62, its low half often 0 or all ones, so
        /// that carries and borrows go through whole limbs.
        fn integer(&mut self) -> i64 {
            let value = self.next() >> (2 + self.next() % 62);
            let value = match self.next() % 4 {
                0 => value & !0xffff_ffff,
                1 => value | (0xffff_ffff >> (self.next() % 32)),
                _ => value,
            };
            let value = i64::try_from(value >> 1).expect("62 bits");
            if self.next().is_multiple_of(2) { -value } else { value }
        }
    }

    #[test]
    fn integers_add_multiply_and_divide_exactly() {
        let of = |number: i128| Integer::of(number.to_string().as_bytes()).expect("an integer");
        let mut random = Random(0x6964_6976);
        for _ in 0..20_000 {
            let (left, right) = (random.integer(), random.integer());
            let count = NonZeroUsize::new(usize::try_from(random.integer().unsigned_abs() + 1).expect("a count"));
            let count = count.expect("above 0");
            let by = i128::try_from(count.get()).expect("a count");
            let wide = i128::from(left) * i128::from(right) + i128::from(right);
            assert_eq!(
                Integer::from(left).plus(&Integer::from(right)),
                of(i128::from(left) + i128::from(right))
            );
            assert_eq!(
                Integer::from(left).minus(&Integer::from(right)),
                of(i128::from(left) - i128::from(right))
            );
            assert_eq!(
                Integer::from(left).times(right),
                of(i128::from(left) * i128::from(right))
            );
            let (quotient, remainder) = of(wide).divided(count);
            assert_eq!(quotient, of(wide.div_euclid(by)), "{wide} by {by}");
            assert_eq!(
                i128::try_from(remainder).expect("a count"),
                wide.rem_euclid(by),
                "{wide} by {by}"
            );
            // An integer of 53 bits is a binary64.
            let small = left >> 9;
            let float = Integer::from(small).to_f64();
            assert_eq!(
                format!("{float:.0}"),
                if small == 0 { "0".to_owned() } else { small.to_string() }
            );
        }
        assert_eq!(of(0).to_f64().to_bits(), 0.0_f64.to_bits());
        // Past 53 bits, to the nearest, and beyond binary64 to its largest number.
        assert_eq!(
            of((1 << 53) + 1).to_f64().to_bits(),
            9_007_199_254_740_992.0_f64.to_bits()
        );
        assert_eq!(
            of(-(1 << 53) - 3).to_f64().to_bits(),
            (-9_007_199_254_740_996.0_f64).to_bits()
        );
        let beyond = Integer::of(format!("-1{}", "0".repeat(400)).as_bytes()).expect("an integer");
        assert_eq!(beyond.to_f64().to_bits(), f64::MIN.to_bits());
    }

    #[test]
    fn keys_play_the_degrees_of_their_patterns() {
        // A pattern of three keys from key 60, the second unmapped, a formal octave of 5
        // degrees apart, in a scale of 7 notes.
        let count = NonZeroUsize::new(7).expect("7");
        let key = |key: u8| Key::new(key).expect("a key");
        let degree = |periods: i64, step: usize| {
            Some(Degree {
                periods: Integer::from(periods),
                step,
            })
        };
        let mapping = parse_kbm(
            b"3 0 127 60 60 261.6 5 0 x 4"
                .map(|byte| if byte == b' ' { b'\n' } else { byte })
                .as_slice(),
        )
        .expect("a mapping");
        for (number, expected) in [
            (60, degree(0, 0)),
            (61, None),
            (62, degree(0, 4)),
            (63, degree(0, 5)),
            (65, degree(1, 2)),
            (59, degree(-1, 6)),
            (58, None),
            (57, degree(-1, 2)),
            (0, degree(-15, 5)),
        ] {
            assert_eq!(mapping.degree(key(number), count), expected, "{number}");
        }
        // A linear mapping plays each degree in turn, and a formal octave of 0 is the
        // scale's own.
        let linear = parse_kbm(b"0\n0\n127\n60\n69\n440\n0").expect("a mapping");
        assert_eq!(linear.degree(key(69), count), degree(1, 2));
        assert_eq!(linear.degree(key(59), count), degree(-1, 6));
        let octaves = parse_kbm(b"2\n0\n127\n60\n60\n440\n0\n0\n3").expect("a mapping");
        assert_eq!(octaves.degree(key(63), count), degree(1, 3));
        assert_eq!(octaves.degree(key(57), count), degree(-2, 3));
        // Of a size beyond any number of entries, the keys below the middle are unmapped,
        // and an entry of any length is held exactly.
        let long = format!("{0}\n0\n127\n60\n60\n440\n0\n1{0}\n-{0}", "0".repeat(29) + "7");
        let long = long.replacen(&"0".repeat(29), &format!("1{}", "0".repeat(28)), 1);
        let mapping = parse_kbm(long.as_bytes()).expect("a mapping");
        assert_eq!(mapping.degree(key(59), count), None);
        assert_eq!(mapping.degree(key(62), count), None);
        let first = mapping.degree(key(60), count).expect("a degree");
        let whole = first
            .periods
            .times(7)
            .plus(&Integer::from(i64::try_from(first.step).expect("a step")));
        assert_eq!(whole.to_string(), format!("1{}7", "0".repeat(29)));
    }

    #[test]
    fn what_is_not_a_mapping_is_refused() {
        let cases: [(&[u8], usize, &str); 9] = [
            (b"", 1, "a file without its size of map"),
            (
                b"12\n0\n127\n60\n69\n440.0\n",
                7,
                "a file without its degree of the formal octave",
            ),
            (
                b"-1\n0\n127\n60\n69\n440.0\n12\n",
                1,
                "a size of map that is not a count",
            ),
            (
                b"12\n0\n128\n60\n69\n440.0\n12\n",
                3,
                "a last key that is not one of 0 to 127",
            ),
            (
                b"12\n0\n127\n60\n69\n0\n12\n",
                6,
                "a reference frequency that is not a number above 0",
            ),
            (
                b"12\n0\n127\n60\n69\n4e2\n12\n",
                6,
                "a reference frequency that is not a number above 0",
            ),
            (
                b"12\n0\n127\n60\n69\n440.0\ntwelve\n",
                7,
                "a degree of the formal octave that is not an integer",
            ),
            (
                b"2\n0\n127\n60\n61\n440.0\n2\n0\ny\n",
                9,
                "an entry that is neither a degree nor x",
            ),
            (
                b"2\n0\n127\n60\n61\n440.0\n2\n0\nx\n",
                5,
                "a reference key that the mapping leaves unmapped",
            ),
        ];
        for (bytes, line, message) in cases {
            assert_eq!(
                parse_kbm(bytes),
                Err(Error { line, message }),
                "{:?}",
                String::from_utf8_lossy(bytes)
            );
        }
        // An entry left out at the end is unmapped, the reference's too, and a
        // reference below the middle key counts back from the pattern's end.
        assert!(parse_kbm(b"3\n0\n127\n60\n62\n440.0\n3\n0\n1\n").is_err());
        assert!(parse_kbm(b"3\n0\n127\n60\n59\n440.0\n3\n0\n1\n2\n").is_ok());
        assert!(parse_kbm(b"3\n0\n127\n60\n59\n440.0\n3\n0\n1\nx\n").is_err());
    }
}
