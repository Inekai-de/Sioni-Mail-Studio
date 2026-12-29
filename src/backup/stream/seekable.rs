use super::{Framing, BLOCK, MAGIC};
use aes_gcm::{aead::AeadInPlace, Nonce, Tag};
use anyhow::{ensure, Context, Result};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    sync::atomic::AtomicBool,
};
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

const HEADER: u64 = MAGIC.len() as u64 + 24;
const OVERHEAD: u64 = 20;
const STRIDE: u64 = BLOCK as u64 + OVERHEAD;

#[derive(Clone, Copy)]
struct Frame {
    disk: u64,
    plain: u64,
    size: usize,
}
pub(in crate::backup) struct Seekable {
    input: File,
    key: Framing,
    length: u64,
    count: u32,
    position: u64,
    variable: Option<Vec<Frame>>,
    cached: Option<u32>,
    data: Zeroizing<Vec<u8>>,
    verified: HashSet<u32>,
}

fn invalid(note: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, note)
}

impl Seekable {
    pub(in crate::backup) fn new(mut input: File, pass: &str, stop: &AtomicBool) -> Result<Self> {
        crate::transfer::check(stop)?;
        let end = input.metadata()?.len();
        ensure!(
            end >= HEADER + OVERHEAD,
            "Die verschlüsselte Sicherung endet vorzeitig."
        );
        let mut magic = [0u8; MAGIC.len()];
        input.read_exact(&mut magic)?;
        ensure!(magic == MAGIC, "Ungültige verschlüsselte Sicherung.");
        let mut salt = [0; 16];
        let mut prefix = [0; 8];
        input.read_exact(&mut salt)?;
        input.read_exact(&mut prefix)?;
        let key = Framing::new(pass, &salt, prefix)?;
        let mut reader = Self {
            input,
            key,
            length: 0,
            count: 0,
            position: 0,
            variable: None,
            cached: None,
            data: Zeroizing::new(Vec::new()),
            verified: HashSet::new(),
        };
        let first = reader.size_at(HEADER)?;
        reader.decrypt(
            0,
            Frame {
                disk: HEADER,
                plain: 0,
                size: first,
            },
        )?;
        let payload = end - HEADER - OVERHEAD;
        let full = payload / STRIDE;
        let tail = payload % STRIDE;
        let count =
            u32::try_from(full + u64::from(tail > 0)).context("Zu viele Sicherungsblöcke.")?;
        let terminal = Frame {
            disk: end - OVERHEAD,
            plain: 0,
            size: 0,
        };
        // Every Sioni writer fills its frames. Establish this layout using the authenticated
        // terminal index and last frame length, without scanning gigabytes on startup.
        let regular = tail == 0
            || tail > OVERHEAD
                && reader
                    .size_at(HEADER + full * STRIDE)
                    .is_ok_and(|size| size as u64 == tail - OVERHEAD);
        if regular && reader.decrypt(count, terminal).is_ok() {
            reader.length = full * BLOCK as u64 + tail.saturating_sub(OVERHEAD);
            reader.count = count;
        } else {
            // Earlier compatible producers may flush short interior frames.
            let mut frames = Vec::new();
            let mut disk = HEADER;
            loop {
                crate::transfer::check(stop)?;
                let size = reader.size_at(disk)?;
                let frame = Frame {
                    disk,
                    plain: reader.length,
                    size,
                };
                let index = u32::try_from(frames.len()).context("Zu viele Sicherungsblöcke.")?;
                disk = disk
                    .checked_add(OVERHEAD + size as u64)
                    .context("Ungültige Sicherungsgröße.")?;
                ensure!(disk <= end, "Die verschlüsselte Sicherung endet vorzeitig.");
                if size == 0 {
                    ensure!(disk == end, "Unerwartete Daten am Ende der Sicherung.");
                    reader.decrypt(index, frame)?;
                    reader.count = index;
                    break;
                }
                frames.push(frame);
                reader.length += size as u64;
            }
            reader.variable = Some(frames);
        }
        reader.cached = None;
        Ok(reader)
    }
    fn size_at(&mut self, disk: u64) -> io::Result<usize> {
        self.input.seek(SeekFrom::Start(disk))?;
        let mut bytes = [0u8; 4];
        self.input.read_exact(&mut bytes)?;
        let size = u32::from_be_bytes(bytes) as usize;
        if size > BLOCK {
            return Err(invalid("Ungültiger Sicherungsblock."));
        }
        Ok(size)
    }
    fn decrypt(&mut self, index: u32, f: Frame) -> io::Result<()> {
        self.cached = None;
        if self.size_at(f.disk)? != f.size {
            return Err(invalid("Ungültige Sicherungsblockgröße."));
        }
        self.data.resize(f.size, 0);
        self.input.read_exact(&mut self.data)?;
        let mut tag = [0u8; 16];
        self.input.read_exact(&mut tag)?;
        let mut nonce = [0u8; 12];
        nonce[..8].copy_from_slice(&self.key.prefix);
        nonce[8..].copy_from_slice(&index.to_be_bytes());
        self.key
            .cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(&nonce),
                &(f.size as u32).to_be_bytes(),
                &mut self.data,
                Tag::from_slice(&tag),
            )
            .map_err(|_| invalid("Kennwort falsch oder Sicherung verändert."))?;
        if f.size > 0 {
            self.verified.insert(index);
            self.cached = Some(index);
        }
        Ok(())
    }
    fn frame(&self, index: u32) -> Frame {
        if let Some(map) = &self.variable {
            return map[index as usize];
        }
        let plain = index as u64 * BLOCK as u64;
        Frame {
            disk: HEADER + index as u64 * STRIDE,
            plain,
            size: (self.length - plain).min(BLOCK as u64) as usize,
        }
    }
    pub(in crate::backup) fn verify_remaining(&mut self, stop: &AtomicBool) -> Result<()> {
        for index in 0..self.count {
            crate::transfer::check(stop)?;
            if !self.verified.contains(&index) {
                self.decrypt(index, self.frame(index))?;
            }
        }
        Ok(())
    }
}
impl Read for Seekable {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.length || out.is_empty() {
            return Ok(0);
        }
        let index = if let Some(map) = &self.variable {
            (map.partition_point(|f| f.plain <= self.position) - 1) as u32
        } else {
            (self.position / BLOCK as u64) as u32
        };
        let f = self.frame(index);
        if self.cached != Some(index) {
            self.decrypt(index, f)?;
        }
        let offset = (self.position - f.plain) as usize;
        let n = out.len().min(f.size - offset);
        out[..n].copy_from_slice(&self.data[offset..offset + n]);
        self.position += n as u64;
        Ok(n)
    }
}
impl Seek for Seekable {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.position = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.position.checked_add_signed(n),
            SeekFrom::End(n) => self.length.checked_add_signed(n),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Ungültige Archivposition."))?;
        Ok(self.position)
    }
    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.position)
    }
}
