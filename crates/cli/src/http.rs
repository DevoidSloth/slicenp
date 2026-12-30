//! Local HTTP server for UI development: static files plus POST /rpc.

use serde_json::{json, Value};
use slicenp_core::session::Session;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub fn run(s: Session, port: u16, root: &str) -> std::io::Result<()> {
    let l = TcpListener::bind(("127.0.0.1", port))?;
    println!("SliceNP on http://127.0.0.1:{port}");
    let (s, root) = (Arc::new(s), PathBuf::from(root));
    for c in l.incoming().flatten() {
        let (s, root) = (s.clone(), root.clone());
        std::thread::spawn(move || {
            let _ = serve(c, &s, &root);
        });
    }
    Ok(())
}

fn reply(c: &mut TcpStream, code: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    write!(c, "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", body.len())?;
    c.write_all(body)
}

fn serve(mut c: TcpStream, s: &Session, root: &Path) -> std::io::Result<()> {
    let mut r = BufReader::new(c.try_clone()?);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut w = line.split_whitespace();
    let (method, url) = (w.next().unwrap_or("").to_string(), w.next().unwrap_or("/").to_string());
    let (mut len, mut host, mut kind) = (0usize, String::new(), String::new());
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            match k.to_lowercase().as_str() {
                "content-length" => len = v.trim().parse().unwrap_or(0),
                "host" => host = v.trim().to_string(),
                "content-type" => kind = v.trim().to_lowercase(),
                _ => {}
            }
        }
    }
    // The API can read and write files, so other websites must not reach it:
    // the Host check stops DNS rebinding and the JSON type forces a CORS preflight.
    let name = host.rsplit_once(':').map_or(host.as_str(), |h| h.0);
    if !matches!(name, "127.0.0.1" | "localhost") {
        return reply(&mut c, "403 Forbidden", "text/plain", b"Local access only");
    }
    if method == "POST" && url == "/rpc" {
        if !kind.starts_with("application/json") {
            return reply(&mut c, "415 Unsupported Media Type", "text/plain", b"Send application/json");
        }
        if len > 1 << 30 {
            return reply(&mut c, "413 Payload Too Large", "text/plain", b"Too large");
        }
        let mut b = vec![0; len];
        r.read_exact(&mut b)?;
        let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
        let out = match s.call(v["method"].as_str().unwrap_or(""), v["params"].clone()) {
            Ok(v) => json!({"ok": v}),
            Err(e) => json!({"error": e.to_string()}),
        };
        return reply(&mut c, "200 OK", "application/json", out.to_string().as_bytes());
    }
    let p = url.split('?').next().unwrap_or("/").trim_start_matches('/');
    let p = Path::new(if p.is_empty() { "index.html" } else { p });
    if method != "GET" || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return reply(&mut c, "404 Not Found", "text/plain", b"Not found");
    }
    match std::fs::read(root.join(p)) {
        Ok(b) => {
            let t = match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
                "html" => "text/html; charset=utf-8",
                "js" => "text/javascript",
                "css" => "text/css",
                "svg" => "image/svg+xml",
                "png" => "image/png",
                "woff2" => "font/woff2",
                "json" => "application/json",
                _ => "application/octet-stream",
            };
            reply(&mut c, "200 OK", t, &b)
        }
        Err(_) => reply(&mut c, "404 Not Found", "text/plain", b"Not found"),
    }
}
