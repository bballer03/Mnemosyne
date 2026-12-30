//! Dumps that are gzip files, told by their first bytes, not their name.
//!
//! A parse unpacks them as it reads. Field values need any place of the dump at
//! any time, so the first question about them unpacks the whole dump into a
//! file that has no name, which goes when the process ends.
//! See docs/parity/specs/P1-11-gzip.md.

use flate2::bufread::MultiGzDecoder;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Whether the file starts as a gzip file does. Leaves it at its start.
pub(crate) fn is_gzip(file: &mut File) -> io::Result<bool> {
    let mut magic = Vec::with_capacity(2);
    Read::by_ref(file).take(2).read_to_end(&mut magic)?;
    file.rewind()?;
    Ok(magic == [0x1f, 0x8b])
}

/// A file that counts the bytes read from it.
struct Counted {
    file: File,
    read: Arc<AtomicU64>,
}

impl Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.file.read(buffer)?;
        self.read.fetch_add(count as u64, Ordering::Relaxed);
        Ok(count)
    }
}

/// The unpacked content of a gzip file of one or several members.
struct Unpack(MultiGzDecoder<BufReader<Counted>>);

impl Read for Unpack {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // A parser takes an unexpected end for the end of the dump, so a
        // stream that is cut off must not look like one.
        self.0.read(buffer).map_err(|error| match error.kind() {
            io::ErrorKind::Interrupted => error,
            _ => io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the gzip stream is cut off or corrupt: {error}"),
            ),
        })
    }
}

fn unpacker(file: File, read: Arc<AtomicU64>) -> Unpack {
    let file = Counted { file, read };
    Unpack(MultiGzDecoder::new(BufReader::with_capacity(1 << 16, file)))
}

/// A dump as a parser reads it: the file, or what is packed in it.
pub(crate) struct DumpReader {
    inner: BufReader<Box<dyn Read>>,
    /// The size of the file.
    pub(crate) file_length: u64,
    /// The bytes given out so far.
    pub(crate) unpacked: u64,
    /// For a gzip file, the bytes of it read so far.
    pub(crate) packed_read: Option<Arc<AtomicU64>>,
}

impl DumpReader {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let file_length = file.metadata()?.len();
        let mut packed_read = None;
        let inner: Box<dyn Read> = if is_gzip(&mut file)? {
            let read = Arc::new(AtomicU64::new(0));
            packed_read = Some(Arc::clone(&read));
            Box::new(unpacker(file, read))
        } else {
            Box::new(file)
        };
        Ok(Self {
            inner: BufReader::with_capacity(1 << 16, inner),
            file_length,
            unpacked: 0,
            packed_read,
        })
    }
}

impl Read for DumpReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.unpacked += count as u64;
        Ok(count)
    }

    fn read_exact(&mut self, buffer: &mut [u8]) -> io::Result<()> {
        // The buffered reader's own, which is short for the many small reads.
        self.inner.read_exact(buffer)?;
        self.unpacked += buffer.len() as u64;
        Ok(())
    }
}

/// Unpack a gzip file into a file that has no name, on the disk that holds the
/// snapshot cache.
pub(crate) fn unpack(file: File) -> io::Result<File> {
    let dir = crate::snapshot::column::spill_dir().unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&dir)?;
    let mut out = tempfile::tempfile_in(dir)?;
    io::copy(&mut unpacker(file, Arc::default()), &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn member(data: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn file_of(bytes: &[u8]) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(bytes).unwrap();
        file
    }

    #[test]
    fn reads_every_member() {
        let file = file_of(&[member(b"one "), member(b"two")].concat());
        let mut reader = DumpReader::open(file.path()).unwrap();
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert_eq!(text, "one two");
        assert_eq!(reader.unpacked, 7);
    }

    #[test]
    fn a_cut_off_stream_is_an_error_not_an_end() {
        let whole = member(&[7; 1000]);
        let file = file_of(&whole[..whole.len() - 6]);
        let mut reader = DumpReader::open(file.path()).unwrap();
        let error = reader.read_to_end(&mut Vec::new()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("cut off or corrupt"), "{error}");
    }
}
