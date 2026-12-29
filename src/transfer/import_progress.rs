use super::Progress;
use serde_json::json;
use std::time::{Duration, Instant};

pub(crate) fn step(show: Progress<'_>, phase: &str, label: &str) {
    show(json!({"activity":"import","phase":phase,"label":label}));
}

/// Only the start and successful end bypass throttling, even for large archives.
pub(crate) struct ImportMeter<'a> {
    show: Progress<'a>,
    phase: &'static str,
    label: &'static str,
    unit: &'static str,
    total: u64,
    bytes: Option<(u64, u64)>,
    last: Option<Instant>,
}

impl<'a> ImportMeter<'a> {
    pub(crate) fn new(show: Progress<'a>, phase: &'static str, label: &'static str, unit: &'static str, total: u64) -> Self {
        let meter = Self { show, phase, label, unit, total, bytes: None, last: None };
        meter.emit(0, "", None);
        meter
    }

    fn emit(&self, current: u64, entry: &str, file: Option<(u64, u64)>) {
        let mut event = json!({"activity":"import","phase":self.phase,"label":self.label,
            "unit":self.unit,"total":self.total,"current":current,"entry":entry});
        if let Some((written,total)) = self.bytes {
            event["bytesCurrent"] = written.into();
            event["bytesTotal"] = total.into();
        }
        if let Some((written,size)) = file {
            event["fileCurrent"] = written.into();
            event["fileTotal"] = size.into();
        }
        (self.show)(event);
    }

    pub(crate) fn update(&mut self, current: u64, entry: &str, file: Option<(u64,u64)>) {
        if self.last.is_none_or(|last| last.elapsed() >= Duration::from_millis(160)) {
            self.emit(current, entry, file);
            self.last = Some(Instant::now());
        }
    }

    pub(crate) fn bytes(&mut self, written: u64, total: u64) {
        self.bytes = Some((written, total));
    }

    pub(crate) fn finish(mut self) {
        if let Some((_, total)) = self.bytes { self.bytes = Some((total, total)); }
        self.emit(self.total, "", None);
    }
}
