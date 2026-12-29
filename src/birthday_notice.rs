use tao::{platform::windows::WindowExtWindows, window::Window};
use windows_sys::Win32::UI::{Shell::*, WindowsAndMessaging::*};

fn icon_data(window:&Window)->NOTIFYICONDATAW {
    NOTIFYICONDATAW{cbSize:std::mem::size_of::<NOTIFYICONDATAW>() as u32,hWnd:window.hwnd() as _,uID:24,..Default::default()}
}
fn wide<const N:usize>(text:&str)->[u16;N]{
    let mut buffer=[0;N];let mut used=0;
    for c in text.chars().filter(|c|!c.is_control()){
        if used+c.len_utf16()>=N{break;}
        used+=c.encode_utf16(&mut buffer[used..]).len();
    }buffer
}
pub fn show(window:&Window,text:&str,title:&str)->bool{
    let mut data=icon_data(window);
    unsafe{
        data.uFlags=NIF_ICON|NIF_TIP;
        data.hIcon=SendMessageW(data.hWnd,WM_GETICON,ICON_SMALL as usize,0) as _;
        if data.hIcon.is_null(){data.hIcon=LoadIconW(std::ptr::null_mut(),IDI_INFORMATION);}
        data.szTip=wide("Sioni Mail Studio");Shell_NotifyIconW(NIM_ADD,&data);
        data.uFlags=NIF_INFO;data.szInfoTitle=wide(title);
        data.szInfo=wide(text);data.dwInfoFlags=NIIF_INFO|NIIF_NOSOUND;
        if Shell_NotifyIconW(NIM_MODIFY,&data)==0{Shell_NotifyIconW(NIM_DELETE,&data);return false;}
    }true
}
pub fn clear(window:&Window){unsafe{Shell_NotifyIconW(NIM_DELETE,&icon_data(window));}}
