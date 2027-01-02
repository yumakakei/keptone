// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The formula of each kind of shape against the exact area of what it stands for
//! within each pixel (docs/DESIGN.md §8.3): boxes with their borders, meters'
//! ends, what lies between two lines, lines with their turns, and what a pen
//! covers along a function.

#[path = "common/polygon.rs"]
mod polygon;
#[path = "common/random.rs"]
mod random;

use keptone_render::colour::Colour;
use keptone_render::cpu::given;
use keptone_render::outline::{Outline, Stripes};
use keptone_render::scene::{Masks, Rect, Scene};
use polygon::Polygon;
use random::Random;
use std::f64::consts::FRAC_PI_2;

const WHITE: Colour = Colour([1.0; 4]);
const RED: Colour = Colour([1.0, 0.0, 0.0, 1.0]);
const GREEN: Colour = Colour([0.0, 1.0, 0.0, 1.0]);

fn real(count: usize) -> f64 {
    f64::from(u32::try_from(count).unwrap())
}

fn whole(random: &mut Random, from: i32, to: i32) -> i32 {
    from + i32::try_from(random.below(u64::try_from(to - from + 1).unwrap())).unwrap()
}

/// Points along an arc, both its ends among them.
fn arc(middle: [f64; 2], radius: f64, from: f64, turn: f64) -> Vec<[f64; 2]> {
    let point = |n: usize| {
        let angle = turn.mul_add(real(n) / 512.0, from);
        [
            radius.mul_add(angle.cos(), middle[0]),
            radius.mul_add(angle.sin(), middle[1]),
        ]
    };
    (0..=512).map(point).collect()
}

/// A box with round corners as a polygon.
fn rounded(rect: Rect, inset: f64, radius: f64) -> Polygon {
    let [left, top] = [rect.left, rect.top].map(|side| f64::from(side) + inset + radius);
    let [right, bottom] = [rect.right, rect.bottom].map(|side| f64::from(side) - inset - radius);
    let corners = [
        ([left, top], 2.0),
        ([right, top], 3.0),
        ([right, bottom], 0.0),
        ([left, bottom], 1.0),
    ];
    let along = |(middle, turns)| arc(middle, radius, turns * FRAC_PI_2, FRAC_PI_2);
    Polygon::new(corners.into_iter().flat_map(along).collect())
}

/// The red and the green light that all shapes of a scene give a pixel together: the
/// shares of it that white covers, or red and green, each of which hides as much.
fn drawn(scene: &Scene, x: i32, y: i32) -> [f64; 2] {
    let pixel = Rect::new(x, y, x + 1, y + 1);
    let mut sum = [0.0; 2];
    for shape in scene
        .shapes()
        .iter()
        .filter(|shape| !shape.bounds().within(pixel).is_empty())
    {
        let given = given(shape, &[], x, y);
        let [red, green, blue] = given.light;
        assert!(
            given
                .hidden
                .iter()
                .all(|hidden| (hidden - (red + green - blue)).abs() < 1e-6),
            "{given:?}"
        );
        sum = [sum[0] + red, sum[1] + green];
    }
    sum
}

fn furthest(worst: &mut f64, apart: f64) {
    if apart.abs() > *worst {
        *worst = apart.abs();
    }
}

#[test]
fn a_box_covers_what_its_round_corners_leave() {
    let mut random = Random(0x626f_7865);
    // The furthest by the lesser of the two radii: below 1.5, below 2, below 4, and from there on.
    let mut worst = [0.0f64; 4];
    for n in 0..400 {
        let (left, top) = (whole(&mut random, -5, 5), whole(&mut random, -5, 5));
        let (wide, high) = (whole(&mut random, 3, 40), whole(&mut random, 3, 40));
        let rect = Rect::new(left, top, left + wide, top + high);
        let most = 0.5 * f64::from(wide.min(high));
        let radius = if n % 8 == 0 {
            most
        } else {
            random.between(0.0, 1.0) * most
        };
        // A border that leaves nothing within it, or what is two pixels wide and high at the least.
        let border = whole(&mut random, 0, 4);
        let border = if wide.min(high) - 2 * border == 1 {
            border - 1
        } else {
            border
        };
        let mut scene = Scene::new(Rect::new(-100, -100, 100, 100));
        scene.rounded(rect, radius, border, RED, GREEN);
        let border = f64::from(border);
        let inner = if radius > border { radius - border } else { 0.0 };
        // A border that leaves nothing within it covers all of the box.
        let some = if border < most { 1.0 } else { 0.0 };
        let (outside, inside) = (rounded(rect, 0.0, radius), rounded(rect, some * border, inner));
        let class = |radius: f64| [1.5, 2.0, 4.0].iter().filter(|least| radius >= **least).count();
        for y in top - 1..=top + high {
            for x in left - 1..=left + wide {
                let pixel = [f64::from(x), f64::from(y)];
                let (outer, held) = (outside.share(pixel), some * inside.share(pixel));
                let [fill, line] = drawn(&scene, x, y);
                furthest(&mut worst[class(radius)], fill + line - outer);
                furthest(&mut worst[class(inner)], fill - held);
            }
        }
    }
    println!("boxes by their radius, below 1.5, 2, 4 and above: {worst:.5?}");
    for (worst, bound) in worst.into_iter().zip([0.001, 0.0002, 3e-5, 3e-5]) {
        assert!(worst <= bound, "{worst} beyond {bound}");
    }
}

#[test]
fn a_bar_and_what_lies_between_two_lines_are_covered_exactly() {
    let mut random = Random(0x6c69_6e65);
    // The furthest for bars, and between lines, whose heights are held to a part in 65535 of what a column takes.
    let (mut worst, mut between) = (0.0, 0.0);
    for _ in 0..300 {
        let mut scene = Scene::new(Rect::new(-100, -100, 100, 100));
        let (left, top) = (random.between(-9.0, 9.0), random.between(-9.0, 9.0));
        let sides = [
            left,
            top,
            left + random.between(0.0, 9.0),
            top + random.between(0.0, 9.0),
        ];
        scene.bar(sides, WHITE);
        let [left, top, right, bottom] = sides;
        let polygon = Polygon::new(vec![[left, top], [right, top], [right, bottom], [left, bottom]]);
        for (y, x) in (-10..20).flat_map(|y| (-10..20).map(move |x| (y, x))) {
            let exact = polygon.share([f64::from(x), f64::from(y)]);
            furthest(&mut worst, drawn(&scene, x, y)[0] - exact);
        }
        // Lines that rise and fall by up to thirty pixels an eighth of a column.
        let steep = [0.1, 3.0, 30.0][random.below(3)];
        let mut heights = |base: f64| {
            (0..65)
                .map(|_| base + random.between(-steep, steep))
                .collect::<Vec<f64>>()
        };
        let (upper, lower) = (heights(-steep), heights(steep + 2.0));
        let mut scene = Scene::new(Rect::new(-100, -100, 100, 100));
        scene.between(-4, &upper, &lower, WHITE);
        for (column, x) in (-4..4).enumerate() {
            let eighths: Vec<Polygon> = (0..8)
                .map(|n| {
                    let (from, k) = (real(n).mul_add(0.125, f64::from(x)), 8 * column + n);
                    let to = from + 0.125;
                    let above = [[from, upper[k]], [to, upper[k + 1]]];
                    Polygon::new([above, [[to, lower[k + 1]], [from, lower[k]]]].concat())
                })
                .collect();
            for y in -70..70 {
                let share = |polygon: &Polygon| polygon.share([f64::from(x), f64::from(y)]);
                let exact: f64 = eighths.iter().map(share).sum();
                furthest(&mut between, drawn(&scene, x, y)[0] - exact);
            }
        }
    }
    println!("the furthest from the exact share: {worst:.7} for bars, {between:.7} between lines");
    assert!(worst <= 1e-5 && between <= 5e-4, "{worst}, {between}");
}

/// The line that a route draws as a polygon: along its left side, and back along its
/// right one, its turns in many points.
fn line(points: &[[f64; 2]], radius: f64, half: f64) -> Vec<[f64; 2]> {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let way = |n: usize| {
        let (x, y) = (points[n + 1][0] - points[n][0], points[n + 1][1] - points[n][1]);
        let long = x.hypot(y);
        ([x / long, y / long], long)
    };
    let mut both = |[x, y]: [f64; 2], [across, down]: [f64; 2]| {
        left.push([half.mul_add(down, x), half.mul_add(-across, y)]);
        right.push([half.mul_add(-down, x), half.mul_add(across, y)]);
    };
    both(points[0], way(0).0);
    for (n, point) in points.iter().enumerate().take(points.len() - 1).skip(1) {
        let ((before, _), (after, _)) = (way(n - 1), way(n));
        let turn = before[0]
            .mul_add(after[1], -(before[1] * after[0]))
            .atan2(before[0].mul_add(after[0], before[1] * after[1]));
        let reach = radius * (0.5 * turn.abs()).tan();
        let begin = [reach.mul_add(-before[0], point[0]), reach.mul_add(-before[1], point[1])];
        let normal = [-before[1] * turn.signum(), before[0] * turn.signum()];
        let middle = [radius.mul_add(normal[0], begin[0]), radius.mul_add(normal[1], begin[1])];
        for k in 0..=128 {
            let angle = turn * real(k) / 128.0;
            let turned = |[x, y]: [f64; 2]| [x * angle.cos() - y * angle.sin(), x * angle.sin() + y * angle.cos()];
            let out = turned(normal.map(|n| -n));
            both(
                [radius.mul_add(out[0], middle[0]), radius.mul_add(out[1], middle[1])],
                turned(before),
            );
        }
    }
    both(points[points.len() - 1], way(points.len() - 2).0);
    right.reverse();
    left.extend(right);
    left
}

#[test]
fn a_route_covers_a_line_with_round_turns_and_each_pixel_once() {
    let mut random = Random(0x726f_7574);
    // The furthest by the turn's radius less half the width: below 1.5, below 4, below 10, and from there on.
    let mut worst = [0.0f64; 4];
    for n in 0..200 {
        let half = 0.5 * random.between(1.0, 4.0);
        let radius = random.between(half + 1.5, 16.0);
        // Two or three turns by up to 120 degrees, a way long enough for both its turns between them.
        let mut angle = random.between(0.0, 6.2);
        let mut points = vec![[random.between(-9.0, 9.0), random.between(-9.0, 9.0)]];
        for _ in 0..3 + n % 2 {
            let long = random.between(2.0, 2.5) * radius * 1.75;
            let [x, y] = points[points.len() - 1];
            points.push([long.mul_add(angle.cos(), x), long.mul_add(angle.sin(), y)]);
            angle += random.between(-2.0, 2.0);
        }
        let mut scene = Scene::new(Rect::new(-1000, -1000, 1000, 1000));
        // A radius that is too small is taken for the least.
        let asked = if radius < half + 2.5 { 0.0 } else { radius };
        let radius = if asked > 0.0 { radius } else { half + 1.5 };
        scene.route(&points, asked, 2.0 * half, WHITE);
        let polygon = Polygon::new(line(&points, radius, half));
        // A line that crosses itself covers what it shares twice, and its polygon too.
        let every = scene.shapes().iter().map(keptone_render::scene::Shape::bounds);
        let around = every.reduce(|a, b| {
            Rect::new(
                a.left.min(b.left),
                a.top.min(b.top),
                a.right.max(b.right),
                a.bottom.max(b.bottom),
            )
        });
        let around = around.unwrap();
        let class = [1.5, 4.0, 10.0].iter().filter(|least| radius - half >= **least).count();
        for (y, x) in (around.top..around.bottom).flat_map(|y| (around.left..around.right).map(move |x| (y, x))) {
            let exact = polygon.share([f64::from(x), f64::from(y)]).abs();
            furthest(&mut worst[class], drawn(&scene, x, y)[0] - exact);
        }
    }
    println!("routes by their turns' inner radius, below 1.5, 4, 10 and above: {worst:.5?}");
    for (worst, bound) in worst.into_iter().zip([0.0, 0.05, 0.03, 0.03]) {
        assert!(worst <= bound, "{worst} beyond {bound}");
    }
}

#[test]
fn turns_share_a_way_that_is_too_short_for_both() {
    let mut random = Random(0x7368_6f72);
    for _ in 0..50 {
        let width = random.between(1.0, 3.0);
        let [first, middle, last] = [30.0, random.between(7.0, 12.0), 30.0];
        let points = [[0.0, 0.0], [first, 0.0], [first, middle], [first + last, middle]];
        let mut scene = Scene::new(Rect::new(-100, -100, 200, 200));
        scene.route(&points, 20.0, width, WHITE);
        let shares = (-20..40)
            .flat_map(|y| (-20..80).map(move |x| (x, y)))
            .map(|(x, y)| drawn(&scene, x, y)[0]);
        let shares: Vec<f64> = shares.collect();
        assert!(
            shares.iter().all(|share| *share <= 1.0 + 1e-6),
            "a pixel is covered twice"
        );
        // Each turn is a quarter of a circle of half the middle way for its radius.
        let length = first + last - middle + FRAC_PI_2 * middle;
        let area: f64 = shares.iter().sum();
        assert!(
            (area / (width * length) - 1.0).abs() < 0.005,
            "{area} for {}",
            width * length
        );
    }
}

#[test]
fn nothing_lies_beyond_a_clip_and_what_comes_after_it_is_whole() {
    let mut scene = Scene::new(Rect::new(0, 0, 90, 80));
    let every = Rect::new(-10, -10, 200, 200);
    scene.within(Rect::new(10, 20, 60, 70), |scene| {
        scene.within(Rect::new(30, 5, 80, 40), |scene| scene.solid(every, WHITE));
        scene.solid(every, WHITE);
        scene.within(Rect::new(70, 5, 80, 40), |scene| scene.solid(every, WHITE));
    });
    scene.solid(every, WHITE);
    let bounds: Vec<Rect> = scene
        .shapes()
        .iter()
        .map(keptone_render::scene::Shape::bounds)
        .collect();
    let expected = [
        Rect::new(30, 20, 60, 40),
        Rect::new(10, 20, 60, 70),
        Rect::new(0, 0, 90, 80),
    ];
    assert_eq!(bounds, expected);
}

#[test]
fn a_plot_covers_what_a_round_pen_does() {
    let mut random = Random(0x706c_6f74);
    // The furthest for waves, and for lines that turn at random by how steep they are.
    let mut worst = [0.0f64; 4];
    for n in 0..80 {
        let half = 0.5 * random.between(1.0, 4.0);
        let mut points = Vec::new();
        let mut x = 0.0;
        if n % 4 == 0 {
            // A wave of 5 to 40 pixels and its third harmonic, by four points a pixel.
            let (long, phase) = (random.between(5.0, 40.0), random.between(0.0, 6.0));
            while x < 16.0 {
                let turn = phase + x * std::f64::consts::TAU / long;
                points.push([x, 12.0f64.mul_add(turn.sin(), 6.0 * (3.0 * turn).sin())]);
                x += 0.25;
            }
        } else {
            // Points a fifth of a pixel to four pixels apart.
            let steep = [0.5, 3.0, 20.0][n % 4 - 1];
            while x < 12.0 {
                points.push([x, random.between(-steep, steep)]);
                x += random.between(0.2, if n % 2 == 0 { 1.5 } else { 4.0 });
            }
        }
        let last = points[points.len() - 1][0];
        let mut scene = Scene::new(Rect::new(-100, -100, 100, 100));
        scene.plot(&points, 2.0 * half, WHITE);
        // The line in many points, and at many places of each column how far the pen reaches.
        let line = |x: f64| {
            let k = points.partition_point(|point| point[0] <= x).clamp(1, points.len() - 1);
            let ([from, first], [to, second]) = (points[k - 1], points[k]);
            (second - first).mul_add((x - from) / (to - from), first)
        };
        let places: Vec<[f64; 2]> = (0..=2000)
            .map(|k| last * real(k) / 2000.0)
            .map(|x| [x, line(x)])
            .collect();
        for x in -3..20 {
            let mut covers = vec![0.0; 60];
            for k in 0..64 {
                let at = f64::from(x) + (real(k) + 0.5) / 64.0;
                let (mut upper, mut lower) = (f64::MAX, f64::MIN);
                let first = places.partition_point(|place| place[0] < at - half);
                for [place, height] in places[first..].iter().take_while(|place| place[0] <= at + half) {
                    let inside = half.mul_add(half, -((place - at) * (place - at)));
                    if inside >= 0.0 {
                        let reach = inside.sqrt();
                        upper = if height - reach < upper { height - reach } else { upper };
                        lower = if height + reach > lower { height + reach } else { lower };
                    }
                }
                if upper > lower {
                    continue;
                }
                for (row, cover) in covers.iter_mut().enumerate() {
                    let top = real(row) - 30.0;
                    *cover += ((lower - top).clamp(0.0, 1.0) - (upper - top).clamp(0.0, 1.0)) / 64.0;
                }
            }
            for (row, cover) in covers.iter().enumerate() {
                let y = i32::try_from(row).unwrap() - 30;
                furthest(&mut worst[n % 4], drawn(&scene, x, y)[0] - cover);
            }
        }
    }
    println!("waves, and turns at random by how steep they are: {worst:.4?}");
    for (worst, bound) in worst.into_iter().zip([0.05, 0.03, 0.05, 0.1]) {
        assert!(worst <= bound, "{worst} beyond {bound}");
    }
}

#[test]
fn a_mask_lies_where_it_is_put_each_channel_by_its_stripe() {
    let mut random = Random(0x7075_7400);
    let mut masks = Masks::default();
    for _ in 0..20 {
        let mut outline = Outline::default();
        outline.move_to([random.between(-9.0, 9.0), random.between(-9.0, 9.0)]);
        for _ in 0..3 {
            outline.line_to([random.between(-9.0, 9.0), random.between(-9.0, 9.0)]);
        }
        outline.close();
        let mask = outline.mask([0.0; 2], Stripes::Rgb);
        let placed = masks.keep(&mask);
        let at = [whole(&mut random, 0, 40), whole(&mut random, 0, 40)];
        let clip = Rect::new(at[0] - 6, at[1] - 4, at[0] + 3, at[1] + 7);
        let mut scene = Scene::new(clip);
        scene.mask(placed, at, Colour([0.5, 0.25, 0.125, 0.5]));
        let height = mask.pixels.len() / mask.width;
        for (y, x) in (0..50).flat_map(|y| (0..50).map(move |x| (y, x))) {
            let [column, row] = [x - at[0] - mask.left, y - at[1] - mask.top].map(usize::try_from);
            let within = !clip.within(Rect::new(x, y, x + 1, y + 1)).is_empty();
            let word = match (column, row) {
                (Ok(column), Ok(row)) if within && column < mask.width && row < height => {
                    mask.pixels[row * mask.width + column]
                }
                _ => 0,
            };
            let on = scene.shapes().iter().find(|shape| {
                let pixel = Rect::new(x, y, x + 1, y + 1);
                shape.bounds().within(pixel) == pixel
            });
            let given = on.map_or_default(|shape| given(shape, masks.words(), x, y));
            let shares = [0, 10, 20].map(|shift| f64::from(word >> shift & 1023) / 1023.0);
            for (n, light) in [0.5, 0.25, 0.125].into_iter().enumerate() {
                assert!(
                    (given.light[n] - light * shares[n]).abs() < 1e-12,
                    "{x}, {y}: {given:?}, {shares:?}"
                );
                assert!((given.hidden[n] - 0.5 * shares[n]).abs() < 1e-12);
            }
        }
    }
}
