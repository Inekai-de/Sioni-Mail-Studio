//! Stream external images to disk. Offline reuse is handled after authorization.
use super::{io, public, raster_signature, Duration, Engine, Read, Url, Value, STANDARD};
use std::{collections::HashSet, thread, fs::File, io::{Seek, SeekFrom, BufReader}};

const IN_FLIGHT: usize = 4;

#[derive(Debug)]
struct Problem {
    code: String,
    transient: bool,
}

impl Problem {
    fn new(code: &str) -> Self {
        Self {
            code: code.into(),
            transient: false,
        }
    }
    fn transport(error: Option<&io::Error>) -> Self {
        use io::ErrorKind::*;
        let code = match error.map(io::Error::kind) {
            Some(PermissionDenied) => return Self::new("unsafe"),
            Some(TimedOut | WouldBlock) => "timeout",
            Some(UnexpectedEof) => "invalid",
            _ => "network",
        };
        Self {
            code: code.into(),
            transient: true,
        }
    }
    fn status(status: u16, response: &ureq::Response) -> Self {
        Self {
            code: format!("http_{status}"),
            transient: matches!(status, 408 | 500 | 502 | 503 | 504)
                && response.header("Retry-After").is_none(),
        }
    }
}

fn allowed(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.port_or_known_default(), Some(80 | 443))
    {
        return false;
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) => public(ip.into()),
        Some(url::Host::Ipv6(ip)) => public(ip.into()),
        Some(url::Host::Domain(host)) => {
            let host = host.trim_end_matches('.');
            host.contains('.') && !host.ends_with(".local") && !host.ends_with(".localhost")
        }
        None => false,
    }
}

fn fetch_once(
    agent: &ureq::Agent,
    raw: &str,
) -> Result<Downloaded, Problem> {
    let mut url = Url::parse(raw).map_err(|_| Problem::new("unsafe"))?;
    for _ in 0..=5 {
        // Revalidate after every redirect, even when the sender is trusted.
        if !allowed(&url) {
            return Err(Problem::new("unsafe"));
        }
        let r = agent
            .get(url.as_str())
            .set(
                "Accept",
                "image/png,image/jpeg,image/gif,image/webp,*/*;q=0.1",
            )
            .call()
            .map_err(|err| match err {
                ureq::Error::Status(n, r) => Problem::status(n, &r),
                ureq::Error::Transport(e) => Problem::transport(
                    std::error::Error::source(&e).and_then(|e| e.downcast_ref::<io::Error>()),
                ),
            })?;
        match r.status() {
            301 | 302 | 303 | 307 | 308 => {
                let location = r
                    .header("Location")
                    .ok_or_else(|| Problem::new("redirect"))?;
                url = url.join(location).map_err(|_| Problem::new("redirect"))?;
                continue;
            }
            200 => {}
            n => return Err(Problem::status(n, &r)),
        }
        let length =
            if r.header("Content-Encoding").is_none() && r.header("Transfer-Encoding").is_none() {
                r.header("Content-Length")
                    .and_then(|v| v.parse::<u64>().ok())
            } else {
                None
            };
        let mut file = tempfile::tempfile().map_err(|_| Problem::new("storage"))?;
        let mut reader = r.into_reader();
        let mut buffer = [0u8; 64 * 1024];
        let mut length_read = 0u64;
        loop {
            let count = reader.read(&mut buffer).map_err(|e| Problem::transport(Some(&e)))?;
            if count == 0 { break; }
            std::io::Write::write_all(&mut file, &buffer[..count]).map_err(|_| Problem::new("storage"))?;
            length_read += count as u64;
        }
        if length.is_some_and(|len| len != length_read) {
            return Err(Problem { code: "invalid".into(), transient: true });
        }
        file.seek(SeekFrom::Start(0)).map_err(|_| Problem::new("storage"))?;
        let mut header = [0;12];
        let n = file.read(&mut header).map_err(|_| Problem::new("storage"))?;
        let mime = raster_signature(&header[..n]).ok_or_else(|| Problem::new("format"))?;
        file.seek(SeekFrom::Start(0)).map_err(|_| Problem::new("storage"))?;
        let size = imagesize::reader_size(BufReader::new(&mut file)).map_err(|_| Problem::new("invalid"))?;
        if size.width == 0 || size.height == 0 { return Err(Problem::new("invalid")); }
        return Ok(Downloaded { file, mime, len:length_read });
    }
    Err(Problem::new("redirect"))
}

pub(crate) struct Downloaded {
    pub file: File,
    pub mime: &'static str,
    pub len: u64,
}
impl Downloaded {
    pub fn chunk(&mut self, offset: u64) -> io::Result<String> {
        self.file.seek(SeekFrom::Start(offset))?;
        let mut bytes = Vec::new();
        (&mut self.file).take(256 * 1024).read_to_end(&mut bytes)?;
        Ok(STANDARD.encode(bytes))
    }
    fn data(mut self) -> io::Result<String> {
        self.file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        self.file.read_to_end(&mut bytes)?;
        Ok(format!("data:image/{};base64,{}", self.mime, STANDARD.encode(bytes)))
    }
}
fn get(agent: &ureq::Agent, url: &str) -> Result<Downloaded, Problem> {
    match fetch_once(agent, url) {
        Err(p) if p.transient => {
            thread::sleep(Duration::from_millis(150));
            fetch_once(agent, url)
        }
        other => other,
    }
}
#[cfg(test)]
pub(crate) fn download(agent: &ureq::Agent, url: &str) -> anyhow::Result<Vec<u8>> {
    let mut image = get(agent,url).map_err(|p| anyhow::anyhow!(p.code))?;
    image.file.seek(SeekFrom::Start(0))?;
    let mut data = Vec::new();
    image.file.read_to_end(&mut data)?;
    Ok(data)
}
pub(super) fn fetch_files(agent: &ureq::Agent, urls: &[Value]) -> (Vec<(String, Downloaded)>, serde_json::Map<String,Value>) {
    let mut seen = HashSet::new();
    let pending: Vec<_> = urls.iter().filter_map(Value::as_str).filter(|url| seen.insert(*url)).collect();
    let mut pictures = Vec::new();
    let mut failures = serde_json::Map::new();
    for chunk in pending.chunks(IN_FLIGHT) {
        thread::scope(|scope| {
            let jobs: Vec<_> = chunk.iter().map(|&url| (url,thread::Builder::new().spawn_scoped(scope, move || get(agent,url)))).collect();
            for (url,job) in jobs {
                match match job {
                    Ok(handle) => handle.join().unwrap_or_else(|_| Err(Problem::new("failed"))),
                    Err(_) => get(agent,url)
                } {
                    Ok(file) => pictures.push((url.into(),file)),
                    Err(e) => { failures.insert(url.into(),e.code.into()); }
                }
            }
        });
    }
    (pictures, failures)
}
pub(super) fn fetch_batch(agent: &ureq::Agent, urls: &[Value], detailed: bool) -> Value {
    let (files,mut failures) = fetch_files(agent,urls);
    let mut pictures = serde_json::Map::new();
    let mut used = 0u64;
    for (url,file) in files {
        let len = file.len;
        match file.data() {
            Ok(data) => { pictures.insert(url,data.into()); used += len; }
            Err(_) => { failures.insert(url,"storage".into()); }
        }
    }
    if detailed { serde_json::json!({"pictures":pictures,"failures":failures,"bytes":used}) }
    else { Value::Object(pictures) }
}
