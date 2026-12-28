//! Deterministic paragraph diffing and page-image similarity for document comparison.
//!
//! Paragraphs use a bounded Myers shortest-edit-script implementation. When the
//! edit distance exceeds the bound, exact common prefixes/suffixes are retained
//! and the middle is treated as one edit hunk. Text token similarity is Unicode-
//! aware (alphanumeric words, case folded) and uses the Sørensen–Dice coefficient.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use image::imageops::{self, FilterType};
use image::{DynamicImage, GenericImageView, GrayImage, Luma};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ingest::{page_count, render_page, IngestError};
use crate::model::DocumentSpec;

const CHANGED_SIMILARITY_THRESHOLD: f32 = 0.5;
const MAX_MYERS_EDIT_DISTANCE: usize = 512;
const NORMALIZED_IMAGE_WIDTH: u32 = 160;
const NORMALIZED_IMAGE_HEIGHT: u32 = 160;

/// An operation in a paragraph-level comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffOp {
    Equal,
    Added,
    Removed,
    Changed,
}

/// A paragraph-level difference. `similarity` is a ratio in `0..=1` for equal
/// and changed entries; added and removed entries use `0.0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffEntry {
    pub op: DiffOp,
    pub before: Option<String>,
    pub after: Option<String>,
    pub similarity: f32,
}

/// Aggregate paragraph counts and a content-weighted similarity percentage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffSummary {
    pub total_before: usize,
    pub total_after: usize,
    pub equal: usize,
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    /// Absent when at least one document has no comparable text.
    pub similarity_percent: Option<f32>,
}

/// The ordered paragraph diff and its aggregate summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffResult {
    pub entries: Vec<DiffEntry>,
    pub summary: DiffSummary,
}

/// One-based page index and page-image similarity percentage rounded to one
/// decimal place (`0.0..=100.0`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageSimilarity {
    pub page: usize,
    pub similarity: f32,
}

impl PageSimilarity {
    /// Convert a normalized similarity ratio (`0..=1`) to the JSON/CLI
    /// percentage representation (`0.0..=100.0`).
    pub fn from_ratio(page: usize, ratio: f32) -> Self {
        let ratio = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            page,
            similarity: ((f64::from(ratio) * 1000.0).round() / 10.0) as f32,
        }
    }
}

/// Source page counts. A count difference means the extra trailing pages were
/// not paired; common pages are always compared by their one-based index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageCounts {
    pub a: usize,
    pub b: usize,
}

/// Page-level comparison result. `pages` contains only paired page indices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageComparison {
    pub page_counts: PageCounts,
    pub pages: Vec<PageSimilarity>,
}

/// JSON/HTML report returned by the CLI and reusable by later application layers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComparisonReport {
    pub a: String,
    pub b: String,
    pub diff: DiffResult,
    /// `null` when `--pages` was not requested; otherwise an array (possibly empty).
    pub pages: Option<Vec<PageSimilarity>>,
    /// Present only when page comparison was requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_counts: Option<PageCounts>,
}

impl ComparisonReport {
    /// Serialize the report as stable, pretty-printed JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Parse a JSON comparison report.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// Render a fully self-contained HTML report. All names and paragraph text
    /// are escaped before insertion into the document.
    pub fn to_html(&self) -> String {
        render_html_report(self)
    }
}

/// Errors returned by page loading, rendering, or image comparison.
#[derive(Debug, Error)]
pub enum CompareError {
    #[error(transparent)]
    Ingest(#[from] IngestError),
    #[error("could not decode raster image «{path}»: {source}")]
    Image {
        path: PathBuf,
        #[source]
        source: image::ImageError,
    },
    #[error("page render width must be greater than zero")]
    InvalidRenderWidth,
    #[error("images must have non-zero dimensions")]
    InvalidImageDimensions,
}

/// Maximum page width used by the CLI when PDF pages are compared.
pub const COMPARE_PAGE_RENDER_WIDTH: u16 = 1100;

#[derive(Debug, Clone, Copy)]
enum Edit {
    Equal(usize, usize),
    Added(usize),
    Removed(usize),
}

/// Compare the ordered, non-empty text blocks of two documents.
///
/// Whitespace within a block is collapsed to one ASCII space. The reported
/// summary score is `(equal + sum(changed paragraph ratios)) / max(before, after)`;
/// added and removed paragraphs contribute zero. No score is reported if either side lacks text.
pub fn compare_documents(before: &DocumentSpec, after: &DocumentSpec) -> DiffResult {
    let before_paragraphs = paragraphs(before);
    let after_paragraphs = paragraphs(after);
    if before_paragraphs.is_empty() || after_paragraphs.is_empty() {
        return DiffResult {
            entries: vec![],
            summary: summarize(&[], before_paragraphs.len(), after_paragraphs.len()),
        };
    }
    let edits = myers_edits(&before_paragraphs, &after_paragraphs);
    let mut entries = Vec::with_capacity(edits.len());
    let mut removed = Vec::new();
    let mut added = Vec::new();

    for edit in edits {
        match edit {
            Edit::Equal(before_index, after_index) => {
                flush_hunk(
                    &before_paragraphs,
                    &after_paragraphs,
                    &mut removed,
                    &mut added,
                    &mut entries,
                );
                entries.push(DiffEntry {
                    op: DiffOp::Equal,
                    before: Some(before_paragraphs[before_index].clone()),
                    after: Some(after_paragraphs[after_index].clone()),
                    similarity: 1.0,
                });
            }
            Edit::Added(index) => added.push(index),
            Edit::Removed(index) => removed.push(index),
        }
    }
    flush_hunk(
        &before_paragraphs,
        &after_paragraphs,
        &mut removed,
        &mut added,
        &mut entries,
    );

    let summary = summarize(&entries, before_paragraphs.len(), after_paragraphs.len());
    DiffResult { entries, summary }
}

fn paragraphs(document: &DocumentSpec) -> Vec<String> {
    document
        .pages
        .iter()
        .flat_map(|page| page.blocks.iter())
        .filter_map(|block| {
            let text = block.text.split_whitespace().collect::<Vec<_>>().join(" ");
            (!text.is_empty()).then_some(text)
        })
        .collect()
}

fn myers_edits(before: &[String], after: &[String]) -> Vec<Edit> {
    let max_distance = before
        .len()
        .saturating_add(after.len())
        .min(MAX_MYERS_EDIT_DISTANCE);
    let offset = MAX_MYERS_EDIT_DISTANCE as isize + 1;
    let mut frontier = vec![0isize; MAX_MYERS_EDIT_DISTANCE * 2 + 3];
    let mut trace = Vec::with_capacity(max_distance + 1);
    let mut found_distance = None;
    let n = before.len() as isize;
    let m = after.len() as isize;

    'search: for distance in 0..=max_distance {
        let distance_signed = distance as isize;
        let start = (offset - distance_signed) as usize;
        let end = (offset + distance_signed) as usize;
        trace.push(frontier[start..=end].to_vec());

        let mut diagonal = -distance_signed;
        while diagonal <= distance_signed {
            let index = (offset + diagonal) as usize;
            let mut x = if diagonal == -distance_signed
                || (diagonal != distance_signed
                    && frontier[(offset + diagonal - 1) as usize]
                        < frontier[(offset + diagonal + 1) as usize])
            {
                frontier[(offset + diagonal + 1) as usize]
            } else {
                frontier[(offset + diagonal - 1) as usize] + 1
            };
            let mut y = x - diagonal;

            while x < n && y < m && x >= 0 && y >= 0 && before[x as usize] == after[y as usize] {
                x += 1;
                y += 1;
            }
            frontier[index] = x;
            if x >= n && y >= m {
                found_distance = Some(distance);
                break 'search;
            }
            diagonal += 2;
        }
    }

    let Some(distance) = found_distance else {
        return fallback_edits(before, after);
    };

    let mut x = n;
    let mut y = m;
    let mut reversed = Vec::with_capacity(before.len() + after.len());

    for current_distance in (1..=distance).rev() {
        let current_distance_signed = current_distance as isize;
        let snapshot = &trace[current_distance];
        let frontier_value =
            |diagonal: isize| snapshot[(diagonal + current_distance_signed) as usize];
        let diagonal = x - y;
        let previous_diagonal = if diagonal == -current_distance_signed
            || (diagonal != current_distance_signed
                && frontier_value(diagonal - 1) < frontier_value(diagonal + 1))
        {
            diagonal + 1
        } else {
            diagonal - 1
        };
        let previous_x = frontier_value(previous_diagonal);
        let previous_y = previous_x - previous_diagonal;

        while x > previous_x && y > previous_y {
            reversed.push(Edit::Equal((x - 1) as usize, (y - 1) as usize));
            x -= 1;
            y -= 1;
        }
        if x == previous_x {
            reversed.push(Edit::Added((y - 1) as usize));
            y -= 1;
        } else {
            reversed.push(Edit::Removed((x - 1) as usize));
            x -= 1;
        }
    }

    while x > 0 && y > 0 {
        if before[(x - 1) as usize] == after[(y - 1) as usize] {
            reversed.push(Edit::Equal((x - 1) as usize, (y - 1) as usize));
            x -= 1;
            y -= 1;
        } else {
            // The zero-distance prefix is normally equal. Keep the fallback
            // defensive so malformed internal traces cannot panic or lose text.
            reversed.push(Edit::Added((y - 1) as usize));
            reversed.push(Edit::Removed((x - 1) as usize));
            x -= 1;
            y -= 1;
        }
    }
    while x > 0 {
        reversed.push(Edit::Removed((x - 1) as usize));
        x -= 1;
    }
    while y > 0 {
        reversed.push(Edit::Added((y - 1) as usize));
        y -= 1;
    }
    reversed.reverse();
    reversed
}

fn fallback_edits(before: &[String], after: &[String]) -> Vec<Edit> {
    let mut prefix = 0;
    while prefix < before.len().min(after.len()) && before[prefix] == after[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix
        < before
            .len()
            .saturating_sub(prefix)
            .min(after.len().saturating_sub(prefix))
        && before[before.len() - suffix - 1] == after[after.len() - suffix - 1]
    {
        suffix += 1;
    }

    let before_middle_end = before.len() - suffix;
    let after_middle_end = after.len() - suffix;
    let mut edits = Vec::with_capacity(before.len() + after.len());
    for index in 0..prefix {
        edits.push(Edit::Equal(index, index));
    }
    for index in prefix..before_middle_end {
        edits.push(Edit::Removed(index));
    }
    for index in prefix..after_middle_end {
        edits.push(Edit::Added(index));
    }
    for offset in 0..suffix {
        edits.push(Edit::Equal(
            before_middle_end + offset,
            after_middle_end + offset,
        ));
    }
    edits
}

fn flush_hunk(
    before: &[String],
    after: &[String],
    removed: &mut Vec<usize>,
    added: &mut Vec<usize>,
    entries: &mut Vec<DiffEntry>,
) {
    let paired = removed.len().min(added.len());
    for (&before_index, &after_index) in removed.iter().zip(added.iter()) {
        let before_text = &before[before_index];
        let after_text = &after[after_index];
        let similarity = text_similarity(before_text, after_text);
        if similarity >= CHANGED_SIMILARITY_THRESHOLD {
            entries.push(DiffEntry {
                op: DiffOp::Changed,
                before: Some(before_text.clone()),
                after: Some(after_text.clone()),
                similarity,
            });
        } else {
            entries.push(DiffEntry {
                op: DiffOp::Removed,
                before: Some(before_text.clone()),
                after: None,
                similarity: 0.0,
            });
            entries.push(DiffEntry {
                op: DiffOp::Added,
                before: None,
                after: Some(after_text.clone()),
                similarity: 0.0,
            });
        }
    }
    for &index in removed.iter().skip(paired) {
        entries.push(DiffEntry {
            op: DiffOp::Removed,
            before: Some(before[index].clone()),
            after: None,
            similarity: 0.0,
        });
    }
    for &index in added.iter().skip(paired) {
        entries.push(DiffEntry {
            op: DiffOp::Added,
            before: None,
            after: Some(after[index].clone()),
            similarity: 0.0,
        });
    }
    removed.clear();
    added.clear();
}

fn text_similarity(before: &str, after: &str) -> f32 {
    let before_tokens = token_counts(before);
    let after_tokens = token_counts(after);
    let before_count = before_tokens.values().sum::<usize>();
    let after_count = after_tokens.values().sum::<usize>();
    let total = before_count + after_count;
    if total == 0 {
        return if before == after { 1.0 } else { 0.0 };
    }
    let common = before_tokens
        .iter()
        .map(|(token, count)| (*count).min(*after_tokens.get(token).unwrap_or(&0)))
        .sum::<usize>();
    round_ratio((2.0 * common as f64) / total as f64)
}

fn token_counts(text: &str) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let mut token = String::new();
    let mut flush = |token: &mut String| {
        if !token.is_empty() {
            *counts.entry(std::mem::take(token)).or_insert(0) += 1;
        }
    };

    for character in text.chars() {
        if character.is_alphanumeric() {
            token.extend(character.to_lowercase());
        } else {
            flush(&mut token);
        }
    }
    flush(&mut token);
    counts
}

fn round_ratio(ratio: f64) -> f32 {
    ((ratio.clamp(0.0, 1.0) * 1000.0).round() / 1000.0) as f32
}

fn summarize(entries: &[DiffEntry], total_before: usize, total_after: usize) -> DiffSummary {
    let equal = entries
        .iter()
        .filter(|entry| entry.op == DiffOp::Equal)
        .count();
    let added = entries
        .iter()
        .filter(|entry| entry.op == DiffOp::Added)
        .count();
    let removed = entries
        .iter()
        .filter(|entry| entry.op == DiffOp::Removed)
        .count();
    let changed = entries
        .iter()
        .filter(|entry| entry.op == DiffOp::Changed)
        .count();
    let denominator = total_before.max(total_after);
    let weighted_matches = entries
        .iter()
        .filter_map(|entry| match entry.op {
            DiffOp::Equal => Some(1.0),
            DiffOp::Changed => Some(f64::from(entry.similarity.clamp(0.0, 1.0))),
            DiffOp::Added | DiffOp::Removed => None,
        })
        .sum::<f64>();
    let similarity_percent = if total_before == 0 || total_after == 0 {
        None
    } else {
        Some(((weighted_matches * 1000.0 / denominator as f64).round() / 10.0) as f32)
    };

    DiffSummary {
        total_before,
        total_after,
        equal,
        added,
        removed,
        changed,
        similarity_percent,
    }
}

/// Unicode-aware multiset Dice similarity for a pair of paragraphs.
pub fn paragraph_similarity(before: &str, after: &str) -> f32 {
    text_similarity(before, after)
}

/// Load a supported raster as one page for image comparison.
pub fn load_raster_page(path: &Path) -> Result<DynamicImage, CompareError> {
    image::open(path).map_err(|source| CompareError::Image {
        path: path.to_path_buf(),
        source,
    })
}

/// Render and compare corresponding PDF pages in index order without retaining
/// all rendered pages in memory. PDFium's shared singleton is preserved through
/// the existing ingest helpers.
pub fn compare_pdf_pages(
    a: &Path,
    b: &Path,
    target_width_px: u16,
) -> Result<PageComparison, CompareError> {
    if target_width_px == 0 {
        return Err(CompareError::InvalidRenderWidth);
    }
    let counts = PageCounts {
        a: page_count(a)?,
        b: page_count(b)?,
    };
    let common_pages = counts.a.min(counts.b);
    let mut pages = Vec::with_capacity(common_pages);
    for index in 0..common_pages {
        let before = render_page(a, index, target_width_px)?;
        let after = render_page(b, index, target_width_px)?;
        pages.push(PageSimilarity::from_ratio(
            index + 1,
            image_similarity(&before, &after)?,
        ));
    }
    Ok(PageComparison {
        page_counts: counts,
        pages,
    })
}

/// Compare two page images after grayscale conversion, aspect-preserving fit to
/// a white 160×160 canvas, and mean absolute pixel difference (MAD).
///
/// The returned normalized ratio is `1 - MAD / 255`, clamped to `0..=1`.
pub fn image_similarity(a: &DynamicImage, b: &DynamicImage) -> Result<f32, CompareError> {
    let a = normalized_grayscale(a)?;
    let b = normalized_grayscale(b)?;
    let difference = a
        .pixels()
        .zip(b.pixels())
        .map(|(left, right)| u64::from(left[0].abs_diff(right[0])))
        .sum::<u64>();
    let pixel_count = u64::from(NORMALIZED_IMAGE_WIDTH * NORMALIZED_IMAGE_HEIGHT);
    let mean_absolute_difference = difference as f64 / pixel_count as f64;
    Ok(round_ratio(1.0 - mean_absolute_difference / 255.0))
}

/// Compare image arrays by zero-based index; returned page numbers are one-based.
pub fn compare_page_images(
    a: &[DynamicImage],
    b: &[DynamicImage],
) -> Result<PageComparison, CompareError> {
    let page_counts = PageCounts {
        a: a.len(),
        b: b.len(),
    };
    let common_pages = a.len().min(b.len());
    let mut pages = Vec::with_capacity(common_pages);
    for (index, (before, after)) in a.iter().zip(b).enumerate() {
        pages.push(PageSimilarity::from_ratio(
            index + 1,
            image_similarity(before, after)?,
        ));
    }
    Ok(PageComparison { page_counts, pages })
}

fn normalized_grayscale(image: &DynamicImage) -> Result<GrayImage, CompareError> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err(CompareError::InvalidImageDimensions);
    }

    let grayscale = image.to_luma8();
    let scale = (f64::from(NORMALIZED_IMAGE_WIDTH) / f64::from(width))
        .min(f64::from(NORMALIZED_IMAGE_HEIGHT) / f64::from(height));
    let resized_width = (f64::from(width) * scale)
        .round()
        .clamp(1.0, f64::from(NORMALIZED_IMAGE_WIDTH)) as u32;
    let resized_height = (f64::from(height) * scale)
        .round()
        .clamp(1.0, f64::from(NORMALIZED_IMAGE_HEIGHT)) as u32;
    let resized = imageops::resize(
        &grayscale,
        resized_width,
        resized_height,
        FilterType::Triangle,
    );
    let mut canvas =
        GrayImage::from_pixel(NORMALIZED_IMAGE_WIDTH, NORMALIZED_IMAGE_HEIGHT, Luma([255]));
    let left = ((NORMALIZED_IMAGE_WIDTH - resized_width) / 2) as i64;
    let top = ((NORMALIZED_IMAGE_HEIGHT - resized_height) / 2) as i64;
    imageops::overlay(&mut canvas, &resized, left, top);
    Ok(canvas)
}

/// Render a complete HTML comparison report with inline CSS and no external assets.
pub fn render_html_report(report: &ComparisonReport) -> String {
    let mut html = String::from(
        "<!doctype html><html lang=\"ru\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>DocForge comparison</title><style>\
         :root{color-scheme:light dark;font:16px/1.5 system-ui,sans-serif}body{max-width:1100px;margin:2rem auto;padding:0 1rem;background:#f7f8fa;color:#172033}h1,h2{line-height:1.2}code,pre{font:inherit;overflow-wrap:anywhere;white-space:pre-wrap}table{width:100%;border-collapse:collapse;margin:1rem 0 2rem;background:#fff}th,td{padding:.65rem .75rem;border:1px solid #d9deea;text-align:left;vertical-align:top}th{background:#edf1f8}.summary{display:flex;flex-wrap:wrap;gap:.75rem}.card{padding:.75rem 1rem;background:#fff;border:1px solid #d9deea;border-radius:.5rem}.marker{font-weight:700;white-space:nowrap}.diff-added .marker{color:#13803c}.diff-removed .marker{color:#bf3030}.diff-changed .marker{color:#9a6700}.diff-equal .marker{color:#65758b}.before{color:#9a2828}.after{color:#16713b}.bar{height:.65rem;min-width:7rem;background:#e7eaf0;border-radius:999px;overflow:hidden}.bar span{display:block;height:100%;background:#3182ce}.muted{color:#64748b}.warning{padding:.7rem 1rem;background:#fff7dd;border-left:4px solid #d99b13}footer{margin-top:2rem;color:#64748b;font-size:.9rem}@media(prefers-color-scheme:dark){body{background:#111827;color:#e5e7eb}table,.card{background:#1f2937}th{background:#293548}th,td{border-color:#3b4658}.bar{background:#374151}.warning{background:#332b18}}</style></head><body>\
         <h1>Сравнение документов</h1>",
    );
    let _ = write!(
        html,
        "<p><strong>A:</strong> <code>{}</code><br><strong>B:</strong> <code>{}</code></p>",
        escape_html(&report.a),
        escape_html(&report.b)
    );
    let summary = &report.diff.summary;
    let similarity = summary
        .similarity_percent
        .filter(|_| summary.total_before > 0 && summary.total_after > 0)
        .map_or_else(
            || "недоступно — отсутствует извлекаемый текст".to_string(),
            |score| format!("{:.1}%", finite_percent(score)),
        );
    let _ = write!(
        html,
        "<section class=\"summary\"><div class=\"card\"><strong>Сходство текста:</strong> {}</div><div class=\"card\"><strong>Равно:</strong> {}</div><div class=\"card\"><strong>Добавлено:</strong> {}</div><div class=\"card\"><strong>Удалено:</strong> {}</div><div class=\"card\"><strong>Изменено:</strong> {}</div></section>",
        similarity,
        summary.equal,
        summary.added,
        summary.removed,
        summary.changed
    );

    html.push_str("<h2>Абзацы</h2><table><thead><tr><th>Операция</th><th>До</th><th>После</th><th>Схожесть</th></tr></thead><tbody>");
    for entry in &report.diff.entries {
        let (class, marker, label) = match entry.op {
            DiffOp::Equal => ("equal", "·", "equal"),
            DiffOp::Added => ("added", "+", "added"),
            DiffOp::Removed => ("removed", "−", "removed"),
            DiffOp::Changed => ("changed", "~", "changed"),
        };
        let similarity = match entry.op {
            DiffOp::Equal | DiffOp::Changed => {
                format!("{:.1}%", finite_percent(entry.similarity * 100.0))
            }
            DiffOp::Added | DiffOp::Removed => "—".to_string(),
        };
        let _ = write!(
            html,
            "<tr class=\"diff-{class}\"><td class=\"marker\" aria-label=\"{label}\">{marker}</td><td class=\"before\"><pre>{}</pre></td><td class=\"after\"><pre>{}</pre></td><td>{similarity}</td></tr>",
            entry.before.as_deref().map(escape_html).unwrap_or_default(),
            entry.after.as_deref().map(escape_html).unwrap_or_default()
        );
    }
    if report.diff.entries.is_empty() {
        html.push_str("<tr><td colspan=\"4\" class=\"muted\">Нет непустых абзацев.</td></tr>");
    }
    html.push_str("</tbody></table>");

    if let Some(pages) = &report.pages {
        html.push_str("<h2>Схожесть страниц</h2>");
        if let Some(counts) = report.page_counts {
            let common = counts.a.min(counts.b);
            let _ = write!(
                html,
                "<p class=\"muted\">Страниц: A — {}, B — {}; попарно сравнено по индексу: {}. Только в A: {}, только в B: {}.</p>",
                counts.a,
                counts.b,
                common,
                counts.a.saturating_sub(common),
                counts.b.saturating_sub(common)
            );
        }
        html.push_str("<table><thead><tr><th>Страница</th><th>Схожесть</th><th>Полоса</th></tr></thead><tbody>");
        for page in pages {
            let percent = finite_percent(page.similarity);
            let _ = write!(
                html,
                "<tr><td>{}</td><td>{percent:.1}%</td><td><div class=\"bar\" role=\"img\" aria-label=\"{percent:.1}%\"><span style=\"width:{percent:.1}%\"></span></div></td></tr>",
                page.page
            );
        }
        if pages.is_empty() {
            html.push_str(
                "<tr><td colspan=\"3\" class=\"muted\">Нет общих страниц для сравнения.</td></tr>",
            );
        }
        html.push_str("</tbody></table>");
    }
    html.push_str("<footer>DocForge — локальный отчёт сравнения.</footer></body></html>");
    html
}

fn finite_percent(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            character if character.is_control() && !matches!(character, '\n' | '\r' | '\t') => {
                let _ = write!(escaped, "&#x{:X};", character as u32);
            }
            character => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BBox, Block, BlockKind, PageSpec};

    fn document(paragraphs: &[&str]) -> DocumentSpec {
        let mut document = DocumentSpec::new("comparison", "und");
        let mut page = PageSpec::new(0, 612.0, 792.0);
        for (index, paragraph) in paragraphs.iter().enumerate() {
            page.blocks.push(Block::new(
                0,
                index,
                BlockKind::Paragraph,
                *paragraph,
                BBox::new(0.1, 0.1, 0.9, 0.2),
            ));
        }
        document.pages.push(page);
        document
    }

    #[test]
    fn identical_documents_have_only_equal_entries_and_full_similarity() {
        let result = compare_documents(
            &document(&["First paragraph", "Второй абзац"]),
            &document(&["First paragraph", "Второй абзац"]),
        );
        assert_eq!(result.summary.equal, 2);
        assert_eq!(result.summary.added, 0);
        assert_eq!(result.summary.removed, 0);
        assert_eq!(result.summary.changed, 0);
        assert_eq!(result.summary.similarity_percent, Some(100.0));
        assert!(result.entries.iter().all(|entry| entry.op == DiffOp::Equal));
    }

    #[test]
    fn identifies_added_removed_changed_and_unrelated_paragraphs() {
        let before = document(&["keep me", "The cat sat here", "obsolete", "alpha beta"]);
        let after = document(&[
            "keep me",
            "The cat rests here",
            "gamma delta",
            "new paragraph",
        ]);
        let result = compare_documents(&before, &after);

        assert_eq!(result.summary.equal, 1);
        assert_eq!(result.summary.changed, 1);
        assert_eq!(result.summary.removed, 2);
        assert_eq!(result.summary.added, 2);
        assert!(result
            .entries
            .iter()
            .any(|entry| entry.op == DiffOp::Changed
                && entry.before.as_deref() == Some("The cat sat here")
                && entry.after.as_deref() == Some("The cat rests here")));
        assert!(result.entries.iter().any(|entry| {
            entry.op == DiffOp::Removed && entry.before.as_deref() == Some("obsolete")
        }));
        assert!(result.entries.iter().any(|entry| {
            entry.op == DiffOp::Added && entry.after.as_deref() == Some("new paragraph")
        }));
    }

    #[test]
    fn collapses_whitespace_ignores_empty_blocks_and_compares_unicode_words() {
        let before = document(&["  Привет\n   мир  ", " \t\n"]);
        let after = document(&["Привет мир"]);
        let result = compare_documents(&before, &after);
        assert_eq!(result.summary.equal, 1);
        assert_eq!(result.summary.total_before, 1);
        assert_eq!(result.summary.similarity_percent, Some(100.0));
        assert!((paragraph_similarity("кот собака", "кот лиса") - 0.5).abs() < 0.001);
        assert_eq!(paragraph_similarity("!!!", "???"), 0.0);
    }

    #[test]
    fn missing_text_has_no_similarity_score() {
        let empty = document(&["", "   ", "\n\t"]);
        let result = compare_documents(&empty, &document(&[]));
        assert_eq!(result.summary.total_before, 0);
        assert_eq!(result.summary.total_after, 0);
        assert_eq!(result.summary.similarity_percent, None);

        let added = compare_documents(&empty, &document(&["one paragraph"]));
        assert_eq!(added.summary.total_after, 1);
        assert_eq!(added.summary.added, 0);
        assert!(added.entries.is_empty());
        assert_eq!(added.summary.similarity_percent, None);
    }

    #[test]
    fn large_edit_distance_fallback_keeps_exact_prefix_and_suffix() {
        let mut before = vec!["fixed prefix".to_string()];
        before.extend((0..598).map(|index| format!("oldvalue{index}")));
        before.push("fixed suffix".to_string());
        let mut after = vec!["fixed prefix".to_string()];
        after.extend((0..598).map(|index| format!("newvalue{index}")));
        after.push("fixed suffix".to_string());
        let mut before_doc = document(&[]);
        let mut after_doc = document(&[]);
        let mut before_page = PageSpec::new(0, 612.0, 792.0);
        let mut after_page = PageSpec::new(0, 612.0, 792.0);
        for (index, text) in before.iter().enumerate() {
            before_page.blocks.push(Block::new(
                0,
                index,
                BlockKind::Paragraph,
                text,
                BBox::new(0.0, 0.0, 1.0, 1.0),
            ));
        }
        for (index, text) in after.iter().enumerate() {
            after_page.blocks.push(Block::new(
                0,
                index,
                BlockKind::Paragraph,
                text,
                BBox::new(0.0, 0.0, 1.0, 1.0),
            ));
        }
        before_doc.pages[0] = before_page;
        after_doc.pages[0] = after_page;
        let result = compare_documents(&before_doc, &after_doc);
        assert_eq!(result.summary.total_before, 600);
        assert_eq!(result.summary.total_after, 600);
        assert_eq!(result.summary.equal, 2);
        assert_eq!(result.summary.removed, 598);
        assert_eq!(result.summary.added, 598);
    }

    #[test]
    fn image_mad_similarity_handles_identical_different_and_resized_pages() {
        let white = DynamicImage::ImageLuma8(GrayImage::from_pixel(100, 140, Luma([255])));
        let same_size = white.clone();
        let same_content_larger =
            DynamicImage::ImageLuma8(GrayImage::from_pixel(200, 280, Luma([255])));
        let different = DynamicImage::ImageLuma8(GrayImage::from_pixel(100, 140, Luma([0])));
        let different_aspect = DynamicImage::ImageLuma8(GrayImage::from_pixel(200, 140, Luma([0])));

        assert_eq!(image_similarity(&white, &same_size).unwrap(), 1.0);
        assert_eq!(image_similarity(&white, &same_content_larger).unwrap(), 1.0);
        assert!(image_similarity(&white, &different).unwrap() < 0.4);
        let resized_similarity = image_similarity(&white, &different_aspect).unwrap();
        assert!((0.0..=1.0).contains(&resized_similarity));
        assert!(resized_similarity < 1.0);
    }

    #[test]
    fn page_pairing_is_by_index_and_reports_unmatched_pages() {
        let white_before = DynamicImage::ImageLuma8(GrayImage::from_pixel(20, 30, Luma([255])));
        let white_after = DynamicImage::ImageLuma8(GrayImage::from_pixel(20, 30, Luma([255])));
        let black = DynamicImage::ImageLuma8(GrayImage::from_pixel(20, 30, Luma([0])));
        let comparison =
            compare_page_images(std::slice::from_ref(&white_before), &[white_after, black])
                .unwrap();
        assert_eq!(comparison.page_counts, PageCounts { a: 1, b: 2 });
        assert_eq!(comparison.pages.len(), 1);
        assert_eq!(comparison.pages[0].page, 1);
        assert_eq!(comparison.pages[0].similarity, 100.0);
    }

    #[test]
    fn zero_sized_image_returns_a_clear_error() {
        let empty = DynamicImage::ImageLuma8(GrayImage::new(0, 1));
        let valid = DynamicImage::ImageLuma8(GrayImage::new(1, 1));
        assert!(matches!(
            image_similarity(&empty, &valid),
            Err(CompareError::InvalidImageDimensions)
        ));
    }

    #[test]
    fn html_escapes_user_text_and_contains_self_contained_page_table() {
        let mut diff = compare_documents(
            &document(&["<script>alert('x') & \"x\"</script>"]),
            &document(&["<script>alert('y') & \"x\"</script>"]),
        );
        // Force a changed hunk that carries user-controlled text into both columns.
        diff.entries[0].op = DiffOp::Changed;
        diff.entries[0].similarity = 0.8;
        diff.summary.changed = 1;
        diff.summary.equal = 0;
        let report = ComparisonReport {
            a: "a<&\"'.pdf".into(),
            b: "b.pdf".into(),
            diff,
            pages: Some(vec![PageSimilarity::from_ratio(1, 0.876)]),
            page_counts: Some(PageCounts { a: 2, b: 3 }),
        };
        let html = report.to_html();
        assert!(html.starts_with("<!doctype html><html lang=\"ru\"><head><meta charset=\"utf-8\">"));
        assert!(html.contains("<table><thead><tr><th>Страница</th>"));
        assert!(html.contains("Только в A: 0, только в B: 1"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("&amp;"));
        assert!(html.contains("&quot;"));
        assert!(html.contains("&#39;"));
        assert!(!html.contains("<script>alert"));
        assert!(html.contains("width:87.6%"));
    }

    #[test]
    fn report_json_roundtrip_is_deterministic_and_pages_are_nullable() {
        let diff = compare_documents(&document(&["Привет"]), &document(&["Привет мир"]));
        let report = ComparisonReport {
            a: "a.pdf".into(),
            b: "b.pdf".into(),
            diff,
            pages: None,
            page_counts: None,
        };
        let json = report.to_json().unwrap();
        let decoded = ComparisonReport::from_json(&json).unwrap();
        assert_eq!(decoded, report);
        assert_eq!(decoded.to_json().unwrap(), json);
        assert!(json.contains("\"pages\": null"));
        assert!(!json.contains("page_counts"));
    }

    #[test]
    fn pdf_page_comparison_uses_pdfium_and_handles_different_page_counts() {
        use std::fs;

        let directory = tempfile::tempdir().unwrap();
        let one_page = directory.path().join("one.pdf");
        let two_pages = directory.path().join("two.pdf");
        let black_page = directory.path().join("black.pdf");
        fs::write(&one_page, synthetic_pdf(&["1 1 1 rg 0 0 612 792 re f\n"])).unwrap();
        fs::write(
            &two_pages,
            synthetic_pdf(&["1 1 1 rg 0 0 612 792 re f\n", "0 0 0 rg 0 0 612 792 re f\n"]),
        )
        .unwrap();
        fs::write(&black_page, synthetic_pdf(&["0 0 0 rg 0 0 612 792 re f\n"])).unwrap();
        let comparison = compare_pdf_pages(&one_page, &two_pages, 180).unwrap();
        assert_eq!(comparison.page_counts, PageCounts { a: 1, b: 2 });
        assert_eq!(comparison.pages.len(), 1);
        assert_eq!(comparison.pages[0].page, 1);
        assert_eq!(comparison.pages[0].similarity, 100.0);
        let changed = compare_pdf_pages(&one_page, &black_page, 180).unwrap();
        assert!(changed.pages[0].similarity < 30.0);
    }

    fn synthetic_pdf(streams: &[&str]) -> Vec<u8> {
        let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string()];
        let kids = (0..streams.len())
            .map(|index| format!("{} 0 R", index + 3))
            .collect::<Vec<_>>()
            .join(" ");
        objects.push(format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>",
            streams.len()
        ));
        for index in 0..streams.len() {
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> /Contents {} 0 R >>",
                streams.len() + 3 + index
            ));
        }
        for stream in streams {
            objects.push(format!(
                "<< /Length {} >>\nstream\n{}endstream",
                stream.len(),
                stream
            ));
        }

        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::with_capacity(objects.len());
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
        }
        let xref_offset = pdf.len();
        pdf.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Root 1 0 R /Size {} >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        ));
        pdf.into_bytes()
    }
}
