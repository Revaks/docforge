//! Local four-corner perspective correction for photographed pages.
use crate::model::InkPoint;
use image::{DynamicImage, RgbImage};

/// The corners must be normalized clockwise: top-left, top-right, bottom-right,
/// bottom-left. Pixel colors are sampled bilinearly from the original raster.
pub fn rectify_perspective(
    image: &DynamicImage,
    corners: [InkPoint; 4],
) -> Result<DynamicImage, String> {
    if image.width() < 2
        || image.height() < 2
        || corners
            .iter()
            .any(|point| !(0.0..=1.0).contains(&point.x) || !(0.0..=1.0).contains(&point.y))
    {
        return Err("invalid perspective corners".into());
    }
    let cross = |a: InkPoint, b: InkPoint, c: InkPoint| {
        (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x)
    };
    if (0..4).any(|i| cross(corners[i], corners[(i + 1) % 4], corners[(i + 2) % 4]) <= 0.0001) {
        return Err("corners must form a clockwise convex quadrilateral".into());
    }
    let [p0, p1, p2, p3] = corners;
    let length = |a: InkPoint, b: InkPoint| {
        ((a.x - b.x) * image.width() as f32).hypot((a.y - b.y) * image.height() as f32)
    };
    let w = (length(p0, p1) + length(p3, p2)) * 0.5;
    let h = (length(p0, p3) + length(p1, p2)) * 0.5;
    let scale = (16_000_000.0 / (w * h))
        .sqrt()
        .min(1.0)
        .min(5000.0 / w)
        .min(5000.0 / h);
    let width = (w * scale).round().max(2.0) as u32;
    let height = (h * scale).round().max(2.0) as u32;
    // Project the unit square into the measured quadrilateral.
    let dx1 = p1.x - p2.x;
    let dx2 = p3.x - p2.x;
    let dx3 = p0.x - p1.x + p2.x - p3.x;
    let dy1 = p1.y - p2.y;
    let dy2 = p3.y - p2.y;
    let dy3 = p0.y - p1.y + p2.y - p3.y;
    let determinant = dx1 * dy2 - dx2 * dy1;
    if determinant.abs() < 0.000001 {
        return Err("perspective corners are nearly collinear".into());
    }
    let g = (dx3 * dy2 - dx2 * dy3) / determinant;
    let h = (dx1 * dy3 - dx3 * dy1) / determinant;
    let a = p1.x - p0.x + g * p1.x;
    let b = p3.x - p0.x + h * p3.x;
    let d = p1.y - p0.y + g * p1.y;
    let e = p3.y - p0.y + h * p3.y;
    let source = image.to_rgb8();
    let mut result = RgbImage::new(width, height);
    for (x, y, pixel) in result.enumerate_pixels_mut() {
        let u = (x as f32 + 0.5) / width as f32;
        let v = (y as f32 + 0.5) / height as f32;
        let denominator = g * u + h * v + 1.0;
        if denominator.abs() < 0.000001 {
            return Err("invalid perspective projection".into());
        }
        let sx = ((a * u + b * v + p0.x) / denominator).clamp(0.0, 1.0);
        let sy = ((d * u + e * v + p0.y) / denominator).clamp(0.0, 1.0);
        *pixel = image::imageops::sample_bilinear(&source, sx, sy)
            .ok_or("could not sample page image")?;
    }
    Ok(DynamicImage::ImageRgb8(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_and_convex_correction_preserve_pixels_and_reject_crossed_corners() {
        let image = DynamicImage::ImageRgb8(RgbImage::from_fn(100, 80, |x, y| {
            image::Rgb([x as u8, y as u8, 17])
        }));
        let points = [
            InkPoint { x: 0., y: 0. },
            InkPoint { x: 1., y: 0. },
            InkPoint { x: 1., y: 1. },
            InkPoint { x: 0., y: 1. },
        ];
        let identity = rectify_perspective(&image, points).unwrap();
        assert_eq!(identity.to_rgb8(), image.to_rgb8());
        let mut slanted = points;
        slanted[0] = InkPoint { x: 0.1, y: 0.15 };
        slanted[1] = InkPoint { x: 0.9, y: 0.05 };
        let corrected = rectify_perspective(&image, slanted).unwrap();
        assert!(corrected.width() < 100 && corrected.height() < 80);
        let crossed = [points[0], points[2], points[1], points[3]];
        assert!(rectify_perspective(&image, crossed).is_err());
    }
}
