//! [MS-OXRTFCP] and the text subset of RTF. No OLE, file references, field
//! instructions, hidden contents or HTML destinations are ever evaluated.
use anyhow::{bail,ensure,Context,Result};
const BAD:&str="Der RTF-Inhalt ist beschädigt oder unvollständig.";
const INITIAL:&[u8;207] = b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par \\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx";

fn unpack(data:&[u8]) -> Result<Vec<u8>> {
    ensure!(data.len()>=16,BAD);
    let num=|n:usize|u32::from_le_bytes(data[n..n+4].try_into().unwrap());
    let size=num(4) as usize;
    let payload=&data[16..];
    ensure!(num(0) as usize==data.len()-4 && size<=crate::mime::MAX_MAIL,BAD);
    if &data[8..12]==b"MELA" {
        ensure!(size==payload.len(),BAD);
        return Ok(payload.into());
    }
    ensure!(&data[8..12]==b"LZFu",BAD);
    // Initial value and final xor both zero, including any padding in the CRC.
    let mut crc=0u32;
    for &byte in payload {
        crc ^= u32::from(byte);
        for _ in 0..8 {crc=if crc&1==1 {(crc>>1)^0xedb88320}else{crc>>1};}
    }
    ensure!(num(12)==crc,BAD);
    let mut dict=[0u8;4096];
    dict[..INITIAL.len()].copy_from_slice(INITIAL);
    let mut pos=INITIAL.len();
    let mut out=Vec::with_capacity(size.min(data.len()));
    let mut src=payload.iter().copied();
    while let Some(flags)=src.next(){
        for bit in 0..8 {
            let b=src.next().context(BAD)?;
            let (mut offset,count)=if flags & (1<<bit)==0 {
                (None,1)
            }else{
                let reference=u16::from_be_bytes([b,src.next().context(BAD)?]) as usize;
                if reference>>4 == pos {
                    ensure!(out.len()==size,BAD);
                    return Ok(out);
                }
                (Some(reference>>4),(reference&15)+2)
            };
            ensure!(out.len()+count<=size,BAD);
            for _ in 0..count {
                let value=if let Some(index)=offset {
                    ensure!(index<INITIAL.len()+out.len(),BAD);
                    offset=Some((index+1)&4095);
                    dict[index]
                }else{b};
                dict[pos]=value;
                pos=(pos+1)&4095;
                out.push(value);
            }
        }
    }
    bail!(BAD)
}

#[derive(Clone,Copy)]
struct State {style:u8,skip:bool,hidden:bool,fallback:usize,page:u32}
fn flush(ansi:&mut Vec<u8>,state:State,out:&mut Vec<u16>){
    if ansi.is_empty(){return}
    if !state.skip && !state.hidden{
        let text=super::msg::text(ansi,state.page);
        out.extend(text.encode_utf16());
    }
    ansi.clear();
}
fn skip_word(key:&[u8])->bool{
    matches!(key,b"fonttbl"|b"filetbl"|b"colortbl"|b"stylesheet"|b"listtable"|b"listoverridetable"|
        b"xmlnstbl"|b"generator"|b"info"|b"pict"|b"shppict"|b"nonshppict"|b"shp"|b"object"|
        b"objdata"|b"fldinst"|b"datafield"|b"themedata"|b"datastore"|b"htmltag"|b"mhtmltag"|
        b"header"|b"footer"|b"headerl"|b"headerr"|b"footerl"|b"footerr"|b"annotation"|
        b"pntext"|b"listtext"|b"latentstyles"|b"rsidtbl"|b"xmlopen"|b"xmlclose")
}
fn render(raw:&[u8],page:u32,rich:bool)->Result<String>{
    let mut spans=Vec::new();let mut active=0;
    ensure!(raw.starts_with(br"{\rtf"),BAD);
    let mut st=State{style:0,skip:false,hidden:false,fallback:1,page};
    let mut stack=Vec::new();
    let (mut i,mut remaining)=(0usize,0usize);
    let (mut ansi,mut out)=(Vec::new(),Vec::new());
    while i<raw.len() {
        let c=raw[i]; i+=1;
        match c{
            b'{'|b'}'=>{
                flush(&mut ansi,st,&mut out);
                remaining=0;
                if c==b'{'{
                    ensure!(stack.len()<512,BAD);stack.push(st);
                }else{
                    st=stack.pop().context(BAD)?;
                    if stack.is_empty(){break;}
                }
            }
            b'\r'|b'\n'|0=>(),
            b'\\'=>{
                let code=*raw.get(i).context(BAD)?; i+=1;
                if !code.is_ascii_alphabetic(){
                    let value=match code{
                        b'\''=>{
                            let raw=std::str::from_utf8(raw.get(i..i+2).context(BAD)?)?;
                            i+=2;u8::from_str_radix(raw,16).context(BAD)?
                        }
                        b'*'=>{flush(&mut ansi,st,&mut out);st.skip=true;continue;}
                        b'~'=>b' ', b'_'=>b'-', b'{'|b'}'|b'\\'=>code, _=>continue
                    };
                    if remaining>0{remaining-=1;}else{ansi.push(value);}
                    continue;
                }
                flush(&mut ansi,st,&mut out);
                let j=i-1;
                while raw.get(i).is_some_and(u8::is_ascii_alphabetic){i+=1;}
                let key=&raw[j..i];
                let j=i;
                if raw.get(i)==Some(&b'-'){i+=1;}
                while raw.get(i).is_some_and(u8::is_ascii_digit){i+=1;}
                let val=if j==i{None}else{Some(std::str::from_utf8(&raw[j..i])?.parse::<i32>().context(BAD)?)};
                if raw.get(i)==Some(&b' '){i+=1;}
                if key==b"bin"{
                    i=i.checked_add(usize::try_from(val.context(BAD)?)?).context(BAD)?;
                    ensure!(i<=raw.len(),BAD);
                    remaining=remaining.saturating_sub(1);
                    continue;
                }
                if remaining>0 {remaining-=1;continue;}
                if st.skip{continue;}
                if skip_word(key){st.skip=true;continue;}
                match key {
                    b"ansicpg"=>st.page=val.unwrap_or(1252) as u32,
                    b"uc"=>st.fallback=val.unwrap_or(1).clamp(0,255) as usize,
                    b"v"=>st.hidden=val!=Some(0),
                    b"plain"=>{st.hidden=false;st.style=0},
                    b"b"|b"i"|b"ul"|b"strike"|b"ulnone"=>{
                      let mask=match key{b"b"=>1,b"i"=>2,b"strike"=>8,_=>4};
                      if val==Some(0)||key==b"ulnone"{st.style &= !mask}else{st.style |= mask}
                    },
                    _ if st.hidden=>(),
                    b"u"=>{out.push(val.context(BAD)? as u16);remaining=st.fallback;},
                    b"line"|b"par"|b"row"|b"page"=>out.push(10),
                    b"tab"|b"cell"=>out.push(9),
                    b"emdash"=>out.push(0x2014),b"endash"=>out.push(0x2013),b"bullet"=>out.push(0x2022),
                    b"lquote"=>out.push(0x2018),b"rquote"=>out.push(0x2019),b"ldblquote"=>out.push(0x201c),b"rdblquote"=>out.push(0x201d),
                    _=>()
                }
            }
            _ if remaining>0=>remaining-=1,
            _=>ansi.push(c),
        }
        if rich && active!=st.style {
            ensure!(spans.len()<100000,BAD);
            spans.push((out.len(),active));active=st.style;
        }
    }
    ensure!(stack.is_empty(),BAD);
    if rich{
        let mut html=String::new();let mut start=0;
        spans.push((out.len(),active));
        for (end,style) in spans{
            if start==end{continue}
            let text=String::from_utf16_lossy(&out[start..end]).replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;").replace('\n',"<br>");
            let tags=["b","i","u","s"];
            for (i,t) in tags.iter().enumerate(){if style&(1<<i)!=0{html+=&format!("<{t}>")}}
            html+=&text;
            for (i,t) in tags.iter().enumerate().rev(){if style&(1<<i)!=0{html+=&format!("</{t}>")}}
            start=end;
        }
        return Ok(html)
    }
    Ok(String::from_utf16_lossy(&out).trim().to_owned())
}
fn plain(raw:&[u8],page:u32)->Result<String>{render(raw,page,false)}
pub(super) fn formatted(data:&[u8],page:u32)->Result<String>{render(&unpack(data)?,page,true)}
#[test] fn rich134(){
 let h=render(br"{\rtf1 a {\b bold} {\i <x>} {\v hidden}}",1252,true).unwrap();
 assert!(h.contains("<b>bold</b>")&&h.contains("<i>&lt;x&gt;</i>")&&!h.contains("hidden"),"{h}");
}
pub(super) fn decode(data:&[u8],page:u32)->Result<String>{
    plain(&unpack(data)?,page)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn ms_oxrtfcp_3_1_1(){
        // Published interop vector, MS-OXRTFCP 3.1.1.
        let mut v=[45,0,0,0,43,0,0,0,76,90,70,117,241,197,199,167,3,0,10,0,114,99,112,103,49,50,53,66,50,10,243,32,104,101,108,9,0,32,98,119,5,176,108,100,125,10,128,15,160];
        assert_eq!(decode(&v,1252).unwrap(),"hello world");
        v[39]^=1;assert!(decode(&v,1252).is_err());
    }
    #[test]
    fn rtf_unicode_hidden_and_fields(){
        let t=br"{\rtf1\ansi\ansicpg1252{\fonttbl Arial;}{\*\htmltag1 secret}Gr\'fc\'dfe\par \uc1\u-10179?\u-8704?{\v hidden}{\field{\*\fldinst file}{\fldrslt Hi}}{\object \bin4 {}{}}}";
        assert_eq!(plain(t,1252).unwrap(),"Grüße\n😀Hi");
        assert!(plain(br"{\rtf1\bin100 test}",1252).is_err());
    }
}
