<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright holder and its
license, in the machine-readable form of the REUSE specification: the GNU
Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

# What voices cost

Keptone integrates the signal that a patch defines, over pieces of time that are short where its phases turn fast ([MATH §11.2](math/11-output-integral.md)). So what a note asks of a processor follows from its patch: from how fast the phase of a carrier turns at its fastest, which the depth, the ratio and the pitch of what modulates it say together. This page tells how much that is.

The numbers are shares of one core's time in per cent, 100 being a core that does nothing else. They were measured on a performance core of an Intel Core i7-1360P of up to 5.0 GHz, the machine otherwise at rest, under CachyOS with Linux 7.4, on 2027-01-02, by `keptone-tools bench` ([DESIGN §11.8](DESIGN.md)) as Rust 1.101.0 builds it for x86-64-v3 in the profile that the plugins have ([DESIGN §13.1](DESIGN.md)): 16 notes that are held, two keys apart from key 40 to key 70, 82 to 466 Hz, in blocks of 512 samples, on one thread, each block's time the least of nine.

## By algorithm and depth

At 48 kHz, by `cargo run --profile dist -p keptone-tools -- bench --table --rounds 9 --seconds 0.5`. The patch is VOICE INIT with the algorithm of the line and every operator at the OUTPUT LEVEL (OL) and the FEEDBACK (FB) of the column; COARSE is the ratio of the operators that modulate others, that of the carriers being 1. An operator at OL 60 turns the phase of the one that it modulates by 0.07 of a turn at the most, at 70 by 0.16, at 80 by 0.39, at 90 by 0.92 and at 99 by 2.

| Algorithm | COARSE | OL 60, FB 4 | OL 70, FB 4 | OL 80, FB 4 | OL 90, FB 5 | OL 99, FB 0 | OL 99, FB 7 |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 1 | 4 | 5 | 6 | 12 | 21 | 37 |
| 2 | 1 | 4 | 4 | 6 | 12 | 21 | 33 |
| 3 | 1 | 4 | 4 | 5 | 10 | 7 | 20 |
| 4 | 1 | 7 | 9 | 25 | 86 | 7 | 523 |
| 5 | 1 | 5 | 5 | 5 | 9 | 4 | 16 |
| 6 | 1 | 7 | 7 | 11 | 22 | 4 | 67 |
| 7 | 1 | 5 | 5 | 5 | 9 | 6 | 20 |
| 8 | 1 | 5 | 5 | 5 | 9 | 7 | 18 |
| 9 | 1 | 5 | 5 | 5 | 9 | 6 | 18 |
| 10 | 1 | 5 | 5 | 5 | 9 | 6 | 19 |
| 11 | 1 | 5 | 5 | 5 | 9 | 6 | 18 |
| 12 | 1 | 5 | 5 | 5 | 9 | 5 | 16 |
| 13 | 1 | 5 | 5 | 5 | 9 | 5 | 17 |
| 14 | 1 | 5 | 5 | 5 | 10 | 8 | 21 |
| 15 | 1 | 5 | 5 | 5 | 10 | 8 | 19 |
| 16 | 1 | 5 | 5 | 6 | 10 | 8 | 22 |
| 17 | 1 | 5 | 5 | 6 | 9 | 8 | 20 |
| 18 | 1 | 5 | 5 | 6 | 13 | 27 | 41 |
| 19 | 1 | 5 | 5 | 5 | 9 | 6 | 18 |
| 20 | 1 | 5 | 5 | 5 | 9 | 5 | 16 |
| 21 | 1 | 5 | 5 | 5 | 9 | 4 | 16 |
| 22 | 1 | 5 | 5 | 5 | 9 | 4 | 16 |
| 23 | 1 | 5 | 5 | 5 | 9 | 4 | 16 |
| 24 | 1 | 5 | 5 | 5 | 9 | 4 | 16 |
| 25 | 1 | 5 | 5 | 5 | 9 | 4 | 16 |
| 26 | 1 | 5 | 5 | 5 | 9 | 5 | 16 |
| 27 | 1 | 5 | 5 | 5 | 9 | 5 | 16 |
| 28 | 1 | 5 | 5 | 5 | 9 | 6 | 19 |
| 29 | 1 | 5 | 5 | 5 | 9 | 4 | 16 |
| 30 | 1 | 5 | 5 | 5 | 9 | 6 | 19 |
| 31 | 1 | 5 | 5 | 5 | 8 | 4 | 16 |
| 32 | 1 | 5 | 5 | 5 | 8 | 4 | 14 |
| 1 | 3 | 5 | 5 | 9 | 29 | 55 | 90 |
| 1 | 7 | 5 | 7 | 17 | 59 | 119 | 192 |
| 1 | 14 | 7 | 12 | 30 | 110 | 228 | 364 |
| 1 | 31 | 14 | 25 | 63 | 238 | 497 | 779 |
| 5 | 3 | 5 | 5 | 5 | 15 | 5 | 25 |
| 5 | 7 | 5 | 5 | 6 | 28 | 6 | 41 |
| 5 | 14 | 5 | 6 | 8 | 50 | 8 | 65 |
| 5 | 31 | 7 | 10 | 16 | 102 | 13 | 122 |

## By the host's rate

The same with `--rate R`, for four of the table's patches, every COARSE being 1:

| Rate, kHz | Algorithm 5, OL 80, FB 4 | Algorithm 5, OL 99, FB 7 | Algorithm 1, OL 99, FB 7 | Algorithm 4, OL 80, FB 4 |
| ---: | ---: | ---: | ---: | ---: |
| 44.1 | 4 | 15 | 37 | 25 |
| 48 | 4 | 16 | 38 | 25 |
| 88.2 | 5 | 16 | 38 | 25 |
| 96 | 5 | 16 | 39 | 25 |
| 176.4 | 7 | 19 | 42 | 26 |
| 192 | 8 | 20 | 42 | 27 |
| 384 | 14 | 28 | 58 | 34 |
| 768 | 26 | 47 | 73 | 47 |

## What this says

- **Up to OL 80 the algorithm hardly matters.** With every ratio 1 sixteen voices take a sixteenth of the core at the most, and up to a quarter of it where a loop leads through several operators, in the algorithms 4 and 6.
- **Deep modulation** costs what it asks for. With every operator at the full level sixteen voices take a fifth of the core by most algorithms, and two fifths of it by those that stack four operators, 1, 2 and 18.
- **A loop through several operators** at the full level is another matter: its gain grows as the third power of the level in algorithm 4 and as the second in algorithm 6, and with it how suddenly the outputs turn. There a core plays three voices of algorithm 4 and twenty of algorithm 6.
- **Fast modulators** ask for work in proportion to their ratio where they are deep: a stack of four at COARSE 14 takes a third of the core at OL 80, and more than three cores at the full level. Such a signal's harmonics reach far into the megahertz, and sixteen voices of it can only be rendered offline.
- **A higher rate** costs little up to 192 kHz, as the laws are worked out as often at every rate ([MATH §11.1](math/11-output-integral.md)). Beyond it the band up to half the rate asks for more nodes and outputs than most patches do: at 768 kHz sixteen voices of moderate depth take a quarter of the core.
- **Short blocks.** The work comes in quanta of 0.4 to 0.8 ms, 32 samples at 44.1 and 48 kHz. A host whose blocks are shorter than that finds all of a quantum's work in one of them, and little in those between; `engine.quantum_s` makes them shorter for more work, or longer for less.
