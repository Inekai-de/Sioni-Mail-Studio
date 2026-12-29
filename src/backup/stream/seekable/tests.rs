use super::*;
use crate::backup::stream::Sealed;
use std::{
    io::{Seek, SeekFrom, Write},
    sync::atomic::AtomicBool,
};

#[test]
fn authenticated_random_access_handles_boundaries_wrong_password_and_tampering() -> Result<()> {
    let temp = tempfile::NamedTempFile::new()?;
    let clear: Vec<_> = (0..BLOCK * 2 + 17).map(|i| (i % 251) as u8).collect();
    let mut writer = Sealed::new(temp.reopen()?, "x")?;
    writer.write_all(&clear)?;
    writer.finish()?;
    let stop = AtomicBool::new(false);
    assert!(Seekable::new(temp.reopen()?, "wrong", &stop).is_err());
    let mut reader = Seekable::new(temp.reopen()?, "x", &stop)?;
    for (offset, n) in [(BLOCK - 7, 24), (0, 64), (2 * BLOCK, 17)] {
        reader.seek(SeekFrom::Start(offset as u64))?;
        let mut part = vec![0; n];
        reader.read_exact(&mut part)?;
        assert_eq!(part, clear[offset..offset + n]);
    }
    assert_eq!(reader.seek(SeekFrom::End(0))?, clear.len() as u64);
    reader.verify_remaining(&stop)?;
    let mut f = temp.reopen()?;
    f.seek(SeekFrom::Start(HEADER + STRIDE + 11))?;
    let mut x = [0];
    f.read_exact(&mut x)?;
    x[0] ^= 1;
    f.seek(SeekFrom::Current(-1))?;
    f.write_all(&x)?;
    drop(f);
    let mut reader = Seekable::new(temp.reopen()?, "x", &stop)?;
    assert!(reader.verify_remaining(&stop).is_err());
    Ok(())
}

#[test]
fn short_authenticated_frames_remain_readable_and_a_missing_end_fails() -> Result<()> {
    let temp = tempfile::NamedTempFile::new()?;
    let stop = AtomicBool::new(false);
    let mut writer = Sealed::new(temp.reopen()?, "a")?;
    writer.write_all(b"ab")?;
    writer.frame()?;
    writer.write_all(b"cd")?;
    writer.frame()?;
    writer.write_all(b"efgh")?;
    writer.finish()?;
    let mut reader = Seekable::new(temp.reopen()?, "a", &stop)?;
    let mut out = Vec::new();
    reader.read_to_end(&mut out)?;
    assert_eq!(&out, b"abcdefgh");
    let f = temp.reopen()?;
    let len = f.metadata()?.len();
    f.set_len(len - 1)?;
    assert!(Seekable::new(temp.reopen()?, "a", &stop).is_err());
    Ok(())
}
