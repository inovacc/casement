//! The taskbar overlay for the unread total (docs/BACKLOG.md B-110, slice 5): a filled disc with the total in a 3x5 pixel font on a 32 x 32
//! canvas, `99+` above 99. the reference shell's `badge_rgba` (`src-tauri/src/notify.rs:238-345`), drawn the same way. Tauri's `set_badge_count` is
//! unsupported on Windows, `set_overlay_icon` works there (the reference shell `notify.rs:20-24`), so the overlay is the badge.
//!
//! Deviation from the reference shell: its colours are read at compile time from the root design tokens (`_tokens.scss` `--err` and `--on-accent`,
//! `notify.rs:244-250`); Casement carries no such file, so the two colours are constants here: the failure/attention red and white.

use crate::unread::badge_label;

const CANVAS: u32 = 32;
/// The disc: an attention red.
const FILL: [u8; 4] = [0xd9, 0x2d, 0x20, 0xff];
/// The figures.
const INK: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
const GLYPH_W: usize = 3;
const GLYPH_H: usize = 5;

/// Rows of the glyph for `c` (digits and `+`), each row's low three bits left to right.
fn glyph(c: char) -> [u8; GLYPH_H] {
    match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '+' => [0b000, 0b010, 0b111, 0b010, 0b000],
        _ => [0; GLYPH_H],
    }
}

/// The overlay for `total` unread: `None` for 0 (no badge), else the RGBA bytes, width and height of a disc with the number on it.
pub(crate) fn badge_rgba(total: u32) -> Option<(Vec<u8>, u32, u32)> {
    if total == 0 {
        return None;
    }
    let text = badge_label(total);
    let size = CANVAS as usize;
    let chars = text.chars().count();
    let scale = if chars <= 2 { 3 } else { 2 };
    let width = chars * GLYPH_W * scale + (chars - 1) * scale;
    let height = GLYPH_H * scale;
    let left = (size - width) / 2;
    let top = (size - height) / 2;
    let mut rgba = vec![0u8; size * size * 4];
    let radius = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 + 0.5 - radius, y as f32 + 0.5 - radius);
            if dx * dx + dy * dy <= radius * radius {
                let at = (y * size + x) * 4;
                rgba[at..at + 4].copy_from_slice(&FILL);
            }
        }
    }
    for (index, c) in text.chars().enumerate() {
        let origin = left + index * (GLYPH_W + 1) * scale;
        for (row, bits) in glyph(c).iter().enumerate() {
            for col in 0..GLYPH_W {
                if bits & (1 << (GLYPH_W - 1 - col)) == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let x = origin + col * scale + sx;
                        let y = top + row * scale + sy;
                        let at = (y * size + x) * 4;
                        rgba[at..at + 4].copy_from_slice(&INK);
                    }
                }
            }
        }
    }
    Some((rgba, CANVAS, CANVAS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_badge_for_zero_and_a_disc_with_figures_otherwise() {
        assert!(badge_rgba(0).is_none());
        for total in [1, 9, 10, 99, 100, 5000, u32::MAX] {
            let Some((rgba, w, h)) = badge_rgba(total) else { panic!("no badge for {total}") };
            assert_eq!((w, h), (CANVAS, CANVAS));
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            let pixels: Vec<&[u8]> = rgba.chunks(4).collect();
            assert!(pixels.iter().any(|p| *p == FILL.as_slice()), "{total}: no disc");
            assert!(pixels.iter().any(|p| *p == INK.as_slice()), "{total}: no figures");
            assert_eq!(pixels[0], [0, 0, 0, 0], "{total}: the corner is clear");
        }
    }

    #[test]
    fn different_totals_draw_different_badges_and_above_99_reads_99_plus() {
        assert_ne!(badge_rgba(3), badge_rgba(4));
        assert_eq!(badge_rgba(100), badge_rgba(5000));
        assert_eq!(badge_rgba(100), badge_rgba(u32::MAX));
        assert_ne!(badge_rgba(99), badge_rgba(100));
    }
}
