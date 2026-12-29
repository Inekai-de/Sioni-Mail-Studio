//! Per-window speech on the desktop's COM thread. Never pass message HTML or
//! SSML to the voice engine. Only Windows handles microphone access.
use anyhow::{bail, ensure, Result};
use serde_json::{json, Value};
use std::cell::RefCell;
use tao::{platform::windows::WindowExtWindows, window::Window};
use windows::{
    core::PCWSTR,
    Win32::{
        Media::Speech::{
            ISpVoice, SpVoice, SPF_ASYNC, SPF_IS_NOT_XML, SPF_PURGEBEFORESPEAK, SPRS_DONE,
            SPVOICESTATUS,
        },
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    },
};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::*, WindowsAndMessaging::GetForegroundWindow,
};

const SPEAK_FLAGS: u32 = (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0 | SPF_IS_NOT_XML.0) as u32;

#[derive(Default)]
pub(crate) struct Voice(RefCell<Option<ISpVoice>>);

impl Voice {
    pub(crate) fn command(&self, window: &Window, cmd: &str, a: &Value) -> Result<Value> {
        match cmd {
            "startDictation" => start_dictation(window)?,
            "speechRead" => {
                let text = a["text"].as_str().unwrap_or_default();
                ensure!(!text.trim().is_empty() && text.len() <= 16_384);
                let wide: Vec<u16> = text
                    .replace('\0', " ")
                    .encode_utf16()
                    .chain([0])
                    .collect();
                let mut slot = self.0.borrow_mut();
                if slot.is_none() {
                    *slot = Some(unsafe { CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER)? });
                }
                if let Some(voice) = slot.as_ref() {
                    unsafe { voice.Speak(PCWSTR(wide.as_ptr()), SPEAK_FLAGS, None)? };
                }
            }
            "speechPlaying" => {
                let slot = self.0.borrow();
                // A lock may have purged the native voice while JS was frozen.
                // Treat it as cancellation, never as permission to read the next passage.
                let Some(voice) = slot.as_ref() else {
                    bail!("Vorlesen beendet.");
                };
                let mut status = SPVOICESTATUS::default();
                unsafe { voice.GetStatus(&mut status, std::ptr::null_mut())? };
                status.hrLastResult.ok()?;
                return Ok(json!(status.dwRunningState != SPRS_DONE.0 as u32));
            }
            "speechStop" => self.stop(),
            _ => bail!("Unbekannter Sprachbefehl."),
        }
        Ok(json!(true))
    }

    pub(crate) fn stop(&self) {
        if let Some(voice) = self.0.take() {
            unsafe { let _ = voice.Speak(PCWSTR::null(), SPEAK_FLAGS, None); }
        }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.stop();
    }
}

fn start_dictation(window: &Window) -> Result<()> {
    // A single fixed Win+H chord. Do not send it to another foreground app
    // or interfere with a key the user is still holding down.
    let key = |w_vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: w_vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let chord = [
        key(VK_LWIN, KEYEVENTF_EXTENDEDKEY),
        key(VK_H, 0),
        key(VK_H, KEYEVENTF_KEYUP),
        key(VK_LWIN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP),
    ];
    let size = std::mem::size_of::<INPUT>() as i32;
    unsafe {
        ensure!([VK_LWIN, VK_RWIN, VK_CONTROL, VK_MENU, VK_SHIFT, VK_H]
            .iter().all(|&vk| GetAsyncKeyState(vk.into()) >= 0));
        ensure!(GetForegroundWindow() == window.hwnd() as _);
        let sent = SendInput(chord.len() as u32, chord.as_ptr(), size);
        if sent != chord.len() as u32 {
            // Release only keys that were pressed successfully.
            if sent == 2 {
                SendInput(2, chord[2..].as_ptr(), size);
            } else if sent == 1 || sent == 3 {
                SendInput(1, &chord[3], size);
            }
            bail!("Windows-Spracheingabe konnte nicht gestartet werden.");
        }
    }
    Ok(())
}
