//! Text cells between the rows of a `.dta` file and the columns of a dataset.
//!
//! The length of a text changes from row to row, so that a processor that has to wait for it
//! guesses wrong most of the time. The loops here move whole blocks of bytes instead and clear
//! what lies behind the text.

use super::types::{FixedStrColumn, dispatch_fixed_stride};

/// Bytes searched at a time.
const BLOCK: usize = 16;
const LOW: u128 = u128::from_ne_bytes([0x01; BLOCK]);
const HIGH: u128 = u128::from_ne_bytes([0x80; BLOCK]);

/// The widest text of the loops with a fixed width.
const WIDEST: usize = 2 * BLOCK;

/// From `WIDEST - n` on, the mask for the first `n` bytes of a text.
static KEEP: [u8; 2 * WIDEST] = {
    let mut keep = [0; 2 * WIDEST];
    let mut i = 0;
    while i < WIDEST {
        keep[i] = 0xFF;
        i += 1;
    }
    keep
};

/// The text before the first zero byte of `block`, zeros after it, and its length.
#[inline(always)]
fn clip(block: u128) -> (u128, usize) {
    // Marks every zero byte; a byte after the first one may be marked by mistake.
    let zeros = block.wrapping_sub(LOW) & !block & HIGH;
    let before = ((zeros & zeros.wrapping_neg()) >> 7).wrapping_sub(1);
    (block & before, zeros.trailing_zeros() as usize / 8)
}

/// The first `n` bytes of `from`, from one to a block, and zeros after them.
#[inline(always)]
fn load(from: &[u8], n: usize) -> u128 {
    match from.first_chunk::<BLOCK>() {
        Some(block) => u128::from_le_bytes(*block) & (u128::MAX >> (8 * (BLOCK - n))),
        None => {
            let mut block = [0; BLOCK];
            block[..n].copy_from_slice(&from[..n]);
            u128::from_le_bytes(block)
        }
    }
}

/// Write the first `n` bytes of `text`, at most a block, and maybe zeros after them.
#[inline(always)]
fn store(to: &mut [u8], n: usize, text: u128) {
    match to.first_chunk_mut::<BLOCK>() {
        Some(block) => *block = text.to_le_bytes(),
        None => to[..n].copy_from_slice(&text.to_le_bytes()[..n]),
    }
}

/// The bytes of `slot` before its first zero byte.
#[inline]
pub(super) fn nul_clipped(slot: &[u8]) -> &[u8] {
    let (blocks, rest) = slot.as_chunks::<BLOCK>();
    for (k, block) in blocks.iter().enumerate() {
        let (_, len) = clip(u128::from_le_bytes(*block));
        if len < BLOCK {
            return &slot[..k * BLOCK + len];
        }
    }
    let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    &slot[..blocks.len() * BLOCK + end]
}

/// Append the texts `offset` bytes into each of `rows`: `width` bytes each to `bytes`, which are
/// zero after the text, and their lengths to `lens`.
pub(super) fn push_texts(
    rows: &[u8],
    row_width: usize,
    offset: usize,
    width: usize,
    bytes: &mut Vec<u8>,
    lens: &mut Vec<u8>,
) {
    dispatch_fixed_stride!(width, push_fixed, rows, row_width, offset, bytes, lens);
}

fn push_fixed<const W: usize>(
    rows: &[u8],
    row_width: usize,
    offset: usize,
    bytes: &mut Vec<u8>,
    lens: &mut Vec<u8>,
) {
    let start = bytes.len();
    let n_rows = rows.len() / row_width;
    bytes.resize(start + n_rows * W, 0);
    // The slots are filled from the first to the last, so that the zeros after a text may run
    // into the next slot.
    let slots = &mut bytes[start..];
    lens.extend((0..n_rows).map(|row| {
        let cell = &rows[row * row_width + offset..];
        let slot = &mut slots[row * W..];
        if W <= BLOCK {
            let (text, len) = clip(load(cell, W));
            store(slot, W, text);
            return len as u8;
        }
        let (head, head_len) = clip(load(cell, BLOCK));
        let (tail, tail_len) = clip(load(&cell[BLOCK..], W - BLOCK));
        // The second block counts if the first one is full.
        let goes_on = head_len / BLOCK;
        store(slot, BLOCK, head);
        let tail = tail & (goes_on as u128).wrapping_neg();
        store(&mut slot[BLOCK..], W - BLOCK, tail);
        (head_len + goes_on * tail_len) as u8
    }));
}

/// Write the texts of `column` from the observation `first` on into the cells `offset` bytes into
/// each of `rows`, with zeros after them.
pub(super) fn put_texts(
    rows: &mut [u8],
    row_width: usize,
    offset: usize,
    column: &FixedStrColumn,
    first: usize,
) {
    if let Some((width, bytes, lens)) = column.fixed_raw_parts() {
        let (bytes, lens) = (&bytes[first * width..], &lens[first..]);
        dispatch_fixed_stride!(width, put_fixed, rows, row_width, offset, bytes, lens);
        return;
    }
    let width = usize::from(column.width());
    for (row, cells) in rows.chunks_exact_mut(row_width).enumerate() {
        let text = column.bytes_at(first + row);
        let text = &text[..text.len().min(width)];
        let (cell, rest) = cells[offset..offset + width].split_at_mut(text.len());
        cell.copy_from_slice(text);
        rest.fill(0);
    }
}

fn put_fixed<const W: usize>(
    rows: &mut [u8],
    row_width: usize,
    offset: usize,
    slots: &[u8],
    lens: &[u8],
) {
    for ((row, cells), &len) in rows.chunks_exact_mut(row_width).enumerate().zip(lens) {
        // Shorter texts leave bytes of longer ones behind them in their slots.
        let slot = &slots[row * W..];
        let keep = &KEEP[WIDEST - usize::from(len).min(W)..];
        let cell: Option<&mut [u8; W]> = cells[offset..].first_chunk_mut();
        let cell = cell.expect("the cell lies inside the row");
        if W <= BLOCK {
            let text = load(slot, W) & load(keep, W);
            cell.copy_from_slice(&text.to_le_bytes()[..W]);
        } else {
            let (slot, keep) = (&slot[..W], &keep[..W]);
            *cell = std::array::from_fn(|i| slot[i] & keep[i]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes that repeat late, about one in `zeros` of them zero.
    fn noise(n: usize, zeros: u32) -> Vec<u8> {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u32
        };
        (0..n)
            .map(|_| match next() {
                draw if draw % zeros == 0 => 0,
                draw => (draw >> 8) as u8,
            })
            .collect()
    }

    fn clipped_slowly(slot: &[u8]) -> &[u8] {
        slot.split(|&b| b == 0).next().unwrap()
    }

    #[test]
    fn a_text_ends_at_the_first_zero_byte() {
        for n in 0..70 {
            for zeros in [2, 9, 60, 5000] {
                for cell in noise(n * 40, zeros).chunks_exact(n.max(1)) {
                    assert_eq!(nul_clipped(cell), clipped_slowly(cell));
                }
            }
        }
        // A one after a zero byte is where a careless test goes wrong.
        assert_eq!(nul_clipped(&[7, 0, 1, 1, 0, 1]), [7]);
        assert_eq!(nul_clipped(&[0x80; 40]), [0x80; 40]);
    }

    #[test]
    fn texts_come_back_from_the_rows_they_were_written_to() {
        for width in 1..=32 {
            // The cell lies before others, or ends the row, or is the whole row.
            for (before, after) in [(0, 0), (3, 0), (3, 1), (0, 15), (2, 40)] {
                let row_width = before + width + after;
                for n_rows in [0, 1, 2, 37] {
                    let rows = noise(row_width * n_rows, 12);
                    let (mut bytes, mut lens) = (vec![9; width], vec![1]);
                    push_texts(&rows, row_width, before, width, &mut bytes, &mut lens);
                    let mut expected = rows.clone();
                    for (row, cells) in rows.chunks_exact(row_width).enumerate() {
                        let text = clipped_slowly(&cells[before..before + width]);
                        let slot = &bytes[(row + 1) * width..][..width];
                        assert_eq!(usize::from(lens[row + 1]), text.len());
                        assert_eq!(&slot[..text.len()], text);
                        assert!(slot[text.len()..].iter().all(|&b| b == 0));
                        let cell = &mut expected[row * row_width + before..][..width];
                        cell[text.len()..].fill(0);
                    }
                    // Whatever stands behind the texts in the column stays out of the file.
                    for (slot, &len) in bytes.chunks_exact_mut(width).zip(&lens) {
                        slot[usize::from(len)..].fill(b'x');
                    }
                    let column = FixedStrColumn::from_fixed_raw_parts(width as u16, bytes, lens);
                    let mut written = rows.clone();
                    put_texts(&mut written, row_width, before, &column, 1);
                    assert_eq!(written, expected, "width {width}, {n_rows} rows");
                }
            }
        }
    }

    #[test]
    fn long_texts_fill_their_cells() {
        let texts = ["", "a", &"é".repeat(20), &"z".repeat(50)];
        let mut column = FixedStrColumn::with_capacity(50, texts.len());
        for text in texts {
            column.push_clipped_bytes(text.as_bytes());
        }
        let mut rows = vec![7; 53 * 3];
        put_texts(&mut rows, 53, 2, &column, 1);
        for (cells, text) in rows.chunks_exact(53).zip(&texts[1..]) {
            assert_eq!((&cells[..2], cells[52]), (&[7, 7][..], 7));
            assert_eq!(&cells[2..2 + text.len()], text.as_bytes());
            assert!(cells[2 + text.len()..52].iter().all(|&b| b == 0));
        }
    }
}
