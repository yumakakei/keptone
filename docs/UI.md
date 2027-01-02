<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The editor

This document specifies what the editor shows and how it behaves. The architecture under it (windows, scene, renderers, GPU backends) is DESIGN §8. The values it displays come from `docs/MATH.md`. Where this document and MATH disagree about a value, MATH wins and this document is fixed.

## 0. Principles

1. **The algorithm is the centre.** An FM patch is a graph of operators, and most of what a parameter does depends on the operator's place in that graph. The graph is always visible, and it is the way into every operator.
2. **Show physical meaning next to every DX7 number.** The 0–99 values stay (they are what banks and players know), but each one is shown with what it does, computed from MATH. Examples:
   - output level 99 → 0 dB as a carrier, peak modulation index 4π rad as a modulator;
   - coarse 2, fine 5 → ratio 2.10, 924 Hz at A4;
   - EG rates → segment times in seconds;
   - FB 6 → β = 3.14, with the regime shown (MATH §9).

   This is the largest single gain in clarity over Dexed and AV Dexed, which show only the raw numbers.
3. **Compare, don't hide.** FM sound design is relational: a modulator's level matters relative to its carrier's ratio, and an operator's envelope relative to the others'. Nothing that edits one operator may hide all the others (see §2.3 on dialogs).
4. **Direct manipulation, with an exact alternative.** Every drag (a knob, an envelope point, an edge in the graph) has a precise keyboard or typed alternative and a single-click alternative ([WCAG22] SC 2.5.7).
5. **Nothing is lost.** Every edit is undoable, including graph edits, bank loads and randomisation. A destructive action (overwrite a bank file, delete a folder) asks first and names what it will change.
6. **Freedom by settings, defaults for the main use.** Anything that changes behaviour is a setting with a visible default and a reset. The editor warns about unusual choices (a silent operator, a feedback loop beyond a gain of 1) but never forbids them.
7. **Live.** What the engine is doing is shown where it applies: operator activity in the graph nodes, the envelope position on the envelope plot, the output scope and spectrum. All of it comes from the telemetry ring (DESIGN §5). The editor never reads engine state directly.

## 1. What AV Dexed does well, and what this editor changes

AV Dexed's Play view puts the algorithm in the centre and lights each operator while it sounds, and clicking an operator opens it in the Advanced view. Its library is real folders on disk. This editor keeps all three ideas.

| AV Dexed | Here | Why |
| --- | --- | --- |
| Two views, Play and Advanced; editing means switching | One view. Graph and inspector are always on screen; the library is a drawer | No mode switch between hearing and editing |
| Advanced: six identical operator panels of knobs, 0–99 values only | Inspector for the selected operators + an operator table with one row each | Shows physical values; the table makes comparison a glance |
| Envelope shown as a small static shape | Envelope plot computed from MATH §4 closed forms, time axis in seconds, draggable points, live position | The DX7's rate/level pairs are notoriously hard to read |
| Algorithm chosen from 32 | 32 presets **and** a graph editable by drag and drop (MATH §8.4) | Requested; prior art: HALION-FMLAB, KORG-OPSIX |
| Feedback: one number | Number + β + regime badge on the loop edge | FB 5–7 are qualitatively different (MATH §9) |

## 2. Layout

### 2.1 Main view

Default size 1200 × 760 logical px. Minimum 880 × 560. Freely resizable; the layout reflows (§2.4).

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ ☰ │ 1 2 │ ◀ 21 BRS T12 ▶  ★ │ A│B │ Algorithm 18 ▾ │ ↶ ↷ │ Sounding 3 / 16 │ ⚙ │  header
├───────────┬──────────────────────────────────────────┬───────────────────────┤
│ (drawer,  │                                          │ INSPECTOR             │
│  closed   │            GRAPH CANVAS                  │ Operator 3   [⚙ pin]  │
│  by       │                                          │ ─ Frequency ───────── │
│  default) │        ┌───┐                             │  ratio 2.10  924 Hz   │
│           │        │ 6 │◯ FB 7  β 6.28 ⚠ lagging     │  coarse 2  fine 5 …   │
│           │        └─┬─┘                             │ ─ Level ───────────── │
│           │        ┌─┴─┐                             │  99 → index 4π rad    │
│           │  ┌───┐ │ 5 │                             │ ─ Envelope ────────── │
│           │  │ 2 │ └─┬─┘ ┌───┐                       │  [plot, seconds]      │
│           │  └─┬─┘   │   │ 3 │                       │ ─ Keyboard scaling ── │
│           │    │   ┌─┴─┐ └─┬─┘                       │  [curve over keys]    │
│           │    │   │ 4 │   │                         │ ─ Sensitivity ─────── │
│           │    │   └─┬─┘   │                         │  velocity · AM · rate │
│           │  ══╧═══╤═╧═════╧══  OUT                  │                       │
├───────────┴────────┴─────────────────────────────────┴───────────────────────┤
│ OPERATORS  # on role   ratio   Hz@A4  level  dB/index  EG ▁▃▇▅▂  live         │  operator
│            1  ●  C     1.00    440   99     0 dB      ▁▇▆▅▁   ███            │  table
│            2  ●  C     2.10    924   85    −12 dB     ▁▇▇▇▁   ██             │
│            3  ●  M→1   1.00    440   79    1.9 rad    ...                    │
├──────────────────────────────────────────────────────────────────────────────┤
│ Pitch EG │ LFO │ Controllers │ Voice │ Part │ Tuning │ Output                │  tabbed
└──────────────────────────────────────────────────────────────────────────────┘  global strip
```

Regions:

- **Header:** the library's drawer; the parts' numbers (§2.7); the patch's name (§4.1.2) with previous/next and favourite; A/B compare slots; undo/redo; the algorithm, with the list of all of them (§3.6); how many voices sound in all of the parts, of how many the plugin has (`voice.count`); settings. What the plugin takes of a processor it does not say: the audio thread would have to read a clock for that, and hosts show it.
- **Library drawer** (§5): closed by default, opens over the left edge, can be pinned open.
- **Graph canvas** (§3).
- **Inspector** (§4): docked on the right. It shows the selection.
- **Operator table** (§4.4): one row per operator, below the graph and beside the inspector.
- **Global strip:** what belongs to the patch and to the part as a whole, under a tab each: the pitch's envelope, the LFO, the controllers (where each stands, how far it goes, and in what), the voice (feedback, transposition, poly or mono, the bend, the portamento and the pedals), the part (§2.7), the tuning (with the files of its scales, DESIGN §16, M8d; until then it is among the settings, §2.9), and the output with the scope and the spectrum (§4.5, §4.6). All of a tab is there at once, in columns side by side, whatever is selected in the graph. A click on the tab that is shown folds the strip to its tabs, and the graph, the table and the inspector have its room; a click on any tab has it back. The popover of a value in it stands above it.

A virtual keyboard is off by default (`ui.keyboard = off | bottom`). In a DAW the user has a controller or a piano roll. The standalone build turns it on.

### 2.2 Selection, the docked inspector and operator panels

- **Click a node** (or its row in the table): select it. The docked inspector shows it.
- **Shift/Ctrl-click** a node or a row: takes that operator to those that are selected, or from them. A click on the names of the table's columns selects all of them. The inspector says which they are and shows the values of the one that was taken last, in whose colour its mark and the points of its plots are. A field whose values differ shows `—`, with a line that goes from the least of them to the most, and none of the buttons stands out where not all have the same; a switch that some of them have off has all of them on. The envelopes and scalings of the others lie behind its own in their colours.
- **What is done to a value of one of them** is done to the same value of all. What moves it (a drag, the wheel, a step, a point of a plot) takes each as far from where it was, within its own scale, and back to there as the pointer goes back. What says a value (what is written, a button, a switch, `Home`, `End`) gives all of them the same. `Ctrl`-click gives each its own default. An operator that is not selected goes alone.
- **Double-click a node or a row, or click the node's ⚙ button:** open that operator's **panel** (§2.3), or by a double click the inspector, as `ui.node_double_click` says. This is the "settings button on each node" idea. Clicks on the node body stay free for selecting, dragging and connecting. The ⚙ in the inspector's head opens the panels of all operators that are selected. A graph that has to be smaller than three quarters (§3.4) has no ⚙ in its nodes.
- **Click empty canvas:** select nothing; the inspector shows the patch's global parameters.

### 2.3 Operator panels are in-editor and non-modal

A panel is a floating box drawn by our renderer inside the editor window:

- it shows the same sections as the inspector for one operator;
- it is non-modal: the graph, the table and other panels stay usable;
- several can be open at once, so operators 5 and 6 can be edited side by side;
- it is moved by its head, has more of its sections to show or fewer as its lower edge is moved, is folded to its head, and is closed with ×;
- the first one opens at the left of the graph and is as high as that, and the next ones lie beside it for as long as there is room, and then a bit lower;
- it keeps its place for the session, also while it is closed. It never leaves the window nor covers the header: where the window becomes smaller, it lies as near to its place as it can;
- the one that has been touched last lies above the others;
- what is done in it is done to its operator alone, whatever is selected;
- each part has panels of its own, which are there while the part is shown.

Two things a dialog would usually be, a panel is not:

1. **Not an OS window.** A second top-level window from a plugin fights the host over focus, z-order and keyboard routing.
2. **Not modal.** A modal dialog hides the comparison between operators that FM editing depends on (§0.3), and modal dialogs in hosts often swallow or leak key events.

The docked inspector stays as well. It follows the selection, so it suits keyboard work and quick tweaks. Panels suit side-by-side comparison. Settings:

- `ui.inspector.docked`, on by default, has the inspector there as an editor opens, and has it come as an operator is clicked. Where it is off, the inspector is there from when its own button opens it until that closes it (§2.4).
- `ui.node_double_click = panel | inspector`, `panel` by default, says what a double click on a node or a row opens: the operator's panel, or the inspector where that is not there.

### 2.4 Sizes and reflow

- The inspector lies beside the canvas at every width, so that it never hides an operator. A button in its head closes it, and the canvas has its room; a button at the canvas's upper right corner opens it again, as a click on an operator does (`ui.inspector.docked`, §2.3).
- Where less than 540 px lie above the strip, which is so in a window below 680 px, there is no operator table: the graph and the inspector have all of what it says.
- `ui.scale` (50–400 %) multiplies all of the above on top of the system scale (DESIGN §8.4). As the user changes it, every open editor asks its host for the size at which it shows as much as before, through CLAP's `gui` and its equivalents in the other formats; a floating window takes it by itself.
- An editor opens at the size at which the same instance's was closed last, and an instance's first one at that at which any was closed last, which the user's settings keep (`ui.size`, DESIGN §7.6): 1200 × 760 where there is none.

### 2.5 Scale and the device-pixel grid

High-DPI is the harder sizing problem: Full HD at 100 %, 4K at 150 % or 200 % on Windows and Linux, and a Mac with a 4K display in a scaled mode. The editor is laid out in logical pixels and drawn at

```math
s = s_{\text{system}} \times \texttt{ui.scale}
```

device pixels per logical pixel. `ui.scale` is 50–400 %, default 100 %. A file may have any number above 0, and a host may say any scale; what is drawn goes by the product of the two from 1/64 to 64, as there is nothing to see beyond either: at the one the whole of an editor is some twenty pixels wide, and at the other a letter is as high as a window.

**Where $`s_{\text{system}}`$ comes from:**

| System | Source | Notes |
| --- | --- | --- |
| Windows | the host's CLAP `gui.set_scale` or VST3 content-scale call; until then the dots an inch of the window's display, `GetDpiForWindow`, and `WM_DPICHANGED` as it comes to another one | Sizes exchanged with the host are in physical pixels [VST3-SCALE]. A window knows as much of its display's dots as the host's: where the host has told the system nothing, it hears of 96, and the system stretches the editor as it does the host. |
| macOS | `backingScaleFactor` of the view's window; `viewDidChangeBackingProperties` | Sizes exchanged with the host are in logical points [VST3-SCALE]. The scale is 2 on any HiDPI mode. In a "looks like 2560 × 1440" mode on a 4K display, the system renders at 5120 × 2880 and downsamples to 3840 × 2160. The editor cannot see that step, so it just draws sharply at 2. |
| X11 | `Xft/DPI` from XSETTINGS, else `Xft.dpi` from the resource database, else 96 dpi | Many desktops leave this at 96 on a 4K display, where everything is small then. `ui.scale` is for that. |
| Wayland | `wp_fractional_scale_v1` + `wp_viewporter` | Integer `wl_surface` scale as the fallback |

Mixing up logical and physical sizes between systems is the classic HiDPI plugin bug: a CLAP editor drawn at half its window on HiDPI macOS, or one that ignores Windows' 200 %. Several shipped synths have had it [HIDPI-BUGS]. The platform layer converts once, at the boundary, and nothing above it sees physical sizes.

**Drawing on the device grid.** Fractional scales (125 %, 150 %, 175 %) blur naively scaled UIs. The rules:

- Layout happens in logical units. Before drawing, every rectangle edge is rounded to a device pixel: $`x_{\text{dev}} = \mathrm{round}(x \cdot s)`$, for both edges independently. A 1 px gap never becomes 0 or 2 px apart from rounding.
- A stroke of logical width $`w`$ is $`\mathrm{max}(1, \mathrm{round}(w s))`$ device pixels wide, and so is a bar that is hardly thicker, such as a meter, a mark on an axis or the line below a tab: two that are alike look alike wherever they lie, where one whose edges are both rounded would have one pixel here and two there at 125 % or 150 %. It is placed so that it covers whole pixels: centred on a pixel centre when that width is odd, on a pixel edge when it is even. Hairlines are exactly one device pixel at every scale.
- Text is drawn at $`\text{size} \times s`$ device pixels, its outlines as the font has them unless the user asks for hinting, and by the stripes of the display's pixels if the user says how they lie (DESIGN §8.5). Its base line lies on a device pixel's edge, and a letter at a quarter of a pixel along it. Glyph advances stay unhinted, so a line of text keeps the same length across scales.
- Curves (envelopes, edges in the graph, plots) are not snapped. They are antialiased by analytic coverage (DESIGN §8.3).
- There are no bitmaps. Icons are paths, so they are exact at every scale.

**Changing scale live.** When the window moves between a Full HD and a 4K monitor:

- the editor re-lays out at the new $`s`$;
- it draws its letters' masks anew at that scale;
- it asks the host for the new physical size (CLAP's `gui.request_resize` and its equivalents in the other formats) so the logical size stays the same.

Nothing is cached at the old scale.

**Windows hosts that are not DPI-aware.** Windows then stretches the host's windows, ours included, as a bitmap. A child window can differ from its parent only if the host opted into mixed-mode DPI hosting (`SetThreadDpiHostingBehavior`). The editor detects the thread's awareness context. If the host is unaware, it renders at the host's DPI, and `ui.scale` is the user's way to compensate.

**Sizes:**

- At 4K and 150 %, 1200 × 760 logical is 1800 × 1140 physical.
- At 4K and 100 % (unscaled Linux), 1200 × 760 is small. That is what `ui.scale` is for.
- Text is never below 11 logical px, also where the graph is drawn smaller (§3.4) or words have little room, which are cut then.
- Lines are as wide as the theme has them (§6b.1), 1 or 2 logical px by the built-in ones.
- Targets are at least 24 logical px.

### 2.6 Front panels of the family

A **front panel** plays an instrument of the DX7's family the way its own panel does: its buttons, its modes and its display (DESIGN §11.2). It is not where Keptone is edited, which is the main view (§2.1), but a view of its own, for those who know the instrument and for the panel switch messages it answers.

- It opens from the header at any time, before any message has come, on the panel chosen in it, and a list in the view switches it to the panel of any other instrument of the family. Each panel keeps its own mode and place while another is shown.
- It is drawn inside the editor's window, as the operator panels are (§2.3), and follows the instrument's panel: its buttons, display and lamps where the instrument has them. Its name is written as text, and no logo is drawn (DESIGN §14).
- Its display shows Keptone's state as the instrument's display would, a value between steps as the nearest step, and its buttons change Keptone's state as the instrument's own change the instrument's, as far as the instrument's panel reaches.
- A panel switch message presses the button its number names on the panel of the instrument it comes from (DESIGN §6.4), shown or not. `ui.front_panel.follow = on | off` (default off) brings that panel into view when one comes.

### 2.7 Parts

The header has a number for each part (DESIGN §6.4), two by default, and the editor shows one of them at a time as a whole: its patch in the graph, the inspector, the table and the strip, its function data, and where its controllers stand.

- Up to four parts have a number each. Of more, the header has the one that is shown and how many there are, as `3/8`, between two buttons that go to the part before and to the next one.
- A click on a number goes to that part. The number of a part that is off is dimmed and has a stroke through it; the part is shown and edited like any other. Each part keeps what is selected in it.
- What says which notes a part takes and how it goes to the output lies together under the strip's tab **Part**: on or off, the channel with MIDI 2.0's group or all of them, the lowest and the highest key, the filter of keys, the note shift, the limit of notes, alternate assignment, the volume and the expression. Channels and groups are counted from 1 there, as musicians count them.
- The scope and the spectrum show the output, all parts together.
- Undo goes back through the steps of all parts, in the order in which they were made, and shows the part whose step it takes back.

### 2.8 What a user sets for every editor

These settings are the user's and not a project's. They lie in a file of the user's own (DESIGN §7.6), which has those that are not at their default, and go for every editor from when one opens, or from when the user changes them on their screen (§2.9).

| Setting | What it may be | Default | What it does |
| --- | --- | --- | --- |
| `ui.theme` | a theme's name | `membrane` | the theme (§6b); one of the user's own goes before a built-in one of its name |
| `ui.variant` | `auto`, `dark`, `light` | `dark` | which of a theme's two variants, where it has both; `auto` is the one that the desktop has its programs take, from when it says so on, and the dark one where it says neither (DESIGN §8.6) |
| `ui.renderer` | `auto`, `cpu`, `gpu` | `auto` | what draws (DESIGN §8.4); the screen says below it what does so by then, by its name, or why no graphics processor does |
| `ui.frame_rate` | a number above 0, `unlimited` | `unlimited` | the most frames a second, where that is less than the display takes (DESIGN §8.4) |
| `ui.text.hinting` | `none`, `slight`, `full` | `none` | how far letters are moved to the display's pixels (DESIGN §8.5) |
| `ui.text.subpixel` | `none`, `rgb`, `bgr`, `vrgb`, `vbgr` | `none` | how the stripes of colour lie in a pixel, where letters go by them (DESIGN §8.5) |
| `ui.language` | `auto`, `en`, `ja` | `auto` | what the editor speaks (§7) |
| `ui.scale` | a number above 0 | 1 | how many times as large as the system has things everything is (§2.5) |
| `ui.size` | two numbers above 0 | 1200, 760 | how large, in logical pixels, an instance's first editor is: as large as the one that was closed last, in whichever instance (§2.4) |
| `ui.activity` | `latest`, `max`, `off` | `latest` | whose loudness is shown while notes sound (§3.1) |
| `ui.keyboard_focus` | `editing`, `editor` | `editing` | whether the editor has the keyboard only while something is written in it, or from a click on it on (§6) |
| `ui.inspector.docked` | `true`, `false` | `true` | whether the inspector is there as an editor opens and comes as an operator is clicked (§2.3) |
| `ui.node_double_click` | `panel`, `inspector` | `panel` | what a double click on an operator opens (§2.3) |
| `ui.algorithm_preview_sound` | `true`, `false` | `false` | whether the patch plays an algorithm as soon as the user is at it in the list of them, or once it is clicked (§3.6) |
| `ui.eg_plot.hold` | a number of 0 or more, `sustain` | 1 | after how many seconds the key is let go in an envelope's plot (§4.2) |
| `ui.eg_plot.time` | `sqrt`, `linear` | `sqrt` | how far from the left a time lies there (§4.2) |
| `ui.scope.periods` | a number above 0 | 2 | how many periods of the newest note the scope shows (§4.5) |
| `ui.spectrum.periods` | a number above 0 | 16 | how many of them the spectrum takes (§4.6) |
| `ui.spectrum.harmonics` | a number above 0 | 48 | up to how many times the note's frequency it goes (§4.6) |
| `ui.spectrum.floor_db` | a number below 0 | −100 | the least level that it shows (§4.6) |

### 2.9 The screen of the settings

The ⚙ at the header's right end opens it in the place of all that lies below the header, and closes it. At its left it has the names of its sections, those for every editor (§2.8) above those for the project (MATH §17), at its right the settings of one of them one below another: each with its name, a sentence of what it does, its control, and, where it is not at its default, a button that takes it back there.

- A setting that may be one of a few has a button for each of them. A number has a field in which its user writes it, as in a value's popover (§4.1.1), and a button on either side by which it goes on to the next round one. The scale is written in hundredths.
- What is changed for every editor holds at once in all that are open, and is kept in the user's file then (DESIGN §7.6), with what somebody else has written there meanwhile. Where it cannot be kept it holds all the same, as long as the plugin is there. Below those settings it says where the user's files lie, and what is wrong with them, if anything.
- Below the theme's settings a button writes the theme that there is into a file of the user's own (§6b.2) and says into which one, where the user has a folder. Which of a theme's colours are too little told from others stands there as well, each pair by its names in the theme's file, with its ratio and the one that it should have.
- What is changed of the project is saved with it, and the plugin plays by it once the host has started it anew (DESIGN §5), but for the gain and A4, which are the parameters of the same names, hold at once, and are steps to take back as any other. Above those settings it says while something waits for the host, or by which of them the plugin cannot play.
- Of the project's settings it has every one but those that have a single value yet: `part.function_source` and, of the sources of a tuning, `mts-esp`. A time is written in thousandths of a second, or with its unit, and `am.max_steps` in decibels.
- A window that is too low for a section moves it by the wheel and by a bar. Nothing else moves there, whatever sounds.
- The size (`ui.size`) is not among them, as each editor leaves it by itself.

## 3. The graph canvas

### 3.1 What is drawn

- **Nodes.** A node is a rounded rectangle with:
  - the operator number, large;
  - the frequency: over the key's, as `×2.10`, or its own, as `924.0 Hz`;
  - what its level does, by its role: `−12.04 dB` where it is heard, and where it is not the most by which it modulates others, `1.440 rad`;
  - its output level on its scale as a faint bar along its lower edge;
  - on that bar, in its full colour, how loud it is now in the newest note, the envelope, the velocity, the keyboard's scaling and the LFO included: as long as the output level at which it would be as loud with its envelope at its highest, so that 0.75 dB are 1 % of it. By `ui.activity = latest | max | off`, `latest` by default, it is that of the newest note, that of whichever of the part's notes it is the loudest in, or none; under `off` nothing else of the newest note is shown either, as where its envelopes are;
  - a ⚙ button;
  - an output port at its bottom edge and an input port at its top edge.
- **Roles.** Carriers sit on the output bus; modulators sit above what they modulate. Role is shown by position and by an outline style: solid for carriers, dashed for modulators. Colour is only a third cue ([WCAG22] SC 1.4.1).
- **Operator colours.** Each operator has one hue used everywhere: node, table row, inspector header, envelope traces. Six hues chosen for colour-vision deficiency safety, distinct in both themes, which begin again with OP7. The number is always printed as well.
- **As many operators as play.** The canvas has a node for each that `graph.operators` has play (MATH §8.4), and so has everything else that shows operators. What a patch has of further ones, their values and their lines, stays as it is and is not to be seen. Nor does anything that is done to the others hang on it: where modulations alone would lead round through operators that do not play, it is their lines on that loop that are feedbacks from then on, and not the one that has been drawn.
- **Edges.** Phase-modulation edges are arrows from a modulator's output port to the target's input port. The carrier connection is a short drop to the **output bus**, a horizontal bar at the bottom.
- **Feedback.** A self-loop is drawn as a loop on the node's side, labelled with the feedback, with β by the operator's level, live while something sounds, and at full level (MATH §9.1), and with a regime badge:
  - none for β < 1 (unique solution);
  - ⚠ for β ≥ 1, where the feedback lags (MATH §9.5).

  A multi-operator loop (algorithms 4 and 6, or user graphs) is drawn as an edge routed back up the side, with the same label, whose β is the gain of the whole loop (MATH §9.6). The label stands above the operator that the loop goes to, or beside the loop where another operator lies above that one. Of a graph with more than one feedback edge, or where something lies in both places, the same is said at the canvas's lower left corner: a line for the feedback, and one for each set of operators that are on common loops, with their numbers and the gain of these loops. Where several outputs come back and the largest eigenvalue of how they move one another is not below 1 there is no such gain (MATH §9.6), and the line says `β ≥ 1`.
- **Not heard.** An operator with no path to the bus has its number in the colour of what is beside the point, and "Not heard" in the place of what its level does. It costs no CPU (the compile step drops it) but keeps its parameters.
- **Disabled.** An operator switched off is drawn hollow.

### 3.2 Editing the graph

Whatever is done to one of the 32 presets gives the patch a graph of the user's own (§3.5), whose operators stay where they are drawn. Keys do what clicks do, in every region that they go to (§6), while the editor has the keyboard.

| What | By a drag | By clicks |
| --- | --- | --- |
| A line from one operator to another | from the one's port to the other | on the port, then on the other |
| to the output | from the port to the output | on the port, then on the output |
| back to the operator itself | from its port to the operator | on the port, then on the operator |
| Take a line elsewhere | the line, by any of its parts, to an operator or to the output | |
| Take it away | the line to where nothing is | on the line, then **Remove**; `Delete` where the keys are on it |
| What it carries and its kind | | on the line: its **factor** (MATH §8.4), and **Modulation** or **Feedback** |
| Move an operator | the operator, by half columns and rows | the arrow keys with `Shift` held |
| Have two change places | the one to the other with `Alt` held | on both with `Shift` held, then **Swap places** |
| change values | | on both, then **Swap values** |
| Give an operator's values to others | the operator to another one with `Ctrl` held | on the others and last on that one, then **Copy to the others** |

- **The port** is the circle in the middle of an operator's lower side, which is there while the pointer is over the operator. It is pressed from its upper edge on downwards, so that whoever presses the operator means that. Of a port and the middle of a line that lie close together the pointer finds the nearer one, and a line within 8 px of it wherever nothing else lies.
- **While a line is drawn** it goes along with the pointer, or to where the keys are, and the operator or the output to which it would go stands out. Where nothing would come of it, as there is such a line already, none does, and letting it go there changes nothing. So it is at its own port and outside of the graph, and `Esc` ends it as well where the editor has the keyboard (§6).
- **A line that closes a loop of modulations is a feedback,** as no loop is without one (MATH §8.4). A feedback may be turned into a modulation where no such loop comes of that.
- **A new line carries all,** and one that is taken elsewhere what it has carried. With two operators that change places the lines' factors go along, so that the sound is that of the same graph with the two operators' values exchanged. What is swapped or copied as values is everything that belongs to an operator, its supplement included.
- **Nothing changes before it is done.** What a drag has begun ends where the button is let go, and the patch has the new graph then, as one step that `Ctrl`+`Z` takes back.
- **What there is to do with the graph lies upon it.** The buttons that are about it, **Tidy** and those of §3.5, and those about several operators that are selected, stand near the canvas's upper left corner, and what there is to do with a line near the line, each where it covers none of the operators: so the graph stays where it is, and as large. In the smallest window more than four buttons may cover part of one, and what there is to do with a line part of another operator than those that it joins.

### 3.3 What the engine does with a new graph mid-note

A sounding voice takes a new graph as MATH §8.3 says: under `graph.algorithm_scope = patch`, the default, from the instant the new patch reaches it, its operators' phases and envelopes going on, which clicks when the change is large, the user's choice; under `voice`, it keeps the graph that it started with until it ends.

### 3.4 Layout

The 32 preset algorithms are drawn as the chart printed on the instruments' panels draws them [DX7-PANEL], with node positions stored with the algorithm data (MATH §8.1). A user graph that has no positions of its own is laid out automatically, and so is any when the user presses **Tidy**, as the layered method does it [SUGIYAMA]:

1. Each operator lies in a row above all those that it modulates, as low as that lets it, so that those that modulate no other lie at the bottom, above the output. Which edges come back up is not to be chosen: the feedback edges do, and without them nothing comes back (MATH §8.4).
2. Along a row two operators change places wherever fewer lines cross or meet an operator then, or as many that go less far to the sides, until no two are better so.
3. Each operator lies as near to the middle of those with which modulations join it as the others of its row let it, by least squares, in halves of a column.

An operator that no line joins with anything lies beside the others, on their right: one above another from the lowest row on, in as many rows as these have and three at the least. So do those after the sixth while the patch plays one of the 32 presets, none of which has them.

This takes some hundredths of a millisecond for 6 operators and some milliseconds for 32. Of a graph with hundreds of lines no more orders are tried than some hundredths of a second let it, and the editor keeps where everything lies until the graph or its place is another one. After that the user can move nodes freely. Positions are stored in the patch's editor data (cosmetic, ignored by the engine and by `.syx` export).

**The lines go upright and level, over no operator,** whatever the graph is and wherever its operators lie. Each leaves one from the middle of its lower side and enters another by the middle of its upper one. One that has rows to pass goes beside or between their operators, 18 px from them where there is room for that and 8 at the least, as near its ends as it finds a place, and a feedback that finds two on the outer side. Level parts between two rows that would meet lie in lanes 8 px apart, in an order in which few lines cross, and the rows lie as far apart as their lanes need. Lines that leave one operator or enter one may lie upon one another, and no others, unless that says nothing false: where two operators modulate the same two. Where each of two lines goes to the operator below the other's, one of them enters it 12 px beside its middle, as both would lie upon one another for a bit in any order.

**The graph fits its canvas.** Its columns lie 160 px apart and its rows 104, and where the canvas has less room up to 132 and 92. Only where that does not suffice the graph becomes smaller, and what is to be read on it keeps its size: a node leaves out a number's unit, and then its last decimals, where it has no room for them, and says one thing of its operator where two lines have none. What a feedback comes to stands above the operator that it goes to, or beside the loop where the graph can be larger so. So every one of the 32 algorithms has its whole size beside the inspector in the window as it opens, and at the least 0.6 of it in the smallest one.

### 3.5 Presets, user graphs and DX7 compatibility

- The header shows **"Algorithm 18"** while the patch plays preset 18, and **"User"** in the number's place while it plays a graph that the user has drawn: the 33rd value of the same parameter (DESIGN §7.4), to which ▶ leads from 32 and the wheel and a drag as well. A patch keeps that graph while it plays a preset, and begins with preset 1's.
- A graph of the user's own whose lines join six operators, whichever these are, is held against the 32 presets, by each of the 720 orders that six have:
  - one that is a preset as it is, its operators where the chart has them, is that preset again at once, as where a user puts a line back;
  - one whose operators lie elsewhere has a button **"Play as algorithm 7"**;
  - one that is a preset by other numbers of its operators has **"Renumber to algorithm 7"**, which gives each operator's values and each line's factor to the one that it is there, so that it sounds as before. Operators that no line joins have the numbers that are left then.
- `.syx` export of a user graph that matches no preset: the export dialog says so, offers the nearest preset (fewest edge edits), and exports nothing until the user picks one or cancels. The native state format always keeps the user graph (DESIGN §11).

### 3.6 The list of the algorithms

A click on the algorithm in the header opens a list of all 32 below it, in eight columns, each drawn by the canvas's own ways of its lines, so small that an operator has room for its number alone. What the patch plays has a line in the accent's colour about it, and a button above them has the patch play the user's own graph, which it keeps whatever it plays (§3.5).

- A click on one has the patch play that, as one step, and the list stays open for the next one. A click beside it closes it, or one on the header's field, or `Esc` where the editor has the keyboard (§6). The header's ◀ and ▶ go from one to the next while it is open as well.
- The operators keep their values, whichever algorithm they are in. No algorithm brings values of its own.
- Under `ui.algorithm_preview_sound` the patch plays the one that the pointer is over, or that the keys are at, for as long as that is so, and what it has played before after that, which makes no step. Without that, as by default, a pointer that goes across the list leaves a note that sounds as it is.
- It has room in the smallest window.

## 4. The inspector

### 4.1 Value controls (everywhere)

Every value is one control type, the **value field**: a label, the DX7 value, the physical value, and a small arc or bar.

| Gesture | Effect |
| --- | --- |
| press and drag vertically | relative change, no popover; `Shift` = fine (×1/10); `Ctrl` = coarse (×10) |
| click (press and release within 3 px) | open the value's **editor popover** (§4.1.1), focus on its main control; typing a digit goes straight to its text field |
| double-click | the same: the popover that the first click has opened stays, which a later one closes |
| `Enter` where the keys are on it (§6) | open the popover; a digit, a sign or a point does so as well, and stands in its field |
| wheel | one step; `Shift` = fine |
| right-click | the host's own menu of the parameter, where it has one |
| `Ctrl`-click | reset to default |

- **What a field shows.** Its name; its value, with the decimals that it has; beside that what the value does, by the first of its quantities and by the others where there is room, each of them whole or not at all; and a line that says how much of its scale it has. The line goes from the place at which the value does nothing: from the start of an output level's scale, and from the middle of a detune's, of a transposition's or of a level's of the pitch envelope. Where several values are alike, as an envelope's rates and levels are, their fields are lower and have the name and the value on one line. What is on or off is so by a click on its field or on its button.
- **A drag goes by whole steps, and by tenths of one with `Shift`.** 200 logical px are a whole scale, though a step takes 2 px at the least and 10 px at the most. A scale no longer than 2, such as a volume's, has steps of a hundredth. The keys count from where they are pressed on, so that a value can be brought near and then to its place in one movement.
- **A drag and a wheel stay within the scale**, or where a value lies beyond it already, between there and the scale. Beyond it a value is typed (MATH §0.5).
- **A wheel stays with what it has begun to turn** until the pointer moves. Over anything of the inspector but a value it moves the sections, and does not begin to turn a value that comes below the pointer by that.
- **The notches of a wheel are one movement** for the host as long as each comes less than a second after the last over the same value, and so are the strokes of the keys that step a value in its popover. It ends a second after the last one, as soon as something else is done, or as another patch comes, whose value the next notch goes on with. A movement that ends at once is over before a host that records only what is touched, as Ardour does in its Touch mode, has looked at it.
- **A drag is one movement** for the host, from the first motion to the release. It ends with the editor where that is closed meanwhile, and with the patch where another one comes, by a state, a dump or a program change, whose value the pointer does not hold. A popover goes with its patch as well, since the value to which it would go back is not the next one's, and so does what has been begun with the graph. What is held goes with the pointer alone: a wheel does nothing meanwhile, and a key that moves a value takes it from the pointer. Where a system keeps the release to itself, the next press ends the movement.

- **The right button is the host's.** It has the host show its own menu of the value's parameter, with the parameter's automation, a controller for it, or whatever else that host offers there [CLAP] [VST3-CONTEXT-MENU]. The editor has none of its own: a value goes back to its default by `Ctrl`-click, and to what it was by a step back. Where a host has no such menu nothing happens, as with an Audio Unit, whose format has no word for it, and with an editor in a window of its own, of which no host knows where it lies.

There is no MIDI learn: a host assigns a controller to any parameter that it is told of, and the DX7's four controllers have ranges and destinations of their own (§4.3).

#### 4.1.1 The editor popover

The DX7's reputation for unintuitive programming has several causes:

- one shared data-entry slider and paged parameters;
- 0–99 values with no stated meaning;
- an envelope given as rates and levels instead of times.

The inspector already removes the paging and draws the envelope. The popover deals with the rest wherever a number is edited. It is drawn by the editor (no OS window) and non-modal: the sound keeps playing and every change is heard at once. It stands beside the panel that has its field, as high as the field, so that the other fields stay in reach, and that of a value in the table or in the strip above these. The field's border shows of which it is.

Contents, top to bottom:

1. **The value**, large, and beside it everything that it does, with when it does so much: `index 1.440 rad`, `−18.81 dB at full envelope`.
2. **Main control, chosen by the kind of value:**
   - **Many steps** (levels, rates, depths, fine, detune, LFO speed): a slider of 310 logical px, which has its value where the pointer is as soon as that is pressed.
     - The value's own scale is above it, and below it that of the first of what the value does (dB, rad, cents, seconds, the octaves of a keyboard), with round numbers where the value comes to them, so that nonlinear maps are visible. Example: output levels below 20 are compressed (MATH §3.1), and the marks of an index lie closer together there. A phase, a frequency and a time have powers of ten as marks.
     - It goes by whole steps, and by tenths with `Shift`, a tenth as far as the pointer. A mark shows the default.
   - **A few steps** (up to eight: feedback, the sensitivities, rate scaling): a button for each, with what that one does. A slider over eight values is a worse control.
   - **Coarse ratio:** a grid of the 32 ratios (0.5, 1, 2 … 31), and for a fixed frequency its four powers of ten. For operators in a modulation chain it shows the resulting carrier/modulator ratio, which is what determines the harmonic or inharmonic character.
   - Curves, the LFO's waves and modes have their buttons in the inspector and no popover.
3. **Text field** in either unit: `79`, `-15dB` and `2.2rad` are the same output level. A number that a whole step has as it is written means that step. One that lies between two steps, or beyond the scale, means the value that comes to it exactly, as every law goes on there (MATH §0.5, §0.6). A comma is a point, as many a keyboard has it on its block of digits.
   - The first sign that is typed takes the place of the number that stands there, wherever the pointer is. A press selects all of it, and once something is written it sets the cursor or selects a part.
   - What is written is shown with what it comes to before it is taken: the value where something else says it, what the value does where it says itself, and `not a value` where it is none.
4. **− / +** step buttons, which go on while they are held: after 400 ms, and then every 60.
5. **A sentence on what the value is there for**, by the operator's place in the graph. For example: "Modulator of operator 1: the higher, the brighter that one sounds."
6. **Before and after:** the value at open, and how far it has gone since in what tells the most of that: decibels for an index and a loop's gain, semitones for a frequency, a multiple for a time.
7. **Revert**, which gives the value back that there was at open, and **Done**. Both close the popover.

Behaviour:

- `Enter`, **Done** or a click beside it takes what is written and closes it (one undo step for the whole popover session). Where that is no value, the first two leave it there to be put right. `Esc` reverts to the value at open.
- `Tab` takes what is written as `Enter` does, and opens the popover of the next value in the inspector, the panel, the table or the strip, `Shift`+`Tab` that of the one before. So a patch is written from one end to the other without the pointer.
- A click beside it on something that acts does that as well, so that a click on another value has the popover of that one. On the ground it does nothing else: the operator stays selected.
- A popover goes with its state where another is loaded.
- `Ctrl`+`C` copies what is selected in the field to the system's clipboard, `Ctrl`+`X` takes it out as well, and `Ctrl`+`V` writes the clipboard's text in its place, with `Command` on macOS. The lines of a longer text come as one. It is so in every field of the editor, in a name's and in a setting's too.
- The arrow keys step, by tenths with `Shift`, and from what is written where something is. `PageUp` and `PageDown` step by 10, and `Home` and `End` go to the scale's ends. Among buttons in rows an arrow upwards goes to the row above. While a text is written, its cursor has the arrows to the left and right, `Home` and `End`.
- Each movement of a hand is one gesture for the host: the slider from its press to its release, a button for as long as it is held, a choice, going back. An open popover is none, since a host that records what is touched would write over what it has for as long as it stands open.
- Fractional values (settings that allow them, MATH §17) use a continuous slider. Integers snap.
- With several operators selected, the popover edits all of them (§2.2). Its head says how many more there are beside its own, and what each of them has is marked in its colour: on the slider, or at the foot of the button that has its value. Going back gives each its own value again.

A host automation gesture is bracketed by begin and end (CLAP `param_gesture_begin/end`).

Where the DX7 value has an exact physical meaning, the physical value is computed by the same `keptone-math` and `keptone-engine` functions the engine uses. The UI never has its own copy of a formula.

#### 4.1.2 The patch's name

The name of the patch stands in the header, in a field of its own, whatever lies below it.

- A click on it has the name written there, all of which is selected at first. `Enter`, `Tab` or a click beside it takes what is written, and that click does as well what it does; `Esc` leaves the name as it was. While it is written the space bar writes a blank.
- The system's input method writes in it too, as Japanese is written (DESIGN §8.1). What that is about to write has a line below it, and a thicker one below the part for which the user is choosing. Whatever takes the name takes that as it stands there.
- A name is any text of any length, and may be none, of which the field says so. A system-exclusive dump has the first ten characters of it, as far as it can hold them (DESIGN §11.2).
- It is a step to take back as any other (§4.7). The host hears of it as of another state, since no parameter has it.
- It is the name of that patch: where a dump, a program change or another state gives the part another one meanwhile, what is being written goes, and the voice of the memory from which the part had its patch keeps its own.

### 4.2 Operator sections

The inspector's head has the operator's number and colour, whether it is a carrier or which operators it modulates, and its switch. Below that lie the sections; a wheel or the bar at the right edge brings those that have no room.

1. **Frequency.**
   - Mode (ratio | fixed), coarse, fine, detune.
   - The resulting ratio, and Hz at A4.
   - Detune in cents (MATH §2).
   - Fixed mode: the frequency in Hz with the coarse/fine decomposition.
2. **Level.**
   - Output level 0–99.
   - The physical value by role:
     - as a carrier: dB at full EG;
     - as a modulator: the peak modulation index in rad;
     - both, if it is both.
3. **Envelope.**
   - A plot of the EG as the engine computes it (MATH §4), at A4 and by the output level, whatever a velocity does to that, with a time axis in seconds. An operator that is silent is shown as it goes at output level 99, so that its envelope can be made before it is to be heard. A line marks where the key is let go: after `ui.eg_plot.hold` seconds, 1 by default, or under `sustain` once the envelope has come to L3, and after 1 s where it never does. There the release branches off, and what a longer hold would go on with lies behind it, in a quieter colour.
   - The axis goes by the square root of the time, and its marks say seconds: `ui.eg_plot.time = sqrt | linear`, default `sqrt`. An attack may take some milliseconds and a decay some ten seconds. Of an axis of 20 s, 5 ms have 1.6 % by the root and 0.025 % in proportion, which is less than a pixel. It ends with the least of 1, 2 and 5 s and their tens by which the envelope has come to all of its levels.
   - The levels go down to −96 dB from the highest that the operator has. The points lie on the curve: the first two where their segments end, which is no lower than the DX7's floor (MATH §4.6), and the last two where the curve comes to L3 and L4, or to the plot's lower edge.
   - Four rate and four level fields under the plot.
   - Dragging a breakpoint vertically sets the level. Dragging it horizontally sets the rate of the segment that ends there, which moves the following points. The value is that at which the point lies nearest to the pointer, among the steps, or among their tenths with Shift, which also takes the point a tenth as far as the pointer goes; where many are as near, as below the floor, it is the one nearest to the value that there was. Each of the two directions counts once the pointer has gone 4 logical px along it, so that a level can be moved and the rate stay as it is. The axes stay as they are while a point is held.
   - Of points that lie at one place the last is taken, as it can be pulled away while the others stay where they are; those can then be taken in turn.
   - Beside the title: when the key is let go; or, with a point under the pointer or held, how long the segment to it takes and the level to which that goes.
   - Rate scaling is shown as a shaded band (the plot at the lowest and highest key of a piano), where there is any.
   - Where the envelope of the newest note is now is a dot with a rim: after as long as its key has been held, or from the key-off marker on as long as it has been let go, and at its level. It lies off the curve where the note has another key than A4 and the rates are scaled, or was let go at another time than the plot's.
4. **Keyboard level scaling.**
   - A curve over a drawn keyboard, from the lowest key at which a break point can be to the highest one, each key as wide as the others: the level that the operator has at each of them, as the engine computes it (MATH §3.2), in dB below the highest that there is, down to −96 dB. It goes in steps of three keys, as the DX7's scaling does, and shows where the level can rise no further.
   - The break point has its key on the keyboard and a line up to the curve, by which it is dragged to another key. The depths are dragged at either end of the curve, up and down. The value is the one nearest to the pointer, as for an envelope.
   - Beside the title, with a point under the pointer or held, its key and the level there.
5. **Sensitivities.** Each of the three has a picture of what it does within its field, by the engine's functions:
   - velocity: the level at each velocity, from 40 dB below the one that no velocity changes to 8 dB above it;
   - amplitude modulation: the level through three periods of the patch's LFO at its whole depth, down to the most that the LFO can take away (`am.max_steps`);
   - rate scaling: how much faster the envelope goes at each key, up to seven octaves of speed.
6. **Extensions** (only when their settings are on): per-edge gain in user graphs, per-operator waveform if MATH ever gains one. Hidden otherwise, so the default editor shows exactly the DX7's parameters.

The EG and scaling plots use the engine's formulas at the current sample rate and settings, so changing, say, `eg.clock_hz` moves them.

### 4.3 Global parameters (nothing selected, or the global strip)

With nothing selected the inspector has the same sections as the strip's tabs, one below another:

- **Pitch EG:** the same plot and fields as an operator envelope, y in cents, as far up and down as the least of 100, 200, 500, 1000, 2000 and 4800 cents that holds every point. A point can be pulled beyond the plot's edges; the axis follows once it is let go.
- **LFO:** wave, speed (Hz), delay (s), PMD, AMD, key sync, below a plot of the wave from the press of a key on, as deep as the delay lets it be by then, until two periods of its whole depth have gone by. Periods of less than 3 logical px are shown by what they fill.
- **Controllers:** for each of wheel, foot, breath and aftertouch: range and destinations (pitch, amplitude, EG bias).
- **Voice:** poly or mono, voices, portamento mode and time (s), transpose, pitch-bend range and step.
- **Feedback:** the FB value is edited on its loop edge or here, with β and the regime.

### 4.4 The operator table

It lies below the graph, as wide as that, with one row per operator. It has room for six of them, and for more where the window is high, as long as it takes no more than a third of what lies between the header and the strip. Where more operators play than that, a wheel over anything but a value moves the rows, and so do a bar at their right side and the keys, and an operator that is clicked on the graph has its row come to be seen. A row has:

- its number in its colour, and a lamp that switches it on and off;
- its role: `C` where it is heard, `M→3` with the operators that it modulates, or both;
- COARSE, FINE and the output level, each a value as in the inspector: dragged, turned by the wheel, and opened by a click;
- what those come to: its ratio or its own frequency, its frequency at A4, and its level in dB or in rad;
- its envelope, as the inspector's plot has it, by the same axis of time;
- how loud it is now in the newest note, by the scale of the bars in the graph (§3.1).

A click anywhere else in a row selects its operator, as one on its node does, and the row under the pointer has its node stand out as well. Where the table has less room, its columns go one after another: the frequency at A4 first, then the envelopes, the ratios and the levels in dB or rad. What a user moves there stays.

The table is a spreadsheet:

- the arrow keys go from cell to cell, and what is typed is written in the one where they are, while the editor has the keyboard (§6);
- `Tab` goes on to the next cell from the popover of one, which stands above the table;
- a click on the columns' names selects every operator, so that what is done to a cell is done to the whole of its column (§2.2).

The six level and ratio cells are the "operator mixer" of KORG-OPSIX: quick sound shaping without opening anything.

### 4.5 The scope

The scope shows the output as the host is given it, the mean of its channels, over `ui.scope.periods` (2 by default, any number above 0) of the note that started last, and over a second at the most.

- **The wave is the signal's**, not a line between its samples: between two of them it is worked out from the 32 about it, by a sinc under Kaiser's window, which errs by less than 0.005 of a sine's height up to 0.45 of the rate. Where more than two samples come to a pixel, it reaches from the lowest to the highest of them.
- **It stands still while the sound stays as it is.** It begins a whole number of the note's periods after the place at which it began before; where the sound has changed so that another place within a period makes it by far more like the wave shown last, by the sum of the squared differences, it begins there.
- **A note's wave looks alike whenever it is played.** It is shown once there is a period more of it than the scope shows, and begins where the signal rises through 0 before the largest of the areas that it has above it within that period. Until then the scope goes on with the wave before it.
- **It moves with the display.** The samples come in the host's blocks. The scope has a present of its own, which goes on with the display's clock behind the newest sample, by no more than the blocks ask for: once a second it makes up for what it has not needed.
- **Its height** is from −1 to 1, and more where the wave reaches further, which goes back to 1 within a second.
- Once nothing sounds and the wave is level, no frame is drawn (DESIGN §8.4).

### 4.6 The spectrum

The spectrum lies beside the scope. It shows how loud each frequency is in the last `ui.spectrum.periods` periods (16 by default) of the note that started last, over 30 ms at the least and a second at the most: up to `ui.spectrum.harmonics` times the note's frequency (48) or half of the rate, and from 0 dB, which is a sine that reaches from −1 to 1, down to `ui.spectrum.floor_db` (−100).

- **Its axis is the note's own.** The harmonics have their numbers below it, so that a partial at 1.41 times the note's frequency is seen to lie between two of them, and a partial is as wide in it whatever the note is.
- **A partial has its own height.** The samples are weighted by the narrowest of Kaiser's windows of which nothing is left of a partial, further away from it than the window's main lobe reaches, but what lies as far below it as the floor lies below 0 dB. At −100 dB that is the one with β = 13.26, whose lobe reaches 4.34 over the window's length in seconds. A floor below −320 dB, where binary64 itself leaves something, asks for no wider one. The frequencies of which it has the levels lie so near one another that no partial falls between two of them by more than 0.19 dB.
- **It says which partial the pointer is at:** the highest peak within four logical pixels, as a multiple of the note's frequency, in hertz and in dB, by the parabola through its three highest levels, and within 0.01 dB of a partial that stands alone.
- **It costs about the same at every rate.** Where the rate is more than three times what is shown, one of several samples is taken, behind a filter that leaves of what would come into the band by that nothing above the floor.
- It goes on with the scope's present, and stands still where that does.

### 4.7 Steps, back and forth

- One arrow in the header takes the last step back, the other one does it again. An arrow is dim where there is no such step. While the editor has the keyboard (§6), `Ctrl`+`Z` does the one, and `Ctrl`+`Shift`+`Z` or `Ctrl`+`Y` the other, with `Command` on macOS. What the pointer holds at that time is the last step by then, and what it goes on with is another one. The part whose step it is comes to be the one that is shown.
- **A step** is what a user does in one go: a drag until the button is let go; a click; all that a popover does until it is closed; a name; and the turns of a wheel over one value, each less than a second after the one before. What it does to several operators is one step. What has come back to where it was is none.
- A step keeps the binary64s that its values had before and have since, so that these come back as they were. To the host each of them is a movement. A value that the host has moved since goes back to where it was before the step as well.
- Once something else is done, what has been taken back can not be done again. There are as many steps as the memory holds.
- **Steps belong to the state** that the plugin was given, and not to the editor: they are there still when it is closed and opened again. Another state has none of them. Where a message gives a part another patch, by a dump or a program change, the steps of that part go, as the values before them are not that patch's; single values that the host or a message gives leave them all.
- **Other numbers of parts and operators** leave them as well. What was done to an operator that plays no more is taken back with the rest of its step, and heard once it plays again; the host has no parameter of it, and hears that something is otherwise alone. What was done to a part that is not there is passed over, and can be taken back once the part is there again.

## 5. Library

- A drawer over the left edge:
  - folders mirror folders on disk (as in AV Dexed);
  - search by name, folder and tag;
  - favourites;
  - "same voice" de-duplication by the SHA-256 of the canonical encoding (DESIGN §11.2);
  - a "duplicates" view.
- **Drop** `.syx`, native patches or folders onto the editor to import, with a preview listing what will be added and where. Nothing is overwritten without a confirmation naming the file.
- **Compare:**
  - A/B slots in the header;
  - a dot at every value that is another one than in the patch as it was loaded;
  - "diff with…" shows a table of every parameter that differs between two voices, with both values and a button to take either side per row.
- **Randomise and mutate** (KORG-OPSIX prior art): a per-parameter lock (padlock in each value field's menu), and an amount. Both are undoable. Default off in the header (`ui.show_randomise`).

## 6. Accessibility, text and theme

Rules taken from [WCAG22] and applied to the editor:

- Text contrast ≥ 4.5:1, and ≥ 3:1 for controls and the lines of the graph and of plots, in both variants of every built-in theme. A test holds every two colours that the editor draws one upon the other to it (§6b.2).
- Targets at least 24 × 24 logical px (SC 2.5.8). The node ports, the wheels in the nodes and the points of plots are drawn smaller but their hit areas are 24 px, and of points that lie close together the pointer takes the nearest. A view's bar and the lower edge of a panel are thinner: a wheel and the keys move a view as well, and nothing is reached by them alone.
- **The keyboard is the host's** until something is typed. Under `ui.keyboard_focus = editing`, the default, the editor has it from the opening of a value's popover, or of a setting's field, to its closing, and gives it back then, so that the host's own keys do what they always do. Under `editor` it has the keyboard from a click on it on, until the user clicks elsewhere or gives it back with `Esc`. Either way a key for which it has no use goes on to the host, where the system or the format has a way for that (DESIGN §8.1). The space bar is the host's but for as long as a name is written, which may have blanks (§4.1.2).
- **Everything is reached by keys** while the editor has the keyboard (SC 2.1.1), region by region: the header, the graph, the table, the inspector, the strip and each panel, or on the screen of the settings the names of its sections and the settings of one. A letter alone does nothing anywhere (SC 2.1.4).

  | Key | What it does |
  | --- | --- |
  | `Tab`, `Shift`+`Tab` | goes to the next region or to the one before, and there to where the keys have been last |
  | `←`, `→` | to the next place of the region in the order in which it is read, or to the one before |
  | `↑`, `↓` | to the row above or below |
  | `Home`, `End` | to the first place of the region or to the last |
  | `Enter` | does there what a click does, with `Shift` or `Ctrl` what a click with that does |
  | `Shift` and an arrow | moves the operator of the graph that is there (§3.2) |
  | `Delete` | takes the graph's line away that is there |
  | a digit, a sign or a point | is written in the field of the value that is there |
  | `Ctrl`+`Z`, `Ctrl`+`Y` | takes a step back, or does it again (§4.7) |
  | `Esc` | ends the line that is being drawn, leaves the screen of the settings, or else gives the keyboard back to the host (SC 2.1.2) |

- **Where the keys are is to be seen** (SC 2.4.7): a line of 2 logical px runs around that place, in the colour of the text, which has more than 3:1 upon every ground (SC 2.4.13). It lies above a panel that covers the place (SC 2.4.11), and what lies about the place in a view that moves goes along, so that all of it is there. It is there from when a key has gone somewhere until the pointer presses something, from which the keys go on then. Where a place goes, as a panel does that is closed, they are where they have been before, or at the place beside it.
- Every drag has a single-pointer alternative (§3.2, SC 2.5.7), and what it does to a value is done by keys as well, in the value's popover. Where a panel lies is the pointer's alone.
- Colour is never the only cue (§3.1).
- Nothing moves but by the user's hand and by the sound: there are no transitions, and no cursor blinks. What notes move can be taken away (SC 2.2.2): the loudness of the operators and the points on the envelopes by `ui.activity = off` (§3.1), and the scope and the spectrum as the strip is folded (§2.1).
- Themes: `ui.theme` names one, `membrane` by default, and `ui.variant = auto | dark | light` says which of its two variants it is, dark by default (§6b). Under `auto` it is the desktop's: an open editor follows as that changes (DESIGN §8.6).
- Languages: English and Japanese at first (`ui.language = auto | en | ja`; `auto` is the first of the system's languages, in the order in which the user would rather have them, that the editor speaks, and English where it speaks none). English stands in the code where it is said, and every other language has a table of what stands in its place, with places for numbers and names, whose order is each language's own. A test build stops where a table has nothing for something that is said. Letters are the theme's own and IBM Plex Sans JP's for what that has none of (§6b.3). Labels are in capitals in English alone. A line of Japanese ends behind a phrase, whose last signs are hiragana, and a number stays with the word that it counts.
- No platform accessibility tree at first (DESIGN §8). This is a known gap with an issue: AccessKit-style integration per OS later.

## 6a. Visual direction

The DX7's product design ([YAMAHA-DX7-DESIGN]) set out to show at a glance that it was a new, digital instrument, and it did so with three choices:

1. **A square, simple form.** It was meant as a clear contrast with the knob-covered analogue synthesizers of 1983.
2. **No three-dimensional controls except the keys.** Flat membrane switches made the controls all-digital.
3. **One vivid colour** on a dark brown body, picked for visibility. That green became a colour for "digital".

The editor takes the principle, not the look. The 2026 equivalent of "no knobs" is to drop skeuomorphic knobs:

- values are flat fields with exact numbers (§4.1) and a thin fill line;
- the graph and the plots are the only pictures;
- one high-contrast accent on a dark, low-chroma ground;
- square geometry;
- numerals in a monospaced face with tabular figures.

In the main view, no DX7 artwork, panel layout or exact colour is reproduced; the front panels (§2.6) follow the instruments' panels. No logo is drawn anywhere: a name is written as text, descriptively (DESIGN §14).

Three directions are mocked up at full size with the same layout and the same patch, in `docs/mockups/` (HTML and PNG; its README says what is binding). The patch's levels, dB, modulation indices and β come from MATH §3 and §9. The scope and spectrum come from a render of that patch.

- **A — Membrane.** The closest descendant of the DX7:
  - a warm brown-black ground;
  - one mint accent;
  - 2 px corners, uppercase labels;
  - IBM Plex Sans and IBM Plex Mono.
- **B — City Night.** City-pop at night:
  - a deep indigo ground;
  - a sodium-amber accent, with mint for the output bus;
  - rounded nodes;
  - a skyline-like trace under the graph;
  - Manrope and DM Mono.
- **C — Ideal Compute.** The "cyber" reading of "computed ideally":
  - a near-black ground with a dot grid;
  - a phosphor accent;
  - square corners;
  - full binary64 precision shown where it is cheap (β to 15 digits);
  - the engine's settings in the header;
  - Space Grotesk and JetBrains Mono.

The chosen direction becomes the theme tokens:

- ground, panels, rules, two text levels, accent and accent ink;
- six operator hues;
- radii;
- the two typefaces.

The tokens are tested for contrast (§8). Every theme also has a light variant: the same accent and the same six hues, as dark as they have to be to be read on a light ground.

## 6b. Themes

The three directions of §6a ship as **built-in themes**:

- `membrane` (default);
- `city-night`;
- `ideal-compute`.

Each has a dark variant and a light one. Users can also load their own themes from files.

### 6b.1 What a theme is

A theme is data only. It contains:

- **Colours:** ground, panels, field, canvas, rules, two text levels, accent, accent ink, edges, output bus, node fills and borders (carrier and modulator), the ground of a selected row, the six operator hues, and what lies between two curves of a plot.
- **Geometry:** corner radius of controls and of nodes; how wide a line is, and one that stands out; each any number of logical pixels from 0 on. A line has one of the display's pixels at the least, and a corner no more than half of its box's lesser side.
- **Type:** the UI face and the numeral face. Each is chosen **by name from the bundled families** (§6b.3).
- **Style switches:** a fixed, enumerated set.
  - `labels = upper | as-written`: names of values and words on buttons in capitals, whose letters lie further apart, or as they are written;
  - `canvas = plain | dots | skyline`: nothing behind the graph, dots at the corners of a grid, or the roofs of a town along its lower edge;
  - `numbers = compact | full`: the gain of a feedback's loop on the graph with three decimals, or with the fifteen figures that binary64 always has;
  - `meters = bar | dot`: how loud an operator is now by a bar that reaches as far, or by a dot that lies there.

  New switches are added to the enum. A theme can never contain code, layout or images.

The editor takes every colour from the theme: a test draws it, with whatever opens in it, by a theme that has the shades of one colour alone, and finds no other. Of the keys of a drawn keyboard the white ones have the lighter one of two of the theme's colours, whichever that is.

### 6b.2 Built-in and external themes take the same path

The built-in themes are theme **files**, `assets/themes/*.keptone-theme`, one for each variant of each, embedded with `include_bytes!`. Those files are the reference for the key names and value forms. They are parsed by the same parser that loads a user's file. The external path is therefore exercised on every start, and supporting it costs:

- the file format and its parser;
- a folder for the user's own themes (DESIGN §7.6), each of which stands among the others once an editor opens or a setting is changed;
- a button that writes the theme that there is into a file there (§2.9), so that a user starts from a built-in one;
- an "Import theme…" command and drag-and-drop of a theme's file, by which it gets into that folder. These come with the other files that are dropped on the editor (DESIGN §16, M8d).

That is a small addition if the UI is built on themes from the start. It would be a large one later, because retrofitting means hunting for hard-coded colours. So external themes come with the editing of patches (DESIGN §16, M8b2).

**The format** (`.keptone-theme`):

- An object of the JSON subset of the native state (DESIGN §11.1), parsed by hand, total, nested no deeper than `json.max_depth` has it by default (MATH §17). A byte order mark at its start is passed over.
- `"base": "<built-in name>"`: what a file leaves out is as in that theme, in the variant that the file names, or in the dark one where it names none. A file of one line that only changes the accent is a theme. One without a base says everything.
- `"name"`, by which the theme is known together with its `"variant"`, `dark` or `light`, and `"title"`, what a user reads. Without them the name is that of the file, and the title is the name.
- Colours as `#RRGGBB` or `#RRGGBBAA`. The ground lets nothing through, as nothing lies below it.
- `"format": 1`, which may be left out.
- Members that no theme has are kept, reported and written again. A file with anything wrong changes nothing and is reported with the member, the line and the column.
- What is written out says all of the theme, without a base, so that it stays what it is whatever becomes of the built-in ones. It has a name of its own, the theme's with `my-` before it, and a number behind that where there is such a file already: no file is written over, and no other theme gives way to it. The theme's other variant gets the same name.
- A fuzz target, mutation tests, and `fuzz/regressions/theme/`.

**Freedom with warnings:**

- The editor works out how well every colour that it draws is told from each one on which it draws it (§6), by the ratio of [WCAG22], and lists what is too little (§2.9). A colour that lets something through counts as it looks where it lies on the ground.
- It does not refuse the theme. A low-contrast theme is the user's choice.
- `ui.theme` is a per-user setting, not saved in projects. A project opened on another machine therefore never forces a theme.

### 6b.3 Fonts

- **Now:** only the bundled families (the six faces of §6a and IBM Plex Sans JP), by name, each at a weight of 400, 500 and 600, or as heavy as its next font. What a family has no letter for comes from IBM Plex Mono first, where all of its letters are as wide as one another, then from IBM Plex Sans, and from IBM Plex Sans JP at last. All of them are under the SIL Open Font License, and are bundled as their makers give them; `docs/DEPENDENCIES.md` records each.
- **Not now, other fonts**, from files or from the operating system. A font is a complex untrusted input, and each way to one is another to test and to fuzz. Recorded as an issue.

## 7. How `keptone-ui` is built

- **State and view.** The editor state (selection, pins, scroll, drawer, drags in progress) is a plain struct. A frame is a pure function `view(&EditorState, &ModelView, &Telemetry) -> Scene` plus hit regions. Input is turned into `Action`s, and `update(&mut EditorState, Action) -> Vec<Command>` produces commands for the host side (parameter changes, graph changes, file operations). Widgets keep interaction state by stable IDs (immediate-mode style), so there is no retained widget tree to synchronise.
- **What a user moves is seen at once.** The editor changes its own copy of the values with the command, and puts the commands that are still on their way upon every copy that comes from the main thread, so that nothing jumps back (DESIGN §5).
- **Undo** (§4.7) lies with the state's values, not with the editor (`keptone_host::steps`): the values before and after of each step. An edit of the graph is recorded with its inverse. The host's own undo sees movements of parameters.
- **Text measurement** is cached by (string, font, size).
- **Damage.** Which parts of the window a frame changes is worked out from the scene itself, and only those are drawn anew (DESIGN §8.3).
- **No unsafe.** Platform and GPU code lives in `keptone-platform` and `keptone-render`.

## 8. Tests

| What | How |
| --- | --- |
| Value formatting and parsing | every step of every parameter comes back from its text as itself, or as a step of the same text; a number between two steps has the value that comes to it; the mock-ups' patch has their numbers; property tests with SplitMix64 |
| Controls | whatever a value is, everything of its field lies within that and nothing on anything else; the pointer finds every value of a patch and of its function data in the inspector and moves it, and nothing else than that, whichever operator or part has been gone to |
| Pictures of the sensitivities, and the LFO's plot | every curve against the engine's laws, by the pixels of the picture; the LFO in time against the engine's own at 48 kHz |
| Operator table | each cell's words and marks for random patches; the envelopes against the engine's; the pointer at every place of every row; the columns that go, in tables of any width, of which nothing lies outside, nor in the gap between two columns |
| Several operators | what becomes of each one's value by every way in which a user moves or gives one, there and back, also far beyond the scales; the pictures of fields, buttons, plots and popovers where the values differ; that the lines of a plot lie behind the curves of all |
| Panels | where they open, for windows of any size, and where they lie wherever they are taken; the second click of a double one in time, too late, and elsewhere; in each the values, the plots, the popover and the wheel of its own operator alone, with others selected and with the same one beside the graph; which of two lies above the other |
| Strip | each tab's values against those that the pointer finds in it, and every value of the patch and of the part in one tab alone; what has its room while it is folded; where its popovers stand, and that its plots go by their own axes; nothing beside its columns at any width and for any values |
| Spectrum | partials of known heights at any rate and for any note: each one's level, what lies beside its lobe, what is left of those above the band, harmonics side by side, silence before the first sample and after the last; the same for any of its settings, by which it takes a second of the output at the most and has as many marks as find room; the curve by the pixels of the picture; what the pointer reads of it, and what the editor says of a note that it hears |
| What sounds | a voice's own words against its probes; the bars, the loop's gain and the dots of a note, held and let go, against what another editor of the same plugin hears; the bars of the loudest of the part's notes, and nothing of them, as the user says |
| Plot of the keyboard's scaling | the curve against the engine's law at each key, every key by its colour, the points and what they do as those of an envelope |
| Plots of envelopes | a curve against the engine's own envelope at 48 kHz, from the key's press and from its release at any time, on either axis; with a release where L3 is come to, and where it never is; every point where the laws put it; for random pulls, no step brings the point nearer to the pointer than the one that it takes, the axes stay, and the host has one movement for each parameter |
| Graph editing | lines that are drawn and taken away one after another at random: each changes itself alone, closes a loop as a feedback and only then, and leaves a graph; every way of §3.2 by a drag, by clicks and by keys, as one step that goes back and forth, with what becomes of the lines' factors, the operators' values and their places; what is seen of it while it is done; and that what there is to do with a line lies beside its two operators, and the buttons beside all of them |
| List of the algorithms | how it opens and closes, and what another control does meanwhile; each algorithm and the user's own graph by a click, as one step; each by the chart's columns and rows, with as many lines as it has, within its place and off its number, and all of them in the smallest window; what is heard before a click, there and back, and that it is one movement and no step; the same by keys |
| Preset matching | each of the 32 presets is itself, and is found by every one of the 720 orders of its operators, which then make it of that graph again; what is left of one without a line is another or none |
| Layout | operators of random graphs each above those that they modulate, and no nearer to one another than a column; the ways of random graphs, as the editor arranges them and with their operators anywhere: over no operator, and upon one another only where that says nothing false; every preset lies within its canvas in windows of any size, in its middle, with nothing on what a feedback comes to, and with no letter smaller than 11 logical px, and every other graph within it as well |
| Event fuzzing | a cargo-fuzz target does to an editor whatever a user can do (the pointer with any keys held, also where a system keeps the end of a press to itself, wheels, keys, what is written, any time between them), gives it any size and scale, closes it with something held or open, and has its host move values, play notes, select programs, send dumps of voices, load states and prepare engines meanwhile: no panic, no shape without an end, no frame of more shapes than a full one has several times over; the host hears whole movements of values that the parameters take, and everybody has the last ones; and all steps lead back to the values from before them and forth to the last ones. The drops of files come with the library |
| Rendering | each kind of shape and the letters' masks against the exact area of what they stand for within every pixel; `cpu.rs` against what its shapes give each pixel; the graphics processors' renderers against `cpu.rs` (DESIGN §8.3) |
| What is kept | every frame of the other tests' editors, the events' of any acts among them, against one that is laid out from the ground up (DESIGN §8.4); and where the editor asks for no frame after something that its window hears, or is not woken by what a host or a player does, the picture against the one that there was |
| Scale | every page, by each theme in both variants and in each language, at s = 0.5, 1, 1.25, 1.5, 1.75, 2, 2.5 and 3: no letter below 11 logical px, every line as thick as any other of its width, a hairline exactly 1 px, nothing to press that is smaller than 24 logical px, and after a change of the scale nothing that a new editor at that one would not have; every algorithm within its canvas; which size a host is asked for, in logical pixels on macOS and in physical ones elsewhere |
| Dark or light | what the desktop says, on a bus, in a registry and in a window of the tests' own, at first and as it changes, and where it says nothing or nothing that can be read; every open editor as it says so, from its first frame on, and what a user says before that |
| Themes | each built-in theme, in both variants, is what its file says, writes that file again, and passes contrast; what a file leaves out comes from its base; what is wrong is told with its place; the parser is fuzzed; one that is written out is itself but for its name, and the files that there are stay; which of a theme's colours are too little told apart; an editor drawn by the shades of one colour shows no other, whatever is opened in it, and by each built-in theme it has that one's colours, faces and labels; every name finds room where it stands by every theme; dots, roofs, broken lines and the levels' dots by their pixels; each family's letters, their lengths against the fonts, and that a heavier one has more ink |
| Languages | every text has one in its place in each language, with the same places for numbers and names; whatever is said on any page, by any theme, has one, and nothing else of English is left there but the units; every name finds the room that it has in English; where a line ends; which of the system's languages is taken |
| Screen of the settings | every setting can be given everything that it may be, and every one of the project's everything by which the engine plays; the two with parameters are changed as those are, and each change is a step; it says while the host has yet to start the plugin anew, and by what it cannot play; what is written in a number's field, and what is none; the way back to the default; every name and button finds room, by every theme and in each language; the whole of a section can be reached in a low window; nothing of the patch is reached through it; what a user sets in one editor holds for every one, and is kept, with what somebody else has written, or not, where it cannot be |
| Settings and files | each setting's values and what is none of them, with its place; what a file has once something is changed, and that all else in it stays; files of any bytes, by a fuzz target; a user's folder with nothing in it, with files that are none, and where nothing can be written; where each system has it; every open editor by what the files say as another one opens; the size that an editor leaves to the next one, and the size for which a host is asked as the scale changes, in each format |
| Popover | open/commit/revert sequences: Esc restores the exact value at open; one undo step for each popover session, and one host gesture for each movement of a hand; what is written against what it comes to, by its number and by each unit |
| Steps | that each way of doing something is one step, and that all of them lead back and forth; which are left after another state, another patch of a part's and single values from others, for editors that have looked since and for those that have not |
| Edits | random edits, with a host that sends them back late, rounded to 32 bits, in part or not at all, changes values of its own and loads states meanwhile: the editor, the main thread and the sound end at the same value, that of the last word; the host hears one movement for each; and where a dump or a state brings another patch, whatever has been begun with the last one ends and leaves that as it has come |
| Keyboard | on each system's windows: no key comes while the editor does not have the keyboard, of the others those for which it has a use just then, while a user writes and while one goes about, and the rest go to the host |
| The host's menu | by the right button in a window of each system, at more than one scale: of which parameter, and where; none by a host that has none, or none for this window; and a host that takes the editor down while it shows one |
| The patch's name | written, taken and left by keys and by a click beside it, on every part and over the settings; a step that is taken back and done again; what becomes of it as another patch comes while it is written; a name of any length costs what is seen of it, and words are cut where the room ends; what the host saves, and that it hears of another state |
| Ways of the keys | `Enter` does what a click does at every place to which keys go, by the pictures and by what the plugin is told, with a panel over the graph and on the screen of the settings too; every value of a part is written by keys alone; from one value to the next by `Tab`; where the keys are is seen as a whole, in the least window and after what was there has gone |
| Contrast and target sizes | computed from the theme tokens and the layout of every screen at 100 % and 50 % scale |
| Real time | an editor in a host's window that a pointer, a wheel and keys drive at random, by the events of the window's own system, while notes sound and the host moves values: RTSan and the tests' allocator have nothing to report of the audio thread |

## 9. Open questions

1. Languages beyond English and Japanese.
2. Which parts a front panel (§2.6) acts on.
