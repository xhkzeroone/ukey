//! Vẽ icon khay "V"/"E" bằng font bitmap 5×7, không cần file ảnh hay thư viện vẽ.

const GLYPH_V: [u8; 7] = [
    0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b01010, 0b00100,
];
const GLYPH_E: [u8; 7] = [
    0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
];

/// Màu nền theo bảng màu Breeze.
const RED: [u8; 3] = [0xda, 0x44, 0x53];
const BLUE: [u8; 3] = [0x3d, 0xae, 0xe9];

/// Icon vuông cạnh `size` ở dạng ARGB32 big-endian (định dạng StatusNotifierItem yêu cầu).
pub fn render(vietnamese: bool, size: usize) -> Vec<u8> {
    let (glyph, bg) = if vietnamese {
        (&GLYPH_V, RED)
    } else {
        (&GLYPH_E, BLUE)
    };
    let scale = (size / 8).max(1);
    let (gw, gh) = (5 * scale, 7 * scale);
    let (ox, oy) = ((size.saturating_sub(gw)) / 2, (size.saturating_sub(gh)) / 2);
    let radius = (size / 5) as f32;

    let mut data = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let pixel = if !inside_rounded(x, y, size, radius) {
                [0, 0, 0, 0]
            } else if glyph_on(glyph, x, y, ox, oy, scale) {
                [0xff, 0xff, 0xff, 0xff]
            } else {
                [0xff, bg[0], bg[1], bg[2]]
            };
            data.extend_from_slice(&pixel);
        }
    }
    data
}

fn glyph_on(glyph: &[u8; 7], x: usize, y: usize, ox: usize, oy: usize, scale: usize) -> bool {
    let (Some(gx), Some(gy)) = (x.checked_sub(ox), y.checked_sub(oy)) else {
        return false;
    };
    let (col, row) = (gx / scale, gy / scale);
    row < 7 && col < 5 && glyph[row] & (1 << (4 - col)) != 0
}

fn inside_rounded(x: usize, y: usize, size: usize, radius: f32) -> bool {
    let (fx, fy, s) = (x as f32 + 0.5, y as f32 + 0.5, size as f32);
    let cx = fx.clamp(radius, s - radius);
    let cy = fy.clamp(radius, s - radius);
    (fx - cx).powi(2) + (fy - cy).powi(2) <= radius * radius
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_and_transparent_corner() {
        let data = render(true, 32);
        assert_eq!(data.len(), 32 * 32 * 4);
        assert_eq!(&data[..4], &[0, 0, 0, 0]);
        // Giữa cạnh trái là nền đỏ, đặc.
        let mid = (16 * 32) * 4;
        assert_eq!(&data[mid..mid + 4], &[0xff, RED[0], RED[1], RED[2]]);
    }
}
