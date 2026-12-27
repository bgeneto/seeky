//! The pages of a TIFF (SPEC-0009-R39, ADR-0106).
//!
//! The `image` decoder reads the first directory of a file only, refuses
//! pictures with a palette and gray ones with 2 or 4 bits, and does not decode
//! Group 3. This module walks the chain of directories, hands the decoders the
//! file with the wanted directory first, and decodes those pictures.

use super::image::{ImageDecodeCaps, ImageDecodeError, MemoryLimit, decode_rgb, exceeds_pixel_cap};
use fax::maps::{Mode, black, mode, white};
use fax::{BitReader, ByteReader};
use std::collections::HashSet;
use std::convert::Infallible;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use tiff::{TiffError, decoder::Decoder, decoder::DecodingResult};

const NEW_SUBFILE_TYPE: u16 = 254;
/// Bit 0 of tag 254 marks a reduced picture, bit 2 a mask: neither is a page.
const NOT_A_PAGE: u64 = 0b101;
const WIDTH: u16 = 256;
const HEIGHT: u16 = 257;
const BITS_PER_SAMPLE: u16 = 258;
const COMPRESSION: u16 = 259;
const PHOTOMETRIC: u16 = 262;
const FILL_ORDER: u16 = 266;
const STRIP_OFFSETS: u16 = 273;
const ORIENTATION: u16 = 274;
const SAMPLES_PER_PIXEL: u16 = 277;
const ROWS_PER_STRIP: u16 = 278;
const STRIP_BYTE_COUNTS: u16 = 279;
const T4_OPTIONS: u16 = 292;
const COLOR_MAP: u16 = 320;
const TILE_WIDTH: u16 = 322;

const COMPRESSION_GROUP_3: u64 = 3;
const COMPRESSION_GROUP_4: u64 = 4;
const PHOTOMETRIC_PALETTE: u64 = 3;

/// Far more tags than a picture has; a damaged count does not take memory.
const MAX_TAGS: u64 = 4_096;
/// TIFF numbers pages in 16 bits (tag 297). This also bounds what a damaged
/// chain can take.
const MAX_DIRECTORIES: usize = 65_536;

#[derive(Clone, Copy)]
struct Layout {
    little: bool,
    big: bool,
}

impl Layout {
    fn number(self, bytes: &[u8]) -> u64 {
        let add = |sum: u64, byte: &u8| (sum << 8) | u64::from(*byte);
        if self.little {
            bytes.iter().rev().fold(0, add)
        } else {
            bytes.iter().fold(0, add)
        }
    }

    fn bytes(self, value: u64, size: usize) -> Vec<u8> {
        if self.little {
            value.to_le_bytes()[..size].to_vec()
        } else {
            value.to_be_bytes()[8 - size..].to_vec()
        }
    }

    /// The size of an offset, and of the value field of a tag.
    fn offset_size(self) -> usize {
        if self.big { 8 } else { 4 }
    }
}

struct Tag {
    id: u16,
    kind: u16,
    count: u64,
    /// Where the value field stands in the file.
    at: u64,
}

struct Directory {
    tags: Vec<Tag>,
    next: u64,
    /// Where the offset of the next directory stands in the file.
    link: u64,
}

fn read_number<R: Read + Seek>(
    reader: &mut R,
    layout: Layout,
    at: u64,
    size: usize,
) -> Option<u64> {
    let mut bytes = [0u8; 8];
    reader.seek(SeekFrom::Start(at)).ok()?;
    reader.read_exact(&mut bytes[..size]).ok()?;
    Some(layout.number(&bytes[..size]))
}

/// The layout of the file and the offset of its first directory.
fn header<R: Read + Seek>(reader: &mut R) -> Option<(Layout, u64)> {
    let mut mark = [0u8; 2];
    reader.seek(SeekFrom::Start(0)).ok()?;
    reader.read_exact(&mut mark).ok()?;
    let little = match &mark {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let mut layout = Layout { little, big: false };
    match read_number(reader, layout, 2, 2)? {
        42 => Some((layout, read_number(reader, layout, 4, 4)?)),
        43 if read_number(reader, layout, 4, 2)? == 8 => {
            layout.big = true;
            Some((layout, read_number(reader, layout, 8, 8)?))
        }
        _ => None,
    }
}

fn directory<R: Read + Seek>(reader: &mut R, layout: Layout, offset: u64) -> Option<Directory> {
    let (count_size, tag_size) = if layout.big { (8, 20) } else { (2, 12) };
    let count = read_number(reader, layout, offset, count_size)?;
    if count > MAX_TAGS {
        return None;
    }
    let mut entries = vec![0u8; usize::try_from(count).ok()? * tag_size];
    let start = offset.checked_add(count_size as u64)?;
    reader.seek(SeekFrom::Start(start)).ok()?;
    reader.read_exact(&mut entries).ok()?;
    let width = layout.offset_size();
    let tags = entries
        .chunks_exact(tag_size)
        .zip(0u64..)
        .map(|(entry, index)| Tag {
            id: layout.number(&entry[..2]) as u16,
            kind: layout.number(&entry[2..4]) as u16,
            count: layout.number(&entry[4..4 + width]),
            at: start + index * tag_size as u64 + 4 + width as u64,
        })
        .collect();
    let end = start.checked_add(entries.len() as u64)?;
    // A file that ends here has no further directory.
    let next = read_number(reader, layout, end, width).unwrap_or(0);
    Some(Directory {
        tags,
        next,
        link: end,
    })
}

impl Directory {
    fn tag(&self, id: u16) -> Option<&Tag> {
        self.tags.iter().find(|tag| tag.id == id)
    }

    /// The whole numbers of a tag, at most `limit` of them.
    fn values<R: Read + Seek>(
        &self,
        reader: &mut R,
        layout: Layout,
        id: u16,
        limit: u64,
    ) -> Option<Vec<u64>> {
        let tag = self.tag(id)?;
        let size: u64 = match tag.kind {
            1 => 1,
            3 => 2,
            4 => 4,
            16 => 8,
            _ => return None,
        };
        if tag.count > limit {
            return None;
        }
        let length = tag.count.checked_mul(size)?;
        let at = if length <= layout.offset_size() as u64 {
            tag.at
        } else {
            read_number(reader, layout, tag.at, layout.offset_size())?
        };
        // The values are read before memory is taken for them: a count that
        // the file cannot hold fails here.
        reader.seek(SeekFrom::Start(at)).ok()?;
        let mut bytes = Vec::new();
        reader.take(length).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 == length).then(|| {
            bytes
                .chunks_exact(size as usize)
                .map(|value| layout.number(value))
                .collect()
        })
    }

    fn value<R: Read + Seek>(&self, reader: &mut R, layout: Layout, id: u16) -> Option<u64> {
        self.values(reader, layout, id, 16)?.first().copied()
    }
}

/// The offsets of the directories of the pages, in the order of the main chain.
/// No pixel is read. A chain that comes back to a directory ends there.
pub(crate) fn pages<R: Read + Seek>(reader: &mut R) -> impl Iterator<Item = u64> + '_ {
    let (layout, mut next) =
        header(reader).map_or((None, 0), |(layout, first)| (Some(layout), first));
    let mut seen = HashSet::new();
    std::iter::from_fn(move || {
        let layout = layout?;
        loop {
            let offset = next;
            if offset == 0 || seen.len() == MAX_DIRECTORIES || !seen.insert(offset) {
                return None;
            }
            let found = directory(reader, layout, offset)?;
            next = found.next;
            let kind = found.value(reader, layout, NEW_SUBFILE_TYPE).unwrap_or(0);
            if kind & NOT_A_PAGE == 0 {
                return Some(offset);
            }
        }
    })
}

/// Width and height of the page whose directory is at `offset`.
pub(crate) fn page_size<R: Read + Seek>(reader: &mut R, offset: u64) -> Option<(u32, u32)> {
    let (layout, _) = header(reader)?;
    let found = directory(reader, layout, offset)?;
    let mut side = |id| {
        found
            .value(reader, layout, id)
            .and_then(|value| u32::try_from(value).ok())
    };
    Some((side(WIDTH)?, side(HEIGHT)?))
}

/// The orientation tag of the page, as TIFF and EXIF number it.
pub(crate) fn orientation(bytes: &[u8], offset: u64) -> Option<u8> {
    let mut reader = Cursor::new(bytes);
    let (layout, _) = header(&mut reader)?;
    let found = directory(&mut reader, layout, offset)?;
    u8::try_from(found.value(&mut reader, layout, ORIENTATION)?).ok()
}

/// A page, with what its decoder needs.
struct Page<'a> {
    bytes: &'a [u8],
    layout: Layout,
    offset: u64,
    directory: Directory,
    width: u32,
    height: u32,
}

impl Page<'_> {
    fn values(&self, id: u16, limit: u64) -> Option<Vec<u64>> {
        self.directory
            .values(&mut Cursor::new(self.bytes), self.layout, id, limit)
    }

    fn value(&self, id: u16) -> Option<u64> {
        self.directory
            .value(&mut Cursor::new(self.bytes), self.layout, id)
    }

    /// A gray picture with 2 or 4 bits for a pixel.
    fn is_coarse_gray(&self) -> bool {
        matches!(self.value(PHOTOMETRIC), Some(0 | 1))
            && matches!(self.value(BITS_PER_SAMPLE), Some(2 | 4))
            && self.value(SAMPLES_PER_PIXEL).unwrap_or(1) == 1
    }

    /// The file with this page as its only directory, without a copy. The
    /// chain ends here because the `tiff` decoder refuses a file whose chain
    /// comes back, which the other pages must not pay for.
    fn alone(&self) -> Patched<'_> {
        let size = self.layout.offset_size();
        Patched {
            inner: Cursor::new(self.bytes),
            patches: vec![
                (size as u64, self.layout.bytes(self.offset, size)),
                (self.directory.link, self.layout.bytes(0, size)),
            ],
        }
    }
}

/// Decode the page whose directory is at `offset`.
pub(crate) fn decode_page(
    bytes: &[u8],
    offset: u64,
    caps: &ImageDecodeCaps,
    limit: Option<MemoryLimit>,
) -> Result<(u32, u32, Vec<u8>), ImageDecodeError> {
    let mut reader = Cursor::new(bytes);
    let (layout, _) = header(&mut reader).ok_or(ImageDecodeError::DecodeFailed)?;
    let found = directory(&mut reader, layout, offset).ok_or(ImageDecodeError::DecodeFailed)?;
    let (width, height) = page_size(&mut reader, offset)
        .filter(|(width, height)| *width > 0 && *height > 0)
        .ok_or(ImageDecodeError::DecodeFailed)?;
    if exceeds_pixel_cap(width, height, caps.max_pixels) {
        return Err(ImageDecodeError::ImageTooLarge);
    }
    let page = Page {
        bytes,
        layout,
        offset,
        directory: found,
        width,
        height,
    };
    let compression = page.value(COMPRESSION);
    // The `tiff` decoder does not read Group 4 with the lowest bit first.
    let reversed_group_4 =
        compression == Some(COMPRESSION_GROUP_4) && page.value(FILL_ORDER) == Some(2);
    if compression == Some(COMPRESSION_GROUP_3) || reversed_group_4 {
        fax_lines(&page, reversed_group_4)
    } else if page.value(PHOTOMETRIC) == Some(PHOTOMETRIC_PALETTE) || page.is_coarse_gray() {
        indexed(&page, caps)
    } else {
        let reader = BufReader::new(page.alone());
        decode_rgb(reader, image::ImageFormat::Tiff, caps, limit)
    }
}

/// The bytes of a file with a few of them replaced.
struct Patched<'a> {
    inner: Cursor<&'a [u8]>,
    patches: Vec<(u64, Vec<u8>)>,
}

impl Read for Patched<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let start = self.inner.position();
        let read = self.inner.read(buffer)?;
        for (at, bytes) in &self.patches {
            for (place, &byte) in (*at..).zip(bytes) {
                if let Some(index) = place.checked_sub(start)
                    && index < read as u64
                {
                    buffer[index as usize] = byte;
                }
            }
        }
        Ok(read)
    }
}

impl Seek for Patched<'_> {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(position)
    }
}

/// A picture whose pixels are indexes: into the colour map of a palette, or
/// into the steps from black to white of a coarse gray picture. The `tiff`
/// decoder refuses the photometric value of a palette, so it is given the page
/// as a gray one and returns the indexes.
fn indexed(
    page: &Page<'_>,
    caps: &ImageDecodeCaps,
) -> Result<(u32, u32, Vec<u8>), ImageDecodeError> {
    let bits = page.value(BITS_PER_SAMPLE).unwrap_or(1);
    if !matches!(bits, 1 | 2 | 4 | 8) || page.value(SAMPLES_PER_PIXEL).unwrap_or(1) != 1 {
        return Err(ImageDecodeError::UnsupportedImage);
    }
    let colours = 1_usize << bits;
    let map = match page.value(PHOTOMETRIC) {
        Some(PHOTOMETRIC_PALETTE) => page
            .values(COLOR_MAP, 3 * colours as u64)
            .filter(|map| map.len() == 3 * colours)
            .ok_or(ImageDecodeError::DecodeFailed)?,
        kind => {
            let last = colours as u64 - 1;
            let step = |index| if kind == Some(0) { last - index } else { index };
            let grays = (0..=last).map(|index| step(index) * 65_535 / last);
            grays.clone().chain(grays.clone()).chain(grays).collect()
        }
    };

    let tag = page
        .directory
        .tag(PHOTOMETRIC)
        .ok_or(ImageDecodeError::DecodeFailed)?;
    let size = if tag.kind == 4 { 4 } else { 2 };
    let mut reader = page.alone();
    reader.patches.push((tag.at, page.layout.bytes(1, size)));
    let mut limits = tiff::decoder::Limits::default();
    limits.decoding_buffer_size = caps.max_pixels as usize;
    let indexes = Decoder::new(reader)
        .map(|decoder| decoder.with_limits(limits))
        .and_then(|mut decoder| decoder.read_image())
        .map_err(|error| map_tiff_error(&error))?;
    let DecodingResult::U8(indexes) = indexes else {
        return Err(ImageDecodeError::DecodeFailed);
    };

    let (width, height) = (page.width as usize, page.height as usize);
    let bits = bits as usize;
    let row_bytes = (width * bits).div_ceil(8);
    if indexes.len() < row_bytes * height {
        return Err(ImageDecodeError::DecodeFailed);
    }
    let mut rgb = Vec::with_capacity(width * height * 3);
    for row in indexes.chunks_exact(row_bytes).take(height) {
        for x in 0..width {
            let shift = 8 - bits - (x * bits) % 8;
            let index = usize::from(row[x * bits / 8] >> shift) & (colours - 1);
            // The map holds all reds, then all greens, then all blues, each in
            // 16 bits.
            for plane in 0..3 {
                rgb.push((map[plane * colours + index] >> 8) as u8);
            }
        }
    }
    Ok((page.width, page.height, rgb))
}

fn map_tiff_error(error: &TiffError) -> ImageDecodeError {
    match error {
        TiffError::UnsupportedError(_) => ImageDecodeError::UnsupportedImage,
        TiffError::LimitsExceeded => ImageDecodeError::ImageTooLarge,
        _ => ImageDecodeError::DecodeFailed,
    }
}

/// A bilevel fax picture: Group 3 (ITU-T T.4), one- or two-dimensional, or
/// Group 4 (T.6), where every line refers to the one above.
fn fax_lines(page: &Page<'_>, group_4: bool) -> Result<(u32, u32, Vec<u8>), ImageDecodeError> {
    let options = if group_4 {
        0
    } else {
        page.value(T4_OPTIONS).unwrap_or(0)
    };
    let photometric = page.value(PHOTOMETRIC).unwrap_or(0);
    // Bit 1 of the options allows uncompressed stretches inside a line.
    if options & 0b10 != 0
        || photometric > 1
        || page.value(BITS_PER_SAMPLE).unwrap_or(1) != 1
        || page.value(SAMPLES_PER_PIXEL).unwrap_or(1) != 1
        || page.directory.tag(TILE_WIDTH).is_some()
    {
        return Err(ImageDecodeError::UnsupportedImage);
    }
    let two_dimensional = options & 0b1 != 0;
    let reversed = page.value(FILL_ORDER) == Some(2);
    // The codes speak of white and black runs; the tag says what a white run
    // is on the page.
    let (paper, ink) = if photometric == 0 { (255, 0) } else { (0, 255) };
    let (width, height) = (page.width as usize, page.height as usize);
    let rows_per_strip = page
        .value(ROWS_PER_STRIP)
        .and_then(|rows| usize::try_from(rows).ok())
        .filter(|rows| *rows > 0)
        .unwrap_or(height)
        .min(height);
    let strips = height.div_ceil(rows_per_strip);
    let offsets = page.values(STRIP_OFFSETS, strips as u64);
    let counts = page.values(STRIP_BYTE_COUNTS, strips as u64);
    let (Some(offsets), Some(counts)) = (offsets, counts) else {
        return Err(ImageDecodeError::DecodeFailed);
    };
    if offsets.len() != strips || counts.len() != strips {
        return Err(ImageDecodeError::DecodeFailed);
    }

    let mut rgb = vec![paper; width * height * 3];
    let mut rows = rgb.chunks_exact_mut(width * 3);
    let (mut reference, mut changes) = (Vec::new(), Vec::new());
    for (&offset, &count) in offsets.iter().zip(&counts) {
        let data = usize::try_from(offset)
            .ok()
            .zip(usize::try_from(count).ok())
            .and_then(|(start, length)| page.bytes.get(start..start.checked_add(length)?))
            .ok_or(ImageDecodeError::DecodeFailed)?;
        // Two bytes of zeros after the data: the code tables look ahead, also
        // at the last code of a strip.
        let mut bits = ByteReader::new(
            data.iter()
                .map(move |&byte| if reversed { byte.reverse_bits() } else { byte })
                .chain([0, 0])
                .map(Ok::<u8, Infallible>),
        )
        .map_err(|never| match never {})?;
        // The first line of a strip refers to no line of another strip.
        reference.clear();
        for row in rows.by_ref().take(rows_per_strip) {
            changes.clear();
            if group_4 {
                line_from_reference(&mut bits, page.width, &reference, &mut changes)
            } else {
                line(
                    &mut bits,
                    two_dimensional,
                    page.width,
                    &reference,
                    &mut changes,
                )
            }
            .ok_or(ImageDecodeError::DecodeFailed)?;
            for black in changes.chunks(2) {
                let end = black.get(1).copied().unwrap_or(page.width);
                row[black[0] as usize * 3..end as usize * 3].fill(ink);
            }
            std::mem::swap(&mut reference, &mut changes);
        }
    }
    Ok((page.width, page.height, rgb))
}

/// Skips the fill bits and the end-of-line mark before a line, when one is
/// there. No run and no mode starts with eleven zeros.
fn end_of_line(bits: &mut impl BitReader) -> bool {
    if bits.peek(11) != Some(0) {
        return false;
    }
    while bits.peek(1) == Some(0) {
        let _ = bits.consume(1);
    }
    let _ = bits.consume(1);
    true
}

/// One line, as the positions where its colour changes; it starts white.
/// `None` when the data is not a line of `width` pixels.
fn line(
    bits: &mut impl BitReader,
    two_dimensional: bool,
    width: u32,
    reference: &[u32],
    changes: &mut Vec<u32>,
) -> Option<()> {
    let marked = end_of_line(bits);
    if two_dimensional {
        // A bit after the mark tells how the line is coded: 1 is by itself.
        let by_itself = bits.peek(1)? == 1;
        let _ = bits.consume(1);
        if !marked {
            return None;
        }
        if !by_itself {
            return line_from_reference(bits, width, reference, changes);
        }
    }
    let (mut at, mut black) = (0, false);
    while at < width {
        at += run(bits, black, width - at)?;
        change(changes, at, width);
        black = !black;
    }
    Some(())
}

/// The two-dimensional code of T.4, section 4.2: each change stands relative to
/// the line above.
fn line_from_reference(
    bits: &mut impl BitReader,
    width: u32,
    reference: &[u32],
    changes: &mut Vec<u32>,
) -> Option<()> {
    // `None` stands before the first pixel.
    let mut a0: Option<u32> = None;
    let mut black = false;
    while a0.is_none_or(|a0| a0 < width) {
        // b1: the first change above, right of a0, to the colour that a0 does
        // not have. Changes at even places go to black.
        let mut first = reference.partition_point(|&change| a0.is_some_and(|a0| change <= a0));
        if (first % 2 == 1) != black {
            first += 1;
        }
        let b1 = reference.get(first).copied().unwrap_or(width);
        let b2 = reference.get(first + 1).copied().unwrap_or(width);
        match mode::decode(bits)? {
            // The run goes on to below b2.
            Mode::Pass => a0 = Some(b2),
            Mode::Vertical(delta) => {
                let a1 = b1.checked_add_signed(i32::from(delta))?;
                if a1 > width || a0.is_some_and(|a0| a1 <= a0) {
                    return None;
                }
                change(changes, a1, width);
                black = !black;
                a0 = Some(a1);
            }
            Mode::Horizontal => {
                let start = a0.unwrap_or(0);
                let a1 = start + run(bits, black, width - start)?;
                let a2 = a1 + run(bits, !black, width - a1)?;
                change(changes, a1, width);
                change(changes, a2, width);
                a0 = Some(a2);
            }
            Mode::Extension | Mode::EOF => return None,
        }
    }
    Some(())
}

/// The length of one run, at most `room`.
fn run(bits: &mut impl BitReader, is_black: bool, room: u32) -> Option<u32> {
    let mut length = 0;
    loop {
        let part = if is_black {
            black::decode(bits)
        } else {
            white::decode(bits)
        }?;
        length += u32::from(part);
        if length > room {
            return None;
        }
        // Codes of 64 and more are followed by the rest of the run.
        if part < 64 {
            return Some(length);
        }
    }
}

/// Note a change of colour. Two at one place are none.
fn change(changes: &mut Vec<u32>, at: u32, width: u32) {
    if at >= width {
        return;
    }
    if changes.last() == Some(&at) {
        changes.pop();
    } else {
        changes.push(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::image::{ImageDocument, decode_image_file, decode_image_page};

    /// One directory of a test file: tags of the type SHORT (3) or LONG (4),
    /// and the strips of the picture.
    #[derive(Clone, Default)]
    struct Dir {
        tags: Vec<(u16, u16, Vec<u32>)>,
        strips: Vec<Vec<u8>>,
    }

    impl Dir {
        fn new(width: u32, height: u32) -> Self {
            Self::default()
                .tag(WIDTH, 4, &[width])
                .tag(HEIGHT, 4, &[height])
        }

        fn tag(mut self, id: u16, kind: u16, values: &[u32]) -> Self {
            self.tags.retain(|tag| tag.0 != id);
            self.tags.push((id, kind, values.to_vec()));
            self
        }

        fn strips(mut self, strips: &[Vec<u8>]) -> Self {
            self.strips = strips.to_vec();
            self
        }

        /// An uncompressed gray picture of one shade.
        fn gray(width: u32, height: u32, shade: u8) -> Self {
            Self::new(width, height)
                .tag(BITS_PER_SAMPLE, 3, &[8])
                .tag(PHOTOMETRIC, 3, &[1])
                .strips(&[vec![shade; (width * height) as usize]])
        }
    }

    /// A TIFF of the directories, classic or big, in either byte order. The
    /// last one points to the directory `back_to`, when one is given.
    fn file(little: bool, big: bool, directories: &[Dir], back_to: Option<usize>) -> Vec<u8> {
        let put = |out: &mut Vec<u8>, value: u64, size: usize| {
            if little {
                out.extend_from_slice(&value.to_le_bytes()[..size]);
            } else {
                out.extend_from_slice(&value.to_be_bytes()[8 - size..]);
            }
        };
        let offset_size = if big { 8 } else { 4 };
        let mut out = if little { b"II" } else { b"MM" }.to_vec();
        if big {
            put(&mut out, 43, 2);
            put(&mut out, 8, 2);
            put(&mut out, 0, 2);
        } else {
            put(&mut out, 42, 2);
        }
        // Where the offset of the next directory is to be written.
        let mut link = out.len();
        put(&mut out, 0, offset_size);
        let patch = |out: &mut Vec<u8>, at: usize, value: u64| {
            let mut bytes = Vec::new();
            put(&mut bytes, value, offset_size);
            out[at..at + offset_size].copy_from_slice(&bytes);
        };

        let mut places = Vec::new();
        for directory in directories {
            let mut tags = directory.tags.clone();
            let mut offsets = Vec::new();
            for strip in &directory.strips {
                offsets.push(out.len() as u32);
                out.extend_from_slice(strip);
            }
            if !offsets.is_empty() {
                let counts = directory.strips.iter().map(|strip| strip.len() as u32);
                tags.push((STRIP_OFFSETS, 4, offsets));
                tags.push((STRIP_BYTE_COUNTS, 4, counts.collect()));
            }
            tags.sort_by_key(|tag| tag.0);
            // Values that do not fit in a tag stand before the directory.
            let entries: Vec<(u16, u16, u64, Vec<u8>)> = tags
                .into_iter()
                .map(|(id, kind, values)| {
                    let mut bytes = Vec::new();
                    for &value in &values {
                        put(&mut bytes, u64::from(value), if kind == 3 { 2 } else { 4 });
                    }
                    if bytes.len() > offset_size {
                        let at = out.len() as u64;
                        out.append(&mut bytes);
                        put(&mut bytes, at, offset_size);
                    }
                    bytes.resize(offset_size, 0);
                    (id, kind, values.len() as u64, bytes)
                })
                .collect();
            places.push(out.len() as u64);
            let at = out.len() as u64;
            patch(&mut out, link, at);
            put(&mut out, entries.len() as u64, if big { 8 } else { 2 });
            for (id, kind, count, value) in entries {
                put(&mut out, u64::from(id), 2);
                put(&mut out, u64::from(kind), 2);
                put(&mut out, count, offset_size);
                out.extend_from_slice(&value);
            }
            link = out.len();
            put(&mut out, 0, offset_size);
        }
        if let Some(back_to) = back_to {
            patch(&mut out, link, places[back_to]);
        }
        out
    }

    fn one(directory: Dir) -> Vec<u8> {
        file(true, false, &[directory], None)
    }

    fn page(bytes: &[u8], page: u32) -> Result<ImageDocument, ImageDecodeError> {
        decode_image_page(bytes, page, &ImageDecodeCaps::provisional())
    }

    // SPEC-0009-R39
    #[test]
    fn a_thumbnail_in_a_tiff_is_not_a_page() {
        let thumbnail = |kind: u32| Dir::gray(4, 4, 99).tag(NEW_SUBFILE_TYPE, 4, &[kind]);
        let directories = [
            Dir::gray(8, 8, 10),
            thumbnail(1),
            // A mask, and a mask of a reduced picture.
            thumbnail(4),
            thumbnail(5),
            // Bit 1 marks one page of several.
            Dir::gray(8, 8, 20).tag(NEW_SUBFILE_TYPE, 4, &[2]),
        ];
        // The last directory points back to the first page.
        for (little, big, back_to) in [
            (true, false, None),
            (false, false, None),
            (true, true, None),
            (false, true, None),
            (true, false, Some(0)),
            (true, false, Some(4)),
        ] {
            let bytes = file(little, big, &directories, back_to);
            let case = format!("little {little}, big {big}, back to {back_to:?}");
            for (number, shade) in [(1, 10), (2, 20)] {
                let document = page(&bytes, number).expect(&case);
                assert_eq!(document.page_count, 2, "{case}");
                assert_eq!(document.page, number, "{case}");
                assert_eq!(document.rgb[..3], [shade; 3], "{case}");
            }
            assert_eq!(page(&bytes, 3), Err(ImageDecodeError::DecodeFailed));
            assert_eq!(page(&bytes, 0), Err(ImageDecodeError::DecodeFailed));
        }
    }

    /// The bits of `code`, the first one highest, padded to bytes. Spaces
    /// separate codes. `E` is an end-of-line mark, `F` one with fill bits before
    /// it so that it ends on a byte boundary.
    fn packed(code: &str) -> Vec<u8> {
        let mut bits = Vec::new();
        for symbol in code.chars() {
            match symbol {
                '0' | '1' => bits.push(symbol == '1'),
                'E' | 'F' => {
                    while symbol == 'F' && (bits.len() + 12) % 8 != 0 {
                        bits.push(false);
                    }
                    bits.extend([false; 11]);
                    bits.push(true);
                }
                _ => {}
            }
        }
        bits.chunks(8)
            .map(|byte| {
                (0..8).fold(0, |sum, at| {
                    (sum << 1) | u8::from(byte.get(at) == Some(&true))
                })
            })
            .collect()
    }

    /// `#` is black and `.` is white, as RGB.
    fn drawn(rows: &[&str]) -> Vec<u8> {
        rows.iter()
            .flat_map(|row| row.chars())
            .flat_map(|pixel| [if pixel == '#' { 0 } else { 255 }; 3])
            .collect()
    }

    fn fax(width: u32, height: u32, compression: u32, strips: &[Vec<u8>]) -> Dir {
        Dir::new(width, height)
            .tag(BITS_PER_SAMPLE, 3, &[1])
            .tag(COMPRESSION, 3, &[compression])
            .tag(PHOTOMETRIC, 3, &[0])
            .strips(strips)
    }

    // SPEC-0009-R39. The codes are written by hand from the tables of ITU-T T.4,
    // so the decoder is not tested against itself.
    #[test]
    fn a_group_3_tiff_is_decoded() {
        let rows = [
            "....####....####",
            "....####....####",
            ".....####....###",
            "................",
            "################",
        ];
        // Runs: white 4 = 1011, black 4 = 011, white 5 = 1100, black 3 = 10,
        // white 16 = 101010, white 0 = 00110101, black 16 = 0000010111.
        let first = "1011 011 1011 011";
        let third = "1100 011 1011 10";
        let white = "101010";
        let black = "00110101 0000010111";
        let one_dimensional = |mark: &str| {
            packed(&format!(
                "{mark} {first} {mark} {first} {mark} {third} {mark} {white} {mark} {black}"
            ))
        };
        // Two dimensions: the bit after a mark is 1 for a line coded by itself
        // and 0 for one coded from the line above, with the modes V0 = 1,
        // VR1 = 011, VR3 = 0000011, pass = 0001 and horizontal = 001.
        let two_dimensional = packed(&format!(
            "E 1 {first} E 0 1 1 1 1 E 0 011 011 011 1 E 0 0001 0000011 E 0 001 {black}"
        ));
        let expected = drawn(&rows);
        let check = |directory: Dir, expected: &[u8], case: &str| {
            let document = page(&one(directory), 1).expect(case);
            assert_eq!((document.width, document.height), (16, 5), "{case}");
            assert_eq!(document.rgb, expected, "{case}");
        };

        let data = one_dimensional("E");
        check(fax(16, 5, 3, std::slice::from_ref(&data)), &expected, "1D");
        check(
            fax(16, 5, 3, &[one_dimensional("F")]).tag(T4_OPTIONS, 4, &[4]),
            &expected,
            "fill bits",
        );
        check(
            fax(16, 5, 3, std::slice::from_ref(&two_dimensional)).tag(T4_OPTIONS, 4, &[1]),
            &expected,
            "2D",
        );
        let reversed: Vec<u8> = data.iter().map(|byte| byte.reverse_bits()).collect();
        check(
            fax(16, 5, 3, &[reversed]).tag(FILL_ORDER, 3, &[2]),
            &expected,
            "lowest bit first",
        );
        let inverted: Vec<u8> = expected.iter().map(|shade| 255 - shade).collect();
        check(
            fax(16, 5, 3, &[data]).tag(PHOTOMETRIC, 3, &[1]),
            &inverted,
            "black is zero",
        );
        // The first line of a strip refers to no other strip.
        let strips = [
            packed(&format!("E 1 {first} E 0 1 1 1 1")),
            packed(&format!("E 0 001 1100 011 001 1011 10 E 1 {white}")),
            packed(&format!("E 1 {black}")),
        ];
        check(
            fax(16, 5, 3, &strips)
                .tag(T4_OPTIONS, 4, &[1])
                .tag(ROWS_PER_STRIP, 4, &[2]),
            &expected,
            "strips",
        );

        // Runs of 64 and more: white 70 = 64 (11011) and 6 (1110), black 130 =
        // 128 (000011001000) and 2 (11).
        let long = one(fax(200, 1, 3, &[packed("E 11011 1110 000011001000 11")]));
        let row = format!("{}{}", ".".repeat(70), "#".repeat(130));
        assert_eq!(page(&long, 1).expect("long runs").rgb, drawn(&[&row]));

        // Group 4 with the lowest bit first, from the encoder of the `fax`
        // crate.
        let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
        for row in rows {
            let pixels = row.chars().map(|pixel| match pixel {
                '#' => fax::Color::Black,
                _ => fax::Color::White,
            });
            encoder.encode_line(pixels, 16).expect("encode");
        }
        let group_4 = encoder.finish().expect("encode").finish();
        let reversed: Vec<u8> = group_4.iter().map(|byte| byte.reverse_bits()).collect();
        check(
            fax(16, 5, 4, &[reversed]).tag(FILL_ORDER, 3, &[2]),
            &expected,
            "Group 4, lowest bit first",
        );
        check(fax(16, 5, 4, &[group_4]), &expected, "Group 4");

        // Data that is not a picture of this size.
        for data in [
            packed("E 1011 011"),
            packed("E 101010 101010 101010 101010 101010"),
            packed(&format!("E {first}")),
        ] {
            let damaged = one(fax(8, 5, 3, &[data]));
            assert_eq!(page(&damaged, 1), Err(ImageDecodeError::DecodeFailed));
        }
    }

    /// PackBits, as runs of literal bytes only.
    fn pack_bits(bytes: &[u8]) -> Vec<u8> {
        bytes
            .chunks(128)
            .flat_map(|run| std::iter::once((run.len() - 1) as u8).chain(run.iter().copied()))
            .collect()
    }

    // SPEC-0009-R39
    #[test]
    fn a_palette_tiff_is_decoded() {
        let colours: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [10, 20, 30]];
        // Three pixels in a row, so that the rows of small indexes are padded.
        let indexes: [[u8; 3]; 3] = [[0, 1, 2], [3, 2, 1], [1, 1, 0]];
        let expected: Vec<u8> = indexes
            .iter()
            .flatten()
            .flat_map(|&index| colours[usize::from(index)])
            .collect();
        for bits in [2u32, 4, 8] {
            // All reds, then all greens, then all blues, each in 16 bits.
            let map: Vec<u32> = (0..3)
                .flat_map(|plane| {
                    (0..1 << bits).map(move |index: usize| {
                        colours
                            .get(index)
                            .map_or(0, |colour| u32::from(colour[plane]) * 257)
                    })
                })
                .collect();
            let rows: Vec<Vec<u8>> = indexes
                .iter()
                .map(|row| {
                    let mut out = vec![0u8; (3 * bits as usize).div_ceil(8)];
                    for (x, &index) in row.iter().enumerate() {
                        let at = x * bits as usize;
                        out[at / 8] |= index << (8 - bits as usize - at % 8);
                    }
                    out
                })
                .collect();
            let directory = Dir::new(3, 3)
                .tag(BITS_PER_SAMPLE, 3, &[bits])
                .tag(PHOTOMETRIC, 3, &[3])
                .tag(COLOR_MAP, 3, &map);
            // One strip, and a packed strip for each row.
            for (case, directory) in [
                ("one strip", directory.clone().strips(&[rows.concat()])),
                (
                    "packed strips",
                    directory
                        .clone()
                        .tag(COMPRESSION, 3, &[32_773])
                        .tag(ROWS_PER_STRIP, 4, &[1])
                        .strips(&rows.iter().map(|row| pack_bits(row)).collect::<Vec<_>>()),
                ),
            ] {
                for little in [true, false] {
                    let bytes = file(little, false, std::slice::from_ref(&directory), None);
                    let document = page(&bytes, 1).expect(case);
                    assert_eq!(document.rgb, expected, "{case}, {bits} bits, {little}");
                }
            }
            // The same rows as steps of gray, from black and from white.
            for (photometric, bits) in [(1, bits), (0, bits)] {
                if bits == 8 {
                    continue;
                }
                let gray = page(
                    &one(directory
                        .clone()
                        .tag(PHOTOMETRIC, 3, &[photometric])
                        .strips(&[rows.concat()])),
                    1,
                )
                .expect("coarse gray");
                let last = (1_u32 << bits) - 1;
                let expected: Vec<u8> = indexes
                    .iter()
                    .flatten()
                    .map(|&index| {
                        if photometric == 0 {
                            last - u32::from(index)
                        } else {
                            u32::from(index)
                        }
                    })
                    .flat_map(|step| [(step * 255 / last) as u8; 3])
                    .collect();
                assert_eq!(gray.rgb, expected, "{bits} bits, {photometric}");
            }
            let without_map = one(Dir::new(3, 3)
                .tag(BITS_PER_SAMPLE, 3, &[bits])
                .tag(PHOTOMETRIC, 3, &[3])
                .strips(&[rows.concat()]));
            assert_eq!(page(&without_map, 1), Err(ImageDecodeError::DecodeFailed));
        }
    }

    // SPEC-0009-R39 and R17
    #[test]
    fn an_unknown_tiff_compression_is_unsupported_not_damaged() {
        // 2 is the fax code without marks, 9999 no compression at all.
        for compression in [2, 9_999] {
            let bytes = one(Dir::gray(8, 8, 10).tag(COMPRESSION, 3, &[compression]));
            assert_eq!(
                page(&bytes, 1),
                Err(ImageDecodeError::UnsupportedImage),
                "{compression}"
            );
        }
        // Group 3 with uncompressed stretches, which this build does not read.
        let bytes = one(fax(8, 8, 3, &[vec![0; 8]]).tag(T4_OPTIONS, 4, &[2]));
        assert_eq!(page(&bytes, 1), Err(ImageDecodeError::UnsupportedImage));
        // A PackBits strip that ends inside a run is damage.
        let bytes = one(Dir::gray(8, 8, 10)
            .tag(COMPRESSION, 3, &[32_773])
            .strips(&[vec![63, 10]]));
        assert_eq!(page(&bytes, 1), Err(ImageDecodeError::DecodeFailed));
    }

    // SPEC-0009-R17: no damage to these readers is a panic.
    #[test]
    fn a_damaged_tiff_never_panics() {
        let palette = Dir::new(8, 2)
            .tag(BITS_PER_SAMPLE, 3, &[4])
            .tag(PHOTOMETRIC, 3, &[3])
            .tag(COLOR_MAP, 3, &[0; 48])
            .strips(&[vec![0x10; 8]]);
        let group_3 =
            fax(16, 2, 3, &[packed("E 1 1011 011 1011 011 E 0 1 1 1 1")]).tag(T4_OPTIONS, 4, &[1]);
        for directories in [[palette, group_3.clone()], [group_3, Dir::gray(4, 4, 7)]] {
            let good = file(true, false, &directories, None);
            let cut = (0..good.len()).map(|length| good[..length].to_vec());
            let changed = (0..good.len()).flat_map(|at| {
                [0x00, 0x01, 0x80, 0xFF].map(|value| {
                    let mut bytes = good.clone();
                    bytes[at] = value;
                    bytes
                })
            });
            for bytes in cut.chain(changed) {
                let _ = decode_image_file(&bytes, &ImageDecodeCaps::provisional());
                let _ = page(&bytes, 2);
            }
        }
    }
}
