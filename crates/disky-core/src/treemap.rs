//! Squarified treemap layout.
//!
//! Only the current zoom level is laid out, to a limited depth, and tiles too
//! small to see are merged into one "small items" tile. So the UI receives a
//! few thousand rectangles at most, however many files the disk holds.

use crate::tree::{NONE, Tree};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Tile {
    /// The node drawn. For a "small items" tile, the folder they belong to.
    pub node: u32,
    pub rect: Rect,
    /// 0 for the direct children of the view.
    pub depth: u8,
    /// A folder drawn as a box with a title strip and its children inside.
    pub header: bool,
    /// The top-level child of the view this tile belongs to (used for colour).
    pub top: u32,
    /// Non-zero for a merged "small items" tile: how many items it holds.
    pub other: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// How many folder levels to nest.
    pub max_depth: u8,
    /// Items smaller than this many square pixels are merged.
    pub min_area: f32,
    pub max_tiles: usize,
    /// Height of a folder's title strip.
    pub header_h: f32,
    /// Padding inside a folder box.
    pub pad: f32,
    /// Gap between tiles.
    pub gap: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_depth: 3,
            min_area: 140.0,
            max_tiles: 1500,
            header_h: 18.0,
            pad: 3.0,
            gap: 3.0,
        }
    }
}

pub fn layout(tree: &Tree, view: u32, w: f32, h: f32, opt: &Options) -> Vec<Tile> {
    let mut out = Vec::new();
    if w >= 4.0 && h >= 4.0 && opt.max_depth > 0 {
        lay(
            tree,
            view,
            Rect {
                x: 0.0,
                y: 0.0,
                w,
                h,
            },
            0,
            NONE,
            opt,
            &mut out,
        );
    }
    out
}

fn lay(
    tree: &Tree,
    parent: u32,
    rect: Rect,
    depth: u8,
    top: u32,
    opt: &Options,
    out: &mut Vec<Tile>,
) {
    let kids = tree.sorted_children(parent);
    let total: u64 = kids.iter().map(|&k| tree.node(k).size).sum();
    if total == 0 || rect.w < 2.0 || rect.h < 2.0 {
        return;
    }
    let area = rect.w as f64 * rect.h as f64;

    let mut items: Vec<(u32, f64)> = Vec::new();
    let (mut rest, mut rest_n) = (0u64, 0u32);
    for &k in &kids {
        let s = tree.node(k).size;
        if s == 0 {
            continue;
        }
        let a = s as f64 / total as f64 * area;
        if a >= opt.min_area as f64 && out.len() + items.len() < opt.max_tiles {
            items.push((k, a));
        } else {
            rest += s;
            rest_n += 1;
        }
    }
    if rest_n > 0 && rest as f64 / total as f64 * area >= 16.0 {
        items.push((NONE, rest as f64 / total as f64 * area));
    }
    if items.is_empty() {
        return;
    }
    items.sort_by(|a, b| b.1.total_cmp(&a.1));

    // Fill the whole rectangle even when tiny items were dropped.
    let sum: f64 = items.iter().map(|i| i.1).sum();
    let scale = area / sum;
    for it in &mut items {
        it.1 *= scale;
    }

    let g = opt.gap / 2.0;
    for (&(node, _), r) in items.iter().zip(squarify(&items, rect)) {
        let r = Rect {
            x: r.x + g,
            y: r.y + g,
            w: r.w - opt.gap,
            h: r.h - opt.gap,
        };
        if r.w < 1.0 || r.h < 1.0 {
            continue;
        }
        if node == NONE {
            out.push(Tile {
                node: parent,
                rect: r,
                depth,
                header: false,
                top,
                other: rest_n,
            });
            continue;
        }
        let t = if depth == 0 { node } else { top };
        let n = tree.node(node);
        let nest = n.is_dir()
            && n.first_child != NONE
            && depth + 1 < opt.max_depth
            && r.w >= 44.0
            && r.h >= opt.header_h + 24.0
            && out.len() < opt.max_tiles;
        if nest {
            out.push(Tile {
                node,
                rect: r,
                depth,
                header: true,
                top: t,
                other: 0,
            });
            let inset = opt.pad - g;
            let inner = Rect {
                x: r.x + inset,
                y: r.y + opt.header_h - g,
                w: r.w - 2.0 * inset,
                h: r.h - opt.header_h - inset + g,
            };
            lay(tree, node, inner, depth + 1, t, opt, out);
        } else {
            out.push(Tile {
                node,
                rect: r,
                depth,
                header: false,
                top: t,
                other: 0,
            });
        }
    }
}

/// Classic squarified layout (Bruls, Huizing, van Wijk). `items` must be
/// sorted largest first and their areas must add up to the rectangle's area.
pub fn squarify(items: &[(u32, f64)], mut r: Rect) -> Vec<Rect> {
    let mut out = Vec::with_capacity(items.len());
    let mut i = 0;
    while i < items.len() {
        let short = r.w.min(r.h) as f64;
        if short <= 0.0 {
            out.resize(
                items.len(),
                Rect {
                    x: r.x,
                    y: r.y,
                    w: 0.0,
                    h: 0.0,
                },
            );
            break;
        }
        let mut end = i + 1;
        let mut sum = items[i].1;
        let mut best = worst(items[i].1, items[i].1, sum, short);
        while end < items.len() {
            let s = sum + items[end].1;
            let w = worst(items[i].1, items[end].1, s, short);
            if w > best {
                break;
            }
            best = w;
            sum = s;
            end += 1;
        }
        if r.w >= r.h {
            // A column along the left edge.
            let cw = (sum / r.h as f64) as f32;
            let mut y = r.y;
            for it in &items[i..end] {
                let h = (it.1 / cw as f64) as f32;
                out.push(Rect {
                    x: r.x,
                    y,
                    w: cw,
                    h,
                });
                y += h;
            }
            r.x += cw;
            r.w -= cw;
        } else {
            // A row along the top edge.
            let rh = (sum / r.w as f64) as f32;
            let mut x = r.x;
            for it in &items[i..end] {
                let w = (it.1 / rh as f64) as f32;
                out.push(Rect {
                    x,
                    y: r.y,
                    w,
                    h: rh,
                });
                x += w;
            }
            r.y += rh;
            r.h -= rh;
        }
        i = end;
    }
    out
}

/// Worst aspect ratio in a row, given its largest and smallest item.
fn worst(max: f64, min: f64, sum: f64, short: f64) -> f64 {
    let s2 = short * short;
    let sum2 = sum * sum;
    (s2 * max / sum2).max(sum2 / (s2 * min))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::ROOT;

    #[test]
    fn tiles_fill_the_area_without_overlap() {
        let items = vec![
            (0, 6.0),
            (1, 6.0),
            (2, 4.0),
            (3, 3.0),
            (4, 2.0),
            (5, 2.0),
            (6, 1.0),
        ];
        let rects = squarify(
            &items,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 6.0,
                h: 4.0,
            },
        );
        let total: f32 = rects.iter().map(|r| r.w * r.h).sum();
        assert!((total - 24.0).abs() < 0.01);
        for (a, r) in items.iter().zip(&rects) {
            assert!((r.w * r.h - a.1 as f32).abs() < 0.01);
        }
    }

    #[test]
    fn nests_folders() {
        let mut t = Tree::new("C:");
        let u = t.add(ROOT, "Users", true, 0, 0, 0);
        for i in 0..5 {
            t.add(u, &format!("f{i}"), false, 1000 * (i + 1), 0, 0);
        }
        t.add(ROOT, "big.bin", false, 9000, 0, 0);
        t.finish();
        let tiles = layout(&t, ROOT, 800.0, 600.0, &Options::default());
        assert!(tiles.iter().any(|x| x.header && x.node == u));
        assert_eq!(tiles.iter().filter(|x| !x.header).count(), 6);
    }
}
