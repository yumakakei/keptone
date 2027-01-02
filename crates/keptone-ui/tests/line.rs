// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A line of text by what a user writes and by the keys that move within it.

use keptone_platform::{Key, Modifiers};
use keptone_ui::line::Line;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const CONTROL: Modifiers = Modifiers { control: true, ..NONE };
const BOTH: Modifiers = Modifiers { shift: true, ..CONTROL };

/// The text, with the cursor as `|` and the other end of what is selected as `*`.
fn seen(line: &Line) -> String {
    let (cursor, selected) = (line.cursor(), line.selected());
    let other = if selected.start == cursor {
        selected.end
    } else {
        selected.start
    };
    let mut seen = String::new();
    for (n, sign) in line.signs().iter().map(Some).chain([None]).enumerate() {
        if n == other && !selected.is_empty() {
            seen.push('*');
        }
        if n == cursor {
            seen.push('|');
        }
        seen.extend(sign);
    }
    seen
}

/// The same after keys, one after another.
fn after(line: &mut Line, keys: &[(Key, Modifiers)]) -> String {
    for (key, held) in keys {
        assert!(line.hear(*key, *held), "{key:?}");
    }
    seen(line)
}

#[test]
fn what_is_written_takes_the_place_of_what_is_selected() {
    let mut line = Line::new("74");
    assert_eq!(seen(&line), "*74|");
    for (sign, expected) in [("-", "-|"), ("1", "-1|"), ("音", "-1音|")] {
        line.write(sign);
        assert_eq!(seen(&line), expected);
    }
    line.go(1, false);
    line.write("2");
    assert_eq!(seen(&line), "-2|1音");
    line.go(4, true);
    assert_eq!(seen(&line), "-2*1音|");
    line.write("9");
    assert_eq!((seen(&line).as_str(), line.text().as_str()), ("-29|", "-29"));
    // Not beyond its end.
    line.go(17, false);
    assert_eq!(seen(&line), "-29|");
    assert_eq!(seen(&Line::default()), "|");
}

#[test]
fn a_text_of_several_lines_is_written_as_one() {
    for (text, expected) in [
        ("two\nlines", "1two lines|5"),
        ("\r\n 99.5\t", "1 99.5|5"),
        ("a\r\n\r\nb\u{7}c", "1a b c|5"),
        ("音色 1", "1音色 1|5"),
        ("\n", "1|5"),
        ("", "1|5"),
    ] {
        let mut line = Line::new("12.5");
        line.go(1, false);
        line.go(3, true);
        line.write(text);
        assert_eq!(seen(&line), expected, "{text:?}");
    }
}

#[test]
fn what_is_cut_goes_and_what_is_copied_stays() {
    let mut line = Line::new("12.5");
    let (copies, cuts, pastes) = (Key::Letter('c'), Key::Letter('x'), Key::Letter('v'));
    for (keys, expected) in [
        (&[(copies, CONTROL), (pastes, CONTROL)][..], "*12.5|"),
        (
            &[
                (Key::Home, NONE),
                (Key::Right, SHIFT),
                (Key::Right, SHIFT),
                (cuts, CONTROL),
            ],
            "|.5",
        ),
        // Nothing is cut where nothing is selected.
        (&[(Key::Right, NONE), (cuts, CONTROL), (copies, CONTROL)], ".|5"),
        (&[(Key::Letter('a'), CONTROL), (cuts, CONTROL)], "|"),
        (&[(cuts, CONTROL)], "|"),
    ] {
        assert_eq!(after(&mut line, keys), expected, "{keys:?}");
    }
    assert!(!line.hear(Key::Letter('s'), CONTROL));
}

#[test]
fn keys_move_the_cursor_and_select() {
    let mut line = Line::new("12.5");
    for (keys, expected) in [
        // From what is selected to its ends.
        (&[(Key::Left, NONE)][..], "|12.5"),
        (&[(Key::Left, NONE)], "|12.5"),
        (&[(Key::Letter('a'), CONTROL), (Key::Right, NONE)], "12.5|"),
        (&[(Key::Right, NONE)], "12.5|"),
        // By a sign, and to the ends.
        (&[(Key::Left, NONE), (Key::Left, NONE)], "12|.5"),
        (&[(Key::Right, NONE)], "12.|5"),
        (&[(Key::Home, NONE)], "|12.5"),
        (&[(Key::End, NONE)], "12.5|"),
        (&[(Key::Left, CONTROL)], "|12.5"),
        (&[(Key::Right, CONTROL)], "12.5|"),
        // With Shift held what they pass is selected, and more of it from where it began.
        (&[(Key::Left, SHIFT), (Key::Left, SHIFT)], "12|.5*"),
        (&[(Key::Right, SHIFT)], "12.|5*"),
        (&[(Key::Left, BOTH)], "|12.5*"),
        (&[(Key::End, SHIFT)], "12.5|"),
        (&[(Key::Left, NONE), (Key::Home, SHIFT)], "|12.*5"),
        (&[(Key::Right, BOTH)], "12.*5|"),
        // From what is selected with Control held to the text's own ends.
        (&[(Key::Left, CONTROL)], "|12.5"),
        (&[(Key::Letter('a'), CONTROL)], "*12.5|"),
    ] {
        assert_eq!(after(&mut line, keys), expected, "{keys:?}");
    }
}

#[test]
fn keys_take_signs_away() {
    for (at, keys, expected) in [
        (2, (Key::Backspace, NONE), "1|.5"),
        (2, (Key::Delete, NONE), "12|5"),
        (0, (Key::Backspace, NONE), "|12.5"),
        (4, (Key::Delete, NONE), "12.5|"),
        // With Control held everything on that side.
        (2, (Key::Backspace, CONTROL), "|.5"),
        (2, (Key::Delete, CONTROL), "12|"),
        (3, (Key::Backspace, SHIFT), "12|5"),
    ] {
        let mut line = Line::new("12.5");
        line.go(at, false);
        assert_eq!(after(&mut line, &[keys]), expected, "{at}, {keys:?}");
    }
    // What is selected, whichever of the two keys it is.
    for key in [Key::Backspace, Key::Delete] {
        for held in [NONE, CONTROL] {
            let mut line = Line::new("12.5");
            line.go(3, false);
            line.go(1, true);
            assert_eq!(after(&mut line, &[(key, held)]), "1|5");
        }
    }
}

#[test]
fn other_keys_do_nothing_in_a_line() {
    let mut line = Line::new("12.5");
    for key in [
        Key::Enter,
        Key::Escape,
        Key::Tab,
        Key::Up,
        Key::Down,
        Key::PageUp,
        Key::PageDown,
        Key::Letter('b'),
    ] {
        assert!(!line.hear(key, NONE), "{key:?}");
        assert_eq!(seen(&line), "*12.5|");
    }
}
