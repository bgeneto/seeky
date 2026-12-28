//! The synthetic page the OCR speed-test probe rasterizes its input from
//! (SPEC-0012-R59).
//!
//! The page is generated in code, so the probe never reads a file, a fixture,
//! or user content: a 1,200 × 1,600 RGB8 sheet carrying 24 dark lines of
//! synthetic English and Portuguese, set in the 5 × 7 bitmap font below and
//! drawn at 3× so the detector sees text-sized bands and the recognizer sees
//! legible characters.
//!
//! The font is authored for Seeky — 42 glyphs, a `char` and seven `u8` rows
//! each with the five pixels in bits 4–0, about 460 bytes of `const` — and
//! never copied from a licensed typeface (ADR-0022). The page is set in
//! capitals: a 5 × 7 cell has no room for lowercase, and a Portuguese `ç`,
//! `ã`, or `é` has no cell of its own, so [`fold`] maps both to the base letter
//! the font carries.

use crate::benchmark::OCR_PROBE_MIN_LINES;
use seeky_core::{CancelToken, ImageInput, InferError, OcrEngine};

/// Rendered page width in pixels (SPEC-0012-R59).
pub(crate) const PAGE_WIDTH: u32 = 1_200;
/// Rendered page height in pixels (SPEC-0012-R59).
pub(crate) const PAGE_HEIGHT: u32 = 1_600;
/// Text lines the page carries (SPEC-0012-R59).
pub(crate) const PAGE_LINES: usize = 24;

/// Glyph cell width in font pixels.
const GLYPH_COLUMNS: u32 = 5;
/// Glyph cell height in font pixels.
const GLYPH_ROWS: u32 = 7;
/// Enlargement of one font pixel, so a glyph is 15 × 21 page pixels.
const GLYPH_SCALE: u32 = 3;
/// Font pixels from one glyph's left edge to the next, one blank column apart.
const GLYPH_ADVANCE: u32 = GLYPH_COLUMNS + 1;
/// Blank paper left of the text block.
const MARGIN_LEFT: u32 = 72;
/// Blank paper above the first line.
const MARGIN_TOP: u32 = 64;
/// Blank paper between the tops of two consecutive lines.
const LINE_PITCH: u32 = 62;
/// Paper and ink values of the RGB8 raster: a high-contrast scan-like page.
const PAPER: u8 = 255;
/// Ink value of a drawn pixel.
const INK: u8 = 16;

/// One 5 × 7 glyph: seven rows, five pixels each in bits 4–0, top row first.
type Glyph = [u8; 7];

/// The 5 × 7 bitmap font the probe page is set in, authored for Seeky
/// (ADR-0022: no third-party or licensed font source).
///
/// Every letter and digit has ink in all seven rows, so a drawn line is one
/// unbroken band of 21 page rows and the detector sees a line rather than a
/// dotted fragment.
#[rustfmt::skip]
const GLYPHS: [(char, Glyph); 42] = [
    ('A', [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
    ('B', [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110]),
    ('C', [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110]),
    ('D', [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110]),
    ('E', [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111]),
    ('F', [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000]),
    ('G', [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111]),
    ('H', [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
    ('I', [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b11111]),
    ('J', [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100]),
    ('K', [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001]),
    ('L', [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111]),
    ('M', [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001]),
    ('N', [0b10001, 0b11001, 0b11001, 0b10101, 0b10011, 0b10011, 0b10001]),
    ('O', [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
    ('P', [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000]),
    ('Q', [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101]),
    ('R', [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001]),
    ('S', [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110]),
    ('T', [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100]),
    ('U', [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
    ('V', [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100]),
    ('W', [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001]),
    ('X', [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001]),
    ('Y', [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100]),
    ('Z', [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111]),
    ('0', [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110]),
    ('1', [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
    ('2', [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111]),
    ('3', [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110]),
    ('4', [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010]),
    ('5', [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110]),
    ('6', [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110]),
    ('7', [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000]),
    ('8', [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110]),
    ('9', [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100]),
    ('.', [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100]),
    (',', [0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100, 0b00100]),
    ('-', [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000]),
    (':', [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000]),
    ('/', [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000]),
    (' ', [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000]),
];

/// The 24 lines the page carries, alternating English and Portuguese. Short
/// enough to fit the text block, and free of any user data or file content.
pub(crate) const PROBE_LINES: [&str; PAGE_LINES] = [
    "Quarterly revenue grew by eight percent.",
    "O relatório trimestral mostra receita estável.",
    "The archive keeps every invoice and receipt.",
    "O arquivo guarda notas fiscais e recibos.",
    "Backup verification runs after midnight, locally.",
    "A verificação de cópias ocorre à noite, local.",
    "Search results ranked by relevance and date.",
    "Os resultados são ordenados por relevância.",
    "The maintenance schedule covers local disks.",
    "A manutenção cobre discos locais e rede.",
    "Certificates rotate before they expire.",
    "Certificados são renovados antes de expirar.",
    "Meeting notes list owners, risks, and deadlines.",
    "A ata da reunião lista prazos e responsáveis.",
    "Extraction handles scanned pages and PDFs.",
    "A extração processa páginas digitalizadas.",
    "Latency budgets apply to every query lane.",
    "As metas de latência valem para cada consulta.",
    "The installer verifies each asset checksum.",
    "O instalador confere a soma de cada arquivo.",
    "Invoices older than 2026 are archived on disk.",
    "As notas anteriores a 2026 ficam em disco.",
    "Folder watchers notice renamed and moved files.",
    "As pastas vigiadas detectam arquivos movidos.",
];

/// The probe page: a deterministic RGB8 raster of [`PAGE_LINES`] text lines.
pub(crate) fn render_page() -> Vec<u8> {
    let mut page = vec![PAPER; (PAGE_WIDTH * PAGE_HEIGHT * 3) as usize];
    for (line, text) in PROBE_LINES.iter().enumerate() {
        let top = MARGIN_TOP + (line as u32) * LINE_PITCH;
        draw_line(&mut page, MARGIN_LEFT, top, text);
    }
    page
}

/// Width, height, and RGB8 bytes of the probe page, for `seeky-bench modes`,
/// which recognizes the same page as the speed test.
#[doc(hidden)]
#[must_use]
pub fn speed_test_page() -> (u32, u32, Vec<u8>) {
    (PAGE_WIDTH, PAGE_HEIGHT, render_page())
}

/// Whether `engine` reads the probe page: it finds as many lines as the speed
/// test asks for (SPEC-0012-R59). A new OCR pack must, before it replaces the
/// installed one (SPEC-0013-R49).
///
/// # Errors
///
/// What the recognition of the page returns.
#[doc(hidden)]
pub fn reads_speed_test_page(engine: &dyn OcrEngine) -> Result<bool, InferError> {
    let (width, height, bytes) = speed_test_page();
    let image = ImageInput::Rgb8 {
        width,
        height,
        bytes: &bytes,
    };
    let page = engine.recognize_page_detailed(image, &CancelToken::new())?;
    Ok(page.lines.len() >= OCR_PROBE_MIN_LINES)
}

/// Draw one line of text with its top-left corner at `(left, top)`, clipping to
/// the page so a longer line degrades to a shorter one instead of panicking.
fn draw_line(page: &mut [u8], left: u32, top: u32, text: &str) {
    let mut x = left;
    for character in text.chars() {
        if let Some(glyph) = glyph_for(character) {
            for row in 0..GLYPH_ROWS {
                let bits = glyph[row as usize];
                for column in 0..GLYPH_COLUMNS {
                    if bits & (1 << (GLYPH_COLUMNS - 1 - column)) == 0 {
                        continue;
                    }
                    fill_block(page, x + column * GLYPH_SCALE, top + row * GLYPH_SCALE);
                }
            }
        }
        x += GLYPH_ADVANCE * GLYPH_SCALE;
    }
}

/// Paint one `GLYPH_SCALE` × `GLYPH_SCALE` block of ink, clipped to the page.
fn fill_block(page: &mut [u8], x: u32, y: u32) {
    for offset_y in 0..GLYPH_SCALE {
        let py = y + offset_y;
        if py >= PAGE_HEIGHT {
            continue;
        }
        for offset_x in 0..GLYPH_SCALE {
            let px = x + offset_x;
            if px >= PAGE_WIDTH {
                continue;
            }
            let start = ((py * PAGE_WIDTH + px) * 3) as usize;
            page[start..start + 3].fill(INK);
        }
    }
}

/// The glyph for `character`, or `None` when the font has no cell for it.
fn glyph_for(character: char) -> Option<&'static Glyph> {
    let folded = fold(character);
    GLYPHS
        .iter()
        .find(|(key, _)| *key == folded)
        .map(|(_, glyph)| glyph)
}

/// The base capital the font carries for `character`: `ç` and `é` fold to `C`
/// and `E`, and a lowercase letter to its capital.
fn fold(character: char) -> char {
    match character.to_uppercase().next().unwrap_or(character) {
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' => 'A',
        'Ç' => 'C',
        'È' | 'É' | 'Ê' | 'Ë' => 'E',
        'Ì' | 'Í' | 'Î' | 'Ï' => 'I',
        'Ñ' => 'N',
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' => 'O',
        'Ù' | 'Ú' | 'Û' | 'Ü' => 'U',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INK_MAX: u8 = 64;
    const PAPER_MIN: u8 = 240;

    /// Rows of the page that carry ink: at least one pixel below mid-grey.
    fn row_carries_ink(page: &[u8], row: u32) -> bool {
        let start = (row * PAGE_WIDTH * 3) as usize;
        let end = start + (PAGE_WIDTH * 3) as usize;
        page[start..end]
            .as_chunks::<3>()
            .0
            .iter()
            .any(|pixel| pixel.iter().all(|channel| *channel < 128))
    }

    /// The contiguous runs of ink rows the page holds, as `(top, bottom)`.
    fn ink_bands(page: &[u8]) -> Vec<(u32, u32)> {
        let mut bands = Vec::new();
        let mut top: Option<u32> = None;
        for row in 0..PAGE_HEIGHT {
            match (row_carries_ink(page, row), top) {
                (true, None) => top = Some(row),
                (false, Some(start)) => {
                    bands.push((start, row));
                    top = None;
                }
                _ => {}
            }
        }
        if let Some(start) = top {
            bands.push((start, PAGE_HEIGHT));
        }
        bands
    }

    // SPEC-0012-R59: 24 dark 3x text lines in a raster the detector and the
    // recognizer can both read, and nothing else on the page.
    #[test]
    fn synthetic_ocr_probe_page_has_high_contrast_text_bands() {
        let page = render_page();
        assert_eq!(page.len(), (PAGE_WIDTH * PAGE_HEIGHT * 3) as usize);
        assert_eq!(PROBE_LINES.len(), PAGE_LINES);
        for line in PROBE_LINES {
            assert!(line.chars().count() <= 52, "line fits the page: {line}");
        }

        let bands = ink_bands(&page);
        assert_eq!(
            bands.len(),
            PAGE_LINES,
            "one band per drawn line: {bands:?}"
        );
        assert!(bands[0].0 >= 32, "a top margin, not edge to edge");
        assert!(
            bands[bands.len() - 1].1 <= PAGE_HEIGHT - 32,
            "a bottom margin, not edge to edge"
        );

        for (index, (top, bottom)) in bands.iter().enumerate() {
            assert!(
                *bottom - *top >= GLYPH_ROWS * GLYPH_SCALE,
                "band {index} is a scaled text line: {} rows",
                bottom - top
            );
            let mut ink = 0_usize;
            let mut paper = 0_usize;
            let mut left = PAGE_WIDTH;
            let mut right = 0_u32;
            for row in *top..*bottom {
                let start = (row * PAGE_WIDTH * 3) as usize;
                let end = start + (PAGE_WIDTH * 3) as usize;
                for (column, pixel) in page[start..end].as_chunks::<3>().0.iter().enumerate() {
                    let column = u32::try_from(column).unwrap_or(u32::MAX);
                    if pixel.iter().all(|channel| *channel <= INK_MAX) {
                        ink += 1;
                        left = left.min(column);
                        right = right.max(column);
                    } else if pixel.iter().all(|channel| *channel >= PAPER_MIN) {
                        paper += 1;
                    }
                }
            }
            let coverage = ink as f64 / (ink + paper).max(1) as f64;
            assert!(
                (0.02..=0.45).contains(&coverage),
                "band {index} is text, not a filled block: coverage {coverage}"
            );
            assert!(
                right.saturating_sub(left) >= PAGE_WIDTH / 2,
                "band {index} spans a line of text, not one glyph"
            );
        }

        for pair in bands.windows(2) {
            assert!(
                pair[1].0 - pair[0].1 >= GLYPH_SCALE * 4,
                "the bands stay apart, so the detector sees lines: {pair:?}"
            );
        }
    }
}
