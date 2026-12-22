//! A small HTTP client for radio streams and lyrics. Written here because radio servers of the
//! Shoutcast kind answer "ICY 200 OK", which ordinary HTTP libraries refuse.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const AGENT: &str = concat!("BongPlayer/", env!("CARGO_PKG_VERSION"));

pub trait Stream: Read + Write + Send + Sync {}
impl Stream for TcpStream {}
impl Stream for Tls {}

/// Reads and writes on a TLS stream both need exclusive access; the lock makes it shareable.
pub struct Tls(std::sync::Mutex<native_tls::TlsStream<TcpStream>>);
impl Read for Tls {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.0.get_mut().map_err(|_| std::io::Error::other("connection lost"))?.read(b)
    }
}
impl Write for Tls {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.get_mut().map_err(|_| std::io::Error::other("connection lost"))?.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.get_mut().map_err(|_| std::io::Error::other("connection lost"))?.flush()
    }
}

pub struct Response {
    pub status: u16,
    pub url: String,
    headers: Vec<(String, String)>,
    pub body: Body,
}

pub struct Body {
    inner: BufReader<Box<dyn Stream>>,
    chunked: bool,
    /// Bytes left in the chunk, or in the whole body when its length is known.
    left: Option<u64>,
    started: bool,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.chunked && self.left == Some(0) {
            let mut line = String::new();
            if self.started {
                self.inner.read_line(&mut line)?;
                line.clear();
            }
            self.started = true;
            self.inner.read_line(&mut line)?;
            let size = line.split(';').next().unwrap_or("").trim();
            self.left = Some(u64::from_str_radix(size, 16).unwrap_or(0));
            if self.left == Some(0) {
                self.chunked = false;
            }
        }
        let max = self.left.map_or(buf.len(), |l| l.min(buf.len() as u64) as usize);
        if max == 0 {
            return Ok(0);
        }
        let n = self.inner.read(&mut buf[..max])?;
        if let Some(l) = &mut self.left {
            *l -= n as u64;
        }
        Ok(n)
    }
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

struct Url {
    tls: bool,
    host: String,
    port: u16,
    path: String,
}

fn split(url: &str) -> Result<Url, String> {
    let (scheme, rest) = url.trim().split_once("://").ok_or("The address must start with http:// or https://")?;
    let tls = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" | "icy" => false,
        s => return Err(format!("“{s}” addresses are not supported")),
    };
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (auth, path) = rest.split_at(cut);
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') || h.ends_with(']') => (h, p.parse().map_err(|_| "The port in the address is not a number")?),
        _ => (auth, if tls { 443 } else { 80 }),
    };
    if host.is_empty() || host.contains(char::is_whitespace) || path.contains(char::is_control) {
        return Err("The address is not complete".into());
    }
    let path = path.split('#').next().unwrap_or("").replace(' ', "%20");
    let path = if path.starts_with('/') { path } else { format!("/{path}") };
    Ok(Url { tls, host: host.into(), port, path })
}

fn join(base: &str, to: &str) -> String {
    if to.contains("://") {
        return to.into();
    }
    let scheme = base.find("://").map_or(0, |i| i + 3);
    if let Some(r) = to.strip_prefix("//") {
        return format!("{}{r}", &base[..scheme]);
    }
    let host = base[scheme..].find('/').map_or(base.len(), |i| i + scheme);
    if to.starts_with('/') {
        format!("{}{to}", &base[..host])
    } else {
        let dir = base[..base.find('?').unwrap_or(base.len())].rfind('/').filter(|i| *i >= host).unwrap_or(host);
        format!("{}/{to}", &base[..dir])
    }
}

fn connect(u: &Url, wait: Duration) -> Result<Box<dyn Stream>, String> {
    let host = u.host.trim_matches(['[', ']']);
    let addrs = (host, u.port).to_socket_addrs().map_err(|_| format!("{host} can't be found. Is the internet working?"))?;
    let mut last = format!("{host} can't be found");
    for a in addrs {
        match TcpStream::connect_timeout(&a, wait) {
            Ok(s) => {
                let _ = s.set_read_timeout(Some(wait));
                let _ = s.set_write_timeout(Some(wait));
                let _ = s.set_nodelay(true);
                if !u.tls {
                    return Ok(Box::new(s));
                }
                let c = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
                return c
                    .connect(host, s)
                    .map(|t| Box::new(Tls(std::sync::Mutex::new(t))) as Box<dyn Stream>)
                    .map_err(|e| format!("No secure connection to {host} ({e})"));
            }
            Err(e) => last = format!("{host} does not answer ({e})"),
        }
    }
    Err(last)
}

/// Opens an address and follows redirects. The body is still to be read.
pub fn open(url: &str, headers: &[(&str, &str)], wait: Duration) -> Result<Response, String> {
    let mut url = url.trim().to_string();
    for _ in 0..8 {
        let u = split(&url)?;
        let mut s = connect(&u, wait)?;
        let default = u.port == if u.tls { 443 } else { 80 };
        let host = if default { u.host.clone() } else { format!("{}:{}", u.host, u.port) };
        let mut req = format!("GET {} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {AGENT}\r\nAccept: */*\r\nConnection: close\r\n", u.path);
        for (k, v) in headers {
            req += &format!("{k}: {v}\r\n");
        }
        req += "\r\n";
        let bad = |e: std::io::Error| format!("{} stopped answering ({e})", u.host);
        s.write_all(req.as_bytes()).map_err(bad)?;
        s.flush().map_err(bad)?;
        let mut r = BufReader::with_capacity(16 * 1024, s);
        let mut line = Vec::new();
        let mut read_line = |r: &mut BufReader<Box<dyn Stream>>| -> Result<String, String> {
            line.clear();
            r.by_ref().take(16_384).read_until(b'\n', &mut line).map_err(bad)?;
            Ok(String::from_utf8_lossy(&line).trim_end().to_string())
        };
        let first = read_line(&mut r)?;
        let status = first.split_whitespace().nth(1).and_then(|c| c.parse().ok());
        let Some(status) = status.filter(|_| first.starts_with("HTTP/") || first.starts_with("ICY")) else {
            return Err(format!("{} did not answer like a web or radio server", u.host));
        };
        let mut headers = Vec::new();
        for _ in 0..200 {
            let l = read_line(&mut r)?;
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let find = |n: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.clone());
        if (300..400).contains(&status) {
            if let Some(to) = find("location") {
                url = join(&url, &to);
                continue;
            }
        }
        let chunked = find("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
        let left = if chunked { Some(0) } else { find("content-length").and_then(|v| v.parse().ok()) };
        return Ok(Response { status, url, headers, body: Body { inner: r, chunked, left, started: false } });
    }
    Err("The address keeps redirecting".into())
}

pub struct Page {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Fetches something small.
pub fn get(url: &str) -> Result<Page, String> {
    let r = open(url, &[], Duration::from_secs(8))?;
    let mut body = Vec::new();
    r.body.take(4 << 20).read_to_end(&mut body).map_err(|e| e.to_string())?;
    Ok(Page { status: r.status, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_split_and_joined() {
        let u = split("http://a.hr:8000/x/y.mp3?z=1#k").unwrap();
        assert_eq!((u.tls, u.host.as_str(), u.port, u.path.as_str()), (false, "a.hr", 8000, "/x/y.mp3?z=1"));
        let u = split("https://a.hr").unwrap();
        assert_eq!((u.tls, u.port, u.path.as_str()), (true, 443, "/"));
        assert!(split("ftp://a").is_err() && split("nonsense").is_err());
        assert_eq!(join("http://a.hr:1/b/c?d", "e"), "http://a.hr:1/b/e");
        assert_eq!(join("http://a.hr/b/c", "/e"), "http://a.hr/e");
        assert_eq!(join("https://a.hr", "//b.hr/x"), "https://b.hr/x");
        assert_eq!(encode("Čista ljubav & 1"), "%C4%8Cista%20ljubav%20%26%201");
    }
}
