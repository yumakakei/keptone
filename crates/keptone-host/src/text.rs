// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The texts of the parameters' numbers (docs/DESIGN.md §7.4): a number with three decimals at
//! most, the names that the instruments' displays give keys, and the number that a text begins
//! with.

/// From here on a number is written with an exponent, since its third decimal lies beyond the
/// digits that a binary64 holds.
const LARGE: f64 = 1e12;

/// The names of the keys of an octave.
const KEYS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// A number with three decimals at most, rounded to the nearest, without zeros at its end; one of
/// 10¹² or more in magnitude with the fewest digits that read back as it, and an exponent. What
/// it is read back as has the same text.
#[must_use]
pub fn number(value: f64) -> String {
    if value.abs() >= LARGE {
        return format!("{value:e}");
    }
    let fixed = format!("{value:.3}");
    let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" { "0" } else { trimmed }.to_owned()
}

/// The name of a key of MIDI's numbers as Yamaha's instruments show it, whose C3 is key 60, of
/// any octave.
#[must_use]
pub fn key(number: i32) -> String {
    let name = usize::try_from(number.rem_euclid(12)).map_or("", |place| KEYS[place]);
    format!("{name}{}", number.div_euclid(12) - 2)
}

/// The number that a text begins with, after any white space: decimal digits with a sign, a
/// point and an exponent, each where it has one; none where it begins with none, or with one
/// beyond binary64's largest.
#[must_use]
pub fn leading_number(text: &str) -> Option<f64> {
    let text = text.trim_start().replace('\u{2212}', "-");
    let bytes = text.as_bytes();
    let digits = |from: usize| bytes[from..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    let signed = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = digits(signed);
    let mut end = signed + whole;
    let mut fraction = 0;
    if bytes.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        if whole + fraction > 0 {
            end += 1 + fraction;
        }
    }
    if whole + fraction == 0 {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    text[..end].parse::<f64>().ok().filter(|value| value.is_finite())
}

/// The key that a text begins with, after any white space: a letter from A to G in either case, a
/// sharp or a flat where it has one, and an octave, as [`key`] writes it.
#[must_use]
pub fn leading_key(text: &str) -> Option<i32> {
    let mut left = text.trim_start().chars();
    let letter = left.next()?.to_ascii_uppercase();
    let place = KEYS
        .iter()
        .position(|name| name.len() == 1 && name.starts_with(letter))?;
    let rest = left.as_str();
    let (rest, bend) = match rest.chars().next()? {
        '#' | '\u{266f}' => (&rest[rest.chars().next()?.len_utf8()..], 1),
        'b' | '\u{266d}' => (&rest[rest.chars().next()?.len_utf8()..], -1),
        _ => (rest, 0),
    };
    let negative = rest.starts_with(['-', '\u{2212}']);
    let digits = rest.trim_start_matches(['-', '\u{2212}']);
    let count = digits.bytes().take_while(u8::is_ascii_digit).count();
    let octave: i32 = digits.get(..count)?.parse().ok().filter(|&octave| octave < 1000)?;
    let octave = if negative { -octave } else { octave };
    Some((octave + 2) * 12 + i32::try_from(place).ok()? + bend)
}

#[cfg(test)]
mod tests {
    use super::{key, leading_key, leading_number, number};

    #[test]
    fn numbers_have_three_decimals_at_most() {
        for (value, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (-0.0001, "0"),
            (99.0, "99"),
            (100.0, "100"),
            (0.5, "0.5"),
            (12.3456, "12.346"),
            (-7.25, "-7.25"),
            (999_999_999_999.5, "999999999999.5"),
            (1e12, "1e12"),
            (-1.5e300, "-1.5e300"),
            (f64::MAX, "1.7976931348623157e308"),
        ] {
            assert_eq!(number(value), text);
            let again = leading_number(text).expect("a number");
            assert_eq!(number(again), text);
        }
    }

    #[test]
    fn a_text_gives_the_number_that_it_begins_with() {
        for (text, value) in [
            ("  64.5 (C3)", Some(64.5)),
            ("+3", Some(3.0)),
            ("-.5dB", Some(-0.5)),
            ("5.", Some(5.0)),
            ("\u{2212}24", Some(-24.0)),
            ("1e3 Hz", Some(1000.0)),
            ("2e", Some(2.0)),
            ("2e+", Some(2.0)),
            ("7E-1", Some(0.7)),
            ("1e999", None),
            ("", None),
            (".", None),
            ("-", None),
            ("Hz 3", None),
        ] {
            assert_eq!(leading_number(text), value, "{text}");
        }
    }

    #[test]
    fn keys_are_named_as_the_instruments_name_them() {
        // Middle C is C3, the DX7's break points run from A-1 to C8.
        for (number, name) in [
            (60, "C3"),
            (21, "A-1"),
            (120, "C8"),
            (0, "C-2"),
            (127, "G8"),
            (61, "C#3"),
            (-1, "B-3"),
        ] {
            assert_eq!(key(number), name);
            assert_eq!(leading_key(name), Some(number));
        }
        assert!((-200..400).all(|number| leading_key(&key(number)) == Some(number)));
        for (text, number) in [
            (" c3 (39)", Some(60)),
            ("Db3", Some(61)),
            ("b\u{266d}2", Some(58)),
            ("Cb3", Some(59)),
            ("a\u{2212}1", Some(21)),
            ("H3", None),
            ("C", None),
            ("C#", None),
            ("C99999999999", None),
            ("", None),
        ] {
            assert_eq!(leading_key(text), number, "{text}");
        }
    }
}
