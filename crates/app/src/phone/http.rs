//! Just enough HTTP for one page and its calls: one request per connection, behind Tailscale's proxy.
use std::borrow::Cow;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const HEAD: usize = 16 * 1024;
const BODY: usize = 512 * 1024;
/// Two minutes of voice.
const LARGE: usize = 4 * 1024 * 1024;
/// A second copy of one of these could mean something else to the proxy than to us.
const SINGLE: [&str; 6] = ["host", "origin", "cookie", "content-length", "content-type", "tailscale-user-login"];

#[derive(Debug, Default)]
pub struct Request {
    pub post: bool,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
impl Request {
    pub fn header(&self, name: &str) -> &str {
        self.headers.iter().find(|(key, _)| key == name).map_or("", |(_, value)| value)
    }
    pub fn has(&self, name: &str) -> bool {
        self.headers.iter().any(|(key, _)| key == name)
    }
    pub fn cookie(&self, name: &str) -> &str {
        self.header("cookie").split(';').filter_map(|part| part.trim().split_once('=')).find(|(key, _)| *key == name).map_or("", |(_, value)| value)
    }
}

/// The request without its body, and how many bytes it took. None while more must arrive.
fn head(data: &[u8]) -> Result<Option<(Request, usize)>, u16> {
    let mut space = [httparse::EMPTY_HEADER; 64];
    let mut parsed = httparse::Request::new(&mut space);
    let used = match parsed.parse(data) {
        Ok(httparse::Status::Complete(used)) => used,
        Ok(httparse::Status::Partial) => return if data.len() >= HEAD { Err(431) } else { Ok(None) },
        Err(_) => return Err(400),
    };
    let post = match parsed.method {
        Some("GET") => false,
        Some("POST") => true,
        _ => return Err(405),
    };
    let target = parsed.path.unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut headers: Vec<(String, String)> = vec![];
    for header in parsed.headers.iter() {
        let name = header.name.to_ascii_lowercase();
        if SINGLE.contains(&name.as_str()) && headers.iter().any(|(key, _)| *key == name) {
            return Err(400);
        }
        // Names in other languages can be in a header nobody reads here, so only this value is lost.
        headers.push((name, std::str::from_utf8(header.value).unwrap_or_default().trim().to_string()));
    }
    let request = Request { post, path: path.into(), query: query.into(), headers, body: vec![] };
    if request.has("transfer-encoding") {
        return Err(411);
    }
    Ok(Some((request, used)))
}

/// None when the other side left without asking anything. The error is the status to answer with.
/// `large` says from the head alone whether a request may bring more than usual.
pub async fn read(stream: &mut TcpStream, large: &dyn Fn(&Request) -> bool) -> Result<Option<Request>, u16> {
    let mut data = Vec::with_capacity(2048);
    let whole_head = async {
        loop {
            if stream.read_buf(&mut data).await.map_err(|_| 400u16)? == 0 {
                return if data.is_empty() { Ok(None) } else { Err(400u16) };
            }
            if let Some(found) = head(&data)? {
                return Ok(Some(found));
            }
        }
    };
    let Some((mut request, used)) = timeout(Duration::from_secs(10), whole_head).await.map_err(|_| 408u16)?? else { return Ok(None) };
    let length = match request.header("content-length") {
        "" => 0,
        text if text.bytes().all(|b| b.is_ascii_digit()) => text.parse::<usize>().map_err(|_| 413u16)?,
        _ => return Err(400),
    };
    let long = length > BODY;
    if length > LARGE || (long && !large(&request)) {
        return Err(413);
    }
    let mut body = data.split_off(used);
    let rest = async {
        while body.len() < length {
            if stream.read_buf(&mut body).await.map_err(|_| 400u16)? == 0 {
                return Err(400u16);
            }
        }
        Ok(())
    };
    timeout(Duration::from_secs(if long { 120 } else { 30 }), rest).await.map_err(|_| 408u16)??;
    body.truncate(length);
    request.body = body;
    Ok(Some(request))
}

pub struct Response {
    pub status: u16,
    pub kind: &'static str,
    pub headers: Vec<(&'static str, String)>,
    pub body: Cow<'static, [u8]>,
}
impl Response {
    pub fn new(status: u16, kind: &'static str, body: impl Into<Cow<'static, [u8]>>) -> Self {
        Self { status, kind, headers: vec![], body: body.into() }
    }
    pub fn json(status: u16, body: &base::Value) -> Self {
        Self::new(status, "application/json", body.to_string().into_bytes())
    }
}

/// `length` is None for a stream that goes on until one side closes.
fn start_of(response: &Response, length: Option<u64>) -> String {
    let reason = if response.status < 300 { "OK" } else { "Error" };
    let mut out = format!("HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nConnection: close\r\n\
        Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; media-src 'self'; connect-src 'self'; manifest-src 'self'; \
        worker-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\
        X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Opener-Policy: same-origin\r\n\
        Cross-Origin-Resource-Policy: same-origin\r\n", response.status, response.kind);
    if !response.headers.iter().any(|(name, _)| *name == "Cache-Control") {
        out += "Cache-Control: no-store\r\n";
    }
    if let Some(length) = length {
        out += &format!("Content-Length: {length}\r\n");
    }
    for (name, value) in &response.headers {
        out += &format!("{name}: {value}\r\n");
    }
    out + "\r\n"
}
/// False when the other side is gone or takes nothing for too long.
pub async fn write(stream: &mut (impl AsyncWriteExt + Unpin), data: &[u8]) -> bool {
    let send = async {
        stream.write_all(data).await?;
        stream.flush().await
    };
    timeout(Duration::from_secs(30), send).await.is_ok_and(|sent| sent.is_ok())
}
pub async fn send(stream: &mut TcpStream, response: &Response) {
    let mut out = start_of(response, Some(response.body.len() as u64)).into_bytes();
    out.extend_from_slice(&response.body);
    if write(stream, &out).await {
        let _ = stream.shutdown().await;
    }
}
/// The part of a file that was asked for, with its end excluded. None is all of it, also for forms nobody uses here.
fn range(asked: &str, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some((from, to)) = asked.strip_prefix("bytes=").and_then(|r| r.split_once('-')) else { return Ok(None) };
    let (from, to) = match (from.parse::<u64>(), to.parse::<u64>()) {
        (Ok(from), Ok(to)) if to >= from => (from, to.saturating_add(1).min(size)),
        (Ok(from), Err(_)) if to.is_empty() => (from, size),
        (Err(_), Ok(last)) if from.is_empty() => (size.saturating_sub(last), size),
        _ => return Ok(None),
    };
    if from < to { Ok(Some((from, to))) } else { Err(()) }
}
/// Sends a file in pieces. An iPhone plays a video only when it can ask for parts of it.
pub async fn send_file(stream: &mut TcpStream, path: &std::path::Path, kind: &'static str, asked: &str) {
    let open = async {
        let file = tokio::fs::File::open(path).await?;
        let size = file.metadata().await?.len();
        Ok::<_, std::io::Error>((file, size))
    };
    let Ok((mut file, size)) = open.await else { return send(stream, &Response::json(404, &base::fail("This file is gone."))).await };
    let mut response = Response::new(200, kind, &b""[..]);
    response.headers = vec![("Accept-Ranges", "bytes".into()), ("Cache-Control", "private, max-age=3600".into())];
    let (from, to) = match range(asked, size) {
        Ok(None) => (0, size),
        Ok(Some((from, to))) => {
            response.status = 206;
            response.headers.push(("Content-Range", format!("bytes {from}-{}/{size}", to - 1)));
            (from, to)
        }
        Err(()) => {
            response.status = 416;
            response.headers = vec![("Content-Range", format!("bytes */{size}"))];
            return send(stream, &response).await;
        }
    };
    if file.seek(std::io::SeekFrom::Start(from)).await.is_err() || !write(stream, start_of(&response, Some(to - from)).as_bytes()).await {
        return;
    }
    let mut left = file.take(to - from);
    let mut piece = vec![0; 64 * 1024];
    while let Ok(n @ 1..) = left.read(&mut piece).await {
        if !write(stream, &piece[..n]).await {
            return;
        }
    }
    let _ = stream.shutdown().await;
}
pub fn stream_start() -> String {
    start_of(&Response::new(200, "text/event-stream", &b""[..]), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_file_is_never_more_than_the_file() {
        assert_eq!([range("", 10), range("bytes=0-1", 10), range("bytes=4-", 10), range("bytes=-3", 10), range("bytes=8-99", 10), range("bytes=0-1,4-5", 10)],
            [Ok(None), Ok(Some((0, 2))), Ok(Some((4, 10))), Ok(Some((7, 10))), Ok(Some((8, 10))), Ok(None)]);
        assert!([range("bytes=10-", 10), range("bytes=-0", 10), range("bytes=0-", 0)].iter().all(Result::is_err));
    }
    #[test]
    fn a_request_is_read_only_when_it_is_clear() {
        let start = "POST /call?a=1 HTTP/1.1\r\nHost: a\r\nCookie: x=1; __Host-tess=abc\r\nContent-Length: 2\r\n\r\n";
        let (request, used) = head(format!("{start}{{}}").as_bytes()).unwrap().unwrap();
        assert!(request.post && request.path == "/call" && request.query == "a=1" && request.cookie("__Host-tess") == "abc");
        assert_eq!(used, start.len());
        assert!(head(b"GET / HTTP/1.1\r\nHost: a\r\n").unwrap().is_none());
        let refused = |text: &str| head(text.as_bytes()).unwrap_err();
        assert_eq!(refused("PUT / HTTP/1.1\r\n\r\n"), 405);
        assert_eq!(refused("GET / HTTP/1.1\r\nHost: a\r\nhost: b\r\n\r\n"), 400);
        assert_eq!(refused("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"), 411);
        assert_eq!(refused(&format!("GET /{} HTTP/1.1\r\n", "a".repeat(HEAD))), 431);
    }
}
