// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The list that a graphics processor is given of a frame.

use crate::scene::{Kind, Rect, Shape};

/// Which of the three programs draws a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Program {
    /// Pixels of one colour.
    Solid,
    /// Masks.
    Mask,
    /// The formulas of every other kind.
    Formula,
}

impl Program {
    /// All of them, each at its own place.
    pub(crate) const ALL: [Self; 3] = [Self::Solid, Self::Mask, Self::Formula];

    /// Its place among them.
    #[expect(clippy::as_conversions, reason = "the enumeration's own order")]
    pub(crate) const fn place(self) -> usize {
        self as usize
    }

    fn of(shape: &Shape) -> Self {
        match shape.kind() {
            Kind::Solid => Self::Solid,
            Kind::Mask => Self::Mask,
            Kind::Box | Kind::Column | Kind::Line | Kind::Arc => Self::Formula,
        }
    }
}

/// Shapes one after another that one program draws in one call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) program: Program,
    pub(crate) first: u32,
    pub(crate) count: u32,
}

/// What a graphics processor is given of a frame: its shapes, cut to the parts of
/// the window that are drawn anew, and the runs of them that one program draws.
#[derive(Debug, Default)]
pub(crate) struct List {
    pub(crate) shapes: Vec<Shape>,
    pub(crate) runs: Vec<Run>,
}

impl List {
    /// Fills it for parts of the window that share no pixel. A mask that does not lie
    /// within so many words of the store is left out, as its program would read what
    /// is not there.
    pub(crate) fn fill(&mut self, shapes: &[Shape], words: usize, parts: &[Rect]) {
        self.shapes.clear();
        self.runs.clear();
        for shape in shapes {
            let (program, bounds) = (Program::of(shape), shape.bounds());
            for shape in parts.iter().filter_map(|part| cut(shape, bounds.within(*part))) {
                if program == Program::Mask && !is_stored(&shape, words) {
                    continue;
                }
                match self.runs.last_mut().filter(|run| run.program == program) {
                    Some(run) => run.count += 1,
                    None => self.runs.push(Run {
                        program,
                        first: u32::try_from(self.shapes.len()).unwrap_or(u32::MAX),
                        count: 1,
                    }),
                }
                self.shapes.push(shape);
            }
        }
    }
}

/// What of a shape lies within bounds, where anything does.
fn cut(shape: &Shape, bounds: Rect) -> Option<Shape> {
    (!bounds.is_empty()).then(|| {
        let mut cut = *shape;
        cut.bounds = bounds.sides();
        cut
    })
}

/// Whether a mask lies as far down as its bounds go within so many words of the store.
fn is_stored(mask: &Shape, words: usize) -> bool {
    let rows = f64::from(mask.bounds[3]) - mask.place()[1];
    let words = u32::try_from(words).unwrap_or(u32::MAX);
    rows.mul_add(f64::from(mask.form[0]), f64::from(mask.first)) <= f64::from(words)
}

#[cfg(test)]
mod tests {
    use super::{List, Program, Run};
    use crate::colour::Colour;
    use crate::outline::{Outline, Stripes};
    use crate::scene::{Masks, Rect, Scene, Shape};

    const WHITE: Colour = Colour([1.0; 4]);

    #[test]
    fn a_list_has_the_parts_alone_in_the_scenes_order_and_a_run_for_each_change_of_program() {
        let mut outline = Outline::default();
        outline.move_to([0.0, 0.0]);
        outline.line_to([4.0, 0.0]);
        outline.line_to([0.0, 4.0]);
        outline.close();
        let mut masks = Masks::default();
        let letter = masks.keep(&outline.mask([0.0; 2], Stripes::None));
        let mut scene = Scene::new(Rect::new(0, 0, 100, 100));
        scene.solid(Rect::new(0, 0, 100, 100), WHITE);
        scene.mask(letter, [8, 8], WHITE);
        scene.mask(letter, [60, 60], WHITE);
        scene.bar([10.5, 10.0, 12.0, 11.0], WHITE);
        scene.solid(Rect::new(20, 0, 30, 100), WHITE);
        let mut list = List::default();
        let parts = [Rect::new(0, 0, 10, 10), Rect::new(10, 5, 40, 20)];
        list.fill(scene.shapes(), masks.words().len(), &parts);
        let bounds: Vec<Rect> = list.shapes.iter().map(Shape::bounds).collect();
        assert_eq!(
            bounds,
            [
                Rect::new(0, 0, 10, 10),
                Rect::new(10, 5, 40, 20),
                Rect::new(8, 8, 10, 10),
                Rect::new(10, 8, 12, 12),
                Rect::new(11, 10, 12, 11),
                Rect::new(10, 10, 11, 11),
                Rect::new(20, 5, 30, 20),
            ]
        );
        let run = |program, first, count| Run { program, first, count };
        assert_eq!(
            list.runs,
            [
                run(Program::Solid, 0, 2),
                run(Program::Mask, 2, 2),
                run(Program::Solid, 4, 1),
                run(Program::Formula, 5, 1),
                run(Program::Solid, 6, 1),
            ]
        );
        // One word less than the letters take, and none of them is drawn; for the first of them that lie above.
        list.fill(scene.shapes(), masks.words().len() - 1, &[Rect::new(0, 0, 100, 100)]);
        assert!(list.runs.iter().all(|run| run.program != Program::Mask));
        list.fill(scene.shapes(), masks.words().len() - 1, &[Rect::new(0, 0, 100, 11)]);
        assert_eq!(list.runs.iter().filter(|run| run.program == Program::Mask).count(), 1);
        list.fill(scene.shapes(), masks.words().len(), &[]);
        assert!(list.shapes.is_empty() && list.runs.is_empty());
    }
}
