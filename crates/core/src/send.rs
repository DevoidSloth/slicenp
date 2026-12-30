//! Uploads sliced jobs to printers on the local network.

use crate::{Error, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Klipper with Moonraker (Mainsail, Fluidd).
    Moonraker,
    OctoPrint,
    PrusaLink,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Host {
    pub kind: Kind,
    pub url: String,
    #[serde(default)]
    pub api_key: String,
}

fn fail(e: impl std::fmt::Display) -> Error {
    Error::Config(format!("The printer did not accept the request: {e}"))
}

impl Host {
    fn url(&self, path: &str) -> Result<String> {
        let u = self.url.trim().trim_end_matches('/');
        let u = if u.contains("://") { u.to_string() } else { format!("http://{u}") };
        if !(u.starts_with("http://") || u.starts_with("https://")) || u.len() < 8 {
            return Err(Error::Config("Enter the printer's address, for example 192.168.1.50.".into()));
        }
        Ok(format!("{u}{path}"))
    }
    fn agent(&self, secs: u64) -> ureq::Agent {
        // No redirects: the key must only reach the address the user entered.
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(secs))).max_redirects(0).build().into()
    }

    pub fn test(&self) -> Result<Value> {
        let path = if self.kind == Kind::Moonraker { "/server/info" } else { "/api/version" };
        let mut q = self.agent(8).get(self.url(path)?);
        if !self.api_key.is_empty() {
            q = q.header("X-Api-Key", &self.api_key);
        }
        let v: Value = q.call().map_err(fail)?.body_mut().read_json().map_err(|_| Error::Config("There is something at this address, but not the chosen kind of printer.".into()))?;
        let info = v["result"]["klippy_state"].as_str().map(|s| format!("Klipper: {s}")).or(v["text"].as_str().map(String::from)).unwrap_or("Connected".into());
        Ok(json!({"ok": true, "info": info}))
    }

    pub fn upload(&self, name: &str, data: &[u8], start: bool) -> Result<Value> {
        let name: String = name.chars().map(|c| if c.is_alphanumeric() || "-_. ".contains(c) { c } else { '_' }).collect();
        let agent = self.agent(600);
        if self.kind == Kind::PrusaLink {
            let path: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            agent
                .put(self.url(&format!("/api/v1/files/usb/{path}"))?)
                .header("X-Api-Key", &self.api_key)
                .header("Content-Type", "text/x.gcode")
                .header("Overwrite", "?1")
                .header("Print-After-Upload", if start { "?1" } else { "?0" })
                .send(data)
                .map_err(fail)?;
            return Ok(json!({"ok": true, "name": name}));
        }
        // The boundary must not occur in the file.
        let mut b = String::from("----slicenp");
        while data.windows(b.len()).any(|w| w == b.as_bytes()) {
            b.push('x');
        }
        let mut body = vec![];
        let yes = if start { "true" } else { "false" };
        for (k, v) in [("root", "gcodes"), ("select", yes), ("print", yes)] {
            body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").bytes());
        }
        body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").bytes());
        body.extend(data);
        body.extend(format!("\r\n--{b}--\r\n").bytes());
        let path = if self.kind == Kind::Moonraker { "/server/files/upload" } else { "/api/files/local" };
        let mut q = agent.post(self.url(path)?).header("Content-Type", format!("multipart/form-data; boundary={b}"));
        if !self.api_key.is_empty() {
            q = q.header("X-Api-Key", &self.api_key);
        }
        q.send(&body[..]).map_err(fail)?;
        Ok(json!({"ok": true, "name": name}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    #[test]
    fn uploads_a_complete_form_and_never_follows_redirects() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut all = vec![];
            let mut buf = [0; 4096];
            while !String::from_utf8_lossy(&all).contains("--slicenp--") {
                let n = c.read(&mut buf).unwrap();
                all.extend(&buf[..n]);
            }
            c.write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
            let (mut c, _) = l.accept().unwrap();
            let _ = c.read(&mut buf).unwrap();
            c.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            String::from_utf8(all).unwrap()
        });
        let h = Host { kind: Kind::Moonraker, url: at.to_string(), api_key: "k".into() };
        assert_eq!(h.upload("a/b\".gcode", b"G28\n", false).unwrap()["name"], "a_b_.gcode");
        assert!(h.test().is_err());
        let s = t.join().unwrap();
        assert!(s.starts_with("POST /server/files/upload") && s.contains("G28\n") && s.contains("name=\"print\"\r\n\r\nfalse"));
    }
}
