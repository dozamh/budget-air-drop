#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod server;
mod state;

use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, RichText, Stroke, Vec2};

use state::*;

const BLUE: Color32 = Color32::from_rgb(10, 132, 255);
const GREEN: Color32 = Color32::from_rgb(52, 199, 89);
const RED: Color32 = Color32::from_rgb(255, 59, 48);
static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn dark() -> bool {
    DARK.load(std::sync::atomic::Ordering::Relaxed)
}
fn pick(light: Color32, dark_c: Color32) -> Color32 {
    if dark() { dark_c } else { light }
}
fn bg() -> Color32 { pick(Color32::from_rgb(242, 242, 247), Color32::from_rgb(16, 16, 18)) }
fn card_fill() -> Color32 { pick(Color32::WHITE, Color32::from_rgb(28, 28, 30)) }
fn line() -> Color32 { pick(Color32::from_rgb(229, 229, 234), Color32::from_rgb(56, 56, 58)) }
fn sub() -> Color32 { pick(Color32::from_rgb(130, 130, 138), Color32::from_rgb(152, 152, 159)) }
fn text_color() -> Color32 { pick(Color32::from_rgb(28, 28, 30), Color32::from_rgb(242, 242, 247)) }
fn soft() -> Color32 { pick(Color32::from_rgb(232, 241, 255), Color32::from_rgb(20, 44, 74)) }
fn soft_hover() -> Color32 { pick(Color32::from_rgb(214, 231, 255), Color32::from_rgb(28, 60, 100)) }
fn zone() -> Color32 { pick(Color32::from_rgb(250, 250, 252), Color32::from_rgb(36, 36, 38)) }
fn selected_fill() -> Color32 { pick(Color32::from_rgb(232, 241, 255), Color32::from_rgb(22, 50, 84)) }

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let screenshot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Budget Air Drop")
        .with_inner_size([1120.0, 720.0])
        .with_min_inner_size([860.0, 560.0])
        .with_drag_and_drop(true)
        .with_icon(Arc::new(app_icon()));
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport,
        run_and_return: false,
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    if screenshot.is_some() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }

    eframe::run_native(
        "Budget Air Drop",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, screenshot)))),
    )
}

/// The window/taskbar icon: the person's picture (assets/icon.jpg), prepared by build.rs.
fn app_icon() -> egui::IconData {
    let rgba = include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba")).to_vec();
    egui::IconData { rgba, width: 256, height: 256 }
}

struct App {
    shared: SharedRef,
    port: u16,
    server_error: Option<String>,
    networks: Vec<(String, Ipv4Addr)>,
    network: usize,
    qr: Option<(String, egui::TextureHandle)>,
    screenshot: Option<PathBuf>,
    frames: u32,
    shot_asked_at: Option<u32>,
    shot: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
    seen_arrivals: u64,
    toast: Option<(String, Instant)>,
    show_help: bool,
    /// The received item picked with a click (Ctrl+C copies it).
    selected: Option<u64>,
    send_text: String,
    /// The app icon picture shown in the top bar.
    logo: Option<egui::TextureHandle>,
}

fn list_networks() -> Vec<(String, Ipv4Addr)> {
    let preferred = local_ip_address::local_ip().ok();
    let mut out: Vec<(String, Ipv4Addr)> = Vec::new();
    if let Ok(list) = local_ip_address::list_afinet_netifas() {
        for (name, ip) in list {
            if let IpAddr::V4(v4) = ip {
                if v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() {
                    continue;
                }
                if out.iter().any(|(_, x)| *x == v4) {
                    continue;
                }
                out.push((name, v4));
            }
        }
    }
    // The network with the default route first; virtual adapters last.
    out.sort_by_key(|(name, ip)| {
        let n = name.to_lowercase();
        let virt = n.contains("vethernet")
            || n.contains("virtual")
            || n.contains("vmware")
            || n.contains("vpn")
            || n.contains("loopback")
            || n.contains("wsl");
        (Some(IpAddr::V4(*ip)) != preferred, virt, !ip.is_private())
    });
    if out.is_empty() {
        out.push(("No network".into(), Ipv4Addr::new(127, 0, 0, 1)));
    }
    out
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>) -> Self {
        let settings = load_settings();
        DARK.store(settings.dark, std::sync::atomic::Ordering::Relaxed);
        setup_style(&cc.egui_ctx);
        let mut shared = Shared::new(&settings);
        shared.ctx = Some(cc.egui_ctx.clone());
        // (testing aid) `--show-code` opens with a code already made
        if std::env::args().any(|a| a == "--show-code") {
            shared.join_code = Some(JoinCode::new());
        }
        let shared = Arc::new(Mutex::new(shared));
        let networks = list_networks();

        // In picture-taking mode, don't open a network port (that would pop up
        // a firewall question in the middle of a check).
        let (port, server_error) = if screenshot.is_some() {
            (server::FIRST_PORT, None)
        } else {
            let _ = std::fs::create_dir_all(&settings.save_dir);
            save_settings(&settings);
            let r = match server::start(shared.clone()) {
                Ok(p) => (p, None),
                Err(e) => (server::FIRST_PORT, Some(e)),
            };
            // The secure link is optional: without it, everything except
            // saving videos straight to Photos still works.
            let names = networks.iter().map(|(_, ip)| ip.to_string()).collect();
            if let Err(e) = server::start_secure(shared.clone(), names) {
                eprintln!("secure link unavailable: {e}");
            }
            r
        };

        App {
            shared,
            port,
            server_error,
            networks,
            network: 0,
            selected: None,
            send_text: String::new(),
            qr: None,
            logo: None,
            screenshot,
            frames: 0,
            shot_asked_at: None,
            shot: Arc::new(Mutex::new(None)),
            seen_arrivals: 0,
            toast: None,
            show_help: false,
        }
    }

    fn url(&self) -> String {
        let ip = self.networks[self.network.min(self.networks.len() - 1)].1;
        let token = self.shared.lock().unwrap().token.clone();
        format!("http://{ip}:{}/?k={token}", self.port)
    }

    fn qr_texture(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        let url = self.url();
        if let Some((u, t)) = &self.qr {
            if *u == url {
                return t.clone();
            }
        }
        let code = qrcode::QrCode::new(url.as_bytes()).expect("url fits in a QR code");
        let w = code.width();
        let quiet = 2;
        let size = w + quiet * 2;
        let colors = code.to_colors();
        let mut img = egui::ColorImage::new([size, size], vec![Color32::WHITE; size * size]);
        for y in 0..w {
            for x in 0..w {
                if colors[y * w + x] == qrcode::Color::Dark {
                    img.pixels_mut()[(y + quiet) * size + x + quiet] = Color32::from_rgb(28, 28, 30);
                }
            }
        }
        let tex = ctx.load_texture("qr", img, egui::TextureOptions::NEAREST);
        self.qr = Some((url, tex.clone()));
        tex
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn save_settings(&self) {
        if self.screenshot.is_none() {
            save_settings(&self.shared.lock().unwrap().settings());
        }
    }

    fn add_outgoing(&mut self, paths: Vec<PathBuf>) {
        let mut added = 0;
        {
            let mut s = self.shared.lock().unwrap();
            for p in paths {
                let Ok(meta) = std::fs::metadata(&p) else { continue };
                if !meta.is_file() || s.outgoing.iter().any(|o| o.path == p) {
                    continue;
                }
                let id = s.next_id();
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file".into());
                s.outgoing.push(Outgoing {
                    id,
                    path: p,
                    name,
                    size: meta.len(),
                    downloads: 0,
                    text: None,
                });
                added += 1;
            }
        }
        if added > 0 {
            self.toast(format!(
                "{added} file{} ready for your iPhone",
                if added == 1 { "" } else { "s" }
            ));
        }
    }

    fn add_outgoing_text(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        {
            let mut s = self.shared.lock().unwrap();
            let id = s.next_id();
            s.outgoing.push(Outgoing {
                id,
                path: PathBuf::new(),
                name: "Text".into(),
                size: text.len() as u64,
                downloads: 0,
                text: Some(text.to_string()),
            });
        }
        self.toast("Text sent to the iPhone page");
    }

    /// Copy a received item: files go on the clipboard as files (paste them in
    /// a folder, chat or document), text as text.
    fn copy_item(&mut self, ctx: &egui::Context, id: u64) {
        let item = self.shared.lock().unwrap().items.iter().find(|i| i.id == id).cloned();
        let Some(item) = item else { return };
        match item.content {
            Content::Text(t) => {
                ctx.copy_text(t);
                self.toast("Copied");
            }
            Content::File { path, .. } => match copy_files_to_clipboard(&[path]) {
                Ok(()) => self.toast(format!("Copied {} — paste it anywhere", item.name)),
                Err(e) => self.toast(format!("Couldn't copy: {e}")),
            },
        }
    }

    /// Ctrl+V: files or text on the clipboard get shared with the iPhone.
    fn paste(&mut self, pasted_text: Option<String>) {
        let files = clipboard_files();
        if !files.is_empty() {
            self.add_outgoing(files);
        } else if let Some(t) = pasted_text {
            self.add_outgoing_text(&t);
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        self.frames += 1;
        ctx.request_repaint();
        let image = self.shot.lock().unwrap().take();
        if let Some(image) = image {
            let [w, h] = image.resolution();
            let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                Some(img) => {
                    if let Err(e) = img.save(&path) {
                        eprintln!("couldn't save screenshot: {e}");
                    }
                }
                None => eprintln!("screenshot had an unexpected size"),
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        match self.shot_asked_at {
            None if self.frames >= 120 => {
                let slot = self.shot.clone();
                let c = ctx.clone();
                ctx.request_screenshot(move |img| {
                    *slot.lock().unwrap() = Some(img);
                    c.request_repaint();
                });
                self.shot_asked_at = Some(self.frames);
            }
            Some(at) if self.frames > at + 600 => {
                eprintln!("no screenshot arrived");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => {}
        }
    }
}

fn setup_style(ctx: &egui::Context) {
    ctx.set_theme(if dark() { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|style| {
        style.visuals = if dark() { egui::Visuals::dark() } else { egui::Visuals::light() };
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line());
        style.visuals.extreme_bg_color = zone();
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.visuals.panel_fill = bg();
        style.visuals.window_fill = card_fill();
        style.visuals.override_text_color = Some(text_color());
        style.visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.active.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.inactive.weak_bg_fill = soft();
        style.visuals.widgets.inactive.bg_fill = soft();
        style.visuals.widgets.hovered.weak_bg_fill = soft_hover();
        style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, BLUE);
        style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, BLUE);
        style.visuals.selection.bg_fill = BLUE;
        style.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.5));
        style.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
        style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
        style.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(20.0));
    });
}

fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(card_fill())
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(16))
        .stroke(Stroke::new(1.0, line()))
}

fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).size(12.0).color(sub()).strong());
}

fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
            .fill(BLUE)
            .corner_radius(CornerRadius::same(8)),
    )
}

fn file_badge(ui: &mut egui::Ui, name: &str, is_text: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
    let ext = split_ext(name).1.trim_start_matches('.').to_lowercase();
    let color = if is_text {
        Color32::from_rgb(255, 159, 10)
    } else {
        match ext.as_str() {
            "jpg" | "jpeg" | "png" | "heic" | "gif" | "webp" => GREEN,
            "mov" | "mp4" | "m4v" => Color32::from_rgb(175, 82, 222),
            "pdf" => RED,
            _ => BLUE,
        }
    };
    ui.painter().rect_filled(rect, CornerRadius::same(10), color);
    let label = if is_text {
        "TXT".to_string()
    } else if ext.is_empty() {
        "FILE".to_string()
    } else {
        ext.chars().take(4).collect::<String>().to_uppercase()
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.0),
        Color32::WHITE,
    );
}

#[cfg(windows)]
fn copy_files_to_clipboard(paths: &[PathBuf]) -> Result<(), String> {
    let _clip = clipboard_win::Clipboard::new_attempts(10).map_err(|e| e.to_string())?;
    clipboard_win::raw::empty().map_err(|e| e.to_string())?;
    let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    clipboard_win::raw::set_file_list(&list).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(not(windows))]
fn copy_files_to_clipboard(_paths: &[PathBuf]) -> Result<(), String> {
    Err("copying files is only supported on Windows".into())
}

#[cfg(windows)]
fn clipboard_files() -> Vec<PathBuf> {
    if !clipboard_win::is_format_avail(clipboard_win::formats::CF_HDROP) {
        return Vec::new();
    }
    clipboard_win::get_clipboard::<Vec<PathBuf>, _>(clipboard_win::formats::FileList).unwrap_or_default()
}

#[cfg(not(windows))]
fn clipboard_files() -> Vec<PathBuf> {
    Vec::new()
}

fn open_path(p: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(p).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(p).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(p).spawn();
    }
}

fn reveal_path(p: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", p.display()))
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(d) = p.parent() {
            open_path(d);
        }
    }
}

enum Action {
    Accept(u64),
    Decline(u64),
    Open(PathBuf),
    Reveal(PathBuf),
    Copy(String),
    Unshare(u64),
    ClearList,
    ToggleTheme,
    Select(u64),
    CopyItem(u64),
    SendText,
    NewCode,
    HideCode,
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx_owned = root.ctx().clone();
        let ctx = &ctx_owned;
        self.handle_screenshot(ctx);
        ctx.request_repaint_after(Duration::from_millis(1000));

        // Files dropped on the window get shared with the phone.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() {
            self.add_outgoing(dropped);
        }
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty());

        // Ctrl+C copies the picked received item; Ctrl+V shares the clipboard
        // with the iPhone. Not while typing in a text box.
        let typing = ctx.memory(|m| m.focused().is_some());
        let (copy_pressed, paste_text, paste_key, escape) = ctx.input(|i| {
            let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let paste = i.events.iter().find_map(|e| match e {
                egui::Event::Paste(t) => Some(t.clone()),
                _ => None,
            });
            let pk = i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. } if modifiers.command)
            });
            (copy, paste, pk, i.key_pressed(egui::Key::Escape))
        });
        if !typing {
            if copy_pressed {
                match self.selected {
                    Some(id) => self.copy_item(ctx, id),
                    None => self.toast("Click something under Received first, then press Ctrl+C"),
                }
            }
            if paste_text.is_some() || paste_key {
                self.paste(paste_text);
            }
            if escape {
                self.selected = None;
            }
        }

        // Something new arrived: flash the taskbar button.
        let (arrivals, snapshot) = {
            let s = self.shared.lock().unwrap();
            (
                s.arrivals,
                (
                    s.items.clone(),
                    s.active.clone(),
                    s.outgoing.clone(),
                    s.phones.clone(),
                    s.save_dir.clone(),
                    s.ask_first,
                    s.pc_name.clone(),
                ),
            )
        };
        if arrivals > self.seen_arrivals {
            self.seen_arrivals = arrivals;
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        }
        let (items, active, outgoing, phones, save_dir, mut ask_first, pc_name) = snapshot;
        let mut actions: Vec<Action> = Vec::new();

        // ---------- top bar ----------
        let logo = self
            .logo
            .get_or_insert_with(|| {
                let icon = app_icon();
                let img = egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                );
                ctx.load_texture("logo", img, egui::TextureOptions::LINEAR)
            })
            .clone();
        egui::Panel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(card_fill())
                    .inner_margin(Margin::symmetric(20, 12))
                    .stroke(Stroke::new(1.0, line())),
            )
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Image::new(&logo)
                            .fit_to_exact_size(Vec2::splat(34.0))
                            .corner_radius(CornerRadius::same(9)),
                    );
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new("Budget Air Drop").size(18.0).strong());
                        ui.label(
                            RichText::new(format!(
                                "iPhone to {pc_name}, over your Wi-Fi{}",
                                if is_portable() { " · portable" } else { "" }
                            ))
                                .size(12.0)
                                .color(sub()),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (text, color) = match &self.server_error {
                            Some(_) => ("Not receiving".to_string(), RED),
                            None => ("Ready to receive".to_string(), GREEN),
                        };
                        egui::Frame::new()
                            .fill(color.gamma_multiply(0.12))
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                // right-to-left: the first item ends up on the right
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(text).color(color).strong().size(13.0));
                                    let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                                    ui.painter().circle_filled(r.center(), 4.0, color);
                                });
                            });
                        ui.add_space(6.0);
                        let label = if dark() { "Light mode" } else { "Dark mode" };
                        if ui.button(label).on_hover_text("Also changes the iPhone page").clicked() {
                            actions.push(Action::ToggleTheme);
                        }
                    });
                });
            });

        // ---------- left: QR code ----------
        egui::Panel::left("connect")
            .exact_size(330.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(bg()).inner_margin(Margin::same(16)))
            .show(root, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, "Connect your iPhone");
                        ui.label("Open the Camera on your iPhone and point it at this code. Tap the link that appears.");
                        ui.add_space(6.0);
                        let tex = self.qr_texture(ctx);
                        ui.vertical_centered(|ui| {
                            ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::splat(230.0)));
                        });
                        ui.add_space(4.0);
                        let url = self.url();
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new(&url).monospace().size(11.5).color(sub()));
                            if ui.button("Copy link").clicked() {
                                actions.push(Action::Copy(url.clone()));
                            }
                        });
                        if self.networks.len() > 1 {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Network").color(sub()));
                                let current = &self.networks[self.network];
                                egui::ComboBox::from_id_salt("net")
                                    .width(190.0)
                                    .selected_text(format!("{} ({})", current.0, current.1))
                                    .show_ui(ui, |ui| {
                                        for (i, (name, ip)) in self.networks.iter().enumerate() {
                                            ui.selectable_value(&mut self.network, i, format!("{name} ({ip})"));
                                        }
                                    });
                            });
                        }

                        // ---- no camera: type an address and a code ----
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);
                        let code = self.shared.lock().unwrap().join_code.clone();
                        match code {
                            None => {
                                ui.vertical_centered(|ui| {
                                    if ui
                                        .button("No camera? Use a code")
                                        .on_hover_text("For PCs, laptops and tablets on the same network")
                                        .clicked()
                                    {
                                        actions.push(Action::NewCode);
                                    }
                                });
                            }
                            Some(c) => {
                                let ip = self.networks[self.network.min(self.networks.len() - 1)].1;
                                let address = format!("{ip}:{}", self.port);
                                ui.label(RichText::new("On the other device, open a web browser and type this address:").size(13.0));
                                ui.add_space(4.0);
                                ui.vertical_centered(|ui| {
                                    let r = ui
                                        .add(
                                            egui::Label::new(RichText::new(&address).monospace().size(17.0).strong())
                                                .sense(egui::Sense::click()),
                                        )
                                        .on_hover_text("Click to copy");
                                    if r.clicked() {
                                        actions.push(Action::Copy(format!("http://{address}")));
                                    }
                                });
                                ui.add_space(6.0);
                                ui.label(RichText::new("Then enter this code:").size(13.0));
                                ui.add_space(2.0);
                                ui.vertical_centered(|ui| {
                                    if c.usable() {
                                        egui::Frame::new()
                                            .fill(soft())
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(Margin::symmetric(18, 6))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(c.spaced())
                                                        .font(FontId::monospace(32.0))
                                                        .strong()
                                                        .color(BLUE),
                                                );
                                            });
                                        let left = c.left_secs();
                                        let tries = CODE_MAX_WRONG - c.wrong;
                                        let mut note = format!("Works for {}:{:02} more", left / 60, left % 60);
                                        if c.wrong > 0 {
                                            note.push_str(&format!(" · {} wrong tries left", tries));
                                        }
                                        ui.label(RichText::new(note).size(12.0).color(sub()));
                                    } else {
                                        let why = if c.wrong >= CODE_MAX_WRONG {
                                            "Too many wrong tries, so this code stopped working."
                                        } else {
                                            "This code has run out."
                                        };
                                        ui.label(RichText::new(why).color(RED));
                                    }
                                    ui.horizontal(|ui| {
                                        let w = 92.0 * 2.0 + ui.spacing().item_spacing.x;
                                        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                                        if ui.add_sized([92.0, 24.0], egui::Button::new("New code")).clicked() {
                                            actions.push(Action::NewCode);
                                        }
                                        if ui.add_sized([92.0, 24.0], egui::Button::new("Hide")).clicked() {
                                            actions.push(Action::HideCode);
                                        }
                                    });
                                });
                                ctx.request_repaint_after(Duration::from_millis(500));
                            }
                        }
                    });

                    ui.add_space(10.0);
                    card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, "Nearby");
                        let live: Vec<(&String, &Phone)> = phones
                            .iter()
                            .filter(|(_, p)| p.last_seen.elapsed() < Duration::from_secs(8))
                            .collect();
                        if live.is_empty() {
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                                ui.painter().circle_stroke(r.center(), 4.0, Stroke::new(1.5, sub()));
                                ui.label(RichText::new("Waiting for your iPhone…").color(sub()));
                            });
                        } else {
                            for (ip, p) in live {
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                                    ui.painter().circle_filled(r.center(), 4.0, GREEN);
                                    ui.label(RichText::new(&p.device).strong());
                                    ui.label(RichText::new(format!("{ip} · connected")).color(sub()).size(12.0));
                                });
                            }
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, line());
                            ui.label(RichText::new("Bluetooth: off").color(sub()));
                        });
                        ui.label(
                            RichText::new(
                                "iPhones only send files to Windows over Bluetooth with an extra iPhone app, so Budget Air Drop uses your Wi-Fi. Keep both on the same network.",
                            )
                            .size(12.0)
                            .color(sub()),
                        );
                    });

                    ui.add_space(10.0);
                    card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, "Saving");
                        ui.label(RichText::new(save_dir.display().to_string()).size(12.5));
                        ui.horizontal(|ui| {
                            if ui.button("Change…").clicked() {
                                if let Some(dir) = rfd::FileDialog::new().set_directory(&save_dir).pick_folder() {
                                    self.shared.lock().unwrap().save_dir = dir;
                                    self.save_settings();
                                }
                            }
                            if ui.button("Open folder").clicked() {
                                let _ = std::fs::create_dir_all(&save_dir);
                                actions.push(Action::Open(save_dir.clone()));
                            }
                        });
                        if ui.checkbox(&mut ask_first, "Ask me before saving each file").changed() {
                            self.shared.lock().unwrap().ask_first = ask_first;
                            self.save_settings();
                        }
                        ui.add_space(2.0);
                        if ui
                            .add(egui::Label::new(RichText::new(if self.show_help { "Hide help" } else { "iPhone can't open the page?" }).color(BLUE).size(12.5)).sense(egui::Sense::click()))
                            .clicked()
                        {
                            self.show_help = !self.show_help;
                        }
                        if self.show_help {
                            ui.label(RichText::new(
                                "• Put the PC and iPhone on the same Wi-Fi (not a guest network).\n\
                                 • If Windows asked about the firewall, choose Allow for private networks.\n\
                                 • Try another network in the list above if the PC has several.\n\
                                 • Keep this window open while sending.",
                            ).size(12.5).color(sub()));
                        }
                        if let Some(e) = &self.server_error {
                            ui.colored_label(RED, format!("Couldn't start receiving: {e}"));
                        }
                    });
                });
            });

        // ---------- right: send to iPhone ----------
        egui::Panel::right("send")
            .exact_size(320.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(bg()).inner_margin(Margin::same(16)))
            .show(root, |ui| {
                card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(ui.available_height() - 2.0);
                    section_title(ui, "Send to iPhone");
                    let zone_color = if hovering_files { BLUE } else { line() };
                    egui::Frame::new()
                        .fill(if hovering_files { soft() } else { zone() })
                        .stroke(Stroke::new(1.5, zone_color))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new("Drop files here").size(16.0).strong());
                                ui.label(RichText::new("They show up on the iPhone page under “From the PC”.").size(12.5).color(sub()));
                                ui.add_space(4.0);
                                if primary_button(ui, "Add files…").clicked() {
                                    if let Some(files) = rfd::FileDialog::new().pick_files() {
                                        self.add_outgoing(files);
                                    }
                                }
                            });
                        });
                    ui.add_space(8.0);
                    ui.label(RichText::new("Send text or a link").size(12.5).color(sub()));
                    ui.horizontal(|ui| {
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut self.send_text)
                                .hint_text("Type or paste…")
                                .desired_width(ui.available_width() - 64.0),
                        );
                        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if (ui.button("Send").clicked() || enter) && !self.send_text.trim().is_empty() {
                            actions.push(Action::SendText);
                        }
                    });
                    ui.label(
                        RichText::new("Tip: press Ctrl+V anywhere in this window to send what you copied.")
                            .size(11.5)
                            .color(sub()),
                    );
                    ui.add_space(4.0);
                    if outgoing.is_empty() {
                        ui.label(RichText::new("Nothing shared yet.").color(sub()));
                    }
                    egui::ScrollArea::vertical().id_salt("out").show(ui, |ui| {
                        for o in outgoing.iter().rev() {
                            ui.horizontal(|ui| {
                                file_badge(ui, &o.name, o.text.is_some());
                                ui.vertical(|ui| {
                                    ui.set_width(ui.available_width() - 34.0);
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    if let Some(t) = &o.text {
                                        ui.add(egui::Label::new(RichText::new(t).strong()).truncate());
                                        ui.label(RichText::new("text · shows on the iPhone page").size(12.0).color(sub()));
                                        return;
                                    }
                                    ui.add(egui::Label::new(RichText::new(&o.name).strong()).truncate());
                                    let dl = match o.downloads {
                                        0 => "not downloaded yet".to_string(),
                                        1 => "downloaded once".to_string(),
                                        n => format!("downloaded {n}×"),
                                    };
                                    ui.label(RichText::new(format!("{} · {dl}", human_size(o.size))).size(12.0).color(sub()));
                                });
                                if ui.small_button("✕").on_hover_text("Stop sharing").clicked() {
                                    actions.push(Action::Unshare(o.id));
                                }
                            });
                            ui.add_space(2.0);
                        }
                    });
                });
            });

        // ---------- middle: received ----------
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(bg()).inner_margin(Margin::symmetric(4, 16)))
            .show(root, |ui| {
                card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(ui.available_height() - 2.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Received").size(20.0).strong());
                        let n = items.iter().filter(|i| i.status != Status::Declined).count();
                        if n > 0 {
                            ui.label(RichText::new(format!("{n}")).color(sub()));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !items.is_empty() && ui.button("Clear list").on_hover_text("Files stay in the folder").clicked() {
                                actions.push(Action::ClearList);
                            }
                        });
                    });
                    ui.add_space(6.0);

                    if items.is_empty() && active.is_empty() {
                        ui.add_space(60.0);
                        ui.vertical_centered(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(84.0, 84.0), egui::Sense::hover());
                            ui.painter().circle_filled(r.center(), 42.0, soft());
                            let c = r.center();
                            let st = Stroke::new(4.0, BLUE);
                            ui.painter().line_segment([c + Vec2::new(0.0, -20.0), c + Vec2::new(0.0, 16.0)], st);
                            ui.painter().line_segment([c + Vec2::new(-13.0, 4.0), c + Vec2::new(0.0, 16.0)], st);
                            ui.painter().line_segment([c + Vec2::new(13.0, 4.0), c + Vec2::new(0.0, 16.0)], st);
                            ui.add_space(12.0);
                            ui.label(RichText::new("Nothing received yet").size(18.0).strong());
                            ui.label(RichText::new("Scan the code with your iPhone, then tap “Choose photos or files”.").color(sub()));
                            ui.label(RichText::new("Photos, videos, documents and text all land here.").color(sub()));
                        });
                        return;
                    }

                    egui::ScrollArea::vertical().id_salt("in").show(ui, |ui| {
                        for a in &active {
                            ui.horizontal(|ui| {
                                file_badge(ui, &a.name, false);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 3.0;
                                    ui.add(egui::Label::new(RichText::new(&a.name).strong()).truncate());
                                    let frac = if a.total > 0 { a.received as f32 / a.total as f32 } else { 0.0 };
                                    ui.add(egui::ProgressBar::new(frac).desired_height(6.0).fill(BLUE));
                                    ui.label(RichText::new(format!(
                                        "Receiving from {} · {} of {}",
                                        a.from,
                                        human_size(a.received),
                                        human_size(a.total)
                                    )).size(12.0).color(sub()));
                                });
                            });
                            ui.separator();
                        }
                        for it in &items {
                            if it.status == Status::Declined {
                                continue;
                            }
                            let is_selected = self.selected == Some(it.id);
                            let row = ui.scope_builder(
                                egui::UiBuilder::new().sense(egui::Sense::click()),
                                |ui| {
                            egui::Frame::new()
                                .fill(if is_selected { selected_fill() } else { Color32::TRANSPARENT })
                                .stroke(Stroke::new(1.0, if is_selected { BLUE } else { Color32::TRANSPARENT }))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(6))
                                .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let is_text = matches!(it.content, Content::Text(_));
                                file_badge(ui, &it.name, is_text);
                                let buttons_w = 290.0;
                                ui.vertical(|ui| {
                                    ui.set_width((ui.available_width() - buttons_w).max(120.0));
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    match &it.content {
                                        Content::File { size, .. } => {
                                            ui.add(egui::Label::new(RichText::new(&it.name).strong()).truncate());
                                            let state = match it.status {
                                                Status::Pending => " · waiting for you",
                                                _ => "",
                                            };
                                            ui.label(RichText::new(format!(
                                                "{} · from {} · {}{state}",
                                                human_size(*size),
                                                it.from,
                                                ago(it.when)
                                            )).size(12.0).color(sub()));
                                        }
                                        Content::Text(t) => {
                                            ui.add(egui::Label::new(RichText::new(t)).wrap());
                                            ui.label(RichText::new(format!("{} from {} · {}", it.name, it.from, ago(it.when))).size(12.0).color(sub()));
                                        }
                                    }
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    match (&it.content, &it.status) {
                                        (Content::File { .. }, Status::Pending) => {
                                            if ui.button("Decline").clicked() {
                                                actions.push(Action::Decline(it.id));
                                            }
                                            if primary_button(ui, "Save").clicked() {
                                                actions.push(Action::Accept(it.id));
                                            }
                                        }
                                        (Content::File { path, .. }, _) => {
                                            if ui.button("Show in folder").clicked() {
                                                actions.push(Action::Reveal(path.clone()));
                                            }
                                            if ui.button("Copy").on_hover_text("Copy the file (Ctrl+C), then paste it anywhere").clicked() {
                                                actions.push(Action::CopyItem(it.id));
                                            }
                                            if primary_button(ui, "Open").clicked() {
                                                actions.push(Action::Open(path.clone()));
                                            }
                                        }
                                        (Content::Text(t), _) => {
                                            if t.starts_with("http://") || t.starts_with("https://") {
                                                if ui.button("Open link").clicked() {
                                                    ctx.open_url(egui::OpenUrl::new_tab(t.clone()));
                                                }
                                            }
                                            if primary_button(ui, "Copy").clicked() {
                                                actions.push(Action::Copy(t.clone()));
                                            }
                                        }
                                    }
                                });
                            });
                                });
                                },
                            );
                            let r = row.response;
                            if r.clicked() {
                                actions.push(Action::Select(it.id));
                            }
                            if r.double_clicked() {
                                if let Content::File { path, .. } = &it.content {
                                    if it.status == Status::Saved {
                                        actions.push(Action::Open(path.clone()));
                                    }
                                }
                            }
                            r.on_hover_text("Click to pick, Ctrl+C to copy, double-click to open");
                            ui.add_space(2.0);
                        }
                    });
                });
            });

        // ---------- toast ----------
        if let Some((msg, at)) = &self.toast {
            if at.elapsed() < Duration::from_millis(2500) {
                egui::Area::new(egui::Id::new("toast"))
                    .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -24.0))
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(Color32::from_rgb(44, 44, 46))
                            .corner_radius(CornerRadius::same(16))
                            .inner_margin(Margin::symmetric(16, 8))
                            .show(ui, |ui| {
                                ui.label(RichText::new(msg).color(Color32::WHITE));
                            });
                    });
                ctx.request_repaint_after(Duration::from_millis(200));
            } else {
                self.toast = None;
            }
        }

        // ---------- apply clicks ----------
        for a in actions {
            match a {
                Action::Open(p) => open_path(&p),
                Action::Reveal(p) => reveal_path(&p),
                Action::Copy(t) => {
                    ctx.copy_text(t);
                    self.toast("Copied");
                }
                Action::Unshare(id) => self.shared.lock().unwrap().outgoing.retain(|o| o.id != id),
                Action::ClearList => {
                    self.selected = None;
                    self.shared.lock().unwrap().items.clear()
                }
                Action::ToggleTheme => {
                    let now = !dark();
                    DARK.store(now, std::sync::atomic::Ordering::Relaxed);
                    self.shared.lock().unwrap().dark = now;
                    setup_style(ctx);
                    self.save_settings();
                }
                Action::Select(id) => self.selected = Some(id),
                Action::NewCode => self.shared.lock().unwrap().join_code = Some(JoinCode::new()),
                Action::HideCode => self.shared.lock().unwrap().join_code = None,
                Action::CopyItem(id) => {
                    self.selected = Some(id);
                    self.copy_item(ctx, id);
                }
                Action::SendText => {
                    let t = std::mem::take(&mut self.send_text);
                    self.add_outgoing_text(&t);
                }
                Action::Accept(id) => {
                    let mut msg = None;
                    {
                        let mut s = self.shared.lock().unwrap();
                        let dir = s.save_dir.clone();
                        let _ = std::fs::create_dir_all(&dir);
                        if let Some(it) = s.items.iter_mut().find(|i| i.id == id) {
                            if let Content::File { path, .. } = &mut it.content {
                                let dest = unique_path(&dir, &it.name);
                                match move_file(path, &dest) {
                                    Ok(()) => {
                                        *path = dest;
                                        it.status = Status::Saved;
                                        msg = Some(format!("Saved {}", it.name));
                                    }
                                    Err(e) => msg = Some(format!("Couldn't save: {e}")),
                                }
                            }
                        }
                    }
                    if let Some(m) = msg {
                        self.toast(m);
                    }
                }
                Action::Decline(id) => {
                    let mut s = self.shared.lock().unwrap();
                    if let Some(it) = s.items.iter_mut().find(|i| i.id == id) {
                        if let Content::File { path, .. } = &it.content {
                            let _ = std::fs::remove_file(path);
                        }
                        it.status = Status::Declined;
                    }
                }
            }
        }
    }
}
