// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What each value is there for, in a sentence or two, as a value's popover says it (docs/UI.md §4.1.1): by where in the
//! graph an operator stands where that matters.

use crate::wiring;
use crate::words::Language;
use keptone_engine::pitch;
use keptone_model::graph::{Graph, Kind};
use keptone_model::id::{Area, PartParameter};
use keptone_model::part::Part;
use keptone_model::voice::Mode;

/// What a parameter's value is there for in a part that plays a graph: nothing for one that has buttons in the place of a
/// value.
#[must_use]
pub fn about(parameter: PartParameter, part: &Part, graph: &Graph, language: Language) -> String {
    if let Some((own, place)) = parameter.of_operator() {
        return of_operator(own, place, (part, graph), language);
    }
    if let Some((from, to)) = parameter.edge() {
        let words = if wiring::kind_of(graph, from, to).is_some() {
            "How much of operator {1}'s output this line takes to operator {2}: all at 1, nothing at 0, and the other way round below that."
        } else {
            "Does nothing in this graph, which has no line from operator {1} to operator {2}."
        };
        return language.with(
            words,
            &[from, to]
                .map(|own| (own + 1).to_string())
                .each_ref()
                .map(String::as_str),
        );
    }
    let number = parameter.number();
    let words = match parameter.area() {
        Area::Voice if number == 135 => return of_feedback(graph, language),
        Area::Voice => of_voice(number),
        Area::Function => of_function(number),
        Area::Part => of_part(number),
        Area::Controller => of_controller(number),
        _ => "",
    };
    language.say(words).to_owned()
}

/// The same of an operator's parameter by its place among the operator's own.
fn of_operator(own: usize, place: u8, (part, graph): (&Part, &Graph), language: Language) -> String {
    let is_fixed = part.patch.operator(own).mode == Mode::Fixed;
    let words = match place {
        0 => "How fast the envelope goes to level 1 once a key is pressed.",
        1 => "How fast the envelope goes on from level 1 to level 2.",
        2 => "How fast it goes from level 2 to level 3, where it stays while the key is held.",
        3 => "How fast it goes to level 4 once the key is let go.",
        4 => "Where the envelope goes first. 99 is the operator's whole level.",
        5 => "Where the envelope goes after level 1.",
        6 => "Where the envelope stays for as long as the key is held.",
        7 => "Where the envelope begins, and where it ends once the key is let go.",
        8 => "The key from which the level changes to either side, by the two depths.",
        9 => "How much the level changes toward the lower keys, by the curve of that side.",
        10 => "How much the level changes toward the higher keys, by the curve of that side.",
        13 => "How much faster the envelope goes at higher keys.",
        14 => "How far the LFO and the controllers take the level down.",
        15 => "How much the level depends on how hard a key is struck.",
        16 => return of_level(own, graph, language),
        18 if is_fixed => "The frequency whatever key is played, to which the fine one adds.",
        18 => {
            let words =
                "The frequency as a multiple of the key's. Whole multiples of one another give a harmonic sound.";
            return language.say(words).to_owned() + &against(own, (part, graph), language);
        }
        19 if is_fixed => "Raises the frequency up to nearly ten times.",
        19 => {
            let words = "Raises the frequency by up to 99 percent, for what lies beside the harmonics, as in bells.";
            return language.say(words).to_owned() + &against(own, (part, graph), language);
        }
        20 => "Moves the frequency by a little, so that it beats against other operators.",
        _ => "",
    };
    language.say(words).to_owned()
}

/// The operators that one modulates.
fn modulated(own: usize, graph: &Graph) -> Vec<usize> {
    let edges = graph.edges().iter();
    let others = edges.filter(|edge| edge.kind == Kind::Modulation && edge.from == own);
    others.map(|edge| edge.to).collect()
}

/// How an operator's frequency lies to those of the operators that it modulates, where both go with the key: a sentence of
/// its own, or nothing.
fn against(own: usize, (part, graph): (&Part, &Graph), language: Language) -> String {
    let ratio = |number: usize| {
        let own = part.patch.operator(number);
        (own.mode == Mode::Ratio).then(|| pitch::ratio(own.coarse.get(), own.fine.get()))
    };
    let every = modulated(own, graph).into_iter().filter_map(|other| {
        let over = ratio(own)? / ratio(other)?;
        let parts = [proportion(over), (other + 1).to_string()];
        let words = || language.with("{1} against operator {2}", &parts.each_ref().map(String::as_str));
        over.is_finite().then(words)
    });
    let every: Vec<String> = every.collect();
    let own = language.list(&every);
    match language {
        _ if every.is_empty() => own,
        Language::English => format!(" {own}."),
        Language::Japanese => own + "\u{ff0e}",
    }
}

/// A proportion by whole numbers, of which the second is 32 at the most, where there are such, and else as a multiple.
fn proportion(over: f64) -> String {
    let is_whole = |under: &f64| {
        let number = over * under;
        (number - number.round()).abs() <= 1e-9 * number.abs()
    };
    match (1..=32u8).map(f64::from).find(is_whole) {
        Some(under) => format!("{} : {under}", (over * under).round()),
        None => format!("{over:.3} : 1"),
    }
}

/// What an operator's output level is there for: how loud a carrier is, how bright what it modulates, or both.
fn of_level(own: usize, graph: &Graph, language: Language) -> String {
    let others: Vec<String> = modulated(own, graph)
        .iter()
        .map(|other| (other + 1).to_string())
        .collect();
    let number = &*(own + 1).to_string();
    if graph.heard().get(own) != Some(&true) {
        let words = "Does nothing in this graph, in which nothing of operator {1} is heard.";
        return language.with(words, &[number]);
    }
    let loud = graph
        .carriers()
        .contains(&own)
        .then(|| language.with("Carrier: how loud operator {1} is in the sound.", &[number]));
    let bright = match others.as_slice() {
        [] => None,
        [one] => {
            let words = "Modulator of operator {1}: the higher, the brighter that one sounds.";
            Some(language.with(words, &[one]))
        }
        [first @ .., last] => {
            let words = "Modulator of operators {1} and {2}: the higher, the brighter these sound.";
            Some(language.with(words, &[&language.list(first), last]))
        }
    };
    let every: Vec<String> = loud.into_iter().chain(bright).collect();
    every.join(if language == Language::English { " " } else { "" })
}

/// The same of what a voice has as a whole.
const fn of_voice(number: u32) -> &'static str {
    match number {
        126 => "How fast the pitch goes to level 1 once a key is pressed.",
        127 => "How fast the pitch goes on from level 1 to level 2.",
        128 => "How fast it goes from level 2 to level 3, where it stays while the key is held.",
        129 => "How fast it goes to level 4 once the key is let go.",
        130 => "Where the pitch goes first. 50 is the key's own.",
        131 => "Where the pitch goes after level 1. 50 is the key's own.",
        132 => "Where the pitch stays for as long as the key is held. 50 is the key's own.",
        133 => "Where the pitch begins, and where it ends once the key is let go. 50 is the key's own.",
        137 => "How many times a second the LFO goes round.",
        138 => "How long the LFO waits after a key, and then takes to its whole depth.",
        139 => "How far the LFO moves the pitch, as much of it as the pitch sensitivity lets through.",
        140 => "How far the LFO takes levels down, as much of it as each operator's own sensitivity lets through.",
        143 => "How much of what the LFO and the controllers do to the pitch comes through.",
        144 => "Moves every key by semitones. 24 leaves each where it is.",
        _ => "",
    }
}

/// What the feedback is there for, by the edges that it is for.
fn of_feedback(graph: &Graph, language: Language) -> String {
    let edges = graph.edges().iter().filter(|edge| edge.kind == Kind::Feedback);
    let ends: Vec<[String; 2]> = edges
        .map(|edge| [edge.from, edge.to].map(|end| (end + 1).to_string()))
        .collect();
    let words = match &*ends {
        [] => "Does nothing in this graph, which has no feedback line.",
        [[from, to]] if from == to => {
            "How far operator {1}'s own output moves its phase: from a sine at 0 toward a sawtooth."
        }
        [_] => "How far the output of operator {1} moves the phase of operator {2}, from which it comes itself.",
        _ => "How far the outputs move phases along the graph's feedback lines: {1}.",
    };
    if let [own] = &*ends {
        return language.with(words, &own.each_ref().map(String::as_str));
    }
    let every: Vec<String> = ends.iter().map(|[from, to]| format!("{from}\u{2192}{to}")).collect();
    language.with(words, &[&language.list(&every)])
}

/// The same of a part's function data.
const fn of_function(number: u32) -> &'static str {
    match number {
        1 => "How far the pitch wheel bends the pitch at its end.",
        2 => "In steps of how many semitones the wheel bends the pitch. 0 bends it without steps.",
        5 => "How long the pitch takes to glide from one key to the next.",
        6 => "How far the modulation wheel goes in what it is switched to.",
        10 => "How far the foot controller goes in what it is switched to.",
        14 => "How far the breath controller goes in what it is switched to.",
        18 => "How far the aftertouch goes in what it is switched to.",
        _ => "",
    }
}

/// The same of what a part has of its own.
const fn of_part(number: u32) -> &'static str {
    match number {
        2 => "The group of MIDI 2.0 in which the part's channel lies. MIDI 1.0 has the first one alone.",
        3 => "The channel whose notes the part takes, unless it takes those of all channels.",
        4 => "The lowest key whose notes the part takes.",
        5 => "The highest key whose notes the part takes.",
        7 => "Moves the part's notes by semitones.",
        8 => "How many notes the part has at once at the most. 0 leaves it all the voices that there are.",
        _ => "",
    }
}

/// The same of where a part's controllers stand.
const fn of_controller(number: u32) -> &'static str {
    match number {
        0 => "Where the modulation wheel stands.",
        1 => "Where the foot controller stands.",
        2 => "Where the breath controller stands.",
        3 => "How hard the keys are pressed.",
        4 => "Where the pitch wheel stands, from one end to the other.",
        7 => "The part's volume, as MIDI's controller 7 sets it.",
        8 => "The part's expression, as MIDI's controller 11 sets it, beside its volume.",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use crate::popover::has_one;
    use crate::words::Language;
    use keptone_host::parameters::Parameter;
    use keptone_model::graph::{Edge, Graph, Kind};
    use keptone_model::id::PartParameter;
    use keptone_model::part::Part;
    use keptone_model::voice::{Algorithm, Mode};
    use std::collections::BTreeSet;

    fn named(name: &str) -> PartParameter {
        PartParameter::of_name(name).unwrap()
    }

    fn about(parameter: PartParameter, part: &Part) -> String {
        super::about(parameter, part, &part.patch.graph(), Language::English)
    }

    #[test]
    fn every_value_with_a_popover_has_a_sentence_of_its_own() {
        let part = Part::initial(true);
        for (language, end) in [(Language::English, '.'), (Language::Japanese, '\u{ff0e}')] {
            for operator in 1..=6 {
                let own = |own: &PartParameter| {
                    let name = own.name();
                    has_one(Parameter::Part(0, *own))
                        && (!name.starts_with("voice.op") || name.starts_with(&format!("voice.op{operator}.")))
                };
                let every = PartParameter::all(6).filter(own);
                let every: Vec<String> = every
                    .map(|own| super::about(own, &part, &part.patch.graph(), language))
                    .collect();
                assert!(every.iter().all(|words| words.ends_with(end)), "{every:?}");
                let count = every.len();
                // Three of the pitch's envelope read as those of an operator's.
                assert!(every.into_iter().collect::<BTreeSet<String>>().len() + 2 >= count);
            }
        }
        assert_eq!(about(named("voice.algorithm"), &part), "");
        assert_eq!(about(named("part.on"), &part), "");
    }

    #[test]
    fn a_line_says_what_it_takes_where_there_is_one() {
        // Algorithm 1, in which OP2 modulates OP1, and nothing goes back.
        let part = Part::initial(true);
        let there = about(named("graph.op2.to.op1"), &part);
        assert!(there.starts_with("How much of operator 2's output") && there.contains("to operator 1"));
        let none = "Does nothing in this graph, which has no line from operator 1 to operator 2.";
        assert_eq!(about(named("graph.op1.to.op2"), &part), none);
    }

    #[test]
    fn a_level_and_a_feedback_go_by_the_graph() {
        let mut part = Part::initial(true);
        for (algorithm, operator, words) in [
            (1, 1, "Carrier: how loud operator 1 is in the sound."),
            (
                1,
                2,
                "Modulator of operator 1: the higher, the brighter that one sounds.",
            ),
            (
                19,
                6,
                "Modulator of operators 4 and 5: the higher, the brighter these sound.",
            ),
            (
                24,
                6,
                "Modulator of operators 3, 4 and 5: the higher, the brighter these sound.",
            ),
        ] {
            part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
            assert_eq!(about(named(&format!("voice.op{operator}.output_level")), &part), words);
        }
        for (algorithm, words) in [
            (
                1,
                "How far operator 6's own output moves its phase: from a sine at 0 toward a sawtooth.",
            ),
            (
                4,
                "How far the output of operator 4 moves the phase of operator 6, from which it comes itself.",
            ),
        ] {
            part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
            assert_eq!(about(named("voice.feedback"), &part), words);
        }
        // And by one that the user has drawn, however many edges it has for it.
        let back = |(from, to)| Edge {
            from,
            to,
            kind: Kind::Feedback,
        };
        let graphs: [(&[(usize, usize)], &str); 3] = [
            (&[], "Does nothing in this graph, which has no feedback line."),
            (
                &[(2, 2)],
                "How far operator 3's own output moves its phase: from a sine at 0 toward a sawtooth.",
            ),
            (
                &[(0, 1), (2, 2)],
                "How far the outputs move phases along the graph's feedback lines: 1\u{2192}2, 3\u{2192}3.",
            ),
        ];
        for (backs, words) in graphs {
            let graph = Graph::new(6, backs.iter().copied().map(back), [0]).unwrap();
            assert!(part.patch.user_graph.draw(&graph));
            part.patch.play_user_graph();
            assert_eq!(about(named("voice.feedback"), &part), words);
        }
        // Operators of it that are heard both ways or not at all.
        let forth = |(from, to)| Edge {
            from,
            to,
            kind: Kind::Modulation,
        };
        let graph = Graph::new(6, [(1, 0), (3, 2), (3, 4)].map(forth), [0, 1]).unwrap();
        for (operator, words) in [
            (
                2,
                "Carrier: how loud operator 2 is in the sound. Modulator of operator 1: the higher, the brighter that one sounds.",
            ),
            (
                4,
                "Does nothing in this graph, in which nothing of operator 4 is heard.",
            ),
            (
                6,
                "Does nothing in this graph, in which nothing of operator 6 is heard.",
            ),
        ] {
            let level = named(&format!("voice.op{operator}.output_level"));
            assert_eq!(super::about(level, &part, &graph, Language::English), words);
        }
    }

    #[test]
    fn a_ratio_is_told_against_what_the_operator_modulates() {
        let mut part = Part::initial(true);
        let mut told = |algorithm: u8, values: [[f64; 2]; 2]| {
            part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
            for (operator, [coarse, fine]) in [6, 4].into_iter().zip(values) {
                assert!(part.set_value(named(&format!("voice.op{operator}.coarse")), coarse));
                assert!(part.set_value(named(&format!("voice.op{operator}.fine")), fine));
            }
            let words = about(named("voice.op6.coarse"), &part);
            let (_, own) = words.split_once("harmonic sound.").unwrap();
            assert!(about(named("voice.op6.fine"), &part).ends_with(own));
            own.trim().to_owned()
        };
        // Operator 6 modulates 4 and 5 in the 19th, 5 alone in the first and none in the last.
        assert_eq!(
            told(19, [[14.0, 0.0], [1.0, 0.0]]),
            "14 : 1 against operator 4, 14 : 1 against operator 5."
        );
        assert_eq!(
            told(19, [[1.0, 0.0], [0.0, 0.0]]),
            "2 : 1 against operator 4, 1 : 1 against operator 5."
        );
        assert_eq!(
            told(19, [[1.0, 50.0], [2.0, 0.0]]),
            "3 : 4 against operator 4, 3 : 2 against operator 5."
        );
        assert_eq!(told(1, [[1.0, 41.0], [1.0, 0.0]]), "1.410 : 1 against operator 5.");
        assert_eq!(told(32, [[1.0, 0.0], [1.0, 0.0]]), "");
        // One that has a frequency of its own is no multiple of the key's.
        part.patch.voice.algorithm = Algorithm::new(19).unwrap();
        part.patch.voice.operators[3].mode = Mode::Fixed;
        assert!(about(named("voice.op6.coarse"), &part).ends_with("sound. 1 : 1 against operator 5."));
        let [coarse, fine] = ["voice.op3.coarse", "voice.op3.fine"].map(named);
        let ratio = [about(coarse, &part), about(fine, &part)];
        part.patch.voice.operators[2].mode = Mode::Fixed;
        assert!(about(coarse, &part).starts_with("The frequency whatever key is played"));
        assert!(about(fine, &part).ends_with("up to nearly ten times."));
        part.patch.voice.operators[2].mode = Mode::Ratio;
        part.patch.voice.operators[0].mode = Mode::Fixed;
        assert_eq!([about(coarse, &part), about(fine, &part)], ratio);
    }
}
