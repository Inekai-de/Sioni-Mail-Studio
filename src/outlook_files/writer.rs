//! Compact [MS-CFB] version 3 writer for OFT. All names are internal MAPI
//! names. No filesystem paths or arbitrary OLE storages are passed through.
use super::cfb::Node;
use anyhow::{ensure,Result};
const END:u32=0xffff_fffe;
const FREE:u32=0xffff_ffff;
const FAT:u32=0xffff_fffd;
const DIF:u32=0xffff_fffc;
const BAD:&str="Die Vorlage kann nicht als OFT gespeichert werden.";
fn put(entry:&mut [u8],i:usize,n:u32){entry[i..i+4].copy_from_slice(&n.to_le_bytes());}
fn put64(entry:&mut [u8],i:usize,n:u64){entry[i..i+8].copy_from_slice(&n.to_le_bytes());}
fn words(v:&[u32])->Vec<u8>{
    let mut data=Vec::with_capacity(v.len().div_ceil(128)*512);
    for &w in v {data.extend_from_slice(&w.to_le_bytes());}
    data.resize(data.len().next_multiple_of(512),255);data
}
#[derive(Default)]
struct Pool{data:Vec<u8>,table:Vec<u32>}
impl Pool{
    fn add(&mut self,bytes:&[u8],width:usize)->Result<u32>{
        if bytes.is_empty(){return Ok(END)}
        let first=self.table.len();
        let after=first+bytes.len().div_ceil(width);
        ensure!(after<0xffff_fffa && after*width < (1usize<<31),BAD);
        self.data.extend_from_slice(bytes);
        self.data.resize(after*width,0);
        self.table.extend((first+1..after).map(|k|k as u32));
        self.table.push(END);
        Ok(first as u32)
    }
}
#[derive(Default)]
struct File{main:Pool,mini:Pool,dir:Vec<[u8;128]>}
impl File{
    fn entry(&mut self,name:&str,kind:u8)->Result<usize>{
        ensure!(name.is_ascii() && name.len()<=31,BAD);
        let mut d=[0u8;128];
        for (i,c) in name.bytes().enumerate(){d[2*i]=c;}
        d[64]=(name.len()*2+2) as u8;d[66]=kind;d[67]=1;
        for i in [68,72,76]{put(&mut d,i,FREE);}
        let id=self.dir.len();self.dir.push(d);Ok(id)
    }
    // CFB compares length first. Median splitting gives heights differing
    // by at most one; colouring the last level red equalises black heights.
    fn sibling(&mut self,items:&[(String,usize)],depth:u32)->u32{
        if items.is_empty(){return FREE}
        let mid=items.len()/2;
        let id=items[mid].1;
        let left=self.sibling(&items[..mid],depth.saturating_sub(1));
        let right=self.sibling(&items[mid+1..],depth.saturating_sub(1));
        let d=&mut self.dir[id];
        put(d,68,left);put(d,72,right);
        if depth==0 {d[67]=0;}
        id as u32
    }
    fn storage(&mut self,root:usize,node:Node)->Result<()> {
        let mut items=Vec::new();
        for (name,data) in node.streams{
            let i=self.entry(&name,2)?;
            let p=if data.len()<4096{self.mini.add(&data,64)?}else{self.main.add(&data,512)?};
            put(&mut self.dir[i],116,p);put64(&mut self.dir[i],120,data.len() as u64);
            items.push((name.to_ascii_uppercase(),i));
        }
        for (name,storage) in node.children{
            let id=self.entry(&name,1)?;
            self.storage(id,storage)?;
            items.push((name.to_ascii_uppercase(),id));
        }
        if !items.is_empty(){
            items.sort_unstable_by(|a,b|a.0.len().cmp(&b.0.len()).then_with(||a.0.cmp(&b.0)));
            let id=self.sibling(&items,items.len().ilog2().max(1));
            put(&mut self.dir[root],76,id);
        }
        Ok(())
    }
}
pub(super) fn write(node:Node)->Result<Vec<u8>>{
    let mut f=File::default();
    f.entry("Root Entry",5)?;
    f.dir[0][80..96].copy_from_slice(&[0x0b,0x0d,0x02,0,0,0,0,0,0xc0,0,0,0,0,0,0,0x46]);
    f.storage(0,node)?;
    let mini=f.main.add(&f.mini.data,512)?;
    put(&mut f.dir[0],116,mini);
    put64(&mut f.dir[0],120,f.mini.data.len() as u64);
    let mini_fat=f.main.add(&words(&f.mini.table),512)?;
    let dir=f.main.add(f.dir.as_flattened(),512)?;
    let count=f.main.table.len();
    let (mut nfat,mut ndif)=(0usize,0usize);
    loop{
        let needed=(count+nfat+ndif).div_ceil(128);
        let extra=needed.saturating_sub(109).div_ceil(127);
        if (needed,extra)==(nfat,ndif){break}
        (nfat,ndif)=(needed,extra);
    }
    ensure!((count+nfat+ndif)*512<(1usize<<31),BAD);
    let mut out=vec![0u8;512];
    out[..8].copy_from_slice(&[0xd0,0xcf,0x11,0xe0,0xa1,0xb1,0x1a,0xe1]);
    out[24..34].copy_from_slice(&[62,0,3,0,254,255,9,0,6,0]);
    put(&mut out,44,nfat as u32);put(&mut out,48,dir);
    put(&mut out,56,4096);put(&mut out,60,mini_fat);
    put(&mut out,64,f.mini.table.len().div_ceil(128) as u32);
    put(&mut out,68,if ndif>0{(count+nfat) as u32}else{END});
    put(&mut out,72,ndif as u32);
    out[76..].fill(255);
    for i in 0..nfat.min(109){put(&mut out,76+4*i,(count+i) as u32);}
    out.append(&mut f.main.data);
    f.main.table.resize(count+nfat,FAT);f.main.table.resize(count+nfat+ndif,DIF);
    out.extend_from_slice(&words(&f.main.table));
    for n in 0..ndif{
        let mut dif=[255u8;512];
        for j in 0..127{
            let idx=109+127*n+j;
            if idx<nfat{put(&mut dif,j*4,(count+idx) as u32);}
        }
        put(&mut dif,508,if n+1<ndif{(count+nfat+n+1) as u32}else{END});
        out.extend_from_slice(&dif);
    }
    Ok(out)
}

#[cfg(test)]
mod tests{
    #[test]
    fn extended_fat_and_minifat_roundtrip(){
        let mut src=super::Node::default();
        for (i,len) in [0,1,63,64,65,4095,4096,4097,8*1024*1024].into_iter().enumerate(){
            src.streams.insert(format!("__substg1.0_370{i}0102"),vec![i as u8;len]);
        }
        let bytes=super::write(src).unwrap();
        let file=super::super::cfb::read(&bytes).unwrap();
        for (i,len) in [0,1,63,64,65,4095,4096,4097,8*1024*1024].into_iter().enumerate(){
            let stream=&file.streams[&format!("__substg1.0_370{i}0102")];
            assert_eq!(stream.len(),len);
            assert!(stream.iter().all(|v|*v==i as u8));
        }
    }
}
