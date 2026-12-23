//! What a photo or video says besides the picture and sound: where and when it
//! was taken, with what, and by whom. Nobody who sends one means to send that.

use anyhow::{Context, Result};
use memmap2::{MmapMut, MmapOptions};
use quick_xml::events::{BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Chunks of a PNG that matter for how it looks, besides the critical ones.
const PNG_KEPT: [&[u8]; 14] = [
    b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"cICP", b"mDCV", b"cLLI", b"sBIT", b"bKGD",
    b"pHYs", b"acTL", b"fcTL", b"fdAT",
];

/// What a file of boxes begins with.
const STARTS: [&[u8]; 6] = [b"ftyp", b"moov", b"mdat", b"wide", b"free", b"skip"];
/// More pieces than any camera makes, but no work.
const MOST_PARTS: usize = 100_000;
/// Hours of a video that has one for each picture.
const MOST_CHUNKS: usize = 1_000_000;

const EMPTY_XMP: &[u8] = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>";

const REFUSAL: &str =
    "Meron can't take hidden details, such as the location, out of this file. It may be damaged.";

/// A file on its way out, cleaned as by [`without_metadata`]. It may be a video
/// of gigabytes, so that isn't read as a whole. The file itself isn't changed.
pub enum Cleaned {
    AsItIs(File, u64),
    Picture(Vec<u8>),
    /// With where it ends.
    Video(MmapMut, usize),
}

impl Cleaned {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut start = Vec::new();
        (&mut file).take(12).read_to_end(&mut start)?;
        file.seek(SeekFrom::Start(0))?;
        if is_picture(&start) {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            return Ok(Self::Picture(without_metadata(bytes)?));
        }
        // Only a file of boxes has one of these there.
        if !start.get(4..8).is_some_and(|kind| STARTS.contains(&kind)) {
            return Ok(Self::AsItIs(file, size));
        }
        // SAFETY: The file is a copy of Meron's own that nothing writes to.
        // What is changed in the mapping stays in memory.
        let mut bytes = unsafe { MmapOptions::new().map_copy(&file)? };
        if !is_boxes(&bytes) {
            return Ok(Self::AsItIs(file, size));
        }
        let end = boxes(&mut bytes, false).context(REFUSAL)?;
        Ok(Self::Video(bytes, end))
    }

    pub fn len(&self) -> u64 {
        match self {
            Self::AsItIs(_, size) => *size,
            Self::Picture(bytes) => bytes.len() as u64,
            Self::Video(_, end) => *end as u64,
        }
    }

    /// The bytes from `at` on, `most` of them unless it ends before.
    pub fn piece(&mut self, at: u64, most: usize) -> Result<Vec<u8>> {
        let bytes = match self {
            Self::AsItIs(file, _) => {
                let mut bytes = Vec::with_capacity(most);
                file.seek(SeekFrom::Start(at))?;
                file.take(most as u64).read_to_end(&mut bytes)?;
                return Ok(bytes);
            }
            Self::Picture(bytes) => &bytes[..],
            Self::Video(bytes, end) => &bytes[..*end],
        };
        let from = bytes.len().min(at as usize);
        let to = bytes.len().min(from + most);
        Ok(bytes[from..to].to_vec())
    }
}

fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xd8, 0xff])
}

fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

fn is_webp(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
}

fn is_picture(bytes: &[u8]) -> bool {
    is_jpeg(bytes) || is_png(bytes) || is_webp(bytes)
}

/// A photo or video without the rest. The picture itself stays as it is, bit by
/// bit. Anything but a JPEG, PNG, WebP, HEIC, AVIF, MP4 or QuickTime file comes
/// back unchanged, and so does music, whose title and artist are meant to be
/// seen.
pub fn without_metadata(mut bytes: Vec<u8>) -> Result<Vec<u8>> {
    let cleaned = if is_jpeg(&bytes) {
        jpeg(&mut bytes).map(|end| {
            bytes.truncate(end);
            bytes
        })
    } else if is_png(&bytes) {
        png(&bytes)
    } else if is_webp(&bytes) {
        webp(&bytes)
    } else if is_boxes(&bytes) {
        boxes(&mut bytes, false).map(|end| {
            bytes.truncate(end);
            bytes
        })
    } else {
        return Ok(bytes);
    };
    cleaned.context(REFUSAL)
}

/// Says where in a photo's file its other pictures and its video are, and how
/// they make an HDR photo brighter.
const LOOKS: [&str; 8] = [
    "http://ns.adobe.com/hdr-gain-map/1.0/",
    "http://ns.apple.com/HDRGainMap/1.0/",
    "http://ns.apple.com/pixeldatainfo/1.0/",
    "http://ns.google.com/photos/1.0/camera/",
    "http://ns.google.com/photos/1.0/container/",
    "http://ns.google.com/photos/1.0/container/item/",
    // How a picture or video is wrapped around the viewer.
    "http://ns.google.com/photos/1.0/panorama/",
    "http://ns.google.com/videos/1.0/spherical/",
];
/// What the same places say about the camera, and when and how it was used.
const PRIVATE: [&str; 9] = [
    "FirstPhotoDate",
    "LastPhotoDate",
    "SourcePhotosCount",
    "ExposureLockUsed",
    "CaptureSoftware",
    // Not the one that says when in its video a motion photo is.
    "Timestamp",
    "SourceCount",
    "hdrp_makernote",
    "shot_log_data",
];
/// Must be there, but not what it says.
const NAMELESS: &str = "StitchingSoftware";
/// What that is written in.
const FRAME: [&str; 2] = [
    "adobe:ns:meta/",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
];

/// What an XMP note says of how to show the photo. `None` if it doesn't.
fn looks(xmp: &[u8]) -> Option<Vec<u8>> {
    let xmp = std::str::from_utf8(xmp).ok()?;
    let mut names = BTreeMap::new();
    let mut reader = Reader::from_str(xmp);
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) | Event::Empty(tag) => {
                for attribute in tag.attributes() {
                    let attribute = attribute.ok()?;
                    if let Some(prefix) = attribute.key.as_ref().strip_prefix("xmlns:") {
                        names.insert(prefix.to_string(), attribute.value.to_string());
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let among = |name: &str, list: &[&str]| {
        let local = name.rsplit(':').next().unwrap_or(name);
        // Google has more than one way to write its own.
        let private = PRIVATE.contains(&local) || local.to_lowercase().contains("makernote");
        let known = name
            .split_once(':')
            .and_then(|(prefix, _)| names.get(prefix));
        !private && known.is_some_and(|name| list.contains(&name.as_str()))
    };
    let mut found = false;
    let mut keep = |name: &str| {
        let says = among(name, &LOOKS);
        found |= says;
        says || among(name, &FRAME)
    };

    let mut writer = Writer::new(Vec::new());
    let mut reader = Reader::from_str(xmp);
    // How deep inside something left out.
    let mut skipping = 0;
    let mut nameless = false;
    loop {
        let event = reader.read_event().ok()?;
        let opens = matches!(event, Event::Start(_));
        let event = match event {
            Event::Eof => break,
            Event::Start(_) if skipping > 0 => {
                skipping += 1;
                continue;
            }
            Event::End(_) if skipping > 0 => {
                skipping -= 1;
                continue;
            }
            _ if skipping > 0 => continue,
            Event::Start(tag) | Event::Empty(tag) => {
                let name = tag.name();
                nameless = opens && name.as_ref().ends_with(NAMELESS);
                if !keep(name.as_ref()) {
                    skipping = usize::from(opens);
                    continue;
                }
                let mut kept = BytesStart::new(name.as_ref());
                for attribute in tag.attributes() {
                    let attribute = attribute.ok()?;
                    let key = attribute.key.as_ref();
                    let is_kept = match key.strip_prefix("xmlns:") {
                        Some(prefix) => {
                            let name = names.get(prefix)?;
                            LOOKS.contains(&name.as_str()) || FRAME.contains(&name.as_str())
                        }
                        None => keep(key),
                    };
                    if is_kept {
                        // Quoted like this from now on.
                        let value = match key.ends_with(NAMELESS) && !attribute.value.is_empty() {
                            true => "-".to_string(),
                            false => attribute.value.replace('"', "&quot;"),
                        };
                        kept.push_attribute((key, value.as_str()));
                    }
                }
                match opens {
                    true => Event::Start(kept.into_owned()),
                    false => Event::Empty(kept.into_owned()),
                }
            }
            Event::Text(_) if nameless => Event::Text(BytesText::new("-")),
            Event::End(_) | Event::Text(_) | Event::PI(_) => {
                nameless = false;
                event
            }
            _ => continue,
        };
        writer.write_event(event).ok()?;
    }
    found.then(|| writer.into_inner())
}

/// Leave in an XMP note only how to show the photo. False if that is nothing.
fn clean_xmp(note: &mut [u8]) -> bool {
    match looks(note) {
        Some(looks) if looks.len() <= note.len() => {
            note.fill(b' ');
            note[..looks.len()].copy_from_slice(&looks);
            true
        }
        _ => false,
    }
}

/// A JPEG, and those after it that belong to it, such as what makes an HDR
/// photo brighter. The first says where the others are, so nothing moves.
/// The video of a motion photo comes last. Answers where the file ends now, or
/// `None` if it isn't what it says.
fn jpeg(bytes: &mut [u8]) -> Option<usize> {
    let mut end = one_jpeg(bytes, 0)?;
    while let Some(gap) = bytes[end..].iter().position(|byte| *byte != 0)
        && is_jpeg(&bytes[end + gap..])
        && let Some(next) = one_jpeg(bytes, end + gap)
    {
        end = next;
    }
    let rest = &mut bytes[end..];
    if let Some(trailer) = trailer(rest).filter(|trailer| trailer.video.is_some()) {
        clean_trailer(rest, 0, &trailer)?;
        return Some(bytes.len());
    }
    let video = memchr::memmem::find(rest, b"ftyp").and_then(|at| at.checked_sub(4));
    let Some(video) = video.filter(|at| is_boxes(&rest[*at..])) else {
        // Notes that some cameras add.
        return Some(end);
    };
    let video_end = video + boxes(&mut rest[video..], true)?;
    rest[..video].fill(0);
    // Some count from the end to where the video is.
    rest[video_end..].fill(0);
    Some(bytes.len())
}

/// What Samsung's cameras put at the end of a file: pieces with a name each, and
/// a list that says how far before it each of them is.
struct Trailer {
    start: usize,
    /// Which bytes say how to play the file, or belong to the format.
    kept: Vec<(usize, usize)>,
    /// A motion photo's.
    video: Option<(usize, usize)>,
}

fn trailer(bytes: &[u8]) -> Option<Trailer> {
    if !bytes.ends_with(b"SEFT") {
        return None;
    }
    let file = Fields {
        bytes,
        little: true,
    };
    let end = bytes.len() - 8.min(bytes.len());
    let list = end.checked_sub(file.number(end, 4)?)?;
    let count = file.number(list + 8, 4)?;
    if !bytes[list..].starts_with(b"SEFH") || count > 1000 {
        return None;
    }
    let mut found = Trailer {
        start: list,
        kept: Vec::new(),
        video: None,
    };
    for entry in (0..count).map(|index| list + 12 + index * 12) {
        let start = list.checked_sub(file.number(entry + 4, 4)?)?;
        let to = start.checked_add(file.number(entry + 8, 4)?)?;
        let from = start
            .checked_add(8)?
            .checked_add(file.number(start + 4, 4)?)?;
        if from > to || to > list {
            return None;
        }
        let name = bytes.get(start + 8..from)?;
        let says = |what: &[u8]| memchr::memmem::find(name, what).is_some();
        let is_kept = says(b"MotionPhoto_") || says(b"SlowMotion_");
        found.kept.push((start, if is_kept { to } else { from }));
        if name == b"MotionPhoto_Data" && is_boxes(&bytes[from..to]) {
            found.video = Some((from, to));
        }
        found.start = found.start.min(start);
    }
    found.kept.push((list, bytes.len()));
    found.kept.sort_unstable();
    Some(found)
}

/// Whether it is in a piece of its own rather than after the last one.
fn is_boxed(bytes: &[u8], trailer: &Trailer) -> bool {
    let mut at = 0;
    for _ in 0..MOST_PARTS {
        match part(bytes, at, bytes.len()) {
            Some(part) if part.body <= trailer.start && part.end == bytes.len() => {
                return part.kind == *b"sefd";
            }
            Some(part) if part.end < trailer.start => at = part.end,
            _ => break,
        }
    }
    false
}

/// Clear what comes `from` there on but for what is needed.
fn clean_trailer(bytes: &mut [u8], from: usize, trailer: &Trailer) -> Option<()> {
    if let Some((start, end)) = trailer.video {
        let video = &mut bytes[start..end];
        let end = boxes(video, true)?;
        video[end..].fill(0);
    }
    let mut at = from;
    for (start, end) in &trailer.kept {
        if *start > at {
            bytes[at..*start].fill(0);
        }
        at = at.max(*end);
    }
    Some(())
}

fn one_jpeg(bytes: &mut [u8], start: usize) -> Option<usize> {
    let mut at = start + 2;
    let mut noted = false;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            // Filling.
            0xff => {
                at += 1;
                continue;
            }
            0xd9 => return Some(at + 2),
            _ => {}
        }
        let end = at + 2 + number(bytes, at + 2, 2)?;
        let content = bytes.get_mut(at + 4..end)?;
        let keep = match marker {
            0xe0 if content.starts_with(b"JFIF\0") => {
                // A small copy, which may show what was cut off since.
                if let Some(copy) = content.get_mut(12..) {
                    copy.fill(0);
                }
                true
            }
            0xe0 => !content.starts_with(b"JFXX\0"),
            0xe1 if content.starts_with(b"Exif\0\0") => {
                let needed = needed(&content[6..]).filter(|_| !noted);
                if let Some(needed) = &needed {
                    content[6..].fill(0);
                    content[6..]
                        .get_mut(..needed.len())?
                        .copy_from_slice(needed);
                    noted = true;
                }
                needed.is_some()
            }
            0xe1 => {
                let xmp = b"http://ns.adobe.com/xap/1.0/\0";
                content.starts_with(xmp) && clean_xmp(&mut content[xmp.len()..])
            }
            0xe2 => [
                &b"ICC_PROFILE\0"[..],
                b"MPF\0",
                b"urn:iso:std:iso:ts:21496:-1\0",
            ]
            .iter()
            .any(|kind| content.starts_with(kind)),
            0xe3..=0xed | 0xef | 0xfe => false,
            _ => true,
        };
        if !keep {
            // A piece that nobody reads.
            content.fill(0);
            bytes[at + 1] = 0xef;
        }
        at = end;
        if marker == 0xda {
            // The picture's data, up to the next marker that isn't part of it.
            let next = (at..bytes.len().saturating_sub(1)).find(|&at| {
                bytes[at] == 0xff && !matches!(bytes[at + 1], 0x00 | 0xff | 0xd0..=0xd7)
            });
            // Cut short, which most programs show all the same.
            let Some(next) = next else {
                return Some(bytes.len());
            };
            at = next;
        }
    }
}

/// Exif data, or what Apple notes in it, which is laid out the same.
struct Fields<'a> {
    bytes: &'a [u8],
    little: bool,
}

impl Fields<'_> {
    fn number(&self, at: usize, length: usize) -> Option<usize> {
        if !self.little {
            return number(self.bytes, at, length);
        }
        let bytes = self.bytes.get(at..at.checked_add(length)?)?;
        let bytes = bytes.iter().rev();
        Some(bytes.fold(0, |number, byte| number << 8 | usize::from(*byte)))
    }

    /// Where a field of the list at `list` is.
    fn find(&self, list: usize, field: usize) -> Option<usize> {
        let count = self.number(list, 2)?;
        (0..count)
            .map(|index| list + 2 + index * 12)
            .find(|at| self.number(*at, 2) == Some(field))
    }
}

/// How much brighter an iPhone's HDR photo gets.
const HEADROOM: [usize; 2] = [0x21, 0x30];
const APPLE: &[u8] = b"Apple iOS\0\0\x01MM";

/// As Apple notes it: a field, and its value.
fn headroom(exif: &Fields) -> Option<Vec<(usize, [u8; 8])>> {
    let list = exif.number(exif.find(exif.number(4, 4)?, 0x8769)? + 8, 4)?;
    let maker = exif.find(list, 0x927c)?;
    let from = exif.number(maker + 8, 4)?;
    let length = exif.number(maker + 4, 4)?;
    let maker = Fields {
        bytes: exif.bytes.get(from..from.checked_add(length)?)?,
        little: false,
    };
    if !maker.bytes.starts_with(APPLE) {
        return None;
    }
    let values = HEADROOM.iter().filter_map(|field| {
        let at = maker.find(APPLE.len(), *field)?;
        // A signed fraction.
        if maker.number(at + 2, 2)? != 10 {
            return None;
        }
        let from = maker.number(at + 8, 4)?;
        let value = maker.bytes.get(from..from.checked_add(8)?)?;
        Some((*field, value.try_into().ok()?))
    });
    Some(values.collect())
}

/// Exif data with only what it takes to show the picture right. `None` if that
/// is nothing.
fn needed(exif: &[u8]) -> Option<Vec<u8>> {
    let exif = Fields {
        bytes: exif,
        little: exif.starts_with(b"II"),
    };
    let orientation = exif
        .find(exif.number(4, 4)?, 0x0112)
        .and_then(|at| exif.number(at + 8, 2))
        .and_then(|value| u8::try_from(value).ok())
        .filter(|value| (2..=8).contains(value));
    let mut inner = Vec::new();
    let mut after = Vec::new();
    // The first list is this long, and then comes another.
    let start = 8 + list_length(usize::from(orientation.is_some()) + 1);
    let headroom = headroom(&exif).unwrap_or_default();
    let adobe = is_adobe_rgb(&exif).unwrap_or(false);
    let at = start + list_length(usize::from(!headroom.is_empty()) + 2 * usize::from(adobe));
    let long = |number: usize| (number as u32).to_be_bytes();
    if !headroom.is_empty() {
        after.extend(APPLE);
        let values = APPLE.len() + list_length(headroom.len());
        let fields = headroom.iter().enumerate();
        let fields = fields.map(|(index, (field, _))| (*field, 10, 1, long(values + index * 8)));
        after.extend(list(&fields.collect::<Vec<_>>()));
        after.extend(headroom.iter().flat_map(|(_, value)| value));
        inner.push((0x927c, 7, after.len(), long(at)));
    }
    if adobe {
        // None of the usual, but the one named there.
        inner.push((0xa001, 3, 1, [0xff, 0xff, 0, 0]));
        inner.push((0xa005, 4, 1, long(at + after.len())));
        after.extend(list(&[(1, 2, 4, *b"R03\0")]));
    }
    let mut fields = Vec::new();
    if let Some(orientation) = orientation {
        fields.push((0x0112, 3, 1, [0, orientation, 0, 0]));
    }
    if !inner.is_empty() {
        fields.push((0x8769, 4, 1, long(start)));
    }
    if fields.is_empty() {
        return None;
    }
    let mut out = b"MM\0*\0\0\0\x08".to_vec();
    out.extend(list(&fields));
    if !inner.is_empty() {
        out.extend(list(&inner));
        out.extend(after);
    }
    Some(out)
}

/// Whether a camera took the picture in Adobe's colors and says so only here.
fn is_adobe_rgb(exif: &Fields) -> Option<bool> {
    let list = exif.number(exif.find(exif.number(4, 4)?, 0x8769)? + 8, 4)?;
    let names = exif.number(exif.find(list, 0xa005)? + 8, 4)?;
    let name = exif.find(names, 1)? + 8;
    Some(exif.bytes.get(name..name + 3)? == b"R03")
}

/// Fields as Exif lists them: each with a type, how many of that there are, and
/// the value or where it is.
fn list(fields: &[(usize, u8, usize, [u8; 4])]) -> Vec<u8> {
    let mut out = (fields.len() as u16).to_be_bytes().to_vec();
    for (field, kind, count, value) in fields {
        out.extend((*field as u16).to_be_bytes());
        out.extend([0, *kind]);
        out.extend((*count as u32).to_be_bytes());
        out.extend(value);
    }
    out.extend([0; 4]);
    out
}

fn list_length(fields: usize) -> usize {
    2 + fields * 12 + 4
}

/// The sum at the end of each piece of a PNG.
fn png_sum(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            sum >> 1 ^ if sum & 1 == 1 { 0xedb8_8320 } else { 0 }
        })
    })
}

fn png(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = bytes[..8].to_vec();
    let mut at = 8;
    loop {
        let length = u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        let kind = bytes.get(at + 4..at + 8)?;
        let end = at.checked_add(12)?.checked_add(length)?;
        let chunk = bytes.get(at..end)?;
        if kind[0].is_ascii_uppercase() || PNG_KEPT.contains(&kind) {
            out.extend(chunk);
        } else if kind == b"eXIf"
            && let Some(needed) = needed(&chunk[8..8 + length])
        {
            let content = [b"eXIf", &needed[..]].concat();
            out.extend((content.len() as u32 - 4).to_be_bytes());
            out.extend(&content);
            out.extend(png_sum(&content).to_be_bytes());
        }
        if kind == b"IEND" {
            return Some(out);
        }
        at = end;
    }
}

fn webp(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = bytes[..12].to_vec();
    let length = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
    let bytes = bytes.get(..length.checked_add(8)?)?;
    let mut at = 12;
    let mut flags = None;
    while at < bytes.len() {
        let kind = bytes.get(at..at + 4)?;
        let length = u32::from_le_bytes(bytes.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let end = at
            .checked_add(8)?
            .checked_add(length)?
            .checked_add(length % 2)?;
        let chunk = bytes.get(at..end)?;
        if matches!(
            kind,
            b"VP8 " | b"VP8L" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP"
        ) {
            out.extend(chunk);
        } else if kind == b"VP8X" {
            flags = Some(out.len() + 8);
            out.extend(chunk);
            // No Exif and no XMP any more.
            *out.get_mut(flags?)? &= !0x0c;
        } else if kind == b"EXIF" {
            let exif = &chunk[8..8 + length];
            let exif = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
            if let Some((flags, exif)) = flags.zip(needed(exif)) {
                out.extend(b"EXIF");
                out.extend((exif.len() as u32).to_le_bytes());
                out.extend(exif);
                out[flags] |= 0x08;
            }
        }
        at = end;
    }
    let length = u32::try_from(out.len() - 8).ok()?;
    out[4..8].copy_from_slice(&length.to_le_bytes());
    Some(out)
}

/// A piece of a HEIC, MP4 or QuickTime file: a size, a kind, and content, which
/// may be more of them.
#[derive(Clone, Copy)]
struct Part {
    kind: [u8; 4],
    start: usize,
    body: usize,
    end: usize,
}

fn number(bytes: &[u8], at: usize, length: usize) -> Option<usize> {
    let bytes = bytes.get(at..at.checked_add(length)?)?;
    bytes.iter().try_fold(0usize, |number, byte| {
        number.checked_mul(256)?.checked_add(usize::from(*byte))
    })
}

fn part(bytes: &[u8], start: usize, to: usize) -> Option<Part> {
    let kind = bytes.get(start + 4..start + 8)?.try_into().ok()?;
    let (body, length) = match number(bytes, start, 4)? {
        // To the end.
        0 => (start + 8, to - start),
        1 => (start + 16, number(bytes, start + 8, 8)?),
        length => (start + 8, length),
    };
    let end = start.checked_add(length)?;
    (body <= end && end <= to).then_some(Part {
        kind,
        start,
        body,
        end,
    })
}

fn parts(bytes: &[u8], from: usize, to: usize) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    let mut at = from;
    // QuickTime may end a list with a zero.
    while at + 8 <= to {
        let part = part(bytes, at, to)?;
        at = part.end;
        parts.push(part);
        if parts.len() > MOST_PARTS {
            return None;
        }
    }
    Some(parts)
}

fn inside(bytes: &[u8], outer: Part) -> Option<Vec<Part>> {
    parts(bytes, outer.body, outer.end)
}

fn find(bytes: &[u8], outer: Part, path: &[&[u8; 4]]) -> Option<Part> {
    path.iter().try_fold(outer, |outer, kind| {
        let mut parts = inside(bytes, outer)?.into_iter();
        parts.find(|part| part.kind == **kind)
    })
}

/// Make a part one that everybody skips. Its size stays, as others say where
/// they are by counting from the start of the file.
fn blank(bytes: &mut [u8], part: Part) {
    bytes[part.start + 4..part.start + 8].copy_from_slice(b"free");
    bytes[part.body..part.end].fill(0);
}

fn is_boxes(bytes: &[u8]) -> bool {
    let mut at = 0;
    // Some leave room before the first that matters.
    for _ in 0..100 {
        let Some(part) = part(bytes, at, bytes.len()) else {
            return false;
        };
        match &part.kind {
            b"wide" | b"free" | b"skip" => at = part.end,
            b"mdat" | b"moov" => return true,
            // Raw photos of Canon cameras need what is taken out here.
            b"ftyp" => return !bytes[part.body..].starts_with(b"crx "),
            _ => return false,
        }
    }
    false
}

/// HEIC, AVIF, MP4 and QuickTime, which may be `inside` a photo. Answers where
/// the file ends now.
fn boxes(bytes: &mut [u8], inside_photo: bool) -> Option<usize> {
    let mut all = Vec::new();
    let mut at = 0;
    let trailer = trailer(bytes).filter(|trailer| !is_boxed(bytes, trailer));
    if inside_photo && trailer.as_ref().is_some_and(|it| it.video.is_some()) {
        return None;
    }
    let to = trailer
        .as_ref()
        .map_or(bytes.len(), |trailer| trailer.start);
    while at < to {
        match part(bytes, at, to) {
            Some(part) => {
                at = part.end;
                all.push(part);
                if all.len() > MOST_PARTS {
                    return None;
                }
            }
            // Cut short.
            None if matches!(bytes.get(at + 4..at + 8), Some(b"mdat" | b"moov" | b"meta")) => {
                return None;
            }
            // Some phones put notes of their own after the end.
            None => break,
        }
    }
    let mut end = at;
    let only = |kind: &[u8; 4]| all.iter().copied().find(|part| part.kind == *kind);
    let photo = only(b"meta").filter(|meta| {
        parts(bytes, meta.body + 4, meta.end)
            .is_some_and(|parts| parts.iter().any(|part| part.kind == *b"iinf"))
    });
    let mut tracks = Vec::new();
    if let Some(moov) = only(b"moov") {
        for track in inside(bytes, moov)? {
            if track.kind == *b"trak" {
                let handler = find(bytes, track, &[b"mdia", b"hdlr"])?;
                let handler = bytes.get(handler.body + 8..handler.body + 12)?;
                tracks.push((track, <[u8; 4]>::try_from(handler).ok()?));
            }
        }
    } else if photo.is_none() {
        return None;
    }
    let shows = |kind: &[u8; 4]| matches!(kind, b"vide" | b"pict" | b"auxv");
    if photo.is_none() && !tracks.iter().any(|(_, kind)| shows(kind)) {
        return Some(bytes.len());
    }

    if let Some(photo) = photo {
        clean_items(bytes, photo)?;
    }
    // Other tracks say where the camera was at each moment, or the time. Some
    // cameras do that in subtitles, which are there to be seen, so they stay.
    for (track, kind) in tracks {
        let is_text = matches!(&kind, b"text" | b"sbtl" | b"subt" | b"subp" | b"clcp");
        if shows(&kind) || is_text || kind == *b"soun" {
            clean_track(bytes, track)?;
            continue;
        }
        // Then what they say is in places that aren't looked up here.
        if only(b"moof").is_some() {
            return None;
        }
        for (from, to) in samples(bytes, track)? {
            bytes.get_mut(from..to)?.fill(0);
        }
        blank(bytes, track);
    }
    for part in all {
        match &part.kind {
            b"moov" => {
                for part in inside(bytes, part)? {
                    match &part.kind {
                        b"mvhd" => forget_times(bytes, part)?,
                        b"trak" | b"mvex" | b"iods" | b"pssh" => {}
                        // Chapters.
                        b"udta" => keep_only(bytes, part, b"chpl"),
                        _ => blank(bytes, part),
                    }
                }
            }
            b"moof" => {
                for part in inside(bytes, part)? {
                    if !matches!(&part.kind, b"mfhd" | b"traf" | b"pssh") {
                        blank(bytes, part);
                    }
                }
            }
            b"meta" if photo.is_some_and(|photo| photo.start == part.start) => {}
            b"ftyp" | b"styp" | b"mdat" | b"sidx" | b"mfra" => {}
            // The video of a motion photo.
            b"mpvd" if !inside_photo && is_boxes(&bytes[part.body..part.end]) => {
                let video = &mut bytes[part.body..part.end];
                let end = boxes(video, true)?;
                video[end..].fill(0);
            }
            // Samsung's photos have it in here.
            b"sefd" if !inside_photo => match self::trailer(&bytes[part.body..part.end]) {
                Some(trailer) => {
                    clean_trailer(&mut bytes[part.body..part.end], 0, &trailer)?;
                }
                None => blank(bytes, part),
            },
            _ => blank(bytes, part),
        }
    }
    if let Some(trailer) = trailer {
        clean_trailer(bytes, end, &trailer)?;
        end = bytes.len();
    }
    Some(end)
}

/// Blank all of a list but one kind of part.
fn keep_only(bytes: &mut [u8], list: Part, kind: &[u8; 4]) {
    match inside(bytes, list) {
        Some(parts) if parts.iter().any(|part| part.kind == *kind) => {
            for part in parts.into_iter().filter(|part| part.kind != *kind) {
                blank(bytes, part);
            }
        }
        _ => blank(bytes, list),
    }
}

/// How a video is wrapped around the viewer.
const SPHERICAL: [u8; 16] = [
    0xff, 0xcc, 0x82, 0x63, 0xf8, 0x55, 0x4a, 0x93, 0x88, 0x14, 0x58, 0x7a, 0x02, 0x52, 0x1f, 0xdd,
];

fn clean_track(bytes: &mut [u8], track: Part) -> Option<()> {
    for part in inside(bytes, track)? {
        match &part.kind {
            b"tkhd" => forget_times(bytes, part)?,
            b"mdia" => {
                for part in inside(bytes, part)? {
                    match &part.kind {
                        b"mdhd" => forget_times(bytes, part)?,
                        b"hdlr" => forget_name(bytes, part),
                        b"minf" => {
                            for part in inside(bytes, part)? {
                                if part.kind == *b"hdlr" {
                                    forget_name(bytes, part);
                                }
                            }
                        }
                        b"elng" => {}
                        _ => blank(bytes, part),
                    }
                }
            }
            b"tref" => {
                // The tracks these name are gone.
                for part in inside(bytes, part)? {
                    if matches!(&part.kind, b"tmcd" | b"cdsc") {
                        blank(bytes, part);
                    }
                }
            }
            // Which subtitles are for whom.
            b"udta" => keep_only(bytes, part, b"tagc"),
            b"uuid"
                if bytes[part.body..part.end].starts_with(&SPHERICAL)
                    && clean_xmp(&mut bytes[part.body + SPHERICAL.len()..part.end]) => {}
            b"edts" | b"tapt" | b"trgr" => {}
            _ => blank(bytes, part),
        }
    }
    Some(())
}

/// What an editor called a track.
fn forget_name(bytes: &mut [u8], handler: Part) {
    if let Some(name) = bytes[..handler.end].get_mut(handler.body + 24..) {
        name.fill(0);
    }
}

/// When something was made and changed.
fn forget_times(bytes: &mut [u8], part: Part) -> Option<()> {
    let length = if *bytes.get(part.body)? == 1 { 16 } else { 8 };
    let from = part.body + 4;
    bytes[..part.end].get_mut(from..from + length)?.fill(0);
    Some(())
}

/// Where in the file the content of a track is.
fn samples(bytes: &[u8], track: Part) -> Option<Vec<(usize, usize)>> {
    let whole = bytes.len();
    let table = find(bytes, track, &[b"mdia", b"minf", b"stbl"])?;
    let find = |kind: &[u8; 4]| find(bytes, table, &[kind]);
    let bytes = &bytes[..table.end];
    let (chunks, width) = match find(b"stco") {
        Some(chunks) => (chunks, 4),
        None => (find(b"co64")?, 8),
    };
    let sizes = find(b"stsz")?;
    let same = number(bytes, sizes.body + 4, 4)?;
    let count = number(bytes, sizes.body + 8, 4)?;
    // No more than there is.
    if same.checked_mul(count)? > whole && same > 0 {
        return None;
    }
    let runs = find(b"stsc")?;
    let run_count = number(bytes, runs.body + 4, 4)?;
    let mut found = Vec::new();
    let mut sample = 0;
    let mut run = 0;
    let chunk_count = number(bytes, chunks.body + 4, 4)?;
    if chunk_count > MOST_CHUNKS {
        return None;
    }
    for chunk in 0..chunk_count {
        // Each run says from which chunk on, counting from one, it holds.
        while run + 1 < run_count && number(bytes, runs.body + 8 + (run + 1) * 12, 4)? <= chunk + 1
        {
            run += 1;
        }
        let from = number(bytes, chunks.body + 8 + chunk * width, width)?;
        let mut to = from;
        for _ in 0..number(bytes, runs.body + 8 + run * 12 + 4, 4)? {
            if sample == count {
                break;
            }
            to = to.checked_add(match same {
                0 => number(bytes, sizes.body + 12 + sample * 4, 4)?,
                same => same,
            })?;
            sample += 1;
        }
        found.push((from, to));
    }
    (sample == count).then_some(found)
}

/// A photo's file is a list of items: pictures, and notes about them. Which way
/// is up is not among the notes.
fn clean_items(bytes: &mut [u8], meta: Part) -> Option<()> {
    let all = parts(bytes, meta.body + 4, meta.end)?;
    let find = |kind: &[u8; 4]| all.iter().copied().find(|part| part.kind == *kind);
    let list = find(b"iinf")?;
    let skip = if bytes.get(list.body)? == &0 { 6 } else { 8 };
    let mut notes = Vec::new();
    for item in parts(bytes, list.body + skip, list.end)? {
        let width = match bytes.get(item.body)? {
            2 => 2,
            3 => 4,
            _ => return None,
        };
        let id = number(bytes, item.body + 4, width)?;
        let at = item.body + 4 + width + 2;
        let kind: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
        if matches!(&kind, b"Exif" | b"mime" | b"uri ") {
            notes.push((id, kind));
        }
    }
    if notes.is_empty() {
        return Some(());
    }

    let places = find(b"iloc")?;
    let version = *bytes.get(places.body)?;
    if version > 2 {
        return None;
    }
    let mut at = places.body + 4;
    let mut next = |bytes: &[u8], length: usize| {
        let number = number(&bytes[..places.end], at, length);
        at += length;
        number
    };
    let widths = next(bytes, 2)?;
    let [offset, length, base, index] = [12, 8, 4, 0].map(|shift| widths >> shift & 0xf);
    let id_width = if version < 2 { 2 } else { 4 };
    let mut ranges_left = MOST_PARTS;
    for _ in 0..next(bytes, id_width)? {
        let id = next(bytes, id_width)?;
        let within = if version > 0 {
            next(bytes, 2)? & 0xf
        } else {
            0
        };
        next(bytes, 2)?;
        let base = next(bytes, base)?;
        let kind = notes.iter().find(|(note, _)| *note == id);
        let kind = kind.map(|(_, kind)| *kind);
        let start = match within {
            0 => 0,
            1 => find(b"idat")?.body,
            _ if kind.is_none() => 0,
            _ => return None,
        };
        let mut ranges = Vec::new();
        for _ in 0..next(bytes, 2)? {
            ranges_left = ranges_left.checked_sub(1)?;
            if version > 0 {
                next(bytes, index)?;
            }
            let from = start.checked_add(base)?.checked_add(next(bytes, offset)?)?;
            ranges.push((from, from.checked_add(next(bytes, length)?)?));
        }
        let Some(kind) = kind else { continue };
        if let [(from, to)] = ranges[..]
            && kind == *b"mime"
            && clean_xmp(bytes.get_mut(from..to)?)
        {
            notes.retain(|(note, _)| *note != id);
            continue;
        }
        for (index, (from, to)) in ranges.into_iter().enumerate() {
            let note = bytes.get_mut(from..to)?;
            let exif = number(note, 0, 4)
                .and_then(|skipped| needed(note.get(skipped.checked_add(4)?..)?))
                .filter(|exif| kind == *b"Exif" && index == 0 && note.len() >= 4 + exif.len());
            // Something that can be read still, and says nothing.
            note.fill(if kind == *b"mime" { b' ' } else { 0 });
            if kind == *b"Exif" && index == 0 && note.len() >= 18 {
                note[4..12].copy_from_slice(b"MM\0*\0\0\0\x08");
            }
            if let Some(exif) = exif {
                note[4..4 + exif.len()].copy_from_slice(&exif);
            }
            if kind == *b"mime" && index == 0 && note.len() >= EMPTY_XMP.len() {
                note[..EMPTY_XMP.len()].copy_from_slice(EMPTY_XMP);
            }
        }
        notes.retain(|(note, _)| *note != id);
    }
    // All of them were found.
    notes.is_empty().then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(bytes: &[u8], what: &[u8]) -> bool {
        bytes.windows(what.len()).any(|window| window == what)
    }

    fn upright(orientation: u8) -> Vec<u8> {
        let mut tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        tiff.extend([orientation, 0, 0, 0, 0, 0, 0]);
        tiff
    }

    fn segment(marker: u8, content: &[u8]) -> Vec<u8> {
        let length = (content.len() as u16 + 2).to_be_bytes();
        [&[0xff, marker], &length[..], content].concat()
    }

    /// Exif as a phone writes it: other fields, and which way is up.
    fn exif(orientation: u8) -> Vec<u8> {
        let mut tiff = b"Exif\0\0II*\0\x08\0\0\0\x02\0".to_vec();
        tiff.extend(b"\x0f\x01\x02\0\x04\0\0\0GPS!");
        tiff.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, orientation, 0, 0, 0]);
        tiff.extend([0; 4]);
        tiff
    }

    #[test]
    fn a_jpeg_keeps_its_picture_and_which_way_is_up() {
        let nothing = |length: usize| segment(0xef, &vec![0; length]);
        let photo = |notes: [Vec<u8>; 5], after: &[u8]| {
            let [exif, xmp, maker, iptc, comment] = notes;
            [
                vec![0xff, 0xd8],
                segment(0xe0, b"JFIF\0"),
                exif,
                xmp,
                segment(0xe2, b"ICC_PROFILE\0colors"),
                maker,
                iptc,
                comment,
                segment(0xda, b"scan"),
                b"first\xff\x00\xff\xd0half".to_vec(),
                segment(0xc4, b"table"),
                segment(0xda, b"scan"),
                b"second\xff\xd9".to_vec(),
                after.to_vec(),
            ]
            .concat()
        };
        let noted = |orientation| {
            let notes = [
                segment(0xe1, &exif(orientation)),
                segment(0xe1, b"http://ns.adobe.com/xap/1.0/\0GPS!"),
                segment(0xe2, b"FPXR\0GPS!"),
                segment(0xed, b"Photoshop 3.0\0GPS!"),
                segment(0xfe, b"GPS!"),
            ];
            photo(notes, b"GPS! and a video")
        };
        let expected = |exif| {
            photo(
                [exif, nothing(33), nothing(9), nothing(18), nothing(4)],
                b"",
            )
        };
        let mut turned = [b"Exif\0\0", &upright(6)[..]].concat();
        assert_eq!(needed(&turned[6..]), Some(upright(6)));
        turned.resize(exif(6).len(), 0);
        let cleaned = without_metadata(noted(6)).unwrap();
        assert_eq!(cleaned, expected(segment(0xe1, &turned)));
        // Nothing is left to take away.
        assert_eq!(without_metadata(cleaned.clone()).unwrap(), cleaned);
        let straight = without_metadata(noted(1)).unwrap();
        assert_eq!(straight, expected(nothing(exif(1).len())));
    }

    #[test]
    fn an_hdr_photo_stays_one() {
        let looks = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
            <x:a xmlns:hdrgm=\"http://ns.adobe.com/hdr-gain-map/1.0/\" hdrgm:Version=\"1.0\"/></x:xmpmeta>";
        let brighter = [
            vec![0xff, 0xd8],
            segment(0xe1, looks),
            segment(0xe2, b"urn:iso:std:iso:ts:21496:-1\0map"),
            segment(0xda, b"scan"),
            b"brighter\xff\xd9".to_vec(),
        ]
        .concat();
        let file = [
            vec![0xff, 0xd8],
            segment(0xe1, looks),
            segment(0xe2, b"MPF\0where it is"),
            segment(0xda, b"scan"),
            b"picture\xff\xd9".to_vec(),
            brighter,
        ]
        .concat();
        assert_eq!(without_metadata(file.clone()).unwrap(), file);

        // What else it says goes.
        let more = [
            &looks[..],
            b"<x:b xmlns:exif='http://ns.adobe.com/exif/1.0/' exif:GPS='1'/>",
        ]
        .concat();
        let file = [&[0xff, 0xd8][..], &segment(0xe1, &more), b"\xff\xd9"].concat();
        assert!(!has(&without_metadata(file).unwrap(), b"GPS"));
    }

    #[test]
    fn a_png_still_opens_without_its_texts() {
        let mut file = Vec::new();
        let picture = image::RgbImage::from_pixel(3, 2, image::Rgb([10, 200, 30]));
        let to = &mut std::io::Cursor::new(&mut file);
        picture.write_to(to, image::ImageFormat::Png).unwrap();
        let end = file.len() - 12;
        // Nobody checks the sum of a chunk they skip.
        let text = [&8u32.to_be_bytes()[..], b"tEXtGPS\0home", &[0; 4]].concat();
        file.splice(end..end, text);
        file.extend(b"GPS after the end");
        let cleaned = without_metadata(file).unwrap();
        assert!(!has(&cleaned, b"GPS"));
        assert_eq!(
            image::load_from_memory(&cleaned).unwrap().to_rgb8(),
            picture
        );
    }

    #[test]
    fn a_png_keeps_which_way_is_up() {
        assert_eq!(png_sum(b"IEND"), 0xae42_6082);
        let start = b"\x89PNG\r\n\x1a\n";
        let end = b"\0\0\0\0IEND\xae\x42\x60\x82";
        let notes = &exif(6)[6..];
        let length = (notes.len() as u32).to_be_bytes();
        let file = [start, &length[..], b"eXIf", notes, &[0; 4], end].concat();
        let cleaned = without_metadata(file).unwrap();
        assert_eq!(cleaned.len(), 8 + 12 + 26 + 12);
        assert_eq!(cleaned[16..42], upright(6));
        assert!(!has(&cleaned, b"GPS"));
    }

    #[test]
    fn a_webp_loses_its_exif() {
        let chunk = |kind: &[u8], content: &[u8]| {
            let length = (content.len() as u32).to_le_bytes();
            let filling = vec![0; content.len() % 2];
            [kind, &length, content, &filling].concat()
        };
        let file = |chunks: &[Vec<u8>]| {
            let body = [b"WEBP".to_vec(), chunks.concat()].concat();
            [&b"RIFF"[..], &(body.len() as u32).to_le_bytes(), &body].concat()
        };
        let head = |flags| chunk(b"VP8X", &[flags, 0, 0, 0, 2, 0, 0, 1, 0, 0]);
        let picture = chunk(b"VP8L", b"picture");
        let with = [
            head(0x1c),
            picture.clone(),
            chunk(b"EXIF", b"GPS"),
            chunk(b"XMP ", b"GPS!"),
        ];
        let cleaned = without_metadata(file(&with)).unwrap();
        assert_eq!(cleaned, file(&[head(0x10), picture.clone()]));

        // Which way is up stays.
        let turned = [head(0x18), picture.clone(), chunk(b"EXIF", &exif(6))];
        let cleaned = without_metadata(file(&turned)).unwrap();
        let expected = [head(0x18), picture, chunk(b"EXIF", &upright(6))];
        assert_eq!(cleaned, file(&expected));
    }

    #[test]
    fn notes_keep_how_to_show_the_photo() {
        let note = "<?xpacket begin='' id='x'?><x:xmpmeta xmlns:x='adobe:ns:meta/'>\
            <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\
            <rdf:Description xmlns:g='http://ns.adobe.com/hdr-gain-map/1.0/' \
            xmlns:exif='http://ns.adobe.com/exif/1.0/' xmlns:dc='http://purl.org/dc/' \
            g:Version='1.0' exif:GPSLatitude='12,30N'><dc:creator><rdf:Seq>\
            <rdf:li>Fictional</rdf:li></rdf:Seq></dc:creator><g:GainMapMax><rdf:Seq>\
            <rdf:li>2.5</rdf:li></rdf:Seq></g:GainMapMax></rdf:Description></rdf:RDF>\
            </x:xmpmeta>";
        let mut cleaned = note.as_bytes().to_vec();
        assert!(clean_xmp(&mut cleaned));
        assert_eq!(cleaned.len(), note.len());
        for kept in [
            &b"g:Version"[..],
            b"<g:GainMapMax>",
            b">2.5<",
            b"</x:xmpmeta>",
        ] {
            assert!(has(&cleaned, kept));
        }
        for gone in [&b"GPS"[..], b"exif", b"Fictional", b"dc:", b"purl"] {
            assert!(!has(&cleaned, gone));
        }
        // When in its video a motion photo is.
        let motion = b"<a:b xmlns:a='adobe:ns:meta/' \
            xmlns:c='http://ns.google.com/photos/1.0/camera/' \
            c:MotionPhotoPresentationTimestampUs='7' c:hdrp_makernote='x' \
            c:StitchingSoftware='mine'/>";
        let mut motion = motion.to_vec();
        assert!(clean_xmp(&mut motion));
        assert!(has(&motion, b"TimestampUs=\"7\"") && !has(&motion, b"makernote"));
        assert!(has(&motion, b"StitchingSoftware=\"-\""));
        let plain = note.replace("hdr-gain-map", "something-else");
        assert!(!clean_xmp(&mut plain.into_bytes()));
    }

    #[test]
    fn an_iphone_photo_stays_as_bright() {
        // Its own list has another field first, and the values at its end.
        let maker = [
            APPLE,
            b"\0\x03\0\x01\0\x09\0\0\0\x01GPS!",
            b"\0\x21\0\x0a\0\0\0\x01\0\0\0\x38\0\x30\0\x0a\0\0\0\x01\0\0\0\x40",
            b"\0\0\0\0\0\0\0\x07\0\0\0\x08\0\0\0\x01\0\0\0\x03",
        ]
        .concat();
        let exif = [
            &b"MM\0*\0\0\0\x08\0\x01\x87\x69\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0"[..],
            b"\0\x01\x92\x7c\0\x07\0\0\0",
            &[maker.len() as u8],
            b"\0\0\0\x2c\0\0\0\0",
            &maker,
        ]
        .concat();
        let kept = needed(&exif).unwrap();
        assert!(!has(&kept, b"GPS"));
        let headroom = |exif| {
            headroom(&Fields {
                bytes: exif,
                little: false,
            })
        };
        let values = headroom(&exif).unwrap();
        assert_eq!(values[0], (0x21, *b"\0\0\0\x07\0\0\0\x08"));
        assert_eq!(values.len(), 2);
        assert_eq!(headroom(&kept), Some(values));
        assert_eq!(needed(&kept), Some(kept));
    }

    #[test]
    fn a_motion_photo_keeps_its_video() {
        let still = [&[0xff, 0xd8][..], &segment(0xfe, b"GPS!"), b"\xff\xd9"].concat();
        let film = video(&[track(b"vide", [24, 32], 4)]);
        let file = [&still[..], b"notes", &film, b"\xff\xffmore GPS"].concat();
        let cleaned = without_metadata(file.clone()).unwrap();
        // The video is found by counting from the end.
        assert_eq!(cleaned.len(), file.len());
        let at = still.len() + 5;
        assert_eq!(
            cleaned[at..at + film.len()],
            without_metadata(film).unwrap()
        );
        assert!(!has(&cleaned, b"notes") && !has(&cleaned, b"more GPS"));
    }

    /// As Samsung's cameras write it.
    fn with_trailer(file: &[u8], pieces: &[(&[u8], &[u8])]) -> Vec<u8> {
        let mut out = file.to_vec();
        let mut starts = Vec::new();
        for (name, data) in pieces {
            starts.push((out.len(), 8 + name.len() + data.len()));
            out.extend(b"\0\0\x90\x08");
            out.extend((name.len() as u32).to_le_bytes());
            out.extend([*name, *data].concat());
        }
        let list = out.len();
        out.extend(b"SEFH\x6b\0\0\0");
        out.extend((pieces.len() as u32).to_le_bytes());
        for (start, length) in starts {
            out.extend(b"\0\0\x90\x08");
            out.extend((list as u32 - start as u32).to_le_bytes());
            out.extend((length as u32).to_le_bytes());
        }
        out.extend((out.len() as u32 - list as u32).to_le_bytes());
        out.extend(b"SEFT");
        out
    }

    #[test]
    fn what_a_samsung_plays_stays() {
        let film = video(&[track(b"vide", [24, 32], 4)]);
        let cleaned_film = without_metadata(film.clone()).unwrap();
        let slow = [
            (&b"Image_UTC_Data"[..], &b"home"[..]),
            (b"SlowMotion_Data", b"0:5:3"),
        ];
        let file = with_trailer(&film, &slow);
        let cleaned = without_metadata(file.clone()).unwrap();
        assert_eq!(cleaned.len(), file.len());
        assert!(cleaned.starts_with(&cleaned_film));
        assert!(has(&cleaned, b"SlowMotion_Data0:5:3") && !has(&cleaned, b"home"));
        assert!(trailer(&cleaned).is_some());

        let still = [&[0xff, 0xd8][..], b"\xff\xd9"].concat();
        let motion = [(&b"MotionPhoto_Data"[..], &film[..]), (b"Color", b"GPS")];
        let file = with_trailer(&still, &motion);
        let cleaned = without_metadata(file.clone()).unwrap();
        assert_eq!(cleaned.len(), file.len());
        assert!(has(
            &cleaned,
            &[b"MotionPhoto_Data", &cleaned_film[..]].concat()
        ));
        let kept = trailer(&cleaned).unwrap();
        assert!(kept.video.is_some());
        assert_eq!(without_metadata(cleaned.clone()).unwrap(), cleaned);
    }

    #[test]
    fn a_samsung_heic_keeps_its_motion() {
        let film = video(&[track(b"vide", [24, 32], 4)]);
        let cleaned_film = without_metadata(film.clone()).unwrap();
        let photo = |motion: &[u8]| {
            let pieces = [(&b"MotionPhoto_Data"[..], motion), (b"Color", b"home")];
            let items = boxed(b"meta", &[&[0; 4][..], &boxed(b"iinf", &[0; 6])].concat());
            [
                boxed(b"ftyp", b"heic\0\0\0\0"),
                items,
                boxed(b"sefd", &with_trailer(b"", &pieces)),
            ]
            .concat()
        };
        let file = photo(&film);
        let cleaned = without_metadata(file.clone()).unwrap();
        assert_eq!(cleaned.len(), file.len());
        assert!(has(&cleaned, b"sefd") && !has(&cleaned, b"home"));
        assert!(has(
            &cleaned,
            &[b"MotionPhoto_Data", &cleaned_film[..]].concat()
        ));

        // Videos in videos have no end.
        let nested = with_trailer(&film, &[(b"MotionPhoto_Data", &film)]);
        assert!(without_metadata(photo(&nested)).is_err());
    }

    #[test]
    fn a_photo_in_adobes_colors_says_so() {
        let exif = [
            &b"II*\0\x08\0\0\0\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0"[..],
            b"\x01\0\x05\xa0\x04\0\x01\0\0\0\x2c\0\0\0\0\0\0\0",
            b"\x01\0\x01\0\x02\0\x04\0\0\0R03\0\0\0\0\0",
        ]
        .concat();
        let kept = needed(&exif).unwrap();
        assert_eq!(needed(&kept), Some(kept.clone()));
        let kept = Fields {
            bytes: &kept,
            little: false,
        };
        assert_eq!(is_adobe_rgb(&kept), Some(true));
        assert_eq!(needed(&exif[..30]), None);
    }

    #[test]
    fn a_long_track_before_the_video_is_fine() {
        // All its samples are of one size, and larger than what is before them.
        let table = [
            boxed(b"stsz", &numbers(&[0, 600, 2])),
            boxed(b"stsc", &numbers(&[0, 1, 1, 2, 1])),
            boxed(b"stco", &numbers(&[0, 1, 0])),
        ];
        let table = boxed(b"minf", &boxed(b"stbl", &table.concat()));
        let track = boxed(b"trak", &boxed(b"mdia", &table));
        let whole = parts(&track, 0, track.len()).unwrap()[0];
        assert_eq!(samples(&track, whole), None);
        let file = [&track[..], &[1; 1300]].concat();
        assert_eq!(samples(&file, whole), Some(vec![(0, 1200)]));
    }

    #[test]
    fn a_video_keeps_what_a_player_shows() {
        let mut spherical = SPHERICAL.to_vec();
        spherical.extend(
            b"<rdf:SphericalVideo xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#' \
            xmlns:g='http://ns.google.com/videos/1.0/spherical/'><g:Spherical>true</g:Spherical>\
            <g:Timestamp>GPS</g:Timestamp>\
            <g:StitchingSoftware>GPS</g:StitchingSoftware></rdf:SphericalVideo>",
        );
        let list = [boxed(b"\xa9xyz", b"GPS"), boxed(b"chpl", b"Chapter 1")].concat();
        let mut turned = track(b"vide", [0, 0], 0);
        turned.extend(boxed(b"uuid", &spherical));
        let length = (turned.len() as u32).to_be_bytes();
        turned[..4].copy_from_slice(&length);
        let file = [
            boxed(b"free", b""),
            boxed(b"ftyp", b"isom\0\0\0\0"),
            boxed(b"moov", &[turned, boxed(b"udta", &list)].concat()),
        ]
        .concat();
        let cleaned = without_metadata(file).unwrap();
        assert!(
            has(&cleaned, b"Chapter 1")
                && has(
                    &cleaned,
                    b"<g:Spherical>true</g:Spherical><g:StitchingSoftware>-<"
                )
        );
        assert!(!has(&cleaned, b"GPS"));
    }

    fn boxed(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let length = (content.len() as u32 + 8).to_be_bytes();
        [&length[..], kind, content].concat()
    }

    fn numbers(numbers: &[u32]) -> Vec<u8> {
        numbers.iter().flat_map(|n| n.to_be_bytes()).collect()
    }

    /// A track of two samples in one chunk each.
    fn track(handler: &[u8; 4], chunks: [u32; 2], size: u32) -> Vec<u8> {
        let table = [
            boxed(b"stsz", &numbers(&[0, 0, 2, size, size])),
            boxed(b"stsc", &numbers(&[0, 1, 1, 1, 1])),
            boxed(b"stco", &numbers(&[0, 2, chunks[0], chunks[1]])),
        ];
        let media = [
            boxed(b"mdhd", &numbers(&[0, 77, 77, 600])),
            boxed(b"hdlr", &[&[0; 8], &handler[..], &[0; 12], b"GPS"].concat()),
            boxed(b"minf", &boxed(b"stbl", &table.concat())),
        ];
        let parts = [
            boxed(b"tkhd", &numbers(&[0, 77, 77, 1])),
            boxed(b"mdia", &media.concat()),
            boxed(b"udta", b"GPS in a track"),
        ];
        boxed(b"trak", &parts.concat())
    }

    fn video(tracks: &[Vec<u8>]) -> Vec<u8> {
        let moov = [
            boxed(b"mvhd", &numbers(&[0, 77, 77, 600])),
            tracks.concat(),
            boxed(b"udta", &boxed(b"\xa9xyz", b"GPS +12.5")),
            boxed(b"meta", b"GPS in keys"),
        ];
        [
            boxed(b"ftyp", b"qt  \0\0\0\0"),
            boxed(b"mdat", b"seenGPS1moreGPS2"),
            boxed(b"moov", &moov.concat()),
            boxed(b"uuid", b"GPS and more"),
        ]
        .concat()
    }

    #[test]
    fn a_video_keeps_its_picture_and_sound_only() {
        let file = video(&[track(b"vide", [24, 32], 4), track(b"meta", [28, 36], 4)]);
        // What is there to be read stays.
        let subtitled = video(&[track(b"vide", [24, 32], 4), track(b"sbtl", [28, 36], 4)]);
        let subtitled = without_metadata(subtitled).unwrap();
        assert_eq!(&subtitled[24..40], b"seenGPS1moreGPS2");
        assert!(has(&subtitled, b"sbtl") && !has(&subtitled, b"GPS +"));

        let cleaned = without_metadata([&file[..], b"\xff\xffGPS notes"].concat()).unwrap();
        // Nothing moved.
        assert_eq!(cleaned.len(), file.len());
        assert_eq!(&cleaned[24..40], b"seen\0\0\0\0more\0\0\0\0");
        assert!(!has(&cleaned, b"GPS"));
        assert!(!has(&cleaned, &77u32.to_be_bytes()));
        assert!(has(&cleaned, b"vide") && !has(&cleaned, b"hdlr\0\0\0\0\0\0\0\0meta"));
        assert_eq!(without_metadata(cleaned.clone()).unwrap(), cleaned);

        // The same without reading it whole, and the file stays as it was.
        let path = std::env::temp_dir().join(format!("meron-{}.mov", uuid::Uuid::new_v4()));
        std::fs::write(&path, &file).unwrap();
        let mut opened = Cleaned::open(&path).unwrap();
        assert!(matches!(opened, Cleaned::Video(..)));
        assert_eq!(opened.len(), cleaned.len() as u64);
        let pieces = (0..).step_by(100).map(|at| opened.piece(at, 100).unwrap());
        let pieces: Vec<_> = pieces.take_while(|piece| !piece.is_empty()).collect();
        assert_eq!(pieces.concat(), cleaned);
        assert_eq!(std::fs::read(&path).unwrap(), file);
        std::fs::remove_file(&path).unwrap();

        // A song keeps its title.
        let song = video(&[track(b"soun", [24, 32], 4)]);
        assert_eq!(without_metadata(song.clone()).unwrap(), song);
        // Cut short, with the rest unknown.
        without_metadata(file[..file.len() - 40].to_vec()).unwrap_err();
    }

    #[test]
    fn a_heic_photo_loses_its_notes() {
        let item = |id: u8, kind: &[u8; 4]| {
            boxed(
                b"infe",
                &[&[2, 0, 0, 0, 0, id, 0, 0], &kind[..], &[0]].concat(),
            )
        };
        let items = [item(1, b"hvc1"), item(2, b"Exif"), item(3, b"mime")].concat();
        // Offsets and lengths of four bytes. The last is kept in `idat`.
        let place = |id: u8, within: u8, from: u32, length: u32| {
            let head = [0, id, 0, within, 0, 0, 0, 1];
            [&head[..], &numbers(&[from, length])].concat()
        };
        let places = [
            vec![1, 0, 0, 0, 0x44, 0, 0, 3],
            place(1, 0, 24, 7),
            place(2, 0, 31, 20),
            place(3, 1, 0, 4),
        ];
        let meta = [
            vec![0; 4],
            boxed(b"iinf", &[&[0, 0, 0, 0, 0, 3], &items[..]].concat()),
            boxed(b"iloc", &places.concat()),
            boxed(b"idat", b"GPS!"),
        ];
        let file = [
            boxed(b"ftyp", b"heic\0\0\0\0"),
            boxed(b"mdat", b"pictureGPS GPS GPS GPS GPS "),
            boxed(b"meta", &meta.concat()),
            boxed(b"mpvd", b"GPS and a video"),
        ];
        let mut file = file.concat();
        let cleaned = without_metadata(file.clone()).unwrap();
        assert_eq!(cleaned.len(), file.len());
        assert_eq!(&cleaned[24..31], b"picture");
        assert_eq!(&cleaned[35..43], b"MM\0*\0\0\0\x08");
        assert!(!has(&cleaned[..51], b"GPS") && !has(&cleaned[51..], b"GPS!"));
        assert!(!has(&cleaned, b"GPS and"));

        // Notes that can't be found aren't sent.
        let at = file.windows(4).position(|kind| kind == b"iloc").unwrap();
        file[at + 4 + 8 + 16 + 1] = 9;
        without_metadata(file).unwrap_err();
    }

    #[test]
    fn no_damage_to_a_file_does_harm() {
        let file = video(&[track(b"vide", [24, 32], 4), track(b"meta", [28, 36], 4)]);
        for at in 0..file.len() {
            for byte in [0, 1, 0x7f, 0xff] {
                let mut file = file.clone();
                file[at] = byte;
                let _ = without_metadata(file);
            }
            let _ = without_metadata(file[..at].to_vec());
        }
    }

    #[test]
    fn other_files_stay_and_damaged_ones_are_refused() {
        let text = b"dear diary".to_vec();
        assert_eq!(without_metadata(text.clone()).unwrap(), text);
        for damaged in [
            &b"\xff\xd8\xff\xe1\xff\xffGPS"[..],
            b"\x89PNG\r\n\x1a\n\xff\xff\xff\xfftEXt",
            b"RIFF\xff\0\0\0WEBPEXIF",
            b"\xff\xd8\xff",
        ] {
            without_metadata(damaged.to_vec()).unwrap_err();
        }
    }
}
