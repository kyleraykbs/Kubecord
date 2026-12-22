//! How several pictures in one message are arranged: a mosaic that follows
//! the pictures' own shapes instead of a fixed grid. Every arrangement of
//! full-width blocks is considered: rows of one to five, and one large
//! picture beside a stack of two or three. The one that crops least and
//! shares the room most evenly wins. No interface code, so every platform
//! draws the same mosaic.

/// Room between tiles.
pub const GAP: i32 = 4;
/// The most pictures side by side.
const MOST_ACROSS: usize = 5;
/// A tile narrower or shorter than this is hard to make out (or click).
const LEAST_SIDE: f64 = 72.0;
/// The tallest a block gets, as a share of the mosaic's width.
const TALLEST: f64 = 0.85;

/// Where one picture goes. Pictures fill their tile, cropped to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tile {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    /// So many pictures side by side.
    Row(usize),
    /// The first picture large on the left, so many stacked on its right.
    LargeFirst(usize),
    /// So many stacked on the left, the last picture large on their right.
    LargeLast(usize),
}

impl Block {
    fn len(self) -> usize {
        match self {
            Self::Row(count) => count,
            Self::LargeFirst(stack) | Self::LargeLast(stack) => stack + 1,
        }
    }
}

/// A picture's width over its height, within what a tile can show of it
/// (a very long screenshot is cropped rather than drawn as a sliver).
fn shape((width, height): (u32, u32)) -> f64 {
    (f64::from(width.max(1)) / f64::from(height.max(1))).clamp(0.5, 2.6)
}

/// The mosaic for pictures of these sizes, `width` wide: a tile for each,
/// in order, and the height of the whole.
pub fn arrange(sizes: &[(u32, u32)], width: i32) -> (Vec<Tile>, i32) {
    let count = sizes.len();
    let width = width.max(1);
    if count == 0 {
        return (Vec::new(), 0);
    }
    let shapes: Vec<f64> = sizes.iter().copied().map(shape).collect();
    // The room each picture would have in a mosaic of a comfortable height:
    // a few make a wide picture, many a square or taller one.
    let room = f64::from(width);
    let comfortable = room * (0.34 + 0.08 * count as f64).min(1.2);
    let share = room * comfortable / count as f64;

    // The best arrangement of the first `n` pictures: its cost, its last
    // block and that block's tiles (measured from the block's top).
    let mut best: Vec<Option<(f64, Block, Vec<Tile>)>> = vec![None; count + 1];
    for end in 1..=count {
        let rows = (1..=MOST_ACROSS).map(Block::Row);
        let large = [2, 3].into_iter().flat_map(|stack| [Block::LargeFirst(stack), Block::LargeLast(stack)]);
        for block in rows.chain(large).filter(|block| block.len() <= end) {
            let start = end - block.len();
            let before = match &best[start] {
                _ if start == 0 => 0.0,
                Some((cost, ..)) => *cost,
                None => continue,
            };
            let shapes = &shapes[start..end];
            let Some(tiles) = place(block, shapes, width) else {
                continue;
            };
            let cost = before + cost(&tiles, shapes, share);
            if best[end].as_ref().is_none_or(|(least, ..)| cost < *least) {
                best[end] = Some((cost, block, tiles));
            }
        }
    }

    // Back from the last block to the first, then down the page.
    let mut blocks = Vec::new();
    let mut end = count;
    while end > 0 {
        let Some((_, block, tiles)) = best[end].take() else {
            break;
        };
        end -= block.len();
        blocks.push(tiles);
    }
    let mut placed = Vec::with_capacity(count);
    let mut top = 0;
    for tiles in blocks.into_iter().rev() {
        let height = tiles.iter().map(|tile| tile.y + tile.height).max().unwrap_or(0);
        placed.extend(tiles.into_iter().map(|tile| Tile { y: tile.y + top, ..tile }));
        top += height + GAP;
    }
    (placed, top - GAP)
}

/// How far a block is from ideal: what it crops, tiles much larger or
/// smaller than their share, and tiles too small to be of use.
fn cost(tiles: &[Tile], shapes: &[f64], share: f64) -> f64 {
    tiles
        .iter()
        .zip(shapes)
        .map(|(tile, shape)| {
            let (width, height) = (f64::from(tile.width), f64::from(tile.height));
            let crop = (width / height / shape).ln();
            let size = (width * height / share).ln();
            let small = (LEAST_SIDE / width.min(height)).ln().max(0.0);
            // Too large is worse than too small: it pushes the chat away.
            let uneven = if size > 0.0 { 1.2 } else { 0.5 };
            4.0 * crop * crop + uneven * size * size + 20.0 * small
        })
        .sum()
}

/// A block's tiles, `width` across in all; `None` when they do not fit.
fn place(block: Block, shapes: &[f64], width: i32) -> Option<Vec<Tile>> {
    let room = f64::from(width);
    let gap = f64::from(GAP);
    let limit = |height: f64| (height.min(room * TALLEST).round() as i32).max(1);
    match block {
        Block::Row(count) => {
            let across = width - GAP * (count as i32 - 1);
            let total: f64 = shapes.iter().sum();
            let height = limit(f64::from(across) / total);
            let widths = split(across, shapes)?;
            let mut x = 0;
            Some(
                widths
                    .into_iter()
                    .map(|width| {
                        let tile = Tile { x, y: 0, width, height };
                        x += width + GAP;
                        tile
                    })
                    .collect(),
            )
        }
        Block::LargeFirst(stack) | Block::LargeLast(stack) => {
            let first = matches!(block, Block::LargeFirst(_));
            let (large, stacked) = if first {
                (shapes[0], &shapes[1..])
            } else {
                (shapes[stack], &shapes[..stack])
            };
            // The stack's width at which it is exactly as tall as the large
            // picture, with nothing cropped.
            let heights: Vec<f64> = stacked.iter().map(|shape| 1.0 / shape).collect();
            let gaps = gap * (stack as f64 - 1.0);
            let side = ((room - gap) / large - gaps) / (heights.iter().sum::<f64>() + 1.0 / large);
            let side = side.round() as i32;
            let main = width - GAP - side;
            if side < 1 || main < 1 {
                return None;
            }
            let height = limit(f64::from(main) / large);
            let down = split(height - GAP * (stack as i32 - 1), &heights)?;
            let (main_x, side_x) = if first { (0, main + GAP) } else { (side + GAP, 0) };
            let mut y = 0;
            let mut tiles: Vec<Tile> = down
                .into_iter()
                .map(|height| {
                    let tile = Tile { x: side_x, y, width: side, height };
                    y += height + GAP;
                    tile
                })
                .collect();
            let main = Tile { x: main_x, y: 0, width: main, height };
            tiles.insert(if first { 0 } else { stack }, main);
            Some(tiles)
        }
    }
}

/// `length` in whole pixels shared out by weight, with none left over.
fn split(length: i32, weights: &[f64]) -> Option<Vec<i32>> {
    let total: f64 = weights.iter().sum();
    let (mut sum, mut from) = (0.0, 0);
    let mut parts = Vec::with_capacity(weights.len());
    for weight in weights {
        sum += weight;
        let to = (f64::from(length) * sum / total).round() as i32;
        parts.push(to - from);
        from = to;
    }
    parts.iter().all(|part| *part > 0).then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: (u32, u32) = (1600, 900);
    const TALL: (u32, u32) = (900, 1600);
    const SQUARE: (u32, u32) = (1000, 1000);

    /// Tiles in bounds, apart from each other, and with no holes.
    fn check(sizes: &[(u32, u32)], width: i32) -> (Vec<Tile>, i32) {
        let (tiles, height) = arrange(sizes, width);
        assert_eq!(tiles.len(), sizes.len());
        for (index, a) in tiles.iter().enumerate() {
            assert!(a.width > 0 && a.height > 0, "{sizes:?} at {width}: {tiles:?}");
            assert!(a.x >= 0 && a.y >= 0 && a.x + a.width <= width && a.y + a.height <= height);
            for b in &tiles[index + 1..] {
                let apart = a.x + a.width + GAP <= b.x
                    || b.x + b.width + GAP <= a.x
                    || a.y + a.height + GAP <= b.y
                    || b.y + b.height + GAP <= a.y;
                assert!(apart, "{sizes:?} at {width}: {a:?} and {b:?}");
            }
        }
        // Grown by the gap, the tiles cover everything exactly.
        let covered: i32 = tiles.iter().map(|tile| (tile.width + GAP) * (tile.height + GAP)).sum();
        assert_eq!(covered, (width + GAP) * (height + GAP), "{sizes:?} at {width}: {tiles:?}");
        (tiles, height)
    }

    #[test]
    fn every_mix_of_shapes_fills_its_mosaic() {
        let shapes = [WIDE, TALL, SQUARE, (4000, 300), (300, 4000)];
        for count in 1..=10 {
            for seed in 0..60usize {
                let sizes: Vec<_> = (0..count).map(|at| shapes[(seed * 7 + at * (seed + 3) + at * at) % 5]).collect();
                for width in [200, 333, 520] {
                    check(&sizes, width);
                }
            }
        }
    }

    #[test]
    fn a_tall_picture_stands_beside_the_others() {
        // Tall first: large on the left. Tall last: large on the right.
        let (tiles, height) = check(&[TALL, WIDE, WIDE], 520);
        assert_eq!((tiles[0].x, tiles[0].height), (0, height));
        assert!(tiles[1].x > 0 && tiles[1].x == tiles[2].x);
        let (tiles, height) = check(&[WIDE, WIDE, TALL], 520);
        assert!(tiles[2].x > 0 && tiles[2].height == height);
        assert_eq!((tiles[0].x, tiles[1].x), (0, 0));
    }

    #[test]
    fn pictures_are_barely_cropped() {
        for sizes in [vec![WIDE, TALL], vec![SQUARE; 4], vec![WIDE, SQUARE, TALL, WIDE, SQUARE]] {
            for (tile, size) in check(&sizes, 520).0.iter().zip(&sizes) {
                let crop = f64::from(tile.width) / f64::from(tile.height) / shape(*size);
                assert!((0.75..1.34).contains(&crop), "{sizes:?}: {tile:?}");
            }
        }
    }

    #[test]
    fn tiles_stay_large_enough_to_click() {
        for count in 2..=10 {
            for shape in [WIDE, TALL, SQUARE] {
                for tile in check(&vec![shape; count], 520).0 {
                    assert!(tile.width >= 72 && tile.height >= 72, "{count} of {shape:?}: {tile:?}");
                }
            }
        }
    }

    #[test]
    fn a_message_of_pictures_stays_compact() {
        // Two wide pictures sit side by side, four tall ones in one row.
        let (tiles, _) = check(&[WIDE, WIDE], 520);
        assert_eq!(tiles[0].y, tiles[1].y);
        let (tiles, _) = check(&[(600, 900); 4], 520);
        assert!(tiles.iter().all(|tile| tile.y == 0));
        for count in 2..=10 {
            for shape in [WIDE, TALL, SQUARE] {
                let (_, height) = check(&vec![shape; count], 520);
                assert!(height <= 900, "{count} of {shape:?}: {height}");
            }
        }
    }

    #[test]
    fn unknown_sizes_do_not_break_it() {
        check(&[(0, 0), (1, 0), (0, 1)], 520);
        assert_eq!(arrange(&[], 520), (Vec::new(), 0));
    }
}
