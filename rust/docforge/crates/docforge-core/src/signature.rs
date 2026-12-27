//! Shared geometry for freehand signatures. Ink is 1.5 points wide in exports.
use std::io::Cursor;

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

use crate::model::{BBox, PageSpec};

pub(crate) const INK_WIDTH_PT: f32 = 1.5;

pub(crate) fn bounds(page: &PageSpec) -> Option<BBox> {
    let signature = page.signature.as_ref().filter(|s| s.is_valid())?;
    if !(page.width_pt > 0.0
        && page.height_pt > 0.0
        && page.width_pt.is_finite()
        && page.height_pt.is_finite())
    {
        return None;
    }
    let mut bbox = BBox {
        x0: 1.0,
        y0: 1.0,
        x1: 0.0,
        y1: 0.0,
    };
    for point in signature.strokes.iter().flatten() {
        bbox.x0 = bbox.x0.min(point.x);
        bbox.x1 = bbox.x1.max(point.x);
        bbox.y0 = bbox.y0.min(point.y);
        bbox.y1 = bbox.y1.max(point.y);
    }
    let (px, py) = (INK_WIDTH_PT / page.width_pt, INK_WIDTH_PT / page.height_pt);
    Some(BBox::new(
        (bbox.x0 - px).max(0.0),
        (bbox.y0 - py).max(0.0),
        (bbox.x1 + px).min(1.0),
        (bbox.y1 + py).min(1.0),
    ))
}

/// A transparent, tightly cropped PNG for word processors, keeping the page
/// position and physical dimensions separately from the image resolution.
pub(crate) fn png(page: &PageSpec) -> Option<(BBox, Vec<u8>)> {
    let bbox = bounds(page)?;
    let (w, h) = (bbox.width() * page.width_pt, bbox.height() * page.height_pt);
    let scale = 4.0_f32.min(2400.0 / w.max(h));
    let mut image = RgbaImage::new(
        (w * scale).ceil().max(1.0) as u32,
        (h * scale).ceil().max(1.0) as u32,
    );
    let radius = (INK_WIDTH_PT * scale / 2.0).max(0.5);
    let locate = |p: &crate::model::InkPoint| {
        (
            (p.x - bbox.x0) * page.width_pt * scale,
            (p.y - bbox.y0) * page.height_pt * scale,
        )
    };
    let mut dot = |x: f32, y: f32| {
        for py in ((y - radius).floor() as i32).max(0)
            ..=((y + radius).ceil() as i32).min(image.height() as i32 - 1)
        {
            for px in ((x - radius).floor() as i32).max(0)
                ..=((x + radius).ceil() as i32).min(image.width() as i32 - 1)
            {
                let distance =
                    ((px as f32 + 0.5 - x).powi(2) + (py as f32 + 0.5 - y).powi(2)).sqrt();
                let alpha = ((radius + 0.5 - distance).clamp(0.0, 1.0) * 255.0) as u8;
                if alpha > image.get_pixel(px as u32, py as u32)[3] {
                    image.put_pixel(px as u32, py as u32, Rgba([18, 37, 77, alpha]));
                }
            }
        }
    };
    for stroke in &page.signature.as_ref()?.strokes {
        let (x, y) = locate(&stroke[0]);
        dot(x, y);
        for pair in stroke.windows(2) {
            let (x, y) = locate(&pair[0]);
            let (xx, yy) = locate(&pair[1]);
            let steps = ((xx - x).hypot(yy - y) * 2.0).ceil().max(1.0) as u32;
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                dot(x + (xx - x) * t, y + (yy - y) * t);
            }
        }
    }
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut bytes, ImageFormat::Png)
        .ok()?;
    Some((bbox, bytes.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InkPoint, Signature};

    #[test]
    fn signature_image_is_transparent_and_cropped_to_page_position() {
        let mut page = PageSpec::new(0, 595., 842.);
        page.signature = Some(Signature {
            strokes: vec![vec![
                InkPoint { x: 0.6, y: 0.8 },
                InkPoint { x: 0.7, y: 0.82 },
                InkPoint { x: 0.8, y: 0.8 },
            ]],
        });
        let (bbox, bytes) = png(&page).unwrap();
        assert!(bbox.x0 < 0.6 && bbox.x0 > 0.59 && bbox.y1 > 0.82);
        let raster = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert!(raster.pixels().any(|p| p[3] == 0));
        assert!(raster.pixels().any(|p| p[3] == 255));
        assert!(raster.width() > raster.height());
        page.signature.as_mut().unwrap().strokes[0][0].x = 2.;
        assert!(png(&page).is_none());
    }
}
