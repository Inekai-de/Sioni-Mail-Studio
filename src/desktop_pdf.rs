use super::{Id,Ui,View};
use anyhow::{ensure,Context,Result};
use std::path::{Path,PathBuf};
use tao::event_loop::EventLoopProxy;
use webview2_com::{Microsoft::Web::WebView2::Win32::{ICoreWebView2_7,ICoreWebView2Environment6},PrintToPdfCompletedHandler};
use windows::core::{HSTRING,Interface};
use wry::{http::Response,NewWindowResponse,PageLoadEvent,WebView,WebViewBuilder,WebViewExtWindows};

pub(super) struct Export { web:WebView, temp:tempfile::TempPath, dest:PathBuf }
impl Export {
    pub(super) fn new(view:&View, id:Id,ticket:i64,html:&str,dest:&Path,proxy:EventLoopProxy<Ui>)->Result<Self>{
        ensure!(view.print_view && dest.is_absolute() && dest.extension().is_some_and(|e|e.eq_ignore_ascii_case("pdf")),"Bitte einen PDF-Speicherort in der Druckansicht wählen.");
        let temp=tempfile::Builder::new().prefix("sioni-druck-").suffix(".pdf").tempfile_in(dest.parent().context("Zielordner fehlt")?)?.into_temp_path();
        let body=std::cell::RefCell::new(Some(html.as_bytes().to_vec()));let origin="http://sionipdf.localhost/";
        let web=WebViewBuilder::new().with_visible(false).with_devtools(false).with_javascript_disabled()
            .with_custom_protocol("sionipdf".into(),move|_,request|{
                if request.uri().path()!="/" {return Response::builder().status(404).body(Vec::new().into()).unwrap();}
                // Hand the complete, verified document to WebView2 once, without
                // retaining or cloning a second copy of every embedded picture.
                let Some(bytes)=body.borrow_mut().take() else {
                    return Response::builder().status(410).body(Vec::new().into()).unwrap();
                };
                Response::builder().header("Content-Type","text/html; charset=utf-8")
                    .header("Content-Security-Policy","default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; object-src 'none'")
                    .header("Referrer-Policy","no-referrer").body(bytes.into()).unwrap()
            })
            .with_navigation_handler(move|url|url==origin||url=="about:blank")
            .with_new_window_req_handler(|_,_|NewWindowResponse::Deny).with_download_started_handler(|_,_|false)
            .with_on_page_load_handler(move|event,url|{if matches!(event,PageLoadEvent::Finished)&&url==origin{let _=proxy.send_event(Ui::PdfReady(id,ticket));}})
            .with_url(origin).build_as_child(&view.window)?;
        Ok(Self{web,temp,dest:dest.to_owned()})
    }
    pub(super) fn print(&self,id:Id,ticket:i64,proxy:EventLoopProxy<Ui>)->Result<()>{
        let core:ICoreWebView2_7=unsafe{self.web.controller().CoreWebView2()?}.cast().context("Die installierte WebView2-Laufzeit unterstützt den PDF-Export nicht.")?;
        let handler=PrintToPdfCompletedHandler::create(Box::new(move|result,ok|{
            let success=result.is_ok()&&ok;let _=proxy.send_event(Ui::PdfDone(id,ticket,success)); Ok(())
        }));
        let environment:ICoreWebView2Environment6=self.web.environment().cast()?;
        let settings=unsafe{environment.CreatePrintSettings()?};
        unsafe {
            settings.SetShouldPrintBackgrounds(true)?;
            core.PrintToPdf(&HSTRING::from(self.temp.as_os_str()), &settings, &handler)?;
        }
        Ok(())
    }
    pub(super) fn finish(self)->Result<()>{
        use std::io::Read;
        let mut header=[0u8;5];std::fs::File::open(&self.temp)?.read_exact(&mut header)?;
        ensure!(&header==b"%PDF-","WebView2 hat keine PDF-Datei erzeugt.");
        self.temp.persist(self.dest)?;Ok(())
    }
}
