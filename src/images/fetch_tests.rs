use super::*;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    thread,
    time::Instant,
};

const PNG: &[u8] = include_bytes!("../../assets/logo.png");

#[derive(Default)]
struct Requests {
    hits: HashMap<String, usize>,
    active: usize,
    peak: usize,
}

fn respond(mut socket: TcpStream, gif: &[u8], requests: &Mutex<Requests>) -> io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut lines = BufReader::new(&socket).lines();
    let request = lines.next().unwrap()?;
    let path = request.split_whitespace().nth(1).unwrap();
    for line in lines {
        if line?.is_empty() {
            break;
        }
    }
    let attempt = {
        let mut log = requests.lock().unwrap();
        log.active += 1;
        log.peak = log.peak.max(log.active);
        let count = log.hits.entry(path.to_owned()).or_default();
        *count += 1;
        *count
    };
    if path.starts_with("/slow/") {
        thread::sleep(Duration::from_millis(25));
    }
    let (status, headers, body): (_, _, &[u8]) = match path {
        "/missing" => ("404 Not Found", "Content-Type: text/plain", b""),
        "/busy" if attempt == 1 => ("503 Service Unavailable", "Content-Type: text/plain", b""),
        "/redirect" => ("302 Found", "Location: http://127.0.0.1/private", b""),
        "/broken" => ("200 OK", "Content-Type: image/gif", b"GIF89a"),
        _ if path.ends_with(".gif") => ("200 OK", "Content-Type: image/gif", gif),
        _ => ("200 OK", "Content-Type: image/png", PNG),
    };
    requests.lock().unwrap().active -= 1;
    write!(
        socket,
        "HTTP/1.1 {status}\r\n{headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    socket.write_all(body)
}

fn offline<T: Send>(
    gif: &[u8],
    run: impl FnOnce(&ureq::Agent) -> T + Send,
) -> Result<(T, Requests)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let peer = listener.local_addr()?;
    let agent = ureq::AgentBuilder::new()
        .resolver(move |name: &str| {
            assert!(name.ends_with(".test:80"), "{name}");
            Ok(vec![peer])
        })
        .redirects(0)
        .timeout(Duration::from_secs(5))
        .build();
    let requests = Mutex::new(Requests::default());
    let output = thread::scope(|scope| -> io::Result<T> {
        let client = scope.spawn(move || run(&agent));
        while !client.is_finished() {
            match listener.accept() {
                Ok((socket, _)) => {
                    let log = &requests;
                    scope.spawn(move || respond(socket, gif, log).unwrap());
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1))
                }
                Err(e) => return Err(e),
            }
        }
        Ok(client.join().unwrap())
    })?;
    Ok((output, requests.into_inner().unwrap()))
}

#[test]
fn fourteen_external_pictures_include_three_large_gifs_from_a_second_host() -> Result<()> {
    // Valid 1×1 GIF89a with a comment extension over 24 MiB, total above 64 MiB.
    let mut gif = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x21\xfe".to_vec();
    for _ in 0..24 * 1024 * 1024 / 256 {
        gif.push(255);
        gif.extend_from_slice(&[b'X'; 255]);
    }
    gif.extend_from_slice(b"\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b");
    assert!(data_image(&gif).is_some());
    let mut urls: Vec<_> = (0..11)
        .map(|i| json!(format!("http://images.example.test/{i}.png")))
        .collect();
    urls.extend((0..3).map(|i| json!(format!("http://cdn.example.test/{i}.gif"))));
    let ((mut pictures,failures), log) = offline(&gif, |agent| fetch::fetch_files(agent, &urls))?;
    assert_eq!(log.hits.len(), 14);
    assert!(log.hits.values().all(|count| *count == 1));
    assert!(failures.is_empty());
    assert_eq!(pictures.iter().map(|(_,f)| f.len).sum::<u64>(), (11 * PNG.len() + 3 * gif.len()) as u64);
    assert_eq!(pictures.len(),14);
    for (_,file) in &mut pictures[11..] {
        assert_eq!(file.mime,"gif");
        for (i,expected) in gif.chunks(256*1024).enumerate() {
            assert_eq!(STANDARD.decode(file.chunk((i*256*1024) as u64)?)?,expected);
        }
    }
    Ok(())
}

#[test]
fn longer_messages_pass_the_old_256_url_limit() -> Result<()> {
    let urls: Vec<_> = (0..300)
        .map(|i| json!(format!("http://media.example.test/{i}.png")))
        .collect();
    let (result, _) = offline(&[], |agent| fetch_batch(agent, &urls, true))?;
    assert_eq!(result["pictures"].as_object().unwrap().len(), 300);
    assert_eq!(result["failures"].as_object().unwrap().len(), 0);
    assert_eq!(result["bytes"], 300 * PNG.len());
    Ok(())
}

#[test]
fn transient_failure_recovers_without_retrying_permanent_failures_or_duplicates() -> Result<()> {
    let urls = ["missing", "busy", "redirect", "broken", "missing", "busy"]
        .map(|name| json!(format!("http://media.example.test/{name}")));
    let (result, log) = offline(&[], |agent| fetch_batch(agent, &urls, true))?;
    assert_eq!(log.hits.len(), 4);
    assert_eq!(log.hits["/missing"], 1);
    assert_eq!(log.hits["/busy"], 2);
    assert_eq!(log.hits["/redirect"], 1);
    assert_eq!(log.hits["/broken"], 1);
    let failures = &result["failures"];
    assert_eq!(failures["http://media.example.test/missing"], "http_404");
    assert_eq!(failures["http://media.example.test/redirect"], "unsafe");
    assert!(failures["http://media.example.test/broken"].is_string());
    assert_eq!(failures.as_object().unwrap().len(), 3);
    assert_eq!(
        result["pictures"]["http://media.example.test/busy"],
        data_image(PNG).unwrap()
    );
    assert_eq!(result["bytes"], PNG.len());
    Ok(())
}

#[test]
fn delayed_images_overlap_in_bounded_batches_and_keep_the_flat_response() -> Result<()> {
    let urls: Vec<_> = (0..8)
        .map(|i| json!(format!("http://media.example.test/slow/{i}")))
        .collect();
    let ((sequential, batch, pictures), log) = offline(&[], |agent| {
        let start = Instant::now();
        for url in &urls {
            let single = fetch_batch(agent, std::slice::from_ref(url), false);
            assert_eq!(single.as_object().unwrap().len(), 1);
        }
        let sequential = start.elapsed();
        let start = Instant::now();
        let pictures = fetch_batch(agent, &urls, false);
        (sequential, start.elapsed(), pictures)
    })?;
    eprintln!("8 × 25 ms loopback: sequential {sequential:?}, batch {batch:?}");
    // Use observed concurrency, not a timing threshold that would depend on CI load.
    assert!((2..=4).contains(&log.peak), "peak {}", log.peak);
    assert_eq!(pictures.as_object().unwrap().len(), urls.len());
    assert!(log.hits.values().all(|count| *count == 2));
    Ok(())
}

#[test]
#[ignore = "requires locally downloaded public original GIFs in SIONI_REAL_GIFS"]
fn real_public_gifs_roundtrip_through_disk_and_chunks() -> Result<()> {
    let dir = std::env::var("SIONI_REAL_GIFS")?;
    let mut count=0;
    for entry in std::fs::read_dir(dir)? {
        let path=entry?.path();
        if path.extension().and_then(|s|s.to_str())!=Some("gif"){continue;}
        let data=std::fs::read(&path)?;
        let urls=[json!("http://cdn.example.test/original.gif")];
        let ((mut files,failed),_) = offline(&data,|agent|fetch::fetch_files(agent,&urls))?;
        assert!(failed.is_empty());
        assert_eq!(files.len(),1);
        let (_,file)=&mut files[0];
        assert_eq!(file.len,data.len() as u64);
        assert_eq!(file.mime,"gif");
        for (i,piece) in data.chunks(256*1024).enumerate() {
            assert_eq!(STANDARD.decode(file.chunk((i*256*1024) as u64)?)?,piece);
        }
        let dimensions=imagesize::blob_size(&data)?;
        eprintln!("{}: {} bytes, {} x {}",path.file_name().unwrap().to_string_lossy(),file.len,dimensions.width,dimensions.height);
        count+=1;
    }
    assert!(count>=4);
    Ok(())
}
