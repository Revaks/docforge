//! Estimate in-plane scan skew from the horizontal projection of foreground ink.
use image::{DynamicImage, GrayImage, Rgb, RgbImage};

const ANALYSIS_SIZE: u32 = 1200;
const MAX_SAMPLE_POINTS: usize = 80_000;
const MAX_ANGLE: f32 = 24.0;
const MIN_ANGLE: f32 = 0.25;

/// Returns the corrected raster and the applied clockwise rotation in degrees.
/// Keep the page dimensions when ink fits after rotation; expand the white
/// canvas only when needed to avoid cropping visible content.
/// No changes are made to the input file; uncertain estimates leave the pixels
/// and dimensions untouched. `None` means processing was cancelled.
pub(crate) fn deskew(
    image: DynamicImage,
    cancelled: &impl Fn() -> bool,
) -> Option<(DynamicImage, Option<f32>)> {
    if cancelled() {
        return None;
    }
    let analysis = if image.width().max(image.height()) > ANALYSIS_SIZE {
        image.thumbnail(ANALYSIS_SIZE, ANALYSIS_SIZE).to_luma8()
    } else {
        image.to_luma8()
    };
    let angle = estimate_skew(&analysis, cancelled).map(|angle| -angle);
    if cancelled() {
        return None;
    }
    let Some(angle) = angle else {
        return Some((image, None));
    };
    let source = if image.color().has_alpha() {
        // Composite transparent scan pixels against the white page before
        // interpolation; otherwise transparent black would introduce edges.
        let rgba = image.into_rgba8();
        RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
            let p = rgba.get_pixel(x, y).0;
            let alpha = u32::from(p[3]);
            Rgb(std::array::from_fn(|c| {
                ((u32::from(p[c]) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
            }))
        })
    } else {
        image.into_rgb8()
    };
    let (width, height) = canvas_dimensions(&source, angle, cancelled)?;
    // Avoid an unbounded allocation on exceptionally large images. The
    // original raster remains a valid OCR input when rotation cannot fit.
    let Some(bytes) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|size| size.checked_mul(3))
    else {
        return Some((DynamicImage::ImageRgb8(source), None));
    };
    let mut buffer = Vec::new();
    if buffer.try_reserve_exact(bytes).is_err() {
        return Some((DynamicImage::ImageRgb8(source), None));
    }
    buffer.resize(bytes, 255);
    rotate_into(&source, &mut buffer, width, height, angle, cancelled)?;
    let corrected = RgbImage::from_raw(width, height, buffer).expect("buffer dimensions match");
    Some((DynamicImage::ImageRgb8(corrected), Some(angle)))
}

/// Estimate the clockwise angle of text baselines. Projection profiles have a
/// sharper peak when glyph rows and horizontal table rules become horizontal.
fn estimate_skew(gray: &GrayImage, cancelled: &impl Fn() -> bool) -> Option<f32> {
    let (width, height) = gray.dimensions();
    if width < 100 || height < 100 {
        return None;
    }
    // Ignore scanner edges and estimate paper brightness instead of assuming
    // scans are perfectly black and white.
    let margin_x = (width / 40).max(1);
    let margin_y = (height / 40).max(1);
    let mut histogram = [0usize; 256];
    let mut total = 0;
    for y in margin_y..height - margin_y {
        for x in margin_x..width - margin_x {
            histogram[gray.get_pixel(x, y)[0] as usize] += 1;
            total += 1;
        }
    }
    let mut sum = 0;
    let paper = histogram.iter().position(|&n| {
        sum += n;
        sum * 100 >= total * 85
    })?;
    if paper < 90 {
        return None;
    }
    let threshold = (paper - 25).min(205);
    let ink_count = histogram[..threshold].iter().sum::<usize>();
    // Dense photographs and nearly blank pages have no reliable text baseline.
    if ink_count < 300 || ink_count * 2 > total {
        return None;
    }
    let stride = ink_count.div_ceil(MAX_SAMPLE_POINTS).max(1);
    let mut points = Vec::with_capacity(ink_count.div_ceil(stride));
    let mut n = 0;
    let (cx, cy) = (width as f32 / 2.0, height as f32 / 2.0);
    for y in margin_y..height - margin_y {
        if y % 64 == 0 && cancelled() {
            return None;
        }
        for x in margin_x..width - margin_x {
            if (gray.get_pixel(x, y)[0] as usize) < threshold {
                if n % stride == 0 {
                    points.push((x as f32 - cx, y as f32 - cy));
                }
                n += 1;
            }
        }
    }
    let x_range = points
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &(x, _)| {
            (lo.min(x), hi.max(x))
        });
    let y_range = points
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &(_, y)| {
            (lo.min(y), hi.max(y))
        });
    if x_range.1 - x_range.0 < width as f32 * 0.20 || y_range.1 - y_range.0 < height as f32 * 0.025
    {
        return None;
    }
    let bins = (width as f32).hypot(height as f32).ceil() as usize + 4;
    let score = |angle| projection_score(&points, bins, angle);
    let upright = score(0.0);
    let mut best = (0.0, upright);
    // Coarse-to-fine search, bounded regardless of input resolution.
    for (radius, step) in [(MAX_ANGLE, 1.0), (1.0, 0.2), (0.2, 0.05)] {
        let center = best.0;
        let steps = (radius / step).round() as i32;
        for i in -steps..=steps {
            if cancelled() {
                return None;
            }
            let angle = center + i as f32 * step;
            if angle.abs() > MAX_ANGLE {
                continue;
            }
            let value = score(angle);
            if value > best.1 {
                best = (angle, value);
            }
        }
    }
    let (angle, peak) = best;
    // Confidence gating avoids changing upright scans for negligible gains,
    // or rotating an image with a flat/ambiguous projection maximum.
    if angle.abs() < MIN_ANGLE || angle.abs() >= MAX_ANGLE - 0.1 || peak < upright * 1.035 {
        return None;
    }
    let off_peak = score(angle - 3.0).max(score(angle + 3.0));
    if peak < off_peak * 1.04 {
        return None;
    }
    Some((angle * 20.0).round() / 20.0)
}

fn projection_score(points: &[(f32, f32)], bins: usize, angle: f32) -> f64 {
    let (sin, cos) = angle.to_radians().sin_cos();
    let offset = bins as f32 / 2.0;
    let mut profile = vec![0.0f32; bins];
    for &(x, y) in points {
        let projected = y * cos - x * sin + offset;
        let index = projected as usize;
        let fraction = projected.fract();
        profile[index] += 1.0 - fraction;
        profile[index + 1] += fraction;
    }
    // Subtract a slowly varying background by comparing bins a few pixels
    // apart. The squared projection emphasizes sharp, repeated baselines.
    profile
        .windows(5)
        .map(|w| f64::from(w[4] - w[0]).powi(2))
        .sum()
}

fn rotated_dimensions(width: u32, height: u32, angle: f32) -> (u32, u32) {
    let (sin, cos) = angle.to_radians().sin_cos();
    let (w, h) = (width as f32, height as f32);
    (
        (w * cos.abs() + h * sin.abs()).ceil() as u32,
        (h * cos.abs() + w * sin.abs()).ceil() as u32,
    )
}

/// Keep the original paper size when rotating its visible content would fit.
/// Only near-white pixels may be lost at the corners. Gray or colored paper
/// and edge-to-edge markings retain the full expanded canvas.
fn canvas_dimensions(
    source: &RgbImage,
    angle: f32,
    cancelled: &impl Fn() -> bool,
) -> Option<(u32, u32)> {
    let (width, height) = source.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (width, height, 0, 0);
    for (x, y, pixel) in source.enumerate_pixels() {
        if x == 0 && y % 64 == 0 && cancelled() {
            return None;
        }
        if pixel.0.iter().any(|&value| value < 250) {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x0 >= width || y0 >= height {
        return Some((width, height));
    }
    let (cx, cy) = ((width as f32 - 1.0) / 2.0, (height as f32 - 1.0) / 2.0);
    let (sin, cos) = angle.to_radians().sin_cos();
    let (mut extent_x, mut extent_y) = (0.0_f32, 0.0_f32);
    for x in [x0, x1] {
        for y in [y0, y1] {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            extent_x = extent_x.max((dx * cos - dy * sin).abs());
            extent_y = extent_y.max((dx * sin + dy * cos).abs());
        }
    }
    let (full_width, full_height) = rotated_dimensions(width, height, angle);
    Some((
        width.max(((extent_x * 2.0 + 3.0).ceil() as u32).min(full_width)),
        height.max(((extent_y * 2.0 + 3.0).ceil() as u32).min(full_height)),
    ))
}

/// Inverse rotation with bilinear interpolation; newly exposed pixels are white.
fn rotate_into(
    source: &RgbImage,
    output: &mut [u8],
    width: u32,
    height: u32,
    angle: f32,
    cancelled: &impl Fn() -> bool,
) -> Option<()> {
    let (sin, cos) = angle.to_radians().sin_cos();
    let (sw, sh) = source.dimensions();
    let (src_x, src_y) = ((sw as f32 - 1.0) / 2.0, (sh as f32 - 1.0) / 2.0);
    let (dst_x, dst_y) = ((width as f32 - 1.0) / 2.0, (height as f32 - 1.0) / 2.0);
    let pixels = source.as_raw();
    let row_stride = sw as usize * 3;
    for y in 0..height {
        if y % 32 == 0 && cancelled() {
            return None;
        }
        let dy = y as f32 - dst_y;
        let row =
            &mut output[y as usize * width as usize * 3..(y as usize + 1) * width as usize * 3];
        for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let dx = x as f32 - dst_x;
            let sx = src_x + dx * cos + dy * sin;
            let sy = src_y - dx * sin + dy * cos;
            if sx < 0.0 || sy < 0.0 || sx > sw as f32 - 1.0 || sy > sh as f32 - 1.0 {
                continue;
            }
            let (ix, iy) = (sx as usize, sy as usize);
            let (nx, ny) = ((ix + 1).min(sw as usize - 1), (iy + 1).min(sh as usize - 1));
            let (fx, fy) = (sx.fract(), sy.fract());
            for (c, channel) in pixel.iter_mut().enumerate() {
                let a = f32::from(pixels[iy * row_stride + ix * 3 + c]);
                let b = f32::from(pixels[iy * row_stride + nx * 3 + c]);
                let d = f32::from(pixels[ny * row_stride + ix * 3 + c]);
                let e = f32::from(pixels[ny * row_stride + nx * 3 + c]);
                let top = a + (b - a) * fx;
                let bottom = d + (e - d) * fx;
                *channel = (top + (bottom - top) * fy).round() as u8;
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_page() -> RgbImage {
        let mut page = RgbImage::from_pixel(800, 900, Rgb([245; 3]));
        // Several aligned text-like baselines with varied glyph widths and
        // interword gaps, plus horizontal and vertical rules.
        for y in [90, 130, 170, 400, 440, 480, 520] {
            for x in (100..650).step_by(19) {
                if (x + y) % 7 == 0 {
                    continue;
                }
                let height = 8 + (x % 9);
                for dy in 0..height {
                    for dx in 0..9 {
                        if dx < 3 || dy < 3 || dy + 3 >= height {
                            page.put_pixel(x + dx, y + dy, Rgb([35; 3]));
                        }
                    }
                }
            }
        }
        for y in [270, 320, 370] {
            for x in 80..720 {
                page.put_pixel(x, y, Rgb([10; 3]));
            }
        }
        for x in [80, 350, 719] {
            for y in 270..371 {
                page.put_pixel(x, y, Rgb([10; 3]));
            }
        }
        page
    }

    fn skewed(page: &RgbImage, angle: f32) -> DynamicImage {
        let (w, h) = rotated_dimensions(page.width(), page.height(), angle);
        let mut pixels = vec![255; (w * h * 3) as usize];
        rotate_into(page, &mut pixels, w, h, angle, &|| false).unwrap();
        DynamicImage::ImageRgb8(RgbImage::from_raw(w, h, pixels).unwrap())
    }

    #[test]
    fn estimates_both_directions_and_corrects_the_raster() {
        let original = test_page();
        for angle in [-11.5, -3.2, 0.8, 6.4, 17.0] {
            let input = skewed(&original, angle);
            let (aligned, applied) = deskew(input, &|| false).unwrap();
            let applied = applied.expect("skew detected");
            assert!(
                (applied + angle).abs() < 0.5,
                "angle {angle}, correction {applied}"
            );
            assert!(estimate_skew(&aligned.to_luma8(), &|| false).is_none());
        }
    }

    #[test]
    fn preserves_page_size_for_white_margins_and_expands_for_edge_content() {
        let mut white = RgbImage::from_pixel(800, 900, Rgb([255; 3]));
        for (x, y, pixel) in test_page().enumerate_pixels() {
            if pixel[0] < 100 {
                white.put_pixel(x, y, *pixel);
            }
        }
        let mut pixels = vec![255; 800 * 900 * 3];
        rotate_into(&white, &mut pixels, 800, 900, 8.0, &|| false).unwrap();
        let skewed = DynamicImage::ImageRgb8(RgbImage::from_raw(800, 900, pixels).unwrap());
        let (aligned, angle) = deskew(skewed, &|| false).unwrap();
        assert!((angle.unwrap() + 8.0).abs() < 0.5);
        assert_eq!((aligned.width(), aligned.height()), (800, 900));
        // Marks at every corner require extra space.
        for (x, y) in [(0, 0), (799, 0), (0, 899), (799, 899)] {
            white.put_pixel(x, y, Rgb([0; 3]));
        }
        let expanded = canvas_dimensions(&white, 8.0, &|| false).unwrap();
        assert!(expanded.0 > 800 && expanded.1 > 900);
    }

    #[test]
    fn leaves_upright_and_blank_pages_untouched_and_supports_cancellation() {
        for source in [test_page(), RgbImage::from_pixel(500, 700, Rgb([255; 3]))] {
            let input = DynamicImage::ImageRgb8(source.clone());
            let (result, angle) = deskew(input, &|| false).unwrap();
            assert!(angle.is_none());
            assert_eq!(result.to_rgb8(), source);
        }
        assert!(deskew(DynamicImage::ImageRgb8(test_page()), &|| true).is_none());
    }
}
