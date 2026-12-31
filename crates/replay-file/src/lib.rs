#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use zstd::stream::{Decoder, Encoder};
use zstd::zstd_safe::{self, FrameHeaderStatus, MAGICNUMBER};

/// Compression level for every stored replay.
pub const COMPRESSION_LEVEL: i32 = 22;
/// The maximum history window plus the decoder's input, output and working buffers.
pub const DECODER_MEMORY_BYTES: u64 = MAX_WINDOW_BYTES + 4 * 1024 * 1024;

const MAX_WINDOW_LOG: u32 = 27;
const MAX_WINDOW_BYTES: u64 = 1 << MAX_WINDOW_LOG;
const MAX_FRAME_HEADER_BYTES: usize = 18;
const MAX_DEMO_BYTES: u64 = u32::MAX as u64;

struct ArchiveReader {
    decoder: Decoder<'static, BufReader<File>>,
    remaining: u64,
}

impl ArchiveReader {
    fn new(mut input: BufReader<File>) -> io::Result<Self> {
        let remaining = archive_size(input.fill_buf()?)?;
        Ok(Self {
            decoder: decoder(input)?.single_frame(),
            remaining,
        })
    }
}

impl Read for ArchiveReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let bytes_read = self.decoder.read(buffer)?;
        if bytes_read == 0 {
            if self.remaining > 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "incomplete replay archive",
                ));
            }
            if !self.decoder.get_mut().fill_buf()?.is_empty() {
                return Err(invalid("trailing data after the replay frame"));
            }
        }
        self.remaining = self
            .remaining
            .checked_sub(bytes_read as u64)
            .ok_or_else(|| invalid("replay exceeds its declared size"))?;
        Ok(bytes_read)
    }
}

/// Whether the filename ends in .dem or .dem.zst.
pub fn is_replay(path: &Path) -> bool {
    is_demo(path) || is_archive(path)
}

/// Whether the filename ends in .dem.zst.
pub fn is_archive(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zst"))
        && path
            .file_stem()
            .is_some_and(|stem| is_demo(Path::new(stem)))
}

/// Appends .zst to a raw demo path.
pub fn archive_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".zst");
    PathBuf::from(name)
}

/// Follows a missing saved replay to its other storage format in the same directory.
pub fn resolve(path: &Path) -> PathBuf {
    if !is_replay(path) || !matches!(path.try_exists(), Ok(false)) {
        return path.to_owned();
    }
    let alternate = if is_archive(path) {
        path.with_extension("")
    } else {
        archive_path(path)
    };
    if alternate.is_file() {
        alternate
    } else {
        path.to_owned()
    }
}

/// Reads the logical length without expanding the replay.
pub fn decoded_size(path: &Path) -> io::Result<u64> {
    if !is_archive(path) {
        return Ok(std::fs::metadata(path)?.len());
    }
    let mut input = BufReader::with_capacity(MAX_FRAME_HEADER_BYTES, File::open(path)?);
    archive_size(input.fill_buf()?)
}

/// Streams replay bytes. Reading through EOF verifies the archive checksum and length.
pub fn reader(path: &Path) -> io::Result<impl Read + Send> {
    let file = File::open(path)?;
    let input: Box<dyn Read + Send> = if is_archive(path) {
        Box::new(ArchiveReader::new(buffered(file))?)
    } else {
        Box::new(file)
    };
    Ok(input)
}

/// Opens a seekable demo. The expanded file lives only as long as the open handle.
pub fn open(path: &Path) -> io::Result<File> {
    open_with_progress(path, |_, _| ControlFlow::Continue(()))
}

/// Reports decoded and total bytes before each archive block. Returning `Break` drops
/// the temporary file and returns [`io::ErrorKind::Interrupted`]. Raw demos open directly.
pub fn open_with_progress(
    path: &Path,
    mut progress: impl FnMut(u64, u64) -> ControlFlow<()>,
) -> io::Result<File> {
    if !is_archive(path) {
        return File::open(path);
    }
    let mut input = ArchiveReader::new(buffered(File::open(path)?))?;
    let total_bytes = input.remaining;
    let mut output = tempfile::tempfile()?;
    let mut block = vec![0; zstd_safe::DCtx::out_size()];
    loop {
        if progress(total_bytes - input.remaining, total_bytes).is_break() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let bytes_read = match input.read(&mut block) {
            Ok(0) => break,
            Ok(bytes_read) => bytes_read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        output.write_all(&block[..bytes_read])?;
    }
    output.rewind()?;
    Ok(output)
}

/// Reads a whole demo for callers that need a byte slice.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    if !is_archive(path) {
        return std::fs::read(path);
    }
    let mut input = ArchiveReader::new(buffered(File::open(path)?))?;
    let decoded_bytes = usize::try_from(input.remaining).map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(decoded_bytes)
        .map_err(io::Error::other)?;
    input.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Writes one checksummed Zstandard frame with the original byte count.
pub fn compress(output: impl Write, mut input: impl Read, size: u64) -> io::Result<()> {
    check_size(size)?;
    let mut encoder = Encoder::new(output, COMPRESSION_LEVEL)?;
    encoder.include_checksum(true)?;
    encoder.set_pledged_src_size(Some(size))?;
    io::copy(&mut input, &mut encoder)?;
    encoder.finish()?.flush()
}

/// Reads a raw demo or a Zstandard download by content, regardless of the CDN suffix.
pub fn import_reader(path: &Path) -> io::Result<impl Read> {
    let mut input = buffered(File::open(path)?);
    let source: Box<dyn Read> = if input.fill_buf()?.starts_with(&MAGICNUMBER.to_le_bytes()) {
        Box::new(decoder(input)?)
    } else {
        Box::new(input)
    };
    Ok(source.take(MAX_DEMO_BYTES + 1))
}

fn buffered(file: File) -> BufReader<File> {
    BufReader::with_capacity(zstd_safe::DCtx::in_size(), file)
}

fn decoder(input: BufReader<File>) -> io::Result<Decoder<'static, BufReader<File>>> {
    let mut decoder = Decoder::with_buffer(input)?;
    decoder.window_log_max(MAX_WINDOW_LOG)?;
    Ok(decoder)
}

fn is_demo(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("dem"))
}

fn archive_size(prefix: &[u8]) -> io::Result<u64> {
    let Ok(FrameHeaderStatus::Complete(header)) = zstd_safe::get_frame_header(prefix) else {
        return Err(invalid("invalid Zstandard replay header"));
    };
    if header.checksumFlag == 0 || header.windowSize > MAX_WINDOW_BYTES || header.dictID != 0 {
        return Err(invalid(
            "unsupported replay frame, import it with cargo xtask replay import",
        ));
    }
    check_size(header.frameContentSize)?;
    Ok(header.frameContentSize)
}

fn check_size(size: u64) -> io::Result<()> {
    if size > MAX_DEMO_BYTES {
        return Err(invalid(
            "missing replay length or length beyond the Source 2 offset range",
        ));
    }
    Ok(())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
