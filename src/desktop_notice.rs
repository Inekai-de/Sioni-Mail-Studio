use crate::{desktop_settings::{Arrival,Corner,Detail,Options},language::Language,store::UiTheme};
use super::main_window::work_area;
use std::{cell::RefCell, ptr, rc::Rc};
use tao::{platform::windows::WindowExtWindows,window::Window};
use windows_sys::{core::w, Win32::{Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*}};

struct Card {
    lines: Vec<String>,
    dpi: f64,
    theme: UiTheme,
    icon: HICON,
    arrival: Option<Arrival>,
    action: Option<String>,
    timer: usize,
    open: Rc<dyn Fn(Vec<i64>)>,
}

fn single_line(text:&str)->String {
    text.chars().take(300).map(|c|if c.is_control(){' '}else{c}).collect::<String>()
        .split_whitespace().collect::<Vec<_>>().join(" ")
}
fn lines(a:&Arrival,detail:Detail,language:Language)->Vec<String>{
    let title=if a.count==1 {language.label("Neue E-Mail").to_owned()}
        else {language.label("{count} neue E-Mails").replace("{count}",&a.count.to_string())};
    let mut result=vec![title];
    if detail!=Detail::Count && !a.sender.trim().is_empty(){result.push(single_line(&a.sender));}
    if detail==Detail::Subject && !a.subject.trim().is_empty(){result.push(single_line(&a.subject));}
    result
}
fn rgb(r:u32,g:u32,b:u32)->u32 {r|(g<<8)|(b<<16)}
unsafe fn fill(dc:HDC,area:&RECT,color:u32) {
    let brush=CreateSolidBrush(color);
    FillRect(dc,area,brush);DeleteObject(brush);
}
unsafe fn paint(hwnd:HWND,card:&Card) {
    let mut ps=PAINTSTRUCT::default();
    let dc=BeginPaint(hwnd,&mut ps);
    let mut r=RECT::default();GetClientRect(hwnd,&mut r);
    let (bg,fg,muted,border,accent)=match card.theme {
        UiTheme::Graphite=>(rgb(65,66,68),rgb(246,246,247),rgb(218,220,221),rgb(108,111,113),rgb(158,205,241)),
        UiTheme::Midnight=>(rgb(33,54,75),rgb(234,240,245),rgb(180,199,215),rgb(64,87,105),rgb(131,190,235)),
        UiTheme::Sage=>(rgb(43,51,47),rgb(238,241,237),rgb(192,201,195),rgb(71,83,77),rgb(151,195,172)),
        UiTheme::Amber=>(rgb(30,30,30),rgb(241,239,235),rgb(196,193,186),rgb(72,70,65),rgb(255,198,50)),
        UiTheme::Ultrablack=>(rgb(8,8,8),rgb(242,242,242),rgb(190,190,190),rgb(85,85,85),rgb(134,204,255)),
        UiTheme::Dark=>(rgb(25,36,48),rgb(240,245,250),rgb(185,203,218),rgb(68,87,106),rgb(92,180,249)),
        UiTheme::Silver=>(rgb(221,228,233),rgb(26,46,62),rgb(52,80,98),rgb(158,176,188),rgb(32,100,148)),
        UiTheme::Emerald=>(rgb(16,62,52),rgb(239,255,248),rgb(202,233,221),rgb(66,117,105),rgb(130,235,190)),
        UiTheme::Copper=>(rgb(34,34,35),rgb(255,248,239),rgb(212,201,189),rgb(98,86,74),rgb(255,181,101)),
        UiTheme::Ocean=>(rgb(17,33,56),rgb(241,247,255),rgb(192,210,231),rgb(53,86,119),rgb(96,220,255)),
        UiTheme::Arctic=>(rgb(237,244,255),rgb(16,39,72),rgb(57,85,121),rgb(178,199,228),rgb(18,86,192)),
        UiTheme::Porcelain=>(rgb(255,255,255),rgb(32,36,40),rgb(80,87,94),rgb(211,214,218),rgb(0,103,158)),
        UiTheme::Stone=>(rgb(219,218,213),rgb(37,44,46),rgb(70,79,80),rgb(165,169,162),rgb(50,107,107)),
    };
    let px=|v:f64|(v*card.dpi).round() as i32;
    fill(dc,&r,border);
    fill(dc,&RECT{left:1,top:1,right:r.right-1,bottom:r.bottom-1},bg);
    fill(dc,&RECT{left:1,top:1,right:px(3.),bottom:r.bottom-1},accent);
    SetBkMode(dc,TRANSPARENT as _);
    if !card.icon.is_null(){DrawIconEx(dc,px(14.),px(12.),card.icon,px(23.),px(23.),0,ptr::null_mut(),DI_NORMAL);}
    let close_pen=CreatePen(PS_SOLID,px(1.5).max(1),muted);
    let old_pen=SelectObject(dc,close_pen);
    let cx=r.right-px(20.);let cy=px(21.);let half=px(4.);
    MoveToEx(dc,cx-half,cy-half,ptr::null_mut());LineTo(dc,cx+half,cy+half);
    MoveToEx(dc,cx+half,cy-half,ptr::null_mut());LineTo(dc,cx-half,cy+half);
    SelectObject(dc,old_pen);DeleteObject(close_pen);
    for (i,line) in card.lines.iter().chain(card.action.iter()).enumerate() {
        let top=px(10.+i as f64*22.);
        let mut row=RECT{left:px(48.),top,right:r.right-px(if i==0{38.}else{14.}),bottom:top+px(22.)};
        let font=CreateFontW(-px(if i==0{15.}else{13.}),0,0,0,if i==0{600}else{400},0,0,0,
            DEFAULT_CHARSET as _,0,0,CLEARTYPE_QUALITY as _,0,w!("Segoe UI"));
        let old=SelectObject(dc,font);
        SetTextColor(dc,if i==card.lines.len(){accent}else if i<2{fg}else{muted});
        let mut wide:Vec<_>=line.encode_utf16().collect();
        DrawTextW(dc,wide.as_mut_ptr(),wide.len() as _,&mut row,DT_SINGLELINE|DT_VCENTER|DT_END_ELLIPSIS|DT_NOPREFIX);
        SelectObject(dc,old);DeleteObject(font);
    }
    EndPaint(hwnd,&ps);
}
unsafe extern "system" fn procedure(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT {
    let data = GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *const RefCell<Card>;
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as _,
        WM_ERASEBKGND => 1,
        WM_SETCURSOR if data.as_ref().is_some_and(|c| c.borrow().arrival.is_some()) => {
            SetCursor(LoadCursorW(ptr::null_mut(),IDC_HAND));1
        }
        WM_TIMER | WM_LBUTTONUP | WM_CLOSE if !data.is_null() => {
            let mut area=RECT::default();GetClientRect(hwnd,&mut area);
            let visible=IsWindowVisible(hwnd)!=0;
            let (timer,open)={
                let mut card=(*data).borrow_mut();
                if msg==WM_TIMER && wp!=card.timer {return 0;}
                let x=(lp as u16 as i16) as i32;
                let y=((lp as usize >> 16) as u16 as i16) as i32;
                let edge=(36.*card.dpi).round() as i32;
                let dismiss=x>=area.right-edge && y<edge;
                let hit=x>=0 && y>=0 && x<area.right && y<area.bottom;
                let arrival=card.arrival.take();
                let open=if msg==WM_LBUTTONUP && visible && hit && !dismiss {
                    arrival.map(|a|(Rc::clone(&card.open),a.ids))
                } else {None};
                card.lines.clear();
                card.action=None;
                (card.timer,open)
            };
            KillTimer(hwnd,timer);
            ShowWindow(hwnd,SW_HIDE);
            if let Some((open,ids))=open {open(ids);}
            0
        }
        WM_PAINT if !data.is_null()=>{paint(hwnd,&(*data).borrow());0}
        _=>DefWindowProcW(hwnd,msg,wp,lp),
    }
}

pub struct Notice { hwnd:HWND,card:Box<RefCell<Card>> }
impl Notice {
    pub fn new(open: impl Fn(Vec<i64>) + 'static)->Self {
        Self{hwnd:ptr::null_mut(),card:Box::new(RefCell::new(Card{lines:Vec::new(),dpi:1.,theme:UiTheme::default(),
            icon:ptr::null_mut(),arrival:None,action:None,timer:0,open:Rc::new(open)}))}
    }
    pub fn hide(&mut self) {
        if !self.hwnd.is_null(){unsafe{SendMessageW(self.hwnd,WM_CLOSE,0,0);}}
    }
    pub fn show(&mut self,main:&Window,arrival:&Arrival,opts:&Options,theme:UiTheme,language:Language,preview:bool)->bool {
        // A quiet period may also start while several accounts are being fetched.
        if arrival.count==0 || (!preview && (!opts.notify || arrival.ids.is_empty()
            || opts.mail_paused_at(chrono::Local::now()))) {return false;}
        let Some(mon)=main.primary_monitor() else{return false};
        let Some(work)=work_area(&mon) else{return false};
        unsafe {
            if !preview && opts.background_only {
                let mut foreground_pid=0;
                GetWindowThreadProcessId(GetForegroundWindow(),&mut foreground_pid);
                if foreground_pid==std::process::id(){return false;}
            }
            let instance=GetModuleHandleW(ptr::null());
            if self.hwnd.is_null(){
                let class=w!("SioniMailStudioArrival");
                let wc=WNDCLASSW{lpfnWndProc:Some(procedure),hInstance:instance,lpszClassName:class,
                    hCursor:LoadCursorW(ptr::null_mut(),IDC_ARROW),..Default::default()};
                RegisterClassW(&wc);
                self.hwnd=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST,class,w!("Sioni Mail Studio"),
                    WS_POPUP,0,0,1,1,ptr::null_mut(),ptr::null_mut(),instance,ptr::null());
                if self.hwnd.is_null(){return false;}
                SetWindowLongPtrW(self.hwnd,GWLP_USERDATA,(&*self.card as *const RefCell<Card>) as isize);
            }
            let dpi=mon.scale_factor();
            let mut icon=SendMessageW(main.hwnd() as _,WM_GETICON,ICON_SMALL as _,0) as HICON;
            if icon.is_null(){icon=LoadIconW(instance,1_usize as _);}
            // No card borrow spans window calls that can synchronously dispatch another message.
            let (old_timer,timer,line_count,label)={
                let mut card=self.card.borrow_mut();
                let old_timer=card.timer;
                card.timer=card.timer.wrapping_add(1).max(1);
                let mut batch=card.arrival.take().unwrap_or_default();
                if preview {
                    card.lines=lines(arrival,opts.detail,language);
                    card.action=None;
                } else {
                    batch.merge(arrival.clone());
                    card.lines=lines(&batch,opts.detail,language);
                    card.action=Some(language.label(if batch.count==1 {"E-Mail öffnen"} else {"Neue E-Mails anzeigen"}).to_owned());
                    card.arrival=Some(batch);
                }
                card.theme=theme;card.dpi=dpi;card.icon=icon;
                let text=card.lines.iter().chain(card.action.iter()).map(String::as_str).collect::<Vec<_>>();
                (old_timer,card.timer,text.len(),text.join(" · "))
            };
            if old_timer!=0 {KillTimer(self.hwnd,old_timer);}
            let px=|v:f64|(v*dpi).round() as i32;
            let margin=px(12.);
            let width=px(360.).min((work.right-work.left-2*margin).max(1));
            let height=px(25.+22.*line_count as f64).min((work.bottom-work.top-2*margin).max(1));
            let x=if matches!(opts.corner,Corner::BottomRight|Corner::TopRight){work.right-margin-width}else{work.left+margin};
            let y=if matches!(opts.corner,Corner::BottomRight|Corner::BottomLeft){work.bottom-margin-height}else{work.top+margin};
            let accessible=label.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
            SetWindowTextW(self.hwnd,accessible.as_ptr());
            SetWindowPos(self.hwnd,HWND_TOPMOST,x,y,width,height,SWP_NOACTIVATE|SWP_SHOWWINDOW);
            InvalidateRect(self.hwnd,ptr::null(),0);
            if SetTimer(self.hwnd,timer,opts.seconds.saturating_mul(1000),None)==0{self.hide();return false;}
            if opts.sound {windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONINFORMATION);}
        }
        true
    }
}
impl Drop for Notice {
    fn drop(&mut self){if !self.hwnd.is_null(){unsafe{DestroyWindow(self.hwnd);}}}
}

#[cfg(test)]
mod tests {
    use super::*;
    use tao::{event_loop::EventLoopBuilder,platform::windows::EventLoopBuilderExtWindows,window::WindowBuilder};
    #[test]
    #[ignore = "Benötigt eine Windows-Desktopsitzung"]
    fn native_alert_uses_primary_corner_without_activating_and_hides_on_timeout() -> anyhow::Result<()> {
        let mut builder=EventLoopBuilder::<()>::with_user_event(); builder.with_any_thread(true);
        let events=builder.build();
        let main=WindowBuilder::new().with_title("Sioni QA").build(&events)?;
        main.set_minimized(true);
        let opens=Rc::new(std::cell::Cell::new(0));let seen=Rc::clone(&opens);
        let mut notice=Notice::new(move |_| seen.set(seen.get()+1));let mut opts=Options::default();
        let sample=Arrival{count:2,ids:vec![2,5],sender:"Testpost".into(),subject:"Beispiel".into(),..Default::default()};
        let work=work_area(&main.primary_monitor().unwrap()).unwrap();
        for corner in [Corner::BottomRight,Corner::TopLeft,Corner::TopRight,Corner::BottomLeft] {
            opts.corner=corner;
            assert!(notice.show(&main,&sample,&opts,UiTheme::Dark,Language::De,false));
            unsafe {
                let mut r=RECT::default();GetWindowRect(notice.hwnd,&mut r);
                let margin=(12.*notice.card.borrow().dpi).round() as i32;
                if matches!(corner,Corner::BottomRight|Corner::TopRight){assert_eq!(r.right,work.right-margin);}else{assert_eq!(r.left,work.left+margin);}
                if matches!(corner,Corner::BottomRight|Corner::BottomLeft){assert_eq!(r.bottom,work.bottom-margin);}else{assert_eq!(r.top,work.top+margin);}
                assert_ne!(GetForegroundWindow(),notice.hwnd);
                assert!(IsWindowVisible(notice.hwnd)!=0 && main.is_minimized());
            }
        }
        opts.detail=Detail::Count;
        assert_eq!(opts.seconds,10);
        let start=std::time::Instant::now();
        assert!(notice.show(&main,&sample,&opts,UiTheme::Dark,Language::De,false));
        assert_eq!(notice.card.borrow().lines,vec!["2 neue E-Mails"]);
        let end=start+std::time::Duration::from_secs(18);
        unsafe {
            while IsWindowVisible(notice.hwnd)!=0 && std::time::Instant::now()<end {
                let mut msg=MSG::default();
                while PeekMessageW(&mut msg,notice.hwnd,0,0,PM_REMOVE)!=0 {TranslateMessage(&msg);DispatchMessageW(&msg);}
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            assert_eq!(IsWindowVisible(notice.hwnd),0);
        }
        assert!(start.elapsed()>=std::time::Duration::from_millis(9800));
        assert_eq!(opens.get(),0);
        opts.notify=false;
        assert!(!notice.show(&main,&sample,&opts,UiTheme::Dark,Language::De,false));
        Ok(())
    }

    #[test]
    #[ignore = "Benötigt eine Windows-Desktopsitzung"]
    fn native_alert_click_routes_exact_batch_and_dismiss_stays_quiet() -> anyhow::Result<()> {
        let mut builder=EventLoopBuilder::<()>::with_user_event();builder.with_any_thread(true);
        let events=builder.build();
        let main=Rc::new(WindowBuilder::new().with_title("Sioni QA").build(&events)?);
        let target=Rc::clone(&main);
        let opens=Rc::new(RefCell::new(Vec::new()));
        let results=Rc::clone(&opens);
        let mut notice=Notice::new(move |ids| {
            super::super::main_window::reveal(&target);
            results.borrow_mut().push(ids);
        });
        let opts=Options::default();
        let sample=|id|Arrival{count:1,ids:vec![id],stamp:(id,id),..Default::default()};
        let show=|notice:&mut Notice,id,preview|notice.show(&main,&sample(id),&opts,UiTheme::Dark,Language::De,preview);
        let click=|hwnd,x:isize,y:isize|unsafe{SendMessageW(hwnd,WM_LBUTTONUP,0,(y<<16)|x);};
        main.set_minimized(true);
        assert!(show(&mut notice,41,false));
        assert_eq!(notice.card.borrow().action.as_deref(),Some("E-Mail öffnen"));
        let old_timer=notice.card.borrow().timer;
        assert!(show(&mut notice,57,false));
        unsafe {SendMessageW(notice.hwnd,WM_TIMER,old_timer,0);}
        assert!(main.is_minimized());
        assert_eq!(notice.card.borrow().lines[0],"2 neue E-Mails");
        click(notice.hwnd,20,20);
        click(notice.hwnd,20,20);
        assert!(!main.is_minimized());
        assert_eq!(*opens.borrow(),vec![vec![41,57]]);
        assert!(show(&mut notice,68,false));
        click(notice.hwnd,20,20);
        assert_eq!(*opens.borrow(),vec![vec![41,57],vec![68]]);
        assert!(show(&mut notice,72,true));
        click(notice.hwnd,20,20);
        assert!(show(&mut notice,78,false));
        let mut rect=RECT::default();
        unsafe{GetClientRect(notice.hwnd,&mut rect);}
        click(notice.hwnd,(rect.right-10) as isize,10);
        assert!(show(&mut notice,79,false));
        notice.hide();
        click(notice.hwnd,20,20);
        assert_eq!(opens.borrow().len(),2);
        Ok(())
    }
}
