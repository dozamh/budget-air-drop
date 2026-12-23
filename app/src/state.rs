//! Everything the window and the little web server share.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub type SharedRef = Arc<Mutex<Shared>>;

#[derive(Clone, PartialEq)]
pub enum Status {
    Saved,
    Pending,
    Declined,
}

#[derive(Clone)]
pub enum Content {
    File { path: PathBuf, size: u64 },
    Text(String),
}

#[derive(Clone)]
pub struct Item {
    pub id: u64,
    pub name: String,
    pub content: Content,
    pub from: String,
    pub when: Instant,
    pub status: Status,
}

#[derive(Clone)]
pub struct Active {
    pub id: u64,
    pub name: String,
    pub total: u64,
    pub received: u64,
    pub from: String,
}

#[derive(Clone)]
pub struct Outgoing {
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub downloads: u32,
    /// Text or a link shared with the phone instead of a file.
    pub text: Option<String>,
}

#[derive(Clone)]
pub struct Phone {
    pub device: String,
    pub last_seen: Instant,
}

pub struct Shared {
    pub token: String,
    pub save_dir: PathBuf,
    pub ask_first: bool,
    pub dark: bool,
    pub secure_port: Option<u16>,
    pub pc_name: String,
    pub items: Vec<Item>,
    pub active: Vec<Active>,
    pub outgoing: Vec<Outgoing>,
    pub phones: HashMap<String, Phone>,
    pub arrivals: u64,
    pub ctx: Option<eframe::egui::Context>,
    /// A short number typed on devices that can't scan the QR code.
    pub join_code: Option<JoinCode>,
    next_id: u64,
}

/// How long a typed code keeps working, and how many wrong tries it survives.
pub const CODE_MINUTES: u64 = 10;
pub const CODE_MAX_WRONG: u32 = 8;

#[derive(Clone)]
pub struct JoinCode {
    pub digits: String,
    pub made: Instant,
    pub wrong: u32,
}

impl JoinCode {
    pub fn new() -> Self {
        let mut digits = String::new();
        for i in 0..6u64 {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(i);
            h.write_u128(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0),
            );
            digits.push((b'0' + (h.finish() % 10) as u8) as char);
        }
        JoinCode { digits, made: Instant::now(), wrong: 0 }
    }

    pub fn left_secs(&self) -> u64 {
        (CODE_MINUTES * 60).saturating_sub(self.made.elapsed().as_secs())
    }

    pub fn usable(&self) -> bool {
        self.left_secs() > 0 && self.wrong < CODE_MAX_WRONG
    }

    /// "482913" -> "482 913"
    pub fn spaced(&self) -> String {
        format!("{} {}", &self.digits[..3], &self.digits[3..])
    }
}

impl Shared {
    pub fn new(settings: &Settings) -> Self {
        let pc_name = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "this PC".to_string());
        Shared {
            token: settings.token.clone(),
            save_dir: settings.save_dir.clone(),
            ask_first: settings.ask_first,
            dark: settings.dark,
            secure_port: None,
            pc_name,
            items: Vec::new(),
            active: Vec::new(),
            outgoing: Vec::new(),
            phones: HashMap::new(),
            arrivals: 0,
            ctx: None,
            join_code: None,
            next_id: 1,
        }
    }

    pub fn next_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn incoming_dir(&self) -> PathBuf {
        self.save_dir.join(".incoming")
    }

    pub fn repaint(&self) {
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    pub fn settings(&self) -> Settings {
        Settings {
            token: self.token.clone(),
            save_dir: self.save_dir.clone(),
            ask_first: self.ask_first,
            dark: self.dark,
        }
    }
}

// ---------- settings kept between runs ----------

#[derive(Clone)]
pub struct Settings {
    pub token: String,
    pub save_dir: PathBuf,
    pub ask_first: bool,
    pub dark: bool,
}

/// Portable mode: when a file named `portable.txt` sits next to the program,
/// everything (settings, the secure-link key, received files) stays in that
/// folder, so it can live on a USB stick and leaves nothing on the PC.
pub fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    dir.join("portable.txt").exists().then_some(dir)
}

pub fn is_portable() -> bool {
    portable_dir().is_some()
}

/// Where settings and the secure-link key are kept.
pub fn data_dir() -> Option<PathBuf> {
    match portable_dir() {
        Some(d) => Some(d.join("data")),
        None => dirs::config_dir().map(|d| {
            // The app used to be called Phone Drop: keep using its settings if they exist.
            let (new, old) = (d.join("BudgetAirDrop"), d.join("PhoneDrop"));
            if !new.exists() && old.exists() { old } else { new }
        }),
    }
}

fn settings_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("settings.txt"))
}

pub fn default_save_dir() -> PathBuf {
    if let Some(d) = portable_dir() {
        return d.join("Received");
    }
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Budget Air Drop")
}

pub fn load_settings() -> Settings {
    let mut s = Settings {
        token: String::new(),
        save_dir: default_save_dir(),
        ask_first: false,
        dark: true,
    };
    if let Some(text) = settings_file().and_then(|p| std::fs::read_to_string(p).ok()) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "token" => s.token = v.trim().to_string(),
                    "save_dir" if !v.trim().is_empty() => {
                        let p = PathBuf::from(v.trim());
                        // Portable: folders inside the program's folder are kept
                        // relative, so a USB stick can get a new drive letter.
                        s.save_dir = match (p.is_relative(), portable_dir()) {
                            (true, Some(base)) => base.join(p),
                            _ => p,
                        };
                    }
                    "ask_first" => s.ask_first = v.trim() == "true",
                    "dark" => s.dark = v.trim() != "false",
                    _ => {}
                }
            }
        }
    }
    if s.token.len() < 8 {
        s.token = new_token();
    }
    s
}

pub fn save_settings(s: &Settings) {
    if let Some(path) = settings_file() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let save_dir = match portable_dir() {
            Some(base) => s
                .save_dir
                .strip_prefix(&base)
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|_| s.save_dir.clone()),
            None => s.save_dir.clone(),
        };
        let text = format!(
            "token={}\nsave_dir={}\nask_first={}\ndark={}\n",
            s.token,
            save_dir.display(),
            s.ask_first,
            s.dark
        );
        let _ = std::fs::write(path, text);
    }
}

pub fn new_token() -> String {
    let alphabet = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut out = String::new();
    for i in 0..10u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        h.write_u32(std::process::id());
        out.push(alphabet[(h.finish() % alphabet.len() as u64) as usize] as char);
    }
    out
}

// ---------- file helpers ----------

/// Make a name safe to use as a Windows file name.
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut out: String = base
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    out = out.trim().trim_matches('.').trim().to_string();
    if out.is_empty() {
        out = "file".to_string();
    }
    if out.chars().count() > 150 {
        let (stem, ext) = split_ext(&out);
        let stem: String = stem.chars().take(140).collect();
        out = format!("{stem}{ext}");
    }
    out
}

pub fn split_ext(name: &str) -> (String, String) {
    match name.rfind('.') {
        Some(i) if i > 0 => (name[..i].to_string(), name[i..].to_string()),
        _ => (name.to_string(), String::new()),
    }
}

pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = split_ext(name);
    let mut i = 1;
    loop {
        let p = dir.join(format!("{stem} ({i}){ext}"));
        if !p.exists() {
            return p;
        }
        i += 1;
    }
}

pub fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    std::fs::remove_file(from)
}

pub fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b < 1024.0 {
        format!("{bytes} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.0} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.2} GB", b / 1024.0 / 1024.0 / 1024.0)
    }
}

pub fn ago(when: Instant) -> String {
    let s = when.elapsed().as_secs();
    if s < 10 {
        "just now".into()
    } else if s < 60 {
        format!("{s} s ago")
    } else if s < 3600 {
        format!("{} min ago", s / 60)
    } else {
        format!("{} h ago", s / 3600)
    }
}
