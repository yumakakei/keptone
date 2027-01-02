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

The numbers are shares of one core's time in per cent, 100 being a core that does nothing else. They were measured on a performance core of an Intel Core i7-1360P of up to 5.0 GHz, the machine otherwise at rest, under CachyOS with Linux 7.4, on 2026-12-30, by `keptone-tools bench` ([DESIGN §11.8](DESIGN.md)) as Rust 1.101.0 builds it for x86-64-v3 in the profile that the plugins have ([DESIGN §13.1](DESIGN.md)): 16 notes that are held, two keys apart from key 40 to key 70, 82 to 466 Hz, in blocks of 512 samples, on one thread, each block's time the least of nine.

## By algorithm and depth

At 48 kHz, by `cargo run --profile dist -p keptone-tools -- bench --table --rounds 9 --seconds 0.5`. The patch is VOICE INIT with the algorithm of the line and every operator at the OUTPUT LEVEL (OL) and the FEEDBACK (FB) of the column; COARSE is the ratio of the operators that modulate others, that of the carriers being 1. An operator at OL 60 turns the phase of the one that it modulates by 0.07 of a turn at the most, at 70 by 0.16, at 80 by 0.39, at 90 by 0.92 and at 99 by 2.

| Algorithm | COARSE | OL 60, FB 4 | OL 70, FB 4 | OL 80, FB 4 | OL 90, FB 5 | OL 99, FB 0 | OL 99, FB 7 |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 1 | 7 | 8 | 9 | 17 | 30 | 46 |
| 2 | 1 | 7 | 8 | 9 | 17 | 30 | 43 |
| 3 | 1 | 8 | 8 | 8 | 14 | 11 | 27 |
| 4 | 1 | 12 | 14 | 32 | 99 | 11 | 584 |
| 5 | 1 | 8 | 8 | 8 | 13 | 7 | 21 |
| 6 | 1 | 11 | 12 | 15 | 29 | 7 | 78 |
| 7 | 1 | 8 | 8 | 8 | 14 | 11 | 25 |
| 8 | 1 | 8 | 8 | 8 | 14 | 11 | 24 |
| 9 | 1 | 8 | 8 | 8 | 14 | 11 | 24 |
| 10 | 1 | 8 | 8 | 8 | 14 | 11 | 24 |
| 11 | 1 | 8 | 8 | 8 | 14 | 11 | 24 |
| 12 | 1 | 8 | 8 | 8 | 13 | 8 | 21 |
| 13 | 1 | 8 | 8 | 8 | 13 | 8 | 22 |
| 14 | 1 | 8 | 8 | 9 | 14 | 12 | 27 |
| 15 | 1 | 8 | 8 | 9 | 14 | 12 | 25 |
| 16 | 1 | 8 | 8 | 8 | 14 | 12 | 28 |
| 17 | 1 | 8 | 8 | 9 | 14 | 12 | 25 |
| 18 | 1 | 8 | 8 | 10 | 17 | 37 | 51 |
| 19 | 1 | 8 | 8 | 8 | 14 | 10 | 24 |
| 20 | 1 | 8 | 8 | 8 | 13 | 8 | 21 |
| 21 | 1 | 8 | 8 | 8 | 13 | 7 | 21 |
| 22 | 1 | 8 | 8 | 8 | 13 | 7 | 22 |
| 23 | 1 | 8 | 8 | 8 | 13 | 7 | 22 |
| 24 | 1 | 8 | 8 | 8 | 13 | 7 | 22 |
| 25 | 1 | 8 | 8 | 8 | 13 | 7 | 22 |
| 26 | 1 | 8 | 8 | 8 | 13 | 8 | 22 |
| 27 | 1 | 8 | 8 | 8 | 13 | 8 | 21 |
| 28 | 1 | 8 | 8 | 8 | 14 | 11 | 24 |
| 29 | 1 | 8 | 8 | 8 | 13 | 7 | 21 |
| 30 | 1 | 8 | 8 | 8 | 14 | 11 | 24 |
| 31 | 1 | 8 | 8 | 8 | 13 | 7 | 21 |
| 32 | 1 | 8 | 8 | 8 | 13 | 7 | 19 |
| 1 | 3 | 8 | 9 | 13 | 37 | 73 | 112 |
| 1 | 7 | 9 | 10 | 21 | 73 | 153 | 235 |
| 1 | 14 | 10 | 15 | 36 | 133 | 290 | 444 |
| 1 | 31 | 15 | 28 | 72 | 274 | 624 | 932 |
| 5 | 3 | 8 | 8 | 8 | 20 | 8 | 30 |
| 5 | 7 | 9 | 9 | 9 | 34 | 10 | 48 |
| 5 | 14 | 9 | 9 | 11 | 58 | 12 | 75 |
| 5 | 31 | 10 | 12 | 16 | 113 | 17 | 132 |

## By the host's rate

The same with `--rate R`, for four of the table's patches, every COARSE being 1:

| Rate, kHz | Algorithm 5, OL 80, FB 4 | Algorithm 5, OL 99, FB 7 | Algorithm 1, OL 99, FB 7 | Algorithm 4, OL 80, FB 4 |
| ---: | ---: | ---: | ---: | ---: |
| 44.1 | 7 | 20 | 46 | 31 |
| 48 | 7 | 21 | 47 | 32 |
| 88.2 | 8 | 21 | 48 | 32 |
| 96 | 9 | 23 | 48 | 33 |
| 176.4 | 10 | 24 | 50 | 34 |
| 192 | 11 | 25 | 52 | 35 |
| 384 | 19 | 34 | 57 | 40 |
| 768 | 34 | 51 | 104 | 53 |

## What this says

- **Up to OL 80 the algorithm hardly matters.** With every ratio 1 sixteen voices take a tenth of the core at the most, and up to a third of it where a loop leads through several operators, in the algorithms 4 and 6.
- **Deep modulation** costs what it asks for. With every operator at the full level sixteen voices take a quarter of the core by most algorithms, and half of it by those that stack four operators, 1, 2 and 18.
- **A loop through several operators** at the full level is another matter: its gain grows as the third power of the level in algorithm 4 and as the second in algorithm 6, and with it how suddenly the outputs turn. There a core plays two voices of algorithm 4 and twenty of algorithm 6.
- **Fast modulators** ask for work in proportion to their ratio where they are deep: a stack of four at COARSE 14 takes a third of the core at OL 80, and more than four cores at the full level. Such a signal's harmonics reach far into the megahertz, and sixteen voices of it can only be rendered offline.
- **A higher rate** costs little up to 192 kHz, as the laws are worked out as often at every rate ([MATH §11.1](math/11-output-integral.md)). Beyond it the band up to half the rate asks for more nodes and outputs than most patches do: at 768 kHz sixteen voices of moderate depth take a third of the core.
- **Short blocks.** The work comes in quanta of 0.4 to 0.8 ms, 32 samples at 44.1 and 48 kHz. A host whose blocks are shorter than that finds all of a quantum's work in one of them, and little in those between; `engine.quantum_s` makes them shorter for more work, or longer for less.
