// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the screen of the settings has: its sections, and each setting's name, what it does and by what it is changed.

/// By which steps the buttons of a number go, and how its field has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    /// How many times something is there, in hundredths.
    Percent,
    /// How often a second, or without a bound.
    Rate,
    /// A frequency.
    Hertz,
    /// That of a key, by whole ones.
    Key,
    /// A time, in thousandths of a second.
    Time,
    /// How far a level goes down, of which the setting has the DX7's steps.
    Decibel,
    /// The same, or once an envelope has come to its third level.
    Hold,
    /// A level below another one, in decibels.
    Level,
    /// How many of something, which may lie between two whole numbers of them.
    Many,
    /// A number by itself.
    Plain,
    /// One below 1, by tenths.
    Tenths,
    /// A count that goes by powers of two.
    Count,
    /// One that goes one by one.
    Whole,
}

/// By what a setting is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// A button for each of a few that it may be, by its name in the file or the state and what the button says.
    Few(&'static [(&'static str, &'static str)]),
    /// The same of a switch: what it is on, and off.
    Switch([&'static str; 2]),
    /// One for each theme that there is.
    Themes,
    /// A field for a number, with a button on either side of it.
    Number(Measure),
}

/// A setting as the screen has it.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    /// Its name in the user's file, which begins with `ui.`, or in the state.
    pub name: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub control: Control,
}

/// Settings that belong together.
#[derive(Debug, Clone, Copy)]
pub struct Section {
    pub title: &'static str,
    pub rows: &'static [Row],
}

/// A setting of a few values.
const fn few(
    name: &'static str,
    label: &'static str,
    about: &'static str,
    every: &'static [(&'static str, &'static str)],
) -> Row {
    Row {
        name,
        label,
        about,
        control: Control::Few(every),
    }
}

/// One that is on or off.
const fn switch(name: &'static str, label: &'static str, about: &'static str, sides: [&'static str; 2]) -> Row {
    Row {
        name,
        label,
        about,
        control: Control::Switch(sides),
    }
}

/// One that is a number.
const fn number(name: &'static str, label: &'static str, about: &'static str, measure: Measure) -> Row {
    Row {
        name,
        label,
        about,
        control: Control::Number(measure),
    }
}

/// Which of a note's own controllers an expression moves.
const fn expression(name: &'static str, label: &'static str) -> Row {
    let about = "Which of a note's own controllers it moves, by MPE or by the host's note expressions.";
    few(
        name,
        label,
        about,
        &[
            ("none", "None"),
            ("modulation-wheel", "Wheel"),
            ("foot-controller", "Foot"),
            ("breath-controller", "Breath"),
            ("aftertouch", "Pressure"),
        ],
    )
}

/// How many of the sections have what a user sets for every editor, before those of the project.
pub const OWN: usize = 4;

/// All of them.
pub const SECTIONS: [Section; 10] = [
    Section {
        title: "Appearance",
        rows: &[
            Row {
                name: "ui.theme",
                label: "Theme",
                about: "Its colours, letters and shapes. Themes of your own lie in the folder of your files.",
                control: Control::Themes,
            },
            few(
                "ui.variant",
                "Brightness",
                "Which of a theme's two variants is taken, where it has both.",
                &[("auto", "The system's"), ("dark", "Dark"), ("light", "Light")],
            ),
            number(
                "ui.scale",
                "Scale",
                "How large everything is, beside the system's own scale. The window goes along with it, where the host lets it.",
                Measure::Percent,
            ),
            few(
                "ui.language",
                "Language",
                "What the editor speaks.",
                &[("auto", "The system's"), ("en", "English"), ("ja", "日本語")],
            ),
        ],
    },
    Section {
        title: "Drawing",
        rows: &[
            few(
                "ui.renderer",
                "Drawn by",
                "A change holds from when every editor has been closed and one is opened again.",
                &[("auto", "Automatic"), ("gpu", "GPU"), ("cpu", "CPU")],
            ),
            number(
                "ui.frame_rate",
                "Frame rate",
                "The most frames a second, where that is less than the display takes.",
                Measure::Rate,
            ),
            few(
                "ui.text.hinting",
                "Hinting",
                "How far letters are moved to the display's pixels. It makes them sharper and changes their shapes.",
                &[("none", "None"), ("slight", "Slight"), ("full", "Full")],
            ),
            few(
                "ui.text.subpixel",
                "Subpixels",
                "How the stripes of colour lie in the display's pixels, by which letters are drawn finer than those.",
                &[
                    ("none", "Not used"),
                    ("rgb", "RGB"),
                    ("bgr", "BGR"),
                    ("vrgb", "RGB, upright"),
                    ("vbgr", "BGR, upright"),
                ],
            ),
        ],
    },
    Section {
        title: "Graph and plots",
        rows: &[
            few(
                "ui.activity",
                "Loudness while notes sound",
                "Of which notes the graph and the table show how loud each operator is.",
                &[("latest", "The newest"), ("max", "The loudest"), ("off", "None")],
            ),
            number(
                "ui.eg_plot.hold",
                "Key off in a plot",
                "After how long an envelope's plot has the key let go, or once it has come to its third level.",
                Measure::Hold,
            ),
            few(
                "ui.eg_plot.time",
                "Time in a plot",
                "By its square root what takes milliseconds is seen beside what takes seconds.",
                &[("sqrt", "Square root"), ("linear", "In proportion")],
            ),
            number(
                "ui.scope.periods",
                "Periods in the scope",
                "How many of the newest note's it shows, over a second at the most.",
                Measure::Many,
            ),
            number(
                "ui.spectrum.periods",
                "Periods in the spectrum",
                "Of how many of the newest note's it is made. More of them tell partials apart that lie nearer to one another, \
                 and follow the sound less soon.",
                Measure::Many,
            ),
            number(
                "ui.spectrum.harmonics",
                "Harmonics in the spectrum",
                "Up to how many times the note's frequency it goes, and to half of the sample rate at the most.",
                Measure::Many,
            ),
            number(
                "ui.spectrum.floor_db",
                "Floor of the spectrum",
                "The lowest level that it shows.",
                Measure::Level,
            ),
        ],
    },
    Section {
        title: "Mouse and keyboard",
        rows: &[
            few(
                "ui.keyboard_focus",
                "Keyboard",
                "Whether the host has it but while something is written, or the editor once it has been clicked. Then Tab, the \
                 arrows and Enter reach everything, and Esc gives it back.",
                &[("editing", "While writing"), ("editor", "Once clicked")],
            ),
            switch(
                "ui.inspector.docked",
                "Inspector",
                "Whether it is there as an editor opens, and comes as an operator is clicked.",
                ["There", "Closed"],
            ),
            few(
                "ui.node_double_click",
                "Double click on an operator",
                "What it opens, in the graph and in the table.",
                &[("panel", "Its panel"), ("inspector", "The inspector")],
            ),
            switch(
                "ui.algorithm_preview_sound",
                "List of the algorithms",
                "Whether the patch plays one as soon as the pointer is over it, or once it is clicked.",
                ["Under the pointer", "By a click"],
            ),
        ],
    },
    Section {
        title: "Tuning",
        rows: &[
            number(
                "tuning.a4_hz",
                "A4",
                "The frequency of A4, MIDI's key 69.",
                Measure::Key,
            ),
            few(
                "tuning.source",
                "Pitches of the keys",
                "Where they come from. Scala's files are the project's; without them an octave has twelve equal steps.",
                &[("12-tet", "Twelve equal steps"), ("scala", "Scala files")],
            ),
            few(
                "tuning.transpose_octave",
                "Transposing by an octave",
                "By how much twelve keys of a transposition move, where a scale does not come round after twelve.",
                &[("keys", "Twelve keys"), ("period", "The scale's period")],
            ),
            few(
                "tuning.modulation",
                "Bends and glides",
                "By what these go: equal semitones, or the keys of the scale.",
                &[("pitch", "Equal semitones"), ("keys", "The scale's keys")],
            ),
            few(
                "osc.fixed_detune",
                "Detune at a fixed frequency",
                "What an operator's detune does while its frequency is fixed.",
                &[("msfa", "Up alone"), ("symmetric", "Both ways"), ("none", "None")],
            ),
        ],
    },
    Section {
        title: "Notes and parts",
        rows: &[
            number(
                "voice.count",
                "Voices",
                "How many notes sound at once at the most, those of every part together.",
                Measure::Count,
            ),
            few(
                "voice.steal",
                "Without a free voice",
                "Which voice a new note takes where every one sounds.",
                &[
                    ("dx7", "As a DX7"),
                    ("oldest", "The oldest"),
                    ("quietest", "The quietest"),
                    ("released-first", "Released ones first"),
                ],
            ),
            few(
                "voice.retrigger",
                "The same key again",
                "What sounds as a key is pressed again before its note has ended.",
                &[("same-voice", "The same voice"), ("new-voice", "Another voice")],
            ),
            few(
                "osc.free_phase_start",
                "Phase without key sync",
                "Where the operators begin with a note whose patch has key sync off.",
                &[("continue", "Goes on"), ("zero", "At zero"), ("random", "At random")],
            ),
            number(
                "graph.operators",
                "Operators",
                "How many play in each voice. What a patch has of further ones is kept, and silent.",
                Measure::Whole,
            ),
            few(
                "graph.algorithm_scope",
                "Another algorithm",
                "When a changed algorithm, with its feedback, is taken by notes.",
                &[("patch", "At once"), ("voice", "With the next note")],
            ),
            number(
                "part.count",
                "Parts",
                "How many there are, each with a patch of its own. One that goes comes back with its patch, as long as the \
                 plugin is there.",
                Measure::Whole,
            ),
            number(
                "voice.max_panels",
                "Most work of a voice",
                "How finely the signal of a voice is taken at the most. One that asks for more is silent.",
                Measure::Count,
            ),
        ],
    },
    Section {
        title: "Envelopes",
        rows: &[
            number(
                "eg.clock_hz",
                "Clock",
                "By what all of them go. Twice as high, they go twice as fast.",
                Measure::Hertz,
            ),
            few(
                "eg.rate_law",
                "Speeds of the rates",
                "How a rate becomes a speed: in a straight line from each octave to the next, as on a DX7, or by one exponential.",
                &[("dx7", "As a DX7"), ("exponential", "Exponential")],
            ),
            switch(
                "eg.attack_jump",
                "Beginning of a rise",
                "Whether a rise begins at a level on its way, as on a DX7, or where it is.",
                ["As a DX7", "Where it is"],
            ),
            few(
                "eg.static_segments",
                "Segments between equal levels",
                "On a DX7 a segment whose level is there already takes a time by its rate all the same.",
                &[("dx7", "As a DX7"), ("none", "No time")],
            ),
            number(
                "param.level_glide_s",
                "Levels that change at once",
                "How long a level takes to a new one that another patch, a switch or a stolen voice asks for.",
                Measure::Time,
            ),
            few(
                "scaling.key",
                "Scaling of the levels",
                "By what the levels go across the keyboard.",
                &[
                    ("key", "The key"),
                    ("onset-pitch", "The pitch at first"),
                    ("pitch", "The pitch as it moves"),
                ],
            ),
            few(
                "scaling.rate_key",
                "Scaling of the rates",
                "By what the envelopes' speeds go across the keyboard.",
                &[("frequency", "The pitch as it moves"), ("level", "As the levels")],
            ),
        ],
    },
    Section {
        title: "LFO and controllers",
        rows: &[
            few(
                "lfo.scope",
                "LFO",
                "Whether a part has one for all of its notes, as on a DX7, or each note its own.",
                &[("part", "One for a part"), ("voice", "One for each note")],
            ),
            number(
                "am.max_steps",
                "Deepest tremolo",
                "By how much the level of an operator goes down at the most, at an AMS of 3.",
                Measure::Decibel,
            ),
            number(
                "control.glide_s",
                "Smoothness of moves",
                "How long a controller, a bend or a parameter that somebody moves takes to its new value.",
                Measure::Time,
            ),
            expression("expression.pressure", "Pressure of a note"),
            expression("expression.brightness", "Brightness of a note"),
            expression("expression.vibrato", "Vibrato of a note"),
            expression("expression.expression", "Expression of a note"),
            number(
                "expression.notes",
                "Notes with expressions",
                "How many notes at once have expressions and modulations of their own at the most.",
                Measure::Count,
            ),
            number(
                "midi.mpe_lower",
                "MPE's lower zone",
                "How many channels from the second one up belong to it, until the host says so itself.",
                Measure::Whole,
            ),
            number(
                "midi.mpe_upper",
                "MPE's upper zone",
                "How many channels from the last but one down belong to it, until the host says so itself.",
                Measure::Whole,
            ),
            number(
                "lfo.seed",
                "Seed of chance",
                "Where sample and hold and random phases begin to draw. The same seed draws the same.",
                Measure::Whole,
            ),
        ],
    },
    Section {
        title: "Output and feedback",
        rows: &[
            number("output.gain", "Gain", "How loud the whole output is.", Measure::Plain),
            few(
                "output.carrier_normalization",
                "Loudness by carriers",
                "By how much an algorithm of more carriers is made softer.",
                &[
                    ("none", "None"),
                    ("count", "By their number"),
                    ("sqrt-count", "By its square root"),
                ],
            ),
            few(
                "output.channels",
                "Channels",
                "How many the output has.",
                &[("stereo", "Stereo"), ("mono", "One channel")],
            ),
            number(
                "output.kernel_s",
                "Reach of the output's filter",
                "How far it reaches to either side. A longer one keeps more of the highest frequencies, and the output comes \
                 later.",
                Measure::Time,
            ),
            number(
                "feedback.tau_s",
                "Lag of a strong feedback",
                "How long what is fed back takes to come.",
                Measure::Time,
            ),
            number(
                "feedback.relaxation_onset",
                "Where the lag begins",
                "The gain of the loop above which a feedback lags. At a gain of 1 all of it does.",
                Measure::Tenths,
            ),
        ],
    },
    Section {
        title: "Files and messages",
        rows: &[
            switch(
                "syx.accept_bad_checksum",
                "Dumps with a wrong checksum",
                "What becomes of a dump whose checksum is not that of its bytes.",
                ["Taken", "Refused"],
            ),
            few(
                "syx.out_of_range",
                "Numbers beyond their scale, read",
                "What becomes of a number in a dump that the instrument's scale does not have.",
                &[
                    ("keep", "As it is"),
                    ("clamp", "The scale's end"),
                    ("reject", "The dump is refused"),
                ],
            ),
            few(
                "syx.export_out_of_range",
                "Numbers beyond their scale, written",
                "What a dump that goes out has in the place of such a number.",
                &[("keep", "As much as fits"), ("clamp", "The scale's end")],
            ),
            number(
                "syx.report_bytes",
                "Room for messages",
                "How many bytes of system exclusive messages are taken at once. What is beyond passes by unread.",
                Measure::Count,
            ),
            number(
                "json.max_depth",
                "Depth of a project's data",
                "How deep the values of a project's data that is read may lie within one another.",
                Measure::Count,
            ),
        ],
    },
];
