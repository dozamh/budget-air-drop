//! A tiny web server on the local network. The iPhone opens its page in Safari
//! (by scanning the QR code) and sends or downloads files through it.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use std::io::{Seek, SeekFrom};
use std::path::Path;

use tiny_http::{Header, Method, Request, Response, Server, SslConfig, StatusCode};

use crate::state::*;

const PAGE: &str = include_str!("page.html");
pub const FIRST_PORT: u16 = 8765;
pub const FIRST_SECURE_PORT: u16 = 8865;

/// The normal link (what the QR code opens).
pub fn start(shared: SharedRef) -> Result<u16, String> {
    start_on("0.0.0.0", FIRST_PORT, None, shared)
}

/// The secure link. iPhones only let a web page hand videos to "Save Video"
/// (the share sheet) over https, so the page can switch to this one.
pub fn start_secure(shared: SharedRef, names: Vec<String>) -> Result<u16, String> {
    let tls = load_or_make_cert(names)?;
    let port = start_on("0.0.0.0", FIRST_SECURE_PORT, Some(tls), shared.clone())?;
    shared.lock().unwrap().secure_port = Some(port);
    Ok(port)
}

fn load_or_make_cert(names: Vec<String>) -> Result<SslConfig, String> {
    let dir = data_dir().ok_or("no settings folder")?;
    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    if let (Ok(c), Ok(k)) = (std::fs::read(&cert_path), std::fs::read(&key_path)) {
        return Ok(SslConfig { certificate: c, private_key: k });
    }
    let mut all = vec!["budget-air-drop.local".to_string()];
    all.extend(names);
    let made = rcgen::generate_simple_self_signed(all).map_err(|e| e.to_string())?;
    let cert = made.cert.pem().into_bytes();
    let key = made.signing_key.serialize_pem().into_bytes();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&cert_path, &cert);
    let _ = std::fs::write(&key_path, &key);
    Ok(SslConfig { certificate: cert, private_key: key })
}

pub fn start_on(
    host: &str,
    first: u16,
    tls: Option<SslConfig>,
    shared: SharedRef,
) -> Result<u16, String> {
    let mut last_err = String::new();
    for port in first..first + 20 {
        let made = match &tls {
            None => Server::http((host, port)),
            Some(t) => Server::https(
                (host, port),
                SslConfig {
                    certificate: t.certificate.clone(),
                    private_key: t.private_key.clone(),
                },
            ),
        };
        match made {
            Ok(server) => {
                let server = Arc::new(server);
                thread::spawn(move || {
                    for req in server.incoming_requests() {
                        let sh = shared.clone();
                        thread::spawn(move || handle(req, sh));
                    }
                });
                return Ok(port);
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(last_err)
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn html(body: String, code: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body)
        .with_status_code(code)
        .with_header(header("Content-Type", "text/html; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
}

fn text(body: &str, code: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body)
        .with_status_code(code)
        .with_header(header("Content-Type", "text/plain; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '<' || c == '>' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn device_name(ua: &str) -> String {
    let n = if ua.contains("iPhone") {
        "iPhone"
    } else if ua.contains("iPad") {
        "iPad"
    } else if ua.contains("Android") {
        "Android phone"
    } else if ua.contains("Macintosh") {
        "Mac or iPad"
    } else if ua.contains("CrOS") {
        "Chromebook"
    } else if ua.contains("Windows") {
        "Windows PC"
    } else if ua.contains("Linux") {
        "Linux PC"
    } else {
        "Browser"
    };
    n.to_string()
}

pub fn mime_for(name: &str) -> &'static str {
    let ext = split_ext(name).1.to_lowercase();
    match ext.as_str() {
        ".jpg" | ".jpeg" => "image/jpeg",
        ".png" => "image/png",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".heic" => "image/heic",
        ".mp4" => "video/mp4",
        ".mov" => "video/quicktime",
        ".m4v" => "video/x-m4v",
        ".webm" => "video/webm",
        ".wav" => "audio/wav",
        ".mp3" => "audio/mpeg",
        ".m4a" => "audio/mp4",
        ".pdf" => "application/pdf",
        ".txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The page shown when the address is typed by hand (no QR code): asks for the
/// 6-digit code the PC shows.
fn code_page(pc_name: &str, dark: bool, error: Option<&str>) -> String {
    let (bg, card, fg, sub, line) = if dark {
        ("#101012", "#1c1c1e", "#f2f2f7", "#98989f", "#38383a")
    } else {
        ("#f2f2f7", "#ffffff", "#1c1c1e", "#82828a", "#e5e5ea")
    };
    let err = error
        .map(|e| format!("<p class=err>{}</p>", html_escape(e)))
        .unwrap_or_default();
    format!(
        r#"<!doctype html><html><head><meta charset=utf-8>
<meta name=viewport content="width=device-width,initial-scale=1">
<title>Budget Air Drop</title><link rel=icon type=image/png href="/icon.png">
<style>
body{{margin:0;background:{bg};color:{fg};font-family:-apple-system,"Segoe UI",system-ui,sans-serif;
display:flex;min-height:100vh;align-items:center;justify-content:center}}
.card{{background:{card};border:1px solid {line};border-radius:18px;padding:28px 24px;width:min(360px,88vw);text-align:center}}
img{{width:56px;height:56px;border-radius:14px;object-fit:cover}}
h1{{font-size:21px;margin:12px 0 4px}} p{{color:{sub};margin:6px 0 18px;line-height:1.4}}
input{{width:100%;box-sizing:border-box;font-size:30px;letter-spacing:8px;text-align:center;padding:12px;
border-radius:12px;border:1px solid {line};background:{bg};color:{fg};font-variant-numeric:tabular-nums}}
button{{margin-top:14px;width:100%;font-size:17px;font-weight:600;padding:13px;border:0;border-radius:12px;background:#0a84ff;color:#fff;cursor:pointer}}
.err{{color:#ff453a;margin:0 0 14px}}
</style></head><body><form class=card action="/join" method=get>
<img src="/icon.png" alt="">
<h1>Connect to {pc}</h1>
<p>Type the 6-digit code shown in Budget Air Drop on the PC.</p>
{err}
<input name=code inputmode=numeric autocomplete=one-time-code maxlength=7 placeholder="000000" autofocus required>
<button type=submit>Connect</button>
<p style="margin:16px 0 0;font-size:13px">Have a camera? You can also scan the QR code on the PC.</p>
</form></body></html>"#,
        pc = html_escape(pc_name),
    )
}

fn handle(mut req: Request, sh: SharedRef) {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
    let path = path.to_string();
    let q: HashMap<String, String> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect();
    let ip = req
        .remote_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|| "?".into());
    let ua = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("User-Agent"))
        .map(|h| h.value.as_str().to_string())
        .unwrap_or_default();
    let device = device_name(&ua);

    if path == "/favicon.ico" || path == "/icon.png" || path == "/apple-touch-icon.png" {
        let png: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon.png"));
        let resp = tiny_http::Response::from_data(png.to_vec()).with_header(
            tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"image/png"[..]).unwrap(),
        );
        let _ = req.respond(resp);
        return;
    }

    let (token, pc_name, dark, secure_port) = {
        let s = sh.lock().unwrap();
        (s.token.clone(), s.pc_name.clone(), s.dark, s.secure_port)
    };
    // Typed code from a device without a camera: swap it for the real link.
    if path == "/join" {
        let typed: String = q
            .get("code")
            .map(|c| c.chars().filter(|c| c.is_ascii_digit()).collect())
            .unwrap_or_default();
        let outcome = {
            let mut s = sh.lock().unwrap();
            match s.join_code.as_mut() {
                Some(c) if c.usable() && c.digits == typed => Ok(()),
                Some(c) if c.usable() => {
                    c.wrong += 1;
                    let left = CODE_MAX_WRONG.saturating_sub(c.wrong);
                    s.repaint();
                    Err(if left == 0 {
                        "Too many wrong tries. Make a new code on the PC.".to_string()
                    } else {
                        "That code isn't right. Check the number on the PC and try again.".to_string()
                    })
                }
                Some(_) => Err("That code has run out. Make a new code on the PC.".to_string()),
                None => Err("There's no code right now. On the PC, click \u{201c}No camera? Use a code\u{201d}.".to_string()),
            }
        };
        match outcome {
            Ok(()) => {
                let resp = Response::empty(StatusCode(303))
                    .with_header(header("Location", &format!("/?k={token}")))
                    .with_header(header("Cache-Control", "no-store"));
                let _ = req.respond(resp);
            }
            Err(msg) => {
                // slow down guessing
                thread::sleep(std::time::Duration::from_millis(800));
                let _ = req.respond(html(code_page(&pc_name, dark, Some(&msg)), 403));
            }
        }
        return;
    }

    if q.get("k").map(|k| k != &token).unwrap_or(true) {
        if path == "/" {
            let _ = req.respond(html(code_page(&pc_name, dark, None), 200));
        } else {
            let _ = req.respond(text("Not allowed", 403));
        }
        return;
    }

    {
        let mut s = sh.lock().unwrap();
        s.phones.insert(
            ip.clone(),
            Phone {
                device: device.clone(),
                last_seen: Instant::now(),
            },
        );
        s.repaint();
    }

    let method = req.method().clone();
    match (method, path.as_str()) {
        (Method::Get, "/") => {
            let page = PAGE
                .replace("{{PC}}", &html_escape(&pc_name))
                .replace("{{THEME}}", if dark { "dark" } else { "light" })
                .replace("{{SECURE_PORT}}", &secure_port.unwrap_or(0).to_string());
            let _ = req.respond(html(page, 200));
        }
        (Method::Get, "/api/files") => {
            let s = sh.lock().unwrap();
            let rows: Vec<String> = s
                .outgoing
                .iter()
                .rev()
                .map(|o| match &o.text {
                    Some(t) => format!(
                        "{{\"id\":{},\"kind\":\"text\",\"text\":{}}}",
                        o.id,
                        json_str(t)
                    ),
                    None => format!(
                        "{{\"id\":{},\"kind\":\"file\",\"name\":{},\"size\":{},\"sizeText\":{},\"mime\":{}}}",
                        o.id,
                        json_str(&o.name),
                        o.size,
                        json_str(&human_size(o.size)),
                        json_str(mime_for(&o.name))
                    ),
                })
                .collect();
            let body = format!(
                "{{\"pc\":{},\"theme\":{},\"files\":[{}]}}",
                json_str(&s.pc_name),
                json_str(if s.dark { "dark" } else { "light" }),
                rows.join(",")
            );
            drop(s);
            let _ = req.respond(
                Response::from_string(body)
                    .with_header(header("Content-Type", "application/json"))
                    .with_header(header("Cache-Control", "no-store")),
            );
        }
        (Method::Get | Method::Head, p) if p.starts_with("/dl/") || p.starts_with("/view/") => {
            let inline = p.starts_with("/view/");
            let id: u64 = p.rsplit('/').next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let range = req
                .headers()
                .iter()
                .find(|h| h.field.equiv("Range"))
                .map(|h| h.value.as_str().to_string());
            // Count a download once: a full fetch, or the first piece of one.
            let counts = !inline
                && *req.method() == Method::Get
                && range.as_deref().map(|r| r.starts_with("bytes=0-")).unwrap_or(true);
            let found = {
                let mut s = sh.lock().unwrap();
                let f = s.outgoing.iter_mut().find(|o| o.id == id && o.text.is_none());
                let r = f.map(|o| {
                    if counts {
                        o.downloads += 1;
                    }
                    (o.path.clone(), o.name.clone())
                });
                s.repaint();
                r
            };
            match found {
                Some((path, name)) => serve_file(req, &path, &name, inline, range.as_deref()),
                None => {
                    let _ = req.respond(text("That file is no longer shared.", 404));
                }
            }
        }
        (Method::Post, "/upload") => upload(req, &sh, &q, &device),
        (Method::Post, "/text") => {
            let mut body = String::new();
            let ok = req
                .as_reader()
                .take(1024 * 1024)
                .read_to_string(&mut body)
                .is_ok();
            if !ok || body.trim().is_empty() {
                let _ = req.respond(text("empty", 400));
                return;
            }
            {
                let mut s = sh.lock().unwrap();
                let id = s.next_id();
                let looks_like_link = body.trim().starts_with("http://")
                    || body.trim().starts_with("https://");
                s.items.insert(
                    0,
                    Item {
                        id,
                        name: if looks_like_link { "Link".into() } else { "Text".into() },
                        content: Content::Text(body.trim().to_string()),
                        from: device.clone(),
                        when: Instant::now(),
                        status: Status::Saved,
                    },
                );
                s.arrivals += 1;
                s.repaint();
            }
            let _ = req.respond(text("ok", 200));
        }
        (Method::Get, "/ping") => {
            let _ = req.respond(text("ok", 200));
        }
        _ => {
            let _ = req.respond(text("not found", 404));
        }
    }
}

/// Parse a "Range: bytes=a-b" header into an inclusive (start, end).
/// Ok(None) = no range asked; Err = a range that can't be served.
pub fn parse_range(range: Option<&str>, len: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(r) = range else { return Ok(None) };
    let Some(spec) = r.trim().strip_prefix("bytes=") else { return Ok(None) };
    // Only the first range of a multi-range request is served.
    let spec = spec.split(',').next().unwrap_or("").trim();
    let (a, b) = spec.split_once('-').ok_or(())?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        (len.saturating_sub(n), len.saturating_sub(1))
    } else {
        let start: u64 = a.parse().map_err(|_| ())?;
        let end: u64 = if b.is_empty() {
            len.saturating_sub(1)
        } else {
            b.parse::<u64>().map_err(|_| ())?.min(len.saturating_sub(1))
        };
        (start, end)
    };
    if len == 0 || start >= len || start > end {
        return Err(());
    }
    Ok(Some((start, end)))
}

/// Send a file, supporting pieces (Range requests). iPhones won't play a
/// video unless the server can hand it out piece by piece.
fn serve_file(req: Request, path: &Path, name: &str, inline: bool, range: Option<&str>) {
    let Ok(mut file) = File::open(path) else {
        let _ = req.respond(text("That file can't be read any more.", 404));
        return;
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let disp = format!(
        "{}; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        percent_encode(name)
    );
    let mut headers = vec![
        header("Content-Type", mime_for(name)),
        header("Content-Disposition", &disp),
        header("Accept-Ranges", "bytes"),
        header("Cache-Control", "no-store"),
    ];
    match parse_range(range, len) {
        Ok(Some((start, end))) => {
            if file.seek(SeekFrom::Start(start)).is_err() {
                let _ = req.respond(text("seek failed", 500));
                return;
            }
            let n = end - start + 1;
            headers.push(header("Content-Range", &format!("bytes {start}-{end}/{len}")));
            let body: Box<dyn Read + Send> = Box::new(file.take(n));
            let _ = req.respond(Response::new(StatusCode(206), headers, body, Some(n as usize), None));
        }
        Ok(None) => {
            let body: Box<dyn Read + Send> = Box::new(file);
            let _ = req.respond(Response::new(StatusCode(200), headers, body, Some(len as usize), None));
        }
        Err(()) => {
            let _ = req.respond(
                text("bad range", 416).with_header(header("Content-Range", &format!("bytes */{len}"))),
            );
        }
    }
}

fn upload(mut req: Request, sh: &SharedRef, q: &HashMap<String, String>, device: &str) {
    let name = safe_file_name(q.get("name").map(|s| s.as_str()).unwrap_or("file"));
    let total = q
        .get("size")
        .and_then(|s| s.parse().ok())
        .or(req.body_length().map(|l| l as u64))
        .unwrap_or(0);

    let (id, incoming) = {
        let mut s = sh.lock().unwrap();
        let id = s.next_id();
        s.active.push(Active {
            id,
            name: name.clone(),
            total,
            received: 0,
            from: device.to_string(),
        });
        s.repaint();
        (id, s.incoming_dir())
    };

    let finish_err = |msg: &str| {
        let mut s = sh.lock().unwrap();
        s.active.retain(|a| a.id != id);
        s.repaint();
        msg.to_string()
    };

    if let Err(e) = std::fs::create_dir_all(&incoming) {
        let m = finish_err(&format!("Can't create the save folder: {e}"));
        let _ = req.respond(text(&m, 500));
        return;
    }
    let tmp = incoming.join(format!("{id}-{}.part", std::process::id()));
    let result = (|| -> std::io::Result<u64> {
        let mut out = File::create(&tmp)?;
        let reader = req.as_reader();
        let mut buf = vec![0u8; 256 * 1024];
        let mut got: u64 = 0;
        let mut last_update = Instant::now();
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            got += n as u64;
            if last_update.elapsed().as_millis() > 80 {
                last_update = Instant::now();
                let mut s = sh.lock().unwrap();
                if let Some(a) = s.active.iter_mut().find(|a| a.id == id) {
                    a.received = got;
                }
                s.repaint();
            }
        }
        out.flush()?;
        Ok(got)
    })();

    let size = match result {
        Ok(n) if total == 0 || n >= total => n,
        Ok(_) => {
            let _ = std::fs::remove_file(&tmp);
            let m = finish_err("The transfer was interrupted.");
            let _ = req.respond(text(&m, 400));
            return;
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            let m = finish_err(&format!("Couldn't save: {e}"));
            let _ = req.respond(text(&m, 500));
            return;
        }
    };

    {
        let mut s = sh.lock().unwrap();
        s.active.retain(|a| a.id != id);
        let (path, status) = if s.ask_first {
            (tmp.clone(), Status::Pending)
        } else {
            let dest = unique_path(&s.save_dir, &name);
            match move_file(&tmp, &dest) {
                Ok(()) => (dest, Status::Saved),
                Err(_) => (tmp.clone(), Status::Pending),
            }
        };
        s.items.insert(
            0,
            Item {
                id,
                name: name.clone(),
                content: Content::File { path, size },
                from: device.to_string(),
                when: Instant::now(),
                status,
            },
        );
        s.arrivals += 1;
        s.repaint();
    }
    let _ = req.respond(text("ok", 200));
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::Mutex;

    fn call(port: u16, method: &str, path: &str, body: &[u8]) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: x\r\nUser-Agent: Mozilla/5.0 (iPhone; CPU iPhone OS 18_0)\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        s.write_all(head.as_bytes()).unwrap();
        s.write_all(body).unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        let text = String::from_utf8_lossy(&out).into_owned();
        let code = text[9..12].parse().unwrap();
        (code, text)
    }

    #[test]
    fn phone_round_trip() {
        let dir = std::env::temp_dir().join(format!("budget-air-drop-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let settings = Settings { token: "testtoken1".into(), save_dir: dir.clone(), ask_first: false, dark: true };
        let shared = Arc::new(Mutex::new(Shared::new(&settings)));
        let port = start_on("127.0.0.1", 18765, None, shared.clone()).unwrap();

        // wrong key: the page asks for the typed code, and the API is refused
        let (code, page) = call(port, "GET", "/?k=nope", b"");
        assert_eq!(code, 200);
        assert!(page.contains("6-digit code") && !page.contains("Choose photos or files"));
        assert_eq!(call(port, "GET", "/api/files?k=nope", b"").0, 403);
        // the phone page loads
        let (code, page) = call(port, "GET", "/?k=testtoken1", b"");
        assert_eq!(code, 200);
        assert!(page.contains("Choose photos or files"));

        // upload a photo
        let data = vec![7u8; 700_000];
        let (code, _) = call(port, "POST", "/upload?k=testtoken1&name=IMG%200001.JPG&size=700000", &data);
        assert_eq!(code, 200);
        let saved = dir.join("IMG 0001.JPG");
        assert_eq!(std::fs::read(&saved).unwrap(), data);
        // same name again gets a new name
        call(port, "POST", "/upload?k=testtoken1&name=IMG%200001.JPG&size=3", b"abc");
        assert!(dir.join("IMG 0001 (1).JPG").exists());

        // text
        assert_eq!(call(port, "POST", "/text?k=testtoken1", b"https://example.com").0, 200);
        {
            let s = shared.lock().unwrap();
            assert_eq!(s.items.len(), 3);
            assert!(matches!(&s.items[0].content, Content::Text(t) if t == "https://example.com"));
            assert_eq!(s.items[1].from, "iPhone");
            assert!(s.phones.values().any(|p| p.device == "iPhone"));
        }

        // ask-first keeps the file waiting
        shared.lock().unwrap().ask_first = true;
        call(port, "POST", "/upload?k=testtoken1&name=doc.pdf&size=4", b"%PDF");
        assert!(!dir.join("doc.pdf").exists());
        assert!(shared.lock().unwrap().items[0].status == Status::Pending);

        // PC -> phone
        let share = dir.join("from-pc.txt");
        std::fs::write(&share, b"hello phone").unwrap();
        {
            let mut s = shared.lock().unwrap();
            let id = s.next_id();
            s.outgoing.push(Outgoing { id, path: share.clone(), name: "from-pc.txt".into(), size: 11, downloads: 0, text: None });
        }
        let (_, list) = call(port, "GET", "/api/files?k=testtoken1", b"");
        assert!(list.contains("from-pc.txt"));
        let id = shared.lock().unwrap().outgoing[0].id;
        let (code, dl) = call(port, "GET", &format!("/dl/{id}?k=testtoken1"), b"");
        assert_eq!(code, 200);
        assert!(dl.ends_with("hello phone"));
        assert_eq!(shared.lock().unwrap().outgoing[0].downloads, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn videos_stream_in_pieces_and_text_reaches_phone() {
        let dir = std::env::temp_dir().join(format!("budget-air-drop-range-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let settings = Settings { token: "testtoken2".into(), save_dir: dir.clone(), ask_first: false, dark: true };
        let shared = Arc::new(Mutex::new(Shared::new(&settings)));
        let port = start_on("127.0.0.1", 18865, None, shared.clone()).unwrap();
        let video = dir.join("clip.mov");
        let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&video, &data).unwrap();
        {
            let mut s = shared.lock().unwrap();
            let id = s.next_id();
            s.outgoing.push(Outgoing { id, path: video.clone(), name: "clip.mov".into(), size: 1000, downloads: 0, text: None });
            let id2 = s.next_id();
            s.outgoing.push(Outgoing { id: id2, path: std::path::PathBuf::new(), name: "Text".into(), size: 5, downloads: 0, text: Some("hello \"phone\"".into()) });
        }
        let id = shared.lock().unwrap().outgoing[0].id;

        // the way Safari probes a video: a 2-byte piece first
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET /view/{id}?k=testtoken2 HTTP/1.1\r\nHost: x\r\nRange: bytes=0-1\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.starts_with("HTTP/1.1 206"), "{text}");
        assert!(text.contains("Content-Range: bytes 0-1/1000"));
        assert!(text.contains("video/quicktime"));
        assert_eq!(&out[out.len() - 2..], &data[0..2]);

        // a middle piece
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET /view/{id}?k=testtoken2 HTTP/1.1\r\nHost: x\r\nRange: bytes=500-\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        assert_eq!(&out[out.len() - 500..], &data[500..]);

        // the text shows up in the list for the phone, safely quoted
        let (_, list) = call(port, "GET", "/api/files?k=testtoken2", b"");
        assert!(list.contains("\"kind\":\"text\""));
        assert!(list.contains("hello \\\"phone\\\""));
        assert!(list.contains("\"theme\":\"dark\""));

        // the page gets the theme
        let (_, page) = call(port, "GET", "/?k=testtoken2", b"");
        assert!(page.contains("data-theme=\"dark\""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range(None, 100), Ok(None));
        assert_eq!(parse_range(Some("bytes=0-1"), 100), Ok(Some((0, 1))));
        assert_eq!(parse_range(Some("bytes=10-"), 100), Ok(Some((10, 99))));
        assert_eq!(parse_range(Some("bytes=-10"), 100), Ok(Some((90, 99))));
        assert_eq!(parse_range(Some("bytes=50-500"), 100), Ok(Some((50, 99))));
        assert!(parse_range(Some("bytes=100-"), 100).is_err());
    }

    #[test]
    fn secure_link_starts() {
        let made = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
        let tls = SslConfig {
            certificate: made.cert.pem().into_bytes(),
            private_key: made.signing_key.serialize_pem().into_bytes(),
        };
        let settings = Settings { token: "t".repeat(10), save_dir: std::env::temp_dir(), ask_first: false, dark: false };
        let shared = Arc::new(Mutex::new(Shared::new(&settings)));
        assert!(start_on("127.0.0.1", 18965, Some(tls), shared).is_ok());
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_file_name("../../a:b?.txt"), "a_b_.txt");
        assert_eq!(safe_file_name("   "), "file");
        assert_eq!(percent_decode("IMG%200001.JPG"), "IMG 0001.JPG");
    }
}
#[cfg(test)]
mod join_code_tests {
    use super::*;
    use std::net::TcpStream;
    use std::sync::Mutex;

    fn get(port: u16, path: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\nUser-Agent: Windows\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    #[test]
    fn typed_code_unlocks_the_page() {
        let settings = Settings {
            token: "secrettoken".into(),
            save_dir: std::env::temp_dir().join("budget-air-drop-test"),
            ask_first: false,
            dark: true,
        };
        let mut shared = Shared::new(&settings);
        let code = JoinCode::new();
        let digits = code.digits.clone();
        shared.join_code = Some(code);
        let sh = Arc::new(Mutex::new(shared));
        let port = start_on("127.0.0.1", 18765, None, sh.clone()).unwrap();

        let page = get(port, "/");
        assert!(page.contains("6-digit code"), "{page}");
        let bad = get(port, "/join?code=000000x");
        assert!(bad.starts_with("HTTP/1.1 403") && bad.contains("isn't right"), "{bad}");
        assert_eq!(sh.lock().unwrap().join_code.as_ref().unwrap().wrong, 1);
        let spaced = format!("{}+{}", &digits[..3], &digits[3..]);
        let good = get(port, &format!("/join?code={spaced}"));
        assert!(good.starts_with("HTTP/1.1 303") && good.contains("Location: /?k=secrettoken"), "{good}");
        assert!(get(port, "/api/files").starts_with("HTTP/1.1 403"));
    }
}
