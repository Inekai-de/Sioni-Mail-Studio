// Store only approved images of fully downloaded mail when offline bodies
// are enabled. URL hashes stay scoped to the immutable original and message.
// Each chunk is small, including when a single source is larger than SQLite's
// maximum BLOB size. The foreign key drops all chunks on message deletion.
use super::{Downloaded,Result};
use rusqlite::{Connection,params};
use std::io::{Read,Seek,Write};

pub(crate) fn restore(db:&Connection,id:i64,original:&str,url:&str)->Result<Option<Downloaded>> {
    let mut stm=db.prepare_cached("SELECT part,content FROM offline_mail_images WHERE message=? AND original=? AND source=? ORDER BY part")?;
    let mut rows=stm.query(params![id,original,crate::mime::digest(url.as_bytes())])?;
    let mut file=None;
    let mut index=0i64;
    let mut len=0u64;
    while let Some(row)=rows.next()? {
        if row.get::<_,i64>(0)?!=index {return Ok(None);}
        let data=row.get_ref(1)?.as_blob()?;
        if file.is_none(){file=Some(tempfile::tempfile()?);}
        if let Some(output)=&mut file{output.write_all(data)?;}
        len+=data.len() as u64;
        index+=1;
    }
    let Some(mut file)=file else{return Ok(None)};
    let mut header=[0;12];
    file.rewind()?;
    let count=file.read(&mut header)?;
    let Some(mime)=super::raster_signature(&header[..count]) else{return Ok(None)};
    file.rewind()?;
    if imagesize::reader_size(std::io::BufReader::new(&mut file)).is_err(){return Ok(None);}
    Ok(Some(Downloaded{file,mime,len}))
}

pub(crate) fn persist(db:&Connection,id:i64,original:&str,url:&str,picture:&mut Downloaded)->Result<()> {
    let source=crate::mime::digest(url.as_bytes());
    let tx=db.unchecked_transaction()?;
    tx.execute("DELETE FROM offline_mail_images WHERE message=? AND source=?",params![id,source])?;
    {
        let mut stmt=tx.prepare_cached("INSERT INTO offline_mail_images(message,original,source,part,content) VALUES(?,?,?,?,?)")?;
        let mut buffer=vec![0u8;256*1024];
        picture.file.rewind()?;
        let mut remaining=picture.len;
        let mut part=0i64;
        while remaining>0 {
            let count=remaining.min(buffer.len() as u64) as usize;
            picture.file.read_exact(&mut buffer[..count])?;
            stmt.execute(params![id,original,source,part,&buffer[..count]])?;
            remaining-=count as u64;
            part+=1;
        }
    }
    tx.commit()?;
    Ok(())
}
