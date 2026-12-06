//! How close two pictures are: what the tests hold the pixel kit to against sharp's
//! output, and what the timings report beside their numbers.

/// Peak signal-to-noise ratio of two buffers of 8-bit samples, in decibels; infinite when
/// they are identical. Above 40 dB two pictures are hard to tell apart; a wrong kernel, a
/// shift by half a pixel or missing alpha handling fall well below 35.
///
/// # Panics
/// When the buffers differ in length (they are not the same picture).
pub fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len(), "PSNR is of two pictures of one size");
    let squares: u64 = a.iter().zip(b).map(|(&x, &y)| u64::from(x.abs_diff(y)).pow(2)).sum();
    if squares == 0 {
        return f64::INFINITY;
    }
    let mse = squares as f64 / a.len() as f64;
    10.0 * (255.0 * 255.0 / mse).log10()
}

/// Structural similarity of two pictures of the same size and channel count, from 0 to 1
/// (1: identical): the mean over every channel of the SSIM index of 8x8 windows, four
/// pixels apart. It follows what the eye sees more closely than PSNR does: blur and
/// lost texture cost more, a slight shift of brightness less.
///
/// # Panics
/// When a buffer is not `width * height * channels` long.
pub fn ssim(a: &[u8], b: &[u8], width: usize, height: usize, channels: usize) -> f64 {
    assert_eq!(a.len(), width * height * channels, "SSIM is of two pictures of one size");
    assert_eq!(b.len(), a.len(), "SSIM is of two pictures of one size");
    const WINDOW: usize = 8;
    const STEP: usize = 4;
    const C1: f64 = (0.01 * 255.0) * (0.01 * 255.0);
    const C2: f64 = (0.03 * 255.0) * (0.03 * 255.0);
    let (win_w, win_h) = (WINDOW.min(width), WINDOW.min(height));
    let count = (win_w * win_h) as f64;
    let (mut total, mut windows) = (0.0, 0u64);
    for channel in 0..channels {
        let mut top = 0;
        loop {
            let mut left = 0;
            loop {
                let (mut sum_a, mut sum_b, mut sum_aa, mut sum_bb, mut sum_ab) = (0u64, 0u64, 0u64, 0u64, 0u64);
                for y in top..top + win_h {
                    let row = (y * width + left) * channels + channel;
                    for x in 0..win_w {
                        let (va, vb) = (u64::from(a[row + x * channels]), u64::from(b[row + x * channels]));
                        sum_a += va;
                        sum_b += vb;
                        sum_aa += va * va;
                        sum_bb += vb * vb;
                        sum_ab += va * vb;
                    }
                }
                let (mean_a, mean_b) = (sum_a as f64 / count, sum_b as f64 / count);
                let var_a = sum_aa as f64 / count - mean_a * mean_a;
                let var_b = sum_bb as f64 / count - mean_b * mean_b;
                let covariance = sum_ab as f64 / count - mean_a * mean_b;
                total += ((2.0 * mean_a * mean_b + C1) * (2.0 * covariance + C2)) / ((mean_a * mean_a + mean_b * mean_b + C1) * (var_a + var_b + C2));
                windows += 1;
                if left + win_w >= width {
                    break;
                }
                left = (left + STEP).min(width - win_w);
            }
            if top + win_h >= height {
                break;
            }
            top = (top + STEP).min(height - win_h);
        }
    }
    total / windows as f64
}
