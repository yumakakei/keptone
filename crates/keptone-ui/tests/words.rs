// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the editor says in each of its languages (docs/UI.md §7): everything that it has to say, in the room that there is.

mod drawn;

use drawn::Drawn;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings};
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_ui::meaning::{self, Terms};
use keptone_ui::overview::SIZE;
use keptone_ui::popover::has_one;
use keptone_ui::theme::{Theme, Variant};
use keptone_ui::words::Language;

/// Whether some words are said in Japanese: they have a sign that English has not, or no words at all.
fn is_japanese(words: &str) -> bool {
    let is_own = |sign: char| matches!(sign, '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}');
    let is_english = |word: &str| word.chars().filter(char::is_ascii_alphabetic).count() > 3;
    words.contains(is_own) || !words.split(' ').any(is_english)
}

#[test]
fn what_a_value_does_is_said_in_every_language() {
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let mut part = Part::initial(true);
    let mut count = 0;
    for algorithm in [1, 4, 5, 32] {
        part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
        for parameter in PartParameter::all(6).filter(|own| has_one(Parameter::Part(0, *own))) {
            for quantity in meaning::of(parameter, &part) {
                let [english, japanese] = Language::ALL.map(|own| quantity.whole_text(&part, &terms, own));
                let own = quantity.text(&part, &terms, Language::Japanese);
                assert!(
                    !english.is_empty() && is_japanese(&japanese) && is_japanese(&own),
                    "{japanese}"
                );
                // Whatever is said beside a number, the number is the same.
                let figures = |words: &str| words.chars().filter(char::is_ascii_digit).collect::<String>();
                assert!(figures(&japanese).ends_with(&figures(&own)), "{english}, {japanese}");
                count += 1;
            }
        }
    }
    assert!(count > 300, "{count}");
}

/// An editor of a plugin, in a language, by a theme.
fn editor(plugin: &Plugin, theme: &str, language: Language) -> Drawn {
    let mut drawn = Drawn::new(plugin, SIZE, 1.0);
    drawn.by = "";
    drawn.dress(&Theme::built_in(theme, Variant::Dark).unwrap());
    drawn.speak(language);
    drawn.show(0);
    drawn
}

#[test]
fn every_page_is_said_in_every_language() {
    // Whatever has nothing in its place ends the test (`Language::say`).
    for theme in Theme::names() {
        for algorithm in [1, 4, 5, 32] {
            let mut state = State::new();
            state.parts_mut()[0].patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
            let plugin = Plugin::new();
            plugin.load(state::write(&state).as_bytes()).unwrap();
            let mut left: Vec<char> = Vec::new();
            let frames = Language::ALL.map(|language| {
                let mut drawn = editor(&plugin, theme, language);
                let mut frames = vec![drawn.show(0).0];
                // Every tab of the strip, wherever its name lies in the language, and the operators one after another, with
                // the popover of whatever lies in the inspector at a few places.
                for step in 0..40u8 {
                    drawn.click([f64::from(step).mul_add(16.0, 20.0), SIZE[1] - 126.0]);
                    frames.push(drawn.show(0).0);
                }
                for row in 0..6u8 {
                    drawn.click([40.0, f64::from(row).mul_add(24.0, 476.0)]);
                    for place in [
                        [900.0, 150.0],
                        [1_000.0, 150.0],
                        [1_100.0, 150.0],
                        [900.0, 240.0],
                        [900.0, 420.0],
                    ] {
                        drawn.click(place);
                        drawn.write("?");
                        frames.push(drawn.show(0).0);
                        drawn.click([5.0, 5.0]);
                    }
                }
                left = drawn.text.characters().into_iter().collect();
                frames
            });
            let [english, japanese] = &frames;
            assert!(english.iter().zip(japanese).all(|(one, other)| one != other), "{theme}");
            // Of the small letters only those of units are left in Japanese, Hz, kHz, dB, ms, s, rad, st and c, and those of
            // the program's name by the theme that writes it with them.
            let name = if theme == "city-night" { "Keptone" } else { "" };
            left.retain(|sign| sign.is_ascii_lowercase() && !"zkdmsratc".contains(*sign) && !name.contains(*sign));
            assert_eq!(left, [], "{theme}, algorithm {algorithm}");
        }
        // The screen of the settings has the languages' own names, and the themes', in every language, and what it says of the
        // plugin while that waits for the host.
        let frames = Language::ALL.map(|language| {
            let plugin = Plugin::new();
            plugin.activate(48_000.0).unwrap();
            let voices = settings::number_of("voice.count").unwrap();
            plugin.view().unwrap().set(voices, settings::Value::Integer(3));
            plugin.attend();
            let mut drawn = editor(&plugin, theme, language);
            drawn.click([SIZE[0] - 28.0, 25.0]);
            [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9].map(|section| {
                let of_the_project = if section < 4 { 0.0 } else { 44.0 };
                drawn.click([100.0, f64::from(section).mul_add(30.0, 111.0 + of_the_project)]);
                drawn.show(0).0
            })
        });
        let [english, japanese] = &frames;
        assert!(english.iter().zip(japanese).all(|(one, other)| one != other), "{theme}");
    }
}
