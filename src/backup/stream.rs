use aes_gcm::{
    aead::{AeadInPlace, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::{anyhow, ensure, Result};
use rand::{rngs::OsRng, RngCore};
use std::{
    io::{self, Write},
};
use zeroize::Zeroizing;

mod seekable;
pub(super) use seekable::Seekable;

pub(super) const MAGIC: &[u8] = b"SIONIMAIL-ENC-2\n";
const BLOCK: usize = 1024 * 1024;
struct Framing {
    cipher: Aes256Gcm,
    prefix: [u8; 8],
    counter: u32,
}
impl Framing {
    fn new(pass: &str, salt: &[u8; 16], prefix: [u8; 8]) -> Result<Self> {
        ensure!(!pass.is_empty(), "Sicherungskennwort erforderlich.");
        let mut key = Zeroizing::new([0u8; 32]);
        scrypt::scrypt(
            pass.as_bytes(),
            salt,
            &scrypt::Params::new(15, 8, 1, 32)?,
            key.as_mut(),
        )
        .map_err(|_| anyhow!("Schlüsselableitung fehlgeschlagen."))?;
        Ok(Self {
            cipher: Aes256Gcm::new_from_slice(key.as_ref()).unwrap(),
            prefix,
            counter: 0,
        })
    }
    fn nonce(&mut self) -> io::Result<[u8; 12]> {
        let mut n = [0; 12];
        n[..8].copy_from_slice(&self.prefix);
        n[8..].copy_from_slice(&self.counter.to_be_bytes());
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Sicherung zu groß."))?;
        Ok(n)
    }
}
// Authenticate independently numbered chunks and a mandatory empty last chunk.
// No plaintext archive, whole-file allocation or second write pass when exporting.
pub(super) struct Sealed<W: Write> {
    inner: W,
    framing: Framing,
    pending: Vec<u8>,
}
impl<W: Write> Sealed<W> {
    pub(super) fn new(mut inner: W, pass: &str) -> Result<Self> {
        let mut salt = [0; 16];
        let mut prefix = [0; 8];
        OsRng.fill_bytes(&mut salt);
        OsRng.fill_bytes(&mut prefix);
        inner.write_all(MAGIC)?;
        inner.write_all(&salt)?;
        inner.write_all(&prefix)?;
        inner.flush()?;
        Ok(Self {
            inner,
            framing: Framing::new(pass, &salt, prefix)?,
            pending: Vec::with_capacity(BLOCK),
        })
    }
    fn frame(&mut self) -> io::Result<()> {
        let len = (self.pending.len() as u32).to_be_bytes();
        let nonce = self.framing.nonce()?;
        let tag = self
            .framing
            .cipher
            .encrypt_in_place_detached(Nonce::from_slice(&nonce), &len, &mut self.pending)
            .map_err(|_| io::Error::other("Verschlüsselung fehlgeschlagen."))?;
        self.inner.write_all(&len)?;
        self.inner.write_all(&self.pending)?;
        self.inner.write_all(&tag)?;
        self.pending.clear();
        Ok(())
    }
    pub(super) fn finish(mut self) -> io::Result<()> {
        if !self.pending.is_empty() {
            self.frame()?;
        }
        self.frame()?;
        self.inner.flush()
    }
}
impl<W: Write> Write for Sealed<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = bytes.len().min(BLOCK - self.pending.len());
        self.pending.extend_from_slice(&bytes[..n]);
        if self.pending.len() == BLOCK {
            self.frame()?;
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
