//! Fitting the guest picture into a window of another size.

/// Where the guest picture goes inside the window: the largest rectangle with the same shape, centred.
pub fn fit(source: (usize, usize), window: (usize, usize)) -> (usize, usize, usize, usize) {
    let (sw, sh) = source;
    let (ww, wh) = window;
    let (w, h) = if ww * sh <= wh * sw { (ww, ww * sh / sw) } else { (wh * sw / sh, wh) };
    ((ww - w) / 2, (wh - h) / 2, w, h)
}

/// Draw `src` scaled (nearest neighbour) into `dst`, with black bars where the shapes differ.
pub fn letterbox(src: &[u32], source: (usize, usize), dst: &mut [u32], window: (usize, usize)) {
    if source == window {
        dst.copy_from_slice(src);
        return;
    }
    let (left, top, w, h) = fit(source, window);
    dst.fill(0);
    for y in 0..h {
        let row = &src[y * source.1 / h * source.0..][..source.0];
        let out = &mut dst[(top + y) * window.0 + left..][..w];
        for (x, pixel) in out.iter_mut().enumerate() {
            *pixel = row[x * source.0 / w];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_shape_and_centres() {
        assert_eq!(fit((1920, 1200), (1920, 1200)), (0, 0, 1920, 1200));
        assert_eq!(fit((1920, 1200), (960, 600)), (0, 0, 960, 600));
        assert_eq!(fit((100, 100), (300, 100)), (100, 0, 100, 100));
        assert_eq!(fit((100, 100), (100, 300)), (0, 100, 100, 100));
    }

    #[test]
    fn doubles_pixels_and_blacks_out_the_bars() {
        let mut dst = [9u32; 6 * 2];
        letterbox(&[1, 2], (2, 1), &mut dst, (6, 2));
        assert_eq!(dst, [0, 1, 1, 2, 2, 0, 0, 1, 1, 2, 2, 0]);
    }
}
