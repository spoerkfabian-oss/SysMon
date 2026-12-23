//! Places rectangles so that their areas match the sizes ("squarified treemap").

use crate::filter::Shown;
use crate::tree::{Kind, NodeId};

/// A rectangle, in any unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    /// Left edge.
    pub x: f64,
    /// Upper edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Area {
    fn size(self) -> f64 {
        self.width * self.height
    }
}

/// Splits `area` between `sizes`. The result has the same order. Works best if the biggest size
/// comes first. A size of zero gives a rectangle without area.
pub fn layout(sizes: &[u64], area: Area) -> Vec<Area> {
    let total: f64 = sizes.iter().map(|size| *size as f64).sum();
    let nothing = Area {
        width: 0.0,
        height: 0.0,
        ..area
    };
    if total <= 0.0 || area.width <= 0.0 || area.height <= 0.0 || !area.size().is_finite() {
        return vec![nothing; sizes.len()];
    }
    let scale = area.size() / total;
    let mut result = Vec::with_capacity(sizes.len());
    let mut free = area;
    let mut rest = sizes;
    while !rest.is_empty() {
        let side = free.width.min(free.height);
        let count = row_length(rest, scale, side);
        let (row, after) = rest.split_at(count);
        let row_area: f64 = row.iter().map(|size| *size as f64 * scale).sum();
        let horizontal = free.width < free.height;
        let length = if horizontal { free.height } else { free.width };
        // Rounding must not leave a gap or go over the edge.
        let last = after.iter().all(|size| *size == 0);
        let depth = if last || side <= 0.0 {
            length
        } else {
            (row_area / side).min(length)
        };
        let mut offset = 0.0;
        for size in row {
            let part = if row_area > 0.0 {
                (*size as f64 * scale / row_area * side).min(side - offset)
            } else {
                0.0
            };
            let (x, y) = (free.x, free.y);
            result.push(if horizontal {
                Area {
                    x: x + offset,
                    y,
                    width: part,
                    height: depth,
                }
            } else {
                Area {
                    x,
                    y: y + offset,
                    width: depth,
                    height: part,
                }
            });
            offset += part;
        }
        if horizontal {
            free.y += depth;
            free.height -= depth;
        } else {
            free.x += depth;
            free.width -= depth;
        }
        rest = after;
    }
    result
}

/// How many of the first sizes fit best next to each other along `side`.
fn row_length(sizes: &[u64], scale: f64, side: f64) -> usize {
    let mut sum = 0.0;
    let mut biggest = 0.0f64;
    let mut smallest = f64::INFINITY;
    let mut best = f64::INFINITY;
    for (count, size) in sizes.iter().enumerate() {
        let size = *size as f64 * scale;
        if size <= 0.0 {
            // Only zeros can follow, if the sizes are sorted.
            return count.max(1);
        }
        sum += size;
        biggest = biggest.max(size);
        smallest = smallest.min(size);
        let worst = (side * side * biggest / (sum * sum)).max(sum * sum / (side * side * smallest));
        if worst > best {
            return count;
        }
        best = worst;
    }
    sizes.len()
}

/// One rectangle of the finished picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    /// The file or folder.
    pub node: NodeId,
    /// Where it is.
    pub area: Area,
    /// 0 for the content of the shown folder, 1 for the content of folders in it, and so on.
    pub depth: u32,
}

/// Rectangles smaller than this are left out. Limits their number and the depth.
const MIN_AREA: f64 = 12.0;
/// Folders smaller than this show no content.
const MIN_SIDE: f64 = 14.0;

/// The rectangles for the content of `folder`, down to the smallest that can be seen, with
/// folders before their content. Folders keep `header` free at the top and `border` around.
pub fn cells(shown: Shown, folder: NodeId, area: Area, header: f64, border: f64) -> Vec<Cell> {
    let mut cells = Vec::new();
    let mut open = vec![(folder, area, 0)];
    while let Some((folder, area, depth)) = open.pop() {
        let children = shown.children(folder);
        let total: u64 = children.iter().map(|child| shown.size(*child)).sum();
        if total == 0 {
            continue;
        }
        let visible =
            |child: &NodeId| shown.size(*child) as f64 / total as f64 * area.size() >= MIN_AREA;
        // The biggest come first.
        let count = children.iter().take_while(|child| visible(child)).count();
        let children = &children[..count];
        let mut sizes: Vec<_> = children.iter().map(|child| shown.size(*child)).collect();
        // Everything too small shares one empty place at the end.
        sizes.push(total - sizes.iter().sum::<u64>());
        for (node, area) in children.iter().copied().zip(layout(&sizes, area)) {
            cells.push(Cell { node, area, depth });
            let inner = Area {
                x: area.x + border,
                y: area.y + header,
                width: area.width - 2.0 * border,
                height: area.height - header - border,
            };
            let big_enough = inner.width >= MIN_SIDE && inner.height >= MIN_SIDE;
            if shown.tree().kind(node) == Kind::Folder && big_enough {
                open.push((node, inner, depth + 1));
            }
        }
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Entry, Tree, id};

    const AREA: Area = Area {
        x: 5.0,
        y: 7.0,
        width: 600.0,
        height: 400.0,
    };

    fn check(sizes: &[u64], area: Area) {
        let result = layout(sizes, area);
        let total: f64 = sizes.iter().map(|size| *size as f64).sum();
        assert_eq!(result.len(), sizes.len());
        for (part, size) in result.iter().zip(sizes) {
            let expected = *size as f64 / total * area.size();
            assert!((part.size() - expected).abs() < 0.01, "{part:?} {expected}");
            assert!(part.width >= 0.0 && part.height >= 0.0);
            assert!(part.x >= area.x - 1e-6 && part.y >= area.y - 1e-6);
            assert!(part.x + part.width <= area.x + area.width + 1e-6);
            assert!(part.y + part.height <= area.y + area.height + 1e-6);
        }
        for (i, a) in result.iter().enumerate() {
            for b in &result[i + 1..] {
                let wide = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
                let high = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
                assert!(wide < 1e-6 || high < 1e-6, "{a:?} covers {b:?}");
            }
        }
    }

    #[test]
    fn areas_match_the_sizes_without_overlap() {
        check(&[6, 6, 4, 3, 2, 2, 1], AREA);
        check(&[1], AREA);
        check(&[1, 2, 3, 1000, 5], AREA);
        check(&[5, 3, 0, 0], AREA);
        check(&[u64::MAX, u64::MAX, u64::MAX / 2], AREA);
        let many: Vec<u64> = (1..200).rev().map(|i| i * i).collect();
        check(&many, AREA);
        check(
            &many,
            Area {
                width: 3.0,
                height: 900.0,
                ..AREA
            },
        );
    }

    #[test]
    fn rectangles_are_not_long_and_thin() {
        for part in layout(&[10; 24], AREA) {
            assert!((part.width / part.height).max(part.height / part.width) < 2.0);
        }
    }

    #[test]
    fn empty_input_gives_no_broken_numbers() {
        assert!(layout(&[], AREA).is_empty());
        let flat = Area { width: 0.0, ..AREA };
        for part in layout(&[0, 0], AREA)
            .into_iter()
            .chain(layout(&[1, 2], flat))
        {
            assert_eq!(part.size(), 0.0);
        }
    }

    #[test]
    fn small_files_are_left_out_and_folders_contain_their_content() {
        let mut tree = Tree::new("/".into(), 0);
        let entry = |name: &str, kind, size| Entry::new(name.into(), kind, size);
        let top = vec![
            entry("folder", Kind::Folder, 0),
            entry("tiny", Kind::File, 1),
        ];
        let folder = id(tree.add_children(Tree::ROOT, top).unwrap().start);
        let file = tree.add_children(folder, vec![entry("file", Kind::File, 1_000_000)]);
        tree.finish();
        let cells = cells(Shown::new(&tree, None), Tree::ROOT, AREA, 16.0, 2.0);
        let nodes: Vec<_> = cells.iter().map(|cell| (cell.node, cell.depth)).collect();
        assert_eq!(nodes, [(folder, 0), (id(file.unwrap().start), 1)]);
        assert!(cells[1].area.y >= cells[0].area.y + 16.0);
    }
}
