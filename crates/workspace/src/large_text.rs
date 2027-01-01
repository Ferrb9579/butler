//! Read-only sparse paging for the pinned T3 large source preview.
//! Full file bytes are never retained just to scroll to another page.
use crate::{
    calls::{self, Bytes},
    remote::{self, Host, Reach, wire},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, Metadata},
    io::{self, Read},
    path::Path,
    sync::Arc,
};

pub const PAGE_ROWS: usize = 32;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ROWS: usize = 5_000_000;
const MAX_LINE_BYTES: u64 = 1024 * 1024;
/// As much as one answer of a server brings.
const PIECE: u32 = 4 * 1024 * 1024;
pub const FIRST_SCREEN_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Stamp {
    bytes: u64,
    /// When it was written, and when anything about it changed.
    times: [i64; 4],
}

impl From<&Metadata> for Stamp {
    #[cfg(unix)]
    fn from(value: &Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            bytes: value.len(),
            times: [
                value.mtime(),
                value.mtime_nsec(),
                value.ctime(),
                value.ctime_nsec(),
            ],
        }
    }

    #[cfg(windows)]
    fn from(value: &Metadata) -> Self {
        use std::os::windows::fs::MetadataExt;
        Self {
            bytes: value.len(),
            times: [
                value.last_write_time().cast_signed(),
                value.creation_time().cast_signed(),
                0,
                0,
            ],
        }
    }
}

fn read_exact_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(file, buffer, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut done = 0;
        while done < buffer.len() {
            match file.seek_read(&mut buffer[done..], offset + done as u64)? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                count => done += count,
            }
        }
        Ok(())
    }
}

/// Read exactly the same initial raw byte window as the reference range
/// request. A cut inside a UTF-8 scalar contributes no provisional glyph.
pub fn prefix_text(root: &Path, relative: &Path) -> io::Result<String> {
    let call = || {
        Ok(calls::ReadStart {
            path: wire(relative)?,
        })
    };
    if let Some(answer) = remote::ask(root, call) {
        return Ok(answer?);
    }
    let (file, _) = crate::project_file_views::open_regular_file(root, relative)?;
    let stamp = Stamp::from(&file.metadata()?);
    let mut bytes = Vec::with_capacity(FIRST_SCREEN_BYTES);
    (&file)
        .take(FIRST_SCREEN_BYTES as u64)
        .read_to_end(&mut bytes)?;
    if stamp != Stamp::from(&file.metadata()?) {
        return Err(changed());
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    if bytes.contains(&0) {
        return Err(binary());
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.to_owned()),
        Err(error) if error.error_len().is_none() && stamp.bytes > FIRST_SCREEN_BYTES as u64 => {
            Ok(std::str::from_utf8(&bytes[..error.valid_up_to()])
                .expect("known UTF-8 prefix")
                .to_owned())
        }
        Err(_) => Err(binary()),
    }
}

/// Where each page of a file begins, and where the last one ends.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Lines {
    stamp: Stamp,
    offsets: Vec<u64>,
    rows: usize,
}

#[derive(Debug)]
enum Source {
    Here(File),
    There(Arc<dyn Host>, String),
}

#[derive(Debug)]
pub struct PageIndex {
    source: Source,
    lines: Lines,
}

/// For an app on another computer, which then reads one page at a time.
pub fn index_lines(root: &Path, relative: &Path) -> io::Result<Lines> {
    let (file, _) = crate::project_file_views::open_regular_file(root, relative)?;
    Lines::of(&file)
}

pub fn read_range(
    root: &Path,
    relative: &Path,
    stamp: Stamp,
    start: u64,
    length: u32,
) -> io::Result<Vec<u8>> {
    if length > PIECE {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (file, _) = crate::project_file_views::open_regular_file(root, relative)?;
    read_unchanged(&file, stamp, start, length as usize)
}

fn read_unchanged(file: &File, stamp: Stamp, start: u64, length: usize) -> io::Result<Vec<u8>> {
    if stamp != Stamp::from(&file.metadata()?) {
        return Err(changed());
    }
    let mut bytes = vec![0; length];
    read_exact_at(file, &mut bytes, start)?;
    if stamp != Stamp::from(&file.metadata()?) {
        return Err(changed());
    }
    Ok(bytes)
}

impl Lines {
    fn of(file: &File) -> io::Result<Self> {
        let stamp = Stamp::from(&file.metadata()?);
        if stamp.bytes > MAX_BYTES {
            return Err(io::Error::other(
                "File exceeds the 256 MiB full preview limit.",
            ));
        }
        let mut read = file.take(stamp.bytes + 1);
        let mut data = [0; 32 * 1024];
        let mut prefix = [0; 4];
        let mut held = 0;
        let mut byte_position = 0;
        let mut line_start = 0;
        let mut offsets = vec![0];
        let mut ends_lf = false;
        let mut rows = 0;
        let mut pending_cr = false;
        let mut finish_row = |at, line_start: &mut u64| -> io::Result<()> {
            if rows >= MAX_ROWS {
                return Err(io::Error::other(
                    "File exceeds the five-million-row preview limit.",
                ));
            }
            rows += 1;
            *line_start = at;
            if rows % PAGE_ROWS == 0 {
                offsets.push(at);
            }
            Ok(())
        };
        loop {
            let count = read.read(&mut data)?;
            if count == 0 {
                break;
            }
            let bytes = &data[..count];
            if bytes.contains(&0) {
                return Err(binary());
            }
            validate_utf8_chunk(bytes, &mut prefix, &mut held)?;
            for &byte in bytes {
                if byte_position - line_start > MAX_LINE_BYTES {
                    return Err(io::Error::other(
                        "A line exceeds the 1 MiB full preview limit.",
                    ));
                }
                if pending_cr && byte != b'\n' {
                    finish_row(byte_position, &mut line_start)?;
                }
                pending_cr = byte == b'\r';
                byte_position += 1;
                ends_lf = byte == b'\n';
                if ends_lf {
                    finish_row(byte_position, &mut line_start)?;
                }
            }
        }
        if held != 0 {
            return Err(binary());
        }
        if byte_position != stamp.bytes || stamp != Stamp::from(&file.metadata()?) {
            return Err(changed());
        }
        if byte_position > 0 && !ends_lf {
            finish_row(byte_position, &mut line_start)?;
        }
        if offsets.last().copied() != Some(byte_position) {
            offsets.push(byte_position);
        }
        Ok(Self {
            stamp,
            offsets,
            rows,
        })
    }
}

impl PageIndex {
    pub fn open(root: &Path, relative: &Path) -> io::Result<Self> {
        if let Reach::There(host) = remote::reach(root) {
            let path = wire(relative)?;
            let call = calls::IndexLines { path: path.clone() };
            let lines = remote::ask_host(&*host, call, &|_| ())?;
            return Ok(Self {
                source: Source::There(host, path),
                lines,
            });
        }
        let (file, _) = crate::project_file_views::open_regular_file(root, relative)?;
        Ok(Self {
            lines: Lines::of(&file)?,
            source: Source::Here(file),
        })
    }

    fn read(&self, start: u64, length: usize) -> io::Result<Vec<u8>> {
        let stamp = self.lines.stamp;
        match &self.source {
            Source::Here(file) => read_unchanged(file, stamp, start, length),
            Source::There(host, path) => {
                let mut whole = Vec::with_capacity(length);
                while whole.len() < length {
                    let left = length - whole.len();
                    let call = calls::ReadRange {
                        path: path.clone(),
                        stamp,
                        start: start + whole.len() as u64,
                        length: u32::try_from(left).unwrap_or(PIECE).min(PIECE),
                    };
                    let Bytes(piece) = remote::ask_host(&**host, call, &|_| ())?;
                    if piece.is_empty() {
                        return Err(changed());
                    }
                    whole.extend(piece);
                }
                Ok(whole)
            }
        }
    }

    pub fn rows(&self) -> usize {
        self.lines.rows
    }

    pub fn len_bytes(&self) -> u64 {
        self.lines.stamp.bytes
    }

    /// Exact decoded source for a later explicit Copy contents action.
    /// No clipboard or write operation is performed by this index.
    pub fn decoded_source(&self) -> io::Result<String> {
        let mut bytes = self.read(0, self.lines.stamp.bytes as usize)?;
        if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
            bytes.drain(..3);
        }
        String::from_utf8(bytes).map_err(|_| binary())
    }

    pub fn page(&self, index: usize) -> io::Result<Vec<String>> {
        let Some(end) = index
            .checked_add(1)
            .filter(|&at| at < self.lines.offsets.len())
        else {
            return Ok(Vec::new());
        };
        let start = self.lines.offsets[index];
        let bytes = self.read(start, (self.lines.offsets[end] - start) as usize)?;
        let bytes = if index == 0 {
            bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes)
        } else {
            &bytes
        };
        let text = std::str::from_utf8(bytes).map_err(|_| binary())?;
        let mut lines = Vec::new();
        let mut cursor = 0;
        while let Some(line_break) = text[cursor..].find(['\n', '\r']) {
            let at = cursor + line_break;
            lines.push(text[cursor..at].to_owned());
            cursor = at + 1;
            if bytes[at] == b'\r' && bytes.get(cursor) == Some(&b'\n') {
                cursor += 1;
            }
        }
        if cursor < text.len() {
            lines.push(text[cursor..].to_owned());
        } else if lines.is_empty() && index == 0 && self.lines.rows == 1 {
            // A data file consisting only of a UTF-8 BOM is one empty row.
            lines.push(String::new());
        }
        Ok(lines)
    }
}

fn binary() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Binary files cannot be previewed as text.",
    )
}

fn changed() -> io::Error {
    io::Error::other("The file changed while its preview was open. Reopen it to refresh.")
}

fn validate_utf8_chunk(mut chunk: &[u8], prefix: &mut [u8; 4], held: &mut usize) -> io::Result<()> {
    while *held > 0 {
        let Some((&start, rest)) = chunk.split_first() else {
            return Ok(());
        };
        prefix[*held] = start;
        *held += 1;
        chunk = rest;
        match std::str::from_utf8(&prefix[..*held]) {
            Ok(_) => *held = 0,
            Err(error) if error.error_len().is_some() => return Err(binary()),
            Err(_) => {}
        }
    }
    if let Err(error) = std::str::from_utf8(chunk) {
        if error.error_len().is_some() {
            return Err(binary());
        }
        let tail = &chunk[error.valid_up_to()..];
        prefix[..tail.len()].copy_from_slice(tail);
        *held = tail.len();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RealPath;
    use std::{fs, path::PathBuf};

    struct Fixture(PathBuf);

    impl Fixture {
        fn create() -> Self {
            let path = std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-large-text-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path.real_path().unwrap())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sparse_pages_expose_the_real_text_past_one_mib_in_read_only_order() {
        let fixture = Fixture::create();
        let relative = Path::new("preview.txt");
        let target = fixture.0.join(relative);
        let mut line = [b'a'; 128];
        line[127] = b'\n';
        let mut bytes = line.repeat(8192);
        assert_eq!(bytes.len(), 1_048_576);
        bytes.extend_from_slice(
            "Obsidian needle past the initial limit\r\nSecond row\rThird row".as_bytes(),
        );
        fs::write(&target, &bytes).unwrap();
        let paging = PageIndex::open(&fixture.0, relative).unwrap();
        assert_eq!(paging.rows(), 8195);
        assert_eq!(paging.page(255).unwrap().len(), PAGE_ROWS);
        assert_eq!(
            paging.page(256).unwrap(),
            [
                "Obsidian needle past the initial limit",
                "Second row",
                "Third row"
            ]
        );
        assert!(paging.page(257).unwrap().is_empty());
        assert_eq!(fs::read(&target).unwrap(), bytes);
        fs::write(&target, "new revision").unwrap();
        assert!(
            paging
                .page(256)
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
    }

    #[test]
    fn first_range_counts_raw_bom_bytes_and_cuts_a_partial_scalar() {
        let fixture = Fixture::create();
        let path = Path::new("range.txt");
        let prefix_len = FIRST_SCREEN_BYTES - 5;
        let text = format!("\u{feff}{}🙂after", "a".repeat(prefix_len));
        fs::write(fixture.0.join(path), &text).unwrap();
        assert_eq!(
            prefix_text(&fixture.0, path).unwrap(),
            "a".repeat(prefix_len)
        );
        assert_eq!(fs::read_to_string(fixture.0.join(path)).unwrap(), text);
    }

    #[test]
    fn exact_copy_source_keeps_original_line_endings_and_excludes_only_the_bom() {
        let fixture = Fixture::create();
        let path = Path::new("source.txt");
        fs::write(fixture.0.join(path), "\u{feff}hello\r\nfrom\rsource\n").unwrap();
        let index = PageIndex::open(&fixture.0, path).unwrap();
        assert_eq!(index.decoded_source().unwrap(), "hello\r\nfrom\rsource\n");
        fs::write(fixture.0.join(path), "another source").unwrap();
        assert!(
            index
                .decoded_source()
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
    }

    #[test]
    fn oversized_single_line_uses_the_reference_full_preview_limit() {
        let fixture = Fixture::create();
        let path = Path::new("long_line.txt");
        fs::write(
            fixture.0.join(path),
            vec![b'x'; MAX_LINE_BYTES as usize + 2],
        )
        .unwrap();
        assert!(
            PageIndex::open(&fixture.0, path)
                .unwrap_err()
                .to_string()
                .contains("A line exceeds")
        );
    }

    #[test]
    fn bom_utf8_and_crlf_crossing_index_reads_do_not_create_extra_rows() {
        let fixture = Fixture::create();
        let relative = Path::new("text.txt");
        let target = fixture.0.join(relative);
        let mut bytes = [0xef, 0xbb, 0xbf].to_vec();
        bytes.extend(std::iter::repeat_n(b'x', 32764));
        bytes.push(b'\r'); // end of the first reader chunk
        bytes.push(b'\n');
        bytes.extend(std::iter::repeat_n(b'y', 32766));
        bytes.extend_from_slice("🙂\nend".as_bytes()); // four-byte scalar across a boundary
        fs::write(&target, bytes).unwrap();
        let paging = PageIndex::open(&fixture.0, relative).unwrap();
        assert_eq!(paging.rows(), 3);
        let page = paging.page(0).unwrap();
        assert_eq!(page.len(), 3);
        assert_eq!(page[0].len(), 32764);
        assert!(page[1].ends_with("🙂"));
        assert_eq!(page[2], "end");
        fs::write(&target, b"early\n\0late").unwrap();
        assert_eq!(
            PageIndex::open(&fixture.0, relative).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
