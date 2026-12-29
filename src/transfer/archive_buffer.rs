use std::io::{self, BufReader, Read, Seek, SeekFrom};

// ZIP reads a local header, then seeks to its payload. Keep those short seeks within
// the buffer, including across adjoining small messages in a large Sioni archive.
pub(super) struct NearbyReads<R> {
    reader: BufReader<R>,
    position: u64,
}
impl<R: Read + Seek> NearbyReads<R> {
    pub(super) fn new(mut input: R) -> io::Result<Self> {
        let position = input.stream_position()?;
        Ok(Self {
            reader: BufReader::with_capacity(128 * 1024, input),
            position,
        })
    }
}
impl<R: Read> Read for NearbyReads<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let count = self.reader.read(output)?;
        self.position += count as u64;
        Ok(count)
    }
}
impl<R: Read + Seek> Seek for NearbyReads<R> {
    fn seek(&mut self, at: SeekFrom) -> io::Result<u64> {
        let target = match at {
            SeekFrom::End(delta) => {
                self.position = self.reader.seek(SeekFrom::End(delta))?;
                return Ok(self.position);
            }
            SeekFrom::Start(target) => target,
            SeekFrom::Current(delta) => {
                self.position.checked_add_signed(delta).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "Ungültige Archivposition.")
                })?
            }
        };
        if target == self.position {
            return Ok(target);
        }
        if let Ok(relative) = i64::try_from(i128::from(target) - i128::from(self.position)) {
            self.reader.seek_relative(relative)?;
        } else {
            self.reader.seek(SeekFrom::Start(target))?;
        }
        self.position = target;
        Ok(target)
    }
    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.position)
    }
}
