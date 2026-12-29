//! Read-only subset of [MS-CFB] for MSG files. There is no OLE activation or
//! evaluation of storage contents. Each referenced sector can be used only once.
use anyhow::{ensure, Context, Result};
use std::collections::{BTreeMap, HashSet};

const BAD: &str = "Ungültige oder beschädigte Outlook-Datei.";
const END: u32 = 0xffff_fffe;
const FREE: u32 = 0xffff_ffff;
fn word(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(data[at..at + 2].try_into().unwrap())
}
fn number(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}
fn numbers(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes.chunks_exact(4).map(|b| number(b, 0))
}
fn sector(data: &[u8], size: usize, id: u32) -> Result<&[u8]> {
    ensure!((id as usize) < data.len() / size, BAD);
    let at = id as usize * size;
    Ok(&data[at..at + size])
}
fn chain(data: &[u8], size: usize, fat: &[u32], used: &mut HashSet<u32>,
         mut id: u32, length: Option<usize>) -> Result<Vec<u8>> {
    let mut result = Vec::new();
    if length == Some(0) {return Ok(result);}
    while id != END {
        ensure!(length.is_none_or(|n| result.len() < n) && used.insert(id), BAD);
        result.extend_from_slice(sector(data, size, id)?);
        id = *fat.get(id as usize).context(BAD)?;
    }
    if let Some(n) = length {
        ensure!(n <= result.len(), BAD);
        result.truncate(n);
    }
    Ok(result)
}

#[derive(Default)]
pub(super) struct Node {
    pub streams: BTreeMap<String, Vec<u8>>,
    pub children: BTreeMap<String, Node>,
}
struct File<'a> {
    data: &'a [u8],
    size: usize,
    fat: Vec<u32>,
    used: HashSet<u32>,
    mini: Vec<u8>,
    mini_fat: Vec<u32>,
    mini_used: HashSet<u32>,
    entries: Vec<u8>,
    visited: HashSet<u32>,
}

fn length(entry:&[u8], size:usize) -> Result<usize> {
    let len = if size == 512 { number(entry,120) as u64 }
        else { u64::from_le_bytes(entry[120..128].try_into().unwrap()) };
    Ok(usize::try_from(len)?)
}
impl File<'_> {
    fn storage(&mut self, child:u32, depth:usize) -> Result<Node> {
        ensure!(depth <= 16, BAD);
        let mut pending = vec![child];
        let mut node = Node::default();
        while let Some(id) = pending.pop() {
            if id == FREE {continue;}
            ensure!(id > 0 && self.visited.insert(id) && self.visited.len() <= 250_000, BAD);
            let e = sector(&self.entries,128,id)?;
            let bytes = word(e,64) as usize;
            ensure!((4..=64).contains(&bytes) && bytes%2 == 0 && word(e,bytes-2)==0, BAD);
            let name = String::from_utf16(&e[..bytes-2].chunks_exact(2)
                .map(|pair|word(pair,0)).collect::<Vec<_>>())?.to_ascii_lowercase();
            pending.extend([number(e,68),number(e,72)]);
            match e[66] {
                1 => {
                    let sub = self.storage(number(e,76),depth+1)?;
                    ensure!(node.children.insert(name,sub).is_none(), BAD);
                }
                2 => {
                    if !name.starts_with("__substg1.0_") && name!="__properties_version1.0" {continue;}
                    let first=number(e,116);
                    let n=length(e,self.size)?;
                    let bytes=if n < 4096 {
                        chain(&self.mini,64,&self.mini_fat,&mut self.mini_used,first,Some(n))?
                    } else {
                        chain(self.data,self.size,&self.fat,&mut self.used,first,Some(n))?
                    };
                    ensure!(node.streams.insert(name,bytes).is_none(), BAD);
                }
                _ => anyhow::bail!(BAD),
            }
        }
        Ok(node)
    }
}
pub(super) fn read(raw:&[u8]) -> Result<Node> {
    ensure!(raw.len()>=512 && raw.starts_with(&[0xd0,0xcf,0x11,0xe0,0xa1,0xb1,0x1a,0xe1]), BAD);
    ensure!(word(raw,28)==0xfffe && word(raw,32)==6 && number(raw,56)==4096, BAD);
    let size = match (word(raw,26),word(raw,30)) {
        (3,9)=>512, (4,12)=>4096, _=>anyhow::bail!(BAD),
    };
    ensure!(raw.len() % size == 0 && raw.len() >= 3*size, BAD);
    let data=&raw[size..];
    let count=data.len()/size;
    let fat_count=number(raw,44) as usize;
    let mini_count=number(raw,64) as usize;
    let difat_count=number(raw,72) as usize;
    ensure!(fat_count>0 && fat_count<=count && mini_count<=count && difat_count<=count, BAD);
    let mut fat_ids=numbers(&raw[76..512]).take(fat_count).collect::<Vec<_>>();
    let mut used=HashSet::new();
    let mut next=number(raw,68);
    for _ in 0..difat_count {
        ensure!(used.insert(next) && fat_ids.len()<fat_count, BAD);
        let d=sector(data,size,next)?;
        fat_ids.extend(numbers(&d[..size-4]).take(fat_count-fat_ids.len()));
        next=number(d,size-4);
    }
    ensure!(fat_ids.len()==fat_count, BAD);
    let mut fat=Vec::new();
    for id in fat_ids {
        ensure!(used.insert(id), BAD);
        fat.extend(numbers(sector(data,size,id)?));
    }
    let entries=chain(data,size,&fat,&mut used,number(raw,48),None)?;
    let root=sector(&entries,128,0)?;
    ensure!(root[66]==5, BAD);
    let mini_table=chain(data,size,&fat,&mut used,number(raw,60),Some(mini_count*size))?;
    let mini_fat=numbers(&mini_table).collect();
    let mini=chain(data,size,&fat,&mut used,number(root,116),Some(length(root,size)?))?;
    let start=number(root,76);
    let mut file=File { data, size, fat, used, mini, mini_fat, mini_used:HashSet::new(),
        entries, visited:HashSet::new() };
    file.storage(start,0)
}
