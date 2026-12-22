//! Runs BongPlayer in a browser, without Windows or a sound card: real program, silent output unless asked.
//! Used to try and test the interface.  cargo run -p bp-core --example serve -- <data> [port] [lyrics address] [sound]

use bp_core::{App, Options};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{mpsc, Arc, Mutex};

type Clients = Arc<Mutex<Vec<mpsc::Sender<String>>>>;

fn main() {
    let mut a = std::env::args().skip(1);
    let data = a.next().unwrap_or("target/serve-data".into());
    let port: u16 = a.next().and_then(|p| p.parse().ok()).unwrap_or(5180);
    let lyrics = a.next().unwrap_or("http://127.0.0.1:9".into());
    // With "sound" as the fourth word it uses the real sound card.
    let hardware = a.next().is_some_and(|x| x == "sound");
    let clients: Clients = Default::default();
    let c = Arc::clone(&clients);
    let (app, engine) = App::new(
        Options { data: Some(data.into()), hardware, lyrics_server: lyrics },
        Arc::new(move |n, j| {
            if let Ok(mut l) = c.lock() {
                l.retain(|t| t.send(format!("event: {n}\ndata: {j}\n\n")).is_ok());
            }
        }),
    )
    .expect("start");
    app.run(engine.expect("engine"));
    let l = TcpListener::bind(("127.0.0.1", port)).expect("port in use");
    println!("BongPlayer on http://127.0.0.1:{port}");
    for s in l.incoming().flatten() {
        let (app, clients) = (Arc::clone(&app), Arc::clone(&clients));
        std::thread::spawn(move || {
            let _ = answer(s, &app, &clients);
        });
    }
}

fn answer(s: TcpStream, app: &Arc<App>, clients: &Clients) -> std::io::Result<()> {
    s.set_nodelay(true)?;
    let mut r = BufReader::new(s.try_clone()?);
    let mut w = s;
    loop {
        let mut first = String::new();
        if r.read_line(&mut first)? == 0 {
            return Ok(());
        }
        let mut len = 0;
        loop {
            let mut h = String::new();
            r.read_line(&mut h)?;
            if h.trim().is_empty() {
                break;
            }
            if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; len];
        r.read_exact(&mut body)?;
        let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
        let mut send = |code: &str, kind: &str, b: &[u8]| -> std::io::Result<()> {
            write!(w, "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n", b.len())?;
            w.write_all(b)
        };
        match path.as_str() {
            "/call" => {
                let v: Value = serde_json::from_slice(&body).unwrap_or_default();
                match app.call(v) {
                    Ok(v) => send("200 OK", "application/json", v.to_string().as_bytes())?,
                    Err(e) => send("400 Bad Request", "text/plain; charset=utf-8", e.as_bytes())?,
                }
            }
            "/wave" => send("200 OK", "application/octet-stream", &app.wave(&String::from_utf8_lossy(&body)))?,
            "/events" => {
                write!(w, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n")?;
                let (tx, rx) = mpsc::channel();
                if let Ok(mut l) = clients.lock() {
                    l.push(tx);
                }
                for e in rx {
                    w.write_all(e.as_bytes())?;
                }
                return Ok(());
            }
            p => {
                let p = p.split('?').next().unwrap_or("/").trim_start_matches('/');
                let p = if p.is_empty() { "index.html" } else { p };
                let kind = match p.rsplit('.').next() {
                    Some("html") => "text/html; charset=utf-8",
                    Some("js") => "text/javascript",
                    Some("css") => "text/css",
                    Some("svg") => "image/svg+xml",
                    Some("woff2") => "font/woff2",
                    _ => "application/octet-stream",
                };
                match std::fs::read(format!("dist/{p}")).ok().filter(|_| !p.contains("..")) {
                    Some(b) => send("200 OK", kind, &b)?,
                    None => send("404 Not Found", "text/plain", b"")?,
                }
            }
        }
    }
}
