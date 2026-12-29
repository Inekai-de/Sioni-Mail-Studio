// A standard modal dialog works before WebView2, any mail store or a profile lock starts.
// The resource template uses Windows dialog units, Segoe UI and keyboard navigation.
use super::{Entry,Language};
use anyhow::{ensure,Result};
use windows_sys::Win32::{
    Foundation::HWND, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};

const LIST:i32=100;
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
fn style(data:&mut Vec<u16>, value:u32){data.extend([value as u16,(value>>16) as u16,0,0]);}
fn control(data:&mut Vec<u16>, class:u16, id:i32, flags:u32, rect:[u16;4], caption:&str){
    if data.len()%2!=0 {data.push(0);}
    style(data,WS_CHILD|WS_VISIBLE|flags);
    data.extend(rect);
    data.extend([id as u16,0xffff,class]);
    data.extend(wide(caption));
    data.push(0);
}
struct Items { labels:Vec<Vec<u16>>, preferred:usize }
unsafe extern "system" fn handler(hwnd:HWND,msg:u32,w:usize,l:isize)->isize{
    match msg {
        WM_INITDIALOG=>{
            // DialogBoxIndirectParamW is synchronous. The initial parameter stays
            // valid until this function returns, and LB_ADDSTRING copies the text.
            let choices=unsafe{&*(l as *const Items)};
            for label in &choices.labels {
                if unsafe{SendDlgItemMessageW(hwnd,LIST,LB_ADDSTRING,0,label.as_ptr() as isize)} < 0 {
                    unsafe{EndDialog(hwnd,-1)};
                    return 1;
                }
            }
            unsafe{SendDlgItemMessageW(hwnd,LIST,LB_SETCURSEL,choices.preferred,0)};
            1
        }
        WM_COMMAND=>{
            let command=(w&0xffff) as i32;
            if command==IDCANCEL {unsafe{EndDialog(hwnd,0)};return 1;}
            if command==IDOK || (command==LIST && (w>>16) as u32==LBN_DBLCLK) {
                let index=unsafe{SendDlgItemMessageW(hwnd,LIST,LB_GETCURSEL,0,0)};
                if index>=0 {unsafe{EndDialog(hwnd,index+1)};}
                return 1;
            }
            0
        }
        WM_CLOSE=>{unsafe{EndDialog(hwnd,0)};1}
        _=>0,
    }
}
pub(super) fn select(rows:&[Entry],preferred:usize,lang:Language)->Result<Option<usize>> {
    let labels=rows.iter().map(|p|{
        let raw=p.path.to_string_lossy();
        let path=raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        wide(&format!("{}   ·   {}",p.name,path))
    }).collect();
    let items=Items{labels,preferred};
    let mut data=Vec::new();
    style(&mut data,WS_POPUP|WS_CAPTION|WS_SYSMENU|(DS_MODALFRAME|DS_CENTER|DS_SETFONT) as u32);
    data.extend([4,0,0,335,165,0,0]);
    data.extend(wide("Sioni Mail Studio"));
    data.push(10);data.extend(wide("Segoe UI"));
    control(&mut data,0x82,-1,0,[12,10,310,15],lang.label("Profil auswählen"));
    control(&mut data,0x83,LIST,WS_TABSTOP|WS_BORDER|WS_VSCROLL|(LBS_NOTIFY|LBS_NOINTEGRALHEIGHT) as u32,
        [12,26,311,100],"");
    control(&mut data,0x80,IDOK,WS_TABSTOP|BS_DEFPUSHBUTTON as u32,[148,135,84,20],lang.label("Öffnen"));
    control(&mut data,0x80,IDCANCEL,WS_TABSTOP,[238,135,85,20],lang.label("Abbrechen"));
    // Both the template and its individual controls must begin on DWORD boundaries.
    data.push(0);
    let aligned:Vec<u32>=data.chunks_exact(2).map(|p|u32::from(p[0])|(u32::from(p[1])<<16)).collect();
    let result=unsafe{
        DialogBoxIndirectParamW(GetModuleHandleW(std::ptr::null()),aligned.as_ptr().cast(),
            std::ptr::null_mut(),Some(handler),&items as *const Items as isize)
    };
    ensure!(result>=0 && result as usize<=rows.len(),"Die Profilauswahl konnte nicht geöffnet werden.");
    Ok((result as usize).checked_sub(1))
}
