use crate::profile;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use tao::{monitor::MonitorHandle, platform::windows::{MonitorHandleExtWindows, WindowExtWindows}, window::Window};
use windows_sys::Win32::{Foundation::{POINT,RECT}, Graphics::Gdi::{GetMonitorInfoW,MONITORINFO}, UI::WindowsAndMessaging::*};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum State { Normal, Maximized, Minimized, MinimizedFromMaximized }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    monitor: String,
    dpi: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    pub state: State,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub placement: Option<Placement>,
    pub composer_placement: Option<Placement>,
    pub reader_placement: Option<Placement>,
    pub view: Value,
}

impl Session {
    pub fn read(root: &Path) -> Self {
        profile::read_json(&root.join("window-session.json")).ok()
            .and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
    }
    pub fn checkpoint(&mut self, root:&Path, options:&crate::desktop_settings::Options,
        window:&Window, original:Option<&Placement>, view:&Value) {
        let placement=if options.remember_window {
            original.cloned().or_else(||Placement::capture(window)).or_else(||self.placement.clone())
        }else{None};
        let next=Self{placement,view:if options.remember_view{view.clone()}else{Value::Null},..self.clone()};
        if *self!=next && next.save(root).is_ok(){*self=next;}
    }

    pub fn allowed_view(v:&Value)->Option<Value>{
        let page=v["page"].as_str()?;
        matches!(page,"mail"|"events"|"contacts"|"tasks"|"notes"|"attachments"|"data"|"settings")
            .then(||json!({"page":page,"tab":v["tab"].as_str().filter(|s|s.len()<80)}))
    }
    pub fn save(&self, root: &Path) -> anyhow::Result<()> {
        if crate::comfort28::diagnostic(){return Ok(())}
        profile::write_json(&root.join("window-session.json"), &json!(self))
    }
}

pub struct Startup<'a> {
    pub saved: Option<&'a Placement>,
    pub mode: crate::desktop_settings::StartMode,
}
impl Startup<'_> {
    pub fn custom(&self)->bool { self.saved.is_some() || self.mode!=crate::desktop_settings::StartMode::Normal }
    pub fn show(&self,window:&Window) {
        use crate::desktop_settings::StartMode;
        if self.saved.is_some_and(|p|p.restore(window)){return;}
        window.set_visible(true);
        match self.mode {StartMode::Maximized=>window.set_maximized(true),StartMode::Minimized=>window.set_minimized(true),StartMode::Normal=>{}}
    }
}

pub fn work_area(monitor:&MonitorHandle) -> Option<RECT> {
    let mut info=MONITORINFO {cbSize:std::mem::size_of::<MONITORINFO>() as u32,..Default::default()};
    (unsafe { GetMonitorInfoW(monitor.hmonitor() as _,&mut info) }!=0).then_some(info.rcWork)
}

// GetWindowPlacement does not consistently report the state that preceded minimization.
const LAST_MAX: *const u16 = windows_sys::w!("Sioni.MailStudio.RestoreMaximized");
unsafe extern "system" fn track_size(hwnd:windows_sys::Win32::Foundation::HWND,msg:u32,wp:usize,lp:isize,id:usize,_:usize)->isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc,RemoveWindowSubclass};
    if msg==WM_SIZE {
        if wp==SIZE_MAXIMIZED as usize { SetPropW(hwnd,LAST_MAX,1_usize as _); }
        else if wp==SIZE_RESTORED as usize { RemovePropW(hwnd,LAST_MAX); }
    } else if msg==WM_NCDESTROY {
        RemovePropW(hwnd,LAST_MAX);RemoveWindowSubclass(hwnd,Some(track_size),id);
    }
    DefSubclassProc(hwnd,msg,wp,lp)
}
pub fn reveal(window:&Window) {
    let hwnd=window.hwnd() as _;
    unsafe {
        if IsIconic(hwnd)!=0 {
            let mode=if !GetPropW(hwnd,LAST_MAX).is_null(){SW_SHOWMAXIMIZED}else{SW_RESTORE};
            ShowWindow(hwnd,mode);
        }
    }
    window.set_focus();
}

pub fn track(window:&Window){
    unsafe {windows_sys::Win32::UI::Shell::SetWindowSubclass(window.hwnd() as _,Some(track_size),1,0);}
}

fn native(window:&Window) -> Option<WINDOWPLACEMENT> {
    let mut p=WINDOWPLACEMENT {length:std::mem::size_of::<WINDOWPLACEMENT>() as u32,..Default::default()};
    (unsafe {GetWindowPlacement(window.hwnd() as _,&mut p)}!=0).then_some(p)
}

fn dpi(monitor:&MonitorHandle) -> u32 { (monitor.scale_factor()*96.).round() as u32 }

impl Placement {
    pub fn capture(window:&Window) -> Option<Self> {
        let p=native(window)?;
        let mon=window.current_monitor()?;
        let origin=mon.position();
        let state=match p.showCmd as i32 {
            SW_SHOWMAXIMIZED=>State::Maximized,
            SW_SHOWMINIMIZED|SW_SHOWMINNOACTIVE|SW_MINIMIZE if p.flags&WPF_RESTORETOMAXIMIZED!=0 || unsafe {!GetPropW(window.hwnd() as _,LAST_MAX).is_null()}=>State::MinimizedFromMaximized,
            SW_SHOWMINIMIZED|SW_SHOWMINNOACTIVE|SW_MINIMIZE=>State::Minimized,
            _=>State::Normal,
        };
        // rcNormalPosition uses workspace coordinates. For a snapped normal window use its actual screen rectangle instead.
        let mut rect=p.rcNormalPosition;
        let (mut x,mut y)=(rect.left-origin.x,rect.top-origin.y);
        if state==State::Normal {
            let mut actual=RECT::default();
            if unsafe {GetWindowRect(window.hwnd() as _,&mut actual)}!=0 {
                let work=work_area(&mon)?;
                x=actual.left-work.left; y=actual.top-work.top; rect=actual;
            }
        }
        let width=rect.right-rect.left;let height=rect.bottom-rect.top;
        (width>0 && height>0).then(||Self{monitor:mon.native_id(),dpi:dpi(&mon),x,y,width,height,state})
    }

    pub fn for_message_window(window: &Window) -> Option<Self> {
        let mut saved = Self::capture(window)?;
        saved.state = match saved.state {
            State::Minimized => State::Normal,
            State::MinimizedFromMaximized => State::Maximized,
            state => state,
        };
        Some(saved)
    }

    // Each window has its own baseline. Closing an older, unchanged reader must not
    // replace the location the user chose by moving a more recent reader.
    pub fn remember(self, last: &mut Option<Self>, preferred: &mut Option<Self>) -> bool {
        if last.as_ref() == Some(&self) && preferred.is_some() { return false; }
        *last = Some(self.clone());
        if preferred.as_ref() == Some(&self) { return false; }
        *preferred = Some(self);
        true
    }

    fn bounds(&self,available:(i32,i32),new_dpi:u32)->Option<(i32,i32,i32,i32)> {
        if self.width<=0 || self.height<=0 || !(48..=960).contains(&self.dpi) || !(48..=960).contains(&new_dpi)
            || available.0<1 || available.1<1 { return None; }
        let scale=|n:i32|(f64::from(n)*f64::from(new_dpi)/f64::from(self.dpi)).round() as i32;
        let width=scale(self.width).clamp(1,available.0);
        let height=scale(self.height).clamp(1,available.1);
        Some((scale(self.x).clamp(0,available.0-width),scale(self.y).clamp(0,available.1-height),width,height))
    }

    pub fn restore(&self,window:&Window)->bool {
        let Some(mon)=window.available_monitors().find(|m|m.native_id()==self.monitor)
            .or_else(||window.primary_monitor()) else{return false};
        let (Some(work),Some(mut p))=(work_area(&mon),native(window)) else{return false};
        let Some((x,y,w,h))=self.bounds((work.right-work.left,work.bottom-work.top),dpi(&mon)) else{return false};
        let origin=mon.position();
        p.rcNormalPosition=RECT{left:origin.x+x,top:origin.y+y,right:origin.x+x+w,bottom:origin.y+y+h};
        p.ptMaxPosition=POINT{x:-1,y:-1}; p.ptMinPosition=POINT{x:-1,y:-1};
        p.flags=if self.state==State::MinimizedFromMaximized {WPF_RESTORETOMAXIMIZED} else {0};
        p.showCmd=match self.state {State::Normal=>SW_SHOWNORMAL,State::Maximized=>SW_SHOWMAXIMIZED,_=>SW_SHOWMINIMIZED} as u32;
        unsafe {
            SetWindowPos(window.hwnd() as _,std::ptr::null_mut(),work.left+x,work.top+y,w,h,SWP_NOZORDER|SWP_NOACTIVATE);
        }
        // Synchronize Tao's visibility bookkeeping while the new window is still at its destination.
        window.set_visible(true);
        unsafe {
            let hwnd=window.hwnd() as _;
            if self.state==State::MinimizedFromMaximized {
                // Establish the zoomed state on this new HWND as well as its normal rectangle.
                // This also preserves the restore target for taskbar activation via ShowWindow.
                let mut zoom=p;zoom.showCmd=SW_SHOWMAXIMIZED as u32;zoom.flags=0;
                if SetWindowPlacement(hwnd,&zoom)==0{return false;}
                ShowWindow(hwnd,SW_MINIMIZE);
                SetPropW(hwnd,LAST_MAX,1_usize as _);
                return IsIconic(hwnd)!=0;
            }
            SetWindowPlacement(hwnd,&p)!=0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_changed_work_area_and_dpi_keep_the_title_bar_on_screen() {
        let mut p=Placement{monitor:"secondary".into(),dpi:96,x:240,y:60,width:800,height:500,state:State::Normal};
        assert_eq!(p.bounds((1920,1080),144),Some((360,90,1200,750)));
        assert_eq!(p.bounds((700,460),144),Some((0,0,700,460)));
        p.x=i32::MAX;p.y=i32::MIN;
        assert_eq!(p.bounds((1920,1080),96),Some((1120,0,800,500)));
        p.dpi=0;assert!(p.bounds((1920,1080),96).is_none());
    }
}

#[cfg(test)]
mod desktop_tests {
    use super::*;
    use tao::{event_loop::EventLoopBuilder,platform::windows::EventLoopBuilderExtWindows,window::WindowBuilder};
    #[test]
    #[ignore = "Benötigt eine Windows-Desktopsitzung"]
    fn placement_restores_all_four_show_states_after_saving_to_the_profile() -> anyhow::Result<()> {
        let mut builder=EventLoopBuilder::<()>::with_user_event();builder.with_any_thread(true);
        let events=builder.build();
        let dir=tempfile::tempdir()?;
        assert!(Session::read(dir.path()).placement.is_none());
        let first=WindowBuilder::new().with_title("Sioni QA").build(&events)?;
        track(&first);
        let mut base=Placement::capture(&first).unwrap();base.x=46;base.y=39;base.width=800;base.height=610;
        assert!(base.restore(&first));
        for state in [State::Normal,State::Maximized,State::MinimizedFromMaximized,State::Minimized] {
            first.set_minimized(false); first.set_maximized(false);
            if matches!(state,State::Maximized|State::MinimizedFromMaximized){first.set_maximized(true);}
            if matches!(state,State::Minimized|State::MinimizedFromMaximized){first.set_minimized(true);}
            let original=Placement::capture(&first).unwrap();
            assert_eq!(original.state,state);
            let session=Session{view:json!({"page":"events"}),placement:Some(original.clone()),..Session::default()};
            session.save(dir.path())?;
            let saved=Session::read(dir.path());
            assert_eq!(saved.view["page"],"events");
            let second=WindowBuilder::new().with_visible(false).with_focused(false).build(&events)?;
            track(&second);
            assert!(saved.placement.unwrap().restore(&second));
            let again=Placement::capture(&second).unwrap();
            assert_eq!(again.state,state);assert_eq!(again.monitor,original.monitor);
            assert_eq!((again.x,again.y,again.width,again.height),(original.x,original.y,original.width,original.height));
            if state==State::MinimizedFromMaximized {
                unsafe { SendMessageW(second.hwnd() as _, WM_SYSCOMMAND,SC_RESTORE as usize,0); }
                assert_ne!(unsafe{IsZoomed(second.hwnd() as _)},0);
            }
        }
        first.set_minimized(false);
        let mut compose=base.clone();
        compose.x=91;compose.y=73;compose.width=720;compose.height=480;
        assert!(compose.restore(&first));
        let compose=Placement::for_message_window(&first).unwrap();
        let saved=Session{placement:Some(base.clone()),composer_placement:Some(compose.clone()),..Session::default()};
        saved.save(dir.path())?;
        let restored=Session::read(dir.path());
        assert_eq!(restored.placement,Some(base.clone()));
        let composer=WindowBuilder::new().with_visible(false).build(&events)?;
        Startup{saved:restored.composer_placement.as_ref(),mode:Default::default()}.show(&composer);
        assert_eq!(Placement::for_message_window(&composer),Some(compose));
        let mut missing=base.clone();missing.monitor="missing display".to_string();missing.x=100000;missing.y=-100000;
        assert!(missing.restore(&first));
        let shown=Placement::capture(&first).unwrap();
        assert_eq!(shown.monitor,first.primary_monitor().unwrap().native_id());assert!(shown.x>=0 && shown.y>=0);
        Ok(())
    }
    #[test]
    #[ignore = "Benötigt eine Windows-Desktopsitzung"]
    fn reader_reuses_last_moved_window_after_restart_and_ignores_an_older_reader() -> anyhow::Result<()> {
        let mut builder = EventLoopBuilder::<()>::with_user_event();
        builder.with_any_thread(true);
        let events = builder.build();
        let open = || WindowBuilder::new().with_visible(false).build(&events);
        let profile_dir = tempfile::tempdir()?;
        let first = open()?;
        first.set_visible(true);
        let mut original = Placement::for_message_window(&first).unwrap();
        original.x = 57;
        original.y = 48;
        original.width = 800;
        original.height = 580;
        assert!(original.restore(&first));
        let original = Placement::for_message_window(&first).unwrap();
        let mut session = Session { composer_placement: Some(original.clone()), ..Session::default() };
        let mut first_seen = None;
        assert!(original.clone().remember(&mut first_seen, &mut session.reader_placement));

        let second = open()?;
        track(&second);
        Startup {saved: session.reader_placement.as_ref(), mode: Default::default()}.show(&second);
        let mut second_seen = Placement::for_message_window(&second);
        assert_eq!(second_seen.as_ref(), Some(&original));
        let mut moved = original.clone();
        if let Some(other) = first.available_monitors().find(|m| m.native_id() != original.monitor) {
            moved.monitor = other.native_id();
            moved.dpi = dpi(&other);
        }
        moved.x = 121;
        moved.y = 82;
        moved.width = 865;
        moved.height = 601;
        assert!(moved.restore(&second));
        let moved = Placement::for_message_window(&second).unwrap();
        assert_ne!(moved, original);
        assert!(moved.clone().remember(&mut second_seen, &mut session.reader_placement));
        assert!(!original.clone().remember(&mut first_seen, &mut session.reader_placement));
        drop(first);
        session.save(profile_dir.path())?;
        drop(second);
        let reloaded = Session::read(profile_dir.path());
        assert_eq!(reloaded.composer_placement, Some(original));
        let opened = open()?;
        track(&opened);
        Startup {saved: reloaded.reader_placement.as_ref(), mode: Default::default()}.show(&opened);
        assert_eq!(Placement::for_message_window(&opened), Some(moved.clone()));
        let mut maximized = moved;
        maximized.state = State::Maximized;
        assert!(maximized.restore(&opened));
        let next = open()?;
        let saved = Placement::for_message_window(&opened).unwrap();
        assert_eq!(saved.state, State::Maximized);
        assert!(saved.restore(&next));
        assert_eq!(Placement::for_message_window(&next).unwrap().state, State::Maximized);
        Ok(())
    }
}
