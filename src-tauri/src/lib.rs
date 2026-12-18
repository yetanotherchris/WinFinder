mod cli;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, UNIX_EPOCH};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

const TRACKED_PANELS: &[&str] = &["recents", "desktop", "documents", "downloads", "home"];
const MAX_FAVORITES: usize = 10;
const MAX_SHOW_HIDDEN_PATHS: usize = 500;

fn is_custom_favorite_panel(panel_id: &str) -> bool {
    panel_id
        .strip_prefix("fav:")
        .map(|p| {
            let trimmed = p.trim();
            !trimmed.is_empty() && !trimmed.starts_with("virtual://")
        })
        .unwrap_or(false)
}

fn is_tracked_panel(panel_id: &str) -> bool {
    TRACKED_PANELS.contains(&panel_id) || is_custom_favorite_panel(panel_id)
}

fn normalize_path_key(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed.trim_end_matches(|c| c == '/' || c == '\\');
    let canonical = if stripped.is_empty() {
        trimmed.to_string()
    } else if stripped.len() == 2 && stripped.as_bytes()[1] == b':' {
        format!("{}\\", stripped)
    } else {
        stripped.to_string()
    };

    #[cfg(target_os = "windows")]
    {
        canonical.to_lowercase()
    }

    #[cfg(not(target_os = "windows"))]
    {
        canonical
    }
}

fn normalize_for_subtree_check(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("virtual://") {
        return trimmed.to_lowercase();
    }
    let slashed = trimmed.replace('\\', "/");
    let stripped = slashed.trim_end_matches('/');
    let canonical = if stripped.is_empty() {
        "/".to_string()
    } else if stripped.len() == 2 && stripped.as_bytes()[1] == b':' {
        format!("{}/", stripped)
    } else {
        stripped.to_string()
    };

    #[cfg(target_os = "windows")]
    {
        canonical.to_lowercase()
    }

    #[cfg(not(target_os = "windows"))]
    {
        canonical
    }
}

fn is_path_within_root(path: &str, root: &str) -> bool {
    let norm_path = normalize_for_subtree_check(path);
    let norm_root = normalize_for_subtree_check(root);
    if norm_path.is_empty() || norm_root.is_empty() {
        return false;
    }
    if norm_root.starts_with("virtual://") {
        return norm_path == norm_root;
    }
    if norm_path == norm_root {
        return true;
    }
    if norm_root.ends_with('/') {
        norm_path.starts_with(&norm_root)
    } else {
        norm_path.starts_with(&norm_root)
            && norm_path.as_bytes().get(norm_root.len()) == Some(&b'/')
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteFolder {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowState {
    pub width: u32,
    pub height: u32,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 1040,
            height: 660,
            x: None,
            y: None,
            maximized: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PersistedSortConfig {
    pub field: String,
    pub direction: String,
    pub folders_first: bool,
}

impl Default for PersistedSortConfig {
    fn default() -> Self {
        Self {
            field: "name".to_string(),
            direction: "asc".to_string(),
            folders_first: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PanelState {
    pub view_mode: String,
    pub sort: PersistedSortConfig,
    pub last_path: Option<String>,
    pub expanded_paths: Vec<String>,
    pub column_paths: Vec<String>,
}

impl Default for PanelState {
    fn default() -> Self {
        Self {
            view_mode: "icons".to_string(),
            sort: PersistedSortConfig::default(),
            last_path: None,
            expanded_paths: Vec::new(),
            column_paths: Vec::new(),
        }
    }
}

fn default_theme() -> String {
    "light".to_string()
}

fn sanitize_theme(theme: &str) -> String {
    if theme.eq_ignore_ascii_case("dark") {
        "dark".to_string()
    } else {
        "light".to_string()
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct SidebarVisibilitySettings {
    #[serde(default = "default_true")]
    pub recents: bool,
    #[serde(default = "default_true")]
    pub applications: bool,
    #[serde(default = "default_true")]
    pub desktop: bool,
    #[serde(default = "default_true")]
    pub documents: bool,
    #[serde(default = "default_true")]
    pub downloads: bool,
    #[serde(default = "default_true")]
    pub home: bool,
    #[serde(default = "default_true")]
    pub drives: bool,
    #[serde(default = "default_true")]
    pub network: bool,
    #[serde(default = "default_true")]
    pub trash: bool,
}

impl Default for SidebarVisibilitySettings {
    fn default() -> Self {
        Self {
            recents: true,
            applications: true,
            desktop: true,
            documents: true,
            downloads: true,
            home: true,
            drives: true,
            network: true,
            trash: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub use_windows_window_controls: bool,
    pub sidebar_visibility: SidebarVisibilitySettings,
    pub use_everything_cli: Option<bool>,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default)]
    pub use_beige_app_icon: bool,
    #[serde(default)]
    pub keep_running_in_background: bool,
    #[serde(default)]
    pub launch_on_startup: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            use_windows_window_controls: false,
            sidebar_visibility: SidebarVisibilitySettings::default(),
            use_everything_cli: None,
            theme: default_theme(),
            use_beige_app_icon: false,
            keep_running_in_background: false,
            launch_on_startup: false,
        }
    }
}

const APP_ICON_PNG: &[u8] = include_bytes!("../icons/128x128@2x.png");

fn decode_png_rgba(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("Failed to decode app icon PNG: {}", e))?;
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(256 * 256 * 4)];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("Failed to read app icon PNG frame: {}", e))?;
    let raw = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in raw.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        _ => return Err("Unsupported app icon PNG color type".to_string()),
    };
    Ok((rgba, info.width, info.height))
}

fn recolor_icon_to_explorer_beige(rgba: &mut [u8], width: u32, height: u32) {
    let w_denom = width.saturating_sub(1).max(1) as f32;
    let h_denom = height.saturating_sub(1).max(1) as f32;
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            let r = rgba[idx] as f32;
            let g = rgba[idx + 1] as f32;
            let b = rgba[idx + 2] as f32;
            let a = rgba[idx + 3] as f32;
            if a <= 12.0 {
                continue;
            }
            let lum = 0.299 * r + 0.587 * g + 0.114 * b;
            let is_square_region = (b > r + 15.0) || (lum > 170.0);
            if !is_square_region {
                continue;
            }
            let t = ((x as f32 / w_denom) * 0.55 + (y as f32 / h_denom) * 0.45).clamp(0.0, 1.0);
            // Windows 11 File Explorer yellow/beige gradient (#FFD55C -> #FABE1C)
            let beige_r = 255.0 * (1.0 - t) + 250.0 * t;
            let beige_g = 213.0 * (1.0 - t) + 190.0 * t;
            let beige_b = 92.0 * (1.0 - t) + 28.0 * t;

            let expected_blue_r = 98.0 * (1.0 - t) + 12.0 * t;
            let mut white_mix = ((r - expected_blue_r - 12.0) / (255.0 - expected_blue_r - 12.0))
                .clamp(0.0, 1.0);
            if a <= 40.0 || lum <= 110.0 {
                white_mix = 0.0;
            }
            white_mix = ((white_mix - 0.06) / 0.88).clamp(0.0, 1.0);

            let expected_blue_g = 205.0 * (1.0 - t) + 122.0 * t;
            let mut shadow_darken = ((expected_blue_g - g) / 140.0).clamp(0.0, 0.22);
            if a <= 200.0 || white_mix >= 0.05 || b <= r + 40.0 {
                shadow_darken = 0.0;
            }

            let black_val = 22.0f32;
            let sq_r = beige_r * (1.0 - shadow_darken * 0.6);
            let sq_g = beige_g * (1.0 - shadow_darken * 0.6);
            let sq_b = beige_b * (1.0 - shadow_darken * 0.6);

            rgba[idx] = (sq_r * (1.0 - white_mix) + black_val * white_mix).clamp(0.0, 255.0) as u8;
            rgba[idx + 1] =
                (sq_g * (1.0 - white_mix) + black_val * white_mix).clamp(0.0, 255.0) as u8;
            rgba[idx + 2] =
                (sq_b * (1.0 - white_mix) + black_val * white_mix).clamp(0.0, 255.0) as u8;
        }
    }
}

fn encode_rgba_to_ico(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("Failed to write ICO PNG header: {}", e))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| format!("Failed to encode ICO PNG data: {}", e))?;
    }

    let png_len = u32::try_from(png_bytes.len())
        .map_err(|_| "Encoded ICO PNG exceeds u32 length".to_string())?;
    let ico_w: u8 = if width >= 256 { 0 } else { width as u8 };
    let ico_h: u8 = if height >= 256 { 0 } else { height as u8 };

    let mut ico = Vec::with_capacity(22 + png_bytes.len());
    // ICONDIR (6 bytes): reserved=0, type=1 (ICO), count=1
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    // ICONDIRENTRY (16 bytes)
    ico.push(ico_w);
    ico.push(ico_h);
    ico.push(0); // color count
    ico.push(0); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // color planes
    ico.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    ico.extend_from_slice(&png_len.to_le_bytes()); // image data size
    ico.extend_from_slice(&22u32.to_le_bytes()); // image data offset (6 + 16)
    ico.extend_from_slice(&png_bytes);
    Ok(ico)
}

#[cfg(target_os = "windows")]
fn write_beige_icon_ico(rgba: &[u8], width: u32, height: u32) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let dir = home.join(".winfinder");
    if dir.is_file() {
        let _ = fs::remove_file(&dir);
    }
    fs::create_dir_all(&dir).ok()?;
    let ico_path = dir.join("app-icon-beige.ico");
    let ico_bytes = encode_rgba_to_ico(rgba, width, height).ok()?;
    let tmp_path = dir.join("app-icon-beige.ico.tmp");
    if fs::write(&tmp_path, &ico_bytes).is_ok() {
        if fs::rename(&tmp_path, &ico_path).is_ok() {
            return Some(ico_path);
        }
        let _ = fs::remove_file(&tmp_path);
    }
    fs::write(&ico_path, ico_bytes).ok()?;
    Some(ico_path)
}

fn build_app_icon_image(use_beige: bool) -> Option<tauri::image::Image<'static>> {
    let (mut rgba, width, height) = decode_png_rgba(APP_ICON_PNG).ok()?;
    if use_beige {
        recolor_icon_to_explorer_beige(&mut rgba, width, height);
    }
    Some(tauri::image::Image::new_owned(rgba, width, height))
}

const TRAY_ID: &str = "winfinder-tray";

fn reveal_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let was_hidden = !window.is_visible().unwrap_or(true);
        if window.is_minimized().unwrap_or(false) {
            let _ = window.unminimize();
        }
        let _ = window.show();
        let _ = window.set_focus();
        if was_hidden {
            let _ = app.emit("window-revealed", ());
        }
    }
}

fn exit_application(app: &tauri::AppHandle) {
    let quit_flag = app.state::<AppQuitFlag>();
    quit_flag.0.store(true, Ordering::Release);
    let store = app.state::<Arc<AppStateStore>>();
    if let Some(window) = app.get_webview_window("main") {
        capture_window_bounds(&window, &store);
    }
    store.save_now();
    let watcher = app.state::<Arc<DirWatcherManager>>();
    watcher.stop();
    let _ = app.remove_tray_by_id(TRAY_ID);
    app.exit(0);
}

fn sync_tray_icon(app: &tauri::AppHandle, enabled: bool, use_beige: bool) {
    if !enabled {
        let _ = app.remove_tray_by_id(TRAY_ID);
        return;
    }

    if let Some(existing) = app.tray_by_id(TRAY_ID) {
        if let Some(icon) = build_app_icon_image(use_beige) {
            let _ = existing.set_icon(Some(icon));
        }
        return;
    }

    let Ok(open_item) = MenuItem::with_id(app, "tray_open", "Open WinFinder", true, None::<&str>)
    else {
        return;
    };
    let Ok(quit_item) = MenuItem::with_id(app, "tray_quit", "Quit WinFinder", true, None::<&str>)
    else {
        return;
    };
    let Ok(menu) = Menu::with_items(app, &[&open_item, &quit_item]) else {
        return;
    };

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("WinFinder")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray_open" => reveal_main_window(app),
            "tray_quit" => exit_application(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => {
                reveal_main_window(tray.app_handle());
            }
            _ => {}
        });

    if let Some(icon) = build_app_icon_image(use_beige) {
        builder = builder.icon(icon);
    } else if let Some(default_icon) = app.default_window_icon().cloned() {
        builder = builder.icon(default_icon);
    }

    let _ = builder.build(app);
}

fn resolve_startup_exe_path_from(exe: PathBuf) -> PathBuf {
    let cleaned = cli::strip_verbatim_prefix(exe);
    #[cfg(target_os = "windows")]
    {
        if let (Some(exe_name), Some(version_dir)) = (cleaned.file_name(), cleaned.parent()) {
            if let Some(app_dir) = version_dir.parent() {
                if app_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.eq_ignore_ascii_case("winfinder"))
                    .unwrap_or(false)
                {
                    if let Some(apps_dir) = app_dir.parent() {
                        if apps_dir
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| n.eq_ignore_ascii_case("apps"))
                            .unwrap_or(false)
                        {
                            let current_candidate = app_dir.join("current").join(exe_name);
                            if current_candidate.is_file() {
                                return current_candidate;
                            }
                        }
                    }
                }
            }
        }
    }
    cleaned
}

fn sync_launch_on_startup(enabled: bool) {
    #[cfg(target_os = "windows")]
    {
        let command_line = if enabled {
            std::env::current_exe().ok().map(|exe| {
                let resolved = resolve_startup_exe_path_from(exe);
                format!("\"{}\" {}", resolved.display(), cli::BACKGROUND_FLAG)
            })
        } else {
            None
        };
        win_shell::sync_launch_on_startup(enabled, command_line.as_deref());
    }

    #[cfg(target_os = "macos")]
    {
        let Some(home) = dirs::home_dir() else {
            return;
        };
        let agents_dir = home.join("Library").join("LaunchAgents");
        let plist_path = agents_dir.join("com.winfinder.app.plist");
        if !enabled {
            let _ = fs::remove_file(&plist_path);
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let resolved = resolve_startup_exe_path_from(exe);
        let escaped_exe = resolved
            .to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>Label</key>\n\
  <string>com.winfinder.app</string>\n\
  <key>ProgramArguments</key>\n\
  <array>\n\
    <string>{}</string>\n\
    <string>{}</string>\n\
  </array>\n\
  <key>RunAtLoad</key>\n\
  <true/>\n\
</dict>\n\
</plist>\n",
            escaped_exe,
            cli::BACKGROUND_FLAG
        );
        if fs::create_dir_all(&agents_dir).is_ok() {
            let _ = fs::write(&plist_path, plist);
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let Some(config_dir) = dirs::config_dir() else {
            return;
        };
        let autostart_dir = config_dir.join("autostart");
        let desktop_path = autostart_dir.join("winfinder.desktop");
        if !enabled {
            let _ = fs::remove_file(&desktop_path);
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let resolved = resolve_startup_exe_path_from(exe);
        let desktop = format!(
            "[Desktop Entry]\nType=Application\nName=WinFinder\nExec=\"{}\" {}\nX-GNOME-Autostart-enabled=true\n",
            resolved.display(),
            cli::BACKGROUND_FLAG
        );
        if fs::create_dir_all(&autostart_dir).is_ok() {
            let _ = fs::write(&desktop_path, desktop);
        }
    }
}

fn apply_app_icon(window: &tauri::WebviewWindow, use_beige: bool, sync_shortcuts: bool) {
    if let Ok((mut rgba, width, height)) = decode_png_rgba(APP_ICON_PNG) {
        if use_beige {
            recolor_icon_to_explorer_beige(&mut rgba, width, height);
        }
        #[cfg(target_os = "windows")]
        {
            let ico_path = if use_beige {
                write_beige_icon_ico(&rgba, width, height)
            } else {
                None
            };
            if let Ok(hwnd) = window.hwnd() {
                win_shell::sync_window_app_user_model_properties(
                    hwnd.0 as isize,
                    use_beige,
                    ico_path.as_deref(),
                );
            }
            if sync_shortcuts {
                win_shell::sync_windows_shortcuts_icon(use_beige, ico_path.as_deref());
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = sync_shortcuts;
        let icon = tauri::image::Image::new_owned(rgba, width, height);
        let _ = window.set_icon(icon);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PersistedAppState {
    pub window: Option<WindowState>,
    pub active_panel: String,
    pub panels: BTreeMap<String, PanelState>,
    pub custom_favorites: Vec<FavoriteFolder>,
    pub show_hidden_paths: Vec<String>,
    pub settings: AppSettings,
}

impl Default for PersistedAppState {
    fn default() -> Self {
        Self {
            window: None,
            active_panel: "home".to_string(),
            panels: BTreeMap::new(),
            custom_favorites: Vec::new(),
            show_hidden_paths: Vec::new(),
            settings: AppSettings::default(),
        }
    }
}

impl PersistedAppState {
    fn sanitize(&mut self) {
        // 1. Clean custom_favorites first so we know which fav:<path> panel keys are valid
        let mut seen = std::collections::HashSet::new();
        let mut fav_panel_by_key: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut cleaned = Vec::new();
        for fav in std::mem::take(&mut self.custom_favorites) {
            let trimmed_path = fav.path.trim().to_string();
            if trimmed_path.is_empty() || trimmed_path.starts_with("virtual://") {
                continue;
            }
            let key = normalize_path_key(&trimmed_path);
            if !seen.insert(key.clone()) {
                continue;
            }
            let name = if fav.name.trim().is_empty() {
                display_name_for_path(Path::new(&trimmed_path))
            } else {
                fav.name.trim().to_string()
            };
            fav_panel_by_key.insert(key, format!("fav:{}", trimmed_path));
            cleaned.push(FavoriteFolder {
                name,
                path: trimmed_path,
            });
            if cleaned.len() >= MAX_FAVORITES {
                break;
            }
        }
        self.custom_favorites = cleaned;

        // 2. Validate & canonicalize active_panel
        if let Some(fav_path) = self.active_panel.strip_prefix("fav:") {
            let key = normalize_path_key(fav_path);
            if let Some(canonical_panel) = fav_panel_by_key.get(&key) {
                self.active_panel = canonical_panel.clone();
            } else {
                self.active_panel = "home".to_string();
            }
        } else if !TRACKED_PANELS.contains(&self.active_panel.as_str()) {
            self.active_panel = "home".to_string();
        }

        // 3. Retain & canonicalize tracked panels (built-in + existing custom favorites)
        let mut sanitized_panels = BTreeMap::new();
        for (panel_key, mut panel) in std::mem::take(&mut self.panels) {
            let canonical_key = if let Some(fav_path) = panel_key.strip_prefix("fav:") {
                let key = normalize_path_key(fav_path);
                match fav_panel_by_key.get(&key) {
                    Some(canonical) => {
                        let root_path = &canonical[4..];
                        if let Some(last_path) = panel.last_path.as_deref() {
                            if !is_path_within_root(last_path, root_path) {
                                panel.last_path = Some(root_path.to_string());
                                panel.expanded_paths.clear();
                                panel.column_paths.clear();
                            }
                        }
                        canonical.clone()
                    }
                    None => continue,
                }
            } else if TRACKED_PANELS.contains(&panel_key.as_str()) {
                panel_key
            } else {
                continue;
            };

            if !matches!(
                panel.view_mode.as_str(),
                "icons" | "list" | "columns" | "gallery"
            ) {
                panel.view_mode = "icons".to_string();
            }
            if !matches!(
                panel.sort.field.as_str(),
                "name" | "kind" | "dateModified" | "size"
            ) {
                panel.sort.field = "name".to_string();
            }
            if !matches!(panel.sort.direction.as_str(), "asc" | "desc") {
                panel.sort.direction = "asc".to_string();
            }

            sanitized_panels.insert(canonical_key, panel);
        }
        self.panels = sanitized_panels;

        // 4. Clean & deduplicate show_hidden_paths (retaining most recent up to MAX_SHOW_HIDDEN_PATHS)
        let mut seen_hidden = std::collections::HashSet::new();
        let mut cleaned_hidden_rev = Vec::new();
        for raw_path in std::mem::take(&mut self.show_hidden_paths).into_iter().rev() {
            let trimmed = raw_path.trim().to_string();
            if trimmed.is_empty() || trimmed.starts_with("virtual://") {
                continue;
            }
            let key = normalize_path_key(&trimmed);
            if !seen_hidden.insert(key) {
                continue;
            }
            cleaned_hidden_rev.push(trimmed);
            if cleaned_hidden_rev.len() >= MAX_SHOW_HIDDEN_PATHS {
                break;
            }
        }
        cleaned_hidden_rev.reverse();
        self.show_hidden_paths = cleaned_hidden_rev;

        self.settings.theme = sanitize_theme(&self.settings.theme);
        if !self.settings.keep_running_in_background {
            self.settings.launch_on_startup = false;
        }
    }
}

fn config_file_path_for_home(home: &Path) -> PathBuf {
    home.join(".winfinder").join("config.json")
}

/// Migrates a legacy `~/.winfinder` regular file to `~/.winfinder/config.json`.
/// Returns `Some(state)` if a legacy file existed and parsed as valid `PersistedAppState`.
fn migrate_legacy_config_file(home: &Path) -> Option<PersistedAppState> {
    let legacy_path = home.join(".winfinder");
    if !legacy_path.is_file() {
        return None;
    }

    let raw = fs::read_to_string(&legacy_path).ok();
    let parsed = raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<PersistedAppState>(s).ok());

    let backup_path = home.join(".winfinder.legacy.tmp");
    let _ = fs::remove_file(&backup_path);
    if fs::rename(&legacy_path, &backup_path).is_err() {
        return parsed;
    }

    if fs::create_dir_all(&legacy_path).is_err() {
        // Roll back so the legacy file is not lost.
        let _ = fs::rename(&backup_path, &legacy_path);
        return parsed;
    }

    let target_path = config_file_path_for_home(home);
    if parsed.is_some() {
        if fs::rename(&backup_path, &target_path).is_err() {
            if let Some(raw_str) = raw {
                let _ = fs::write(&target_path, raw_str);
            }
            let _ = fs::remove_file(&backup_path);
        }
    } else {
        let _ = fs::remove_file(&backup_path);
    }

    parsed
}

struct AppStateStore {
    state_path: Option<PathBuf>,
    state: Mutex<PersistedAppState>,
    dirty: Mutex<bool>,
    dirty_cv: Condvar,
}

impl AppStateStore {
    fn from_home(home: Option<PathBuf>) -> Self {
        let (state_path, mut initial) = match home {
            Some(home_dir) => {
                let migrated = migrate_legacy_config_file(&home_dir);
                let config_path = config_file_path_for_home(&home_dir);
                let loaded = migrated
                    .or_else(|| {
                        fs::read_to_string(&config_path)
                            .ok()
                            .and_then(|raw| serde_json::from_str::<PersistedAppState>(&raw).ok())
                    })
                    .unwrap_or_default();
                (Some(config_path), loaded)
            }
            None => (None, PersistedAppState::default()),
        };
        initial.sanitize();

        Self {
            state_path,
            state: Mutex::new(initial),
            dirty: Mutex::new(false),
            dirty_cv: Condvar::new(),
        }
    }

    fn load() -> Arc<Self> {
        let store = Arc::new(Self::from_home(dirs::home_dir()));
        store.start_debounced_writer();
        store
    }

    fn start_debounced_writer(self: &Arc<Self>) {
        let store = Arc::clone(self);
        std::thread::spawn(move || {
            let flush_interval = Duration::from_secs(5);
            loop {
                let mut dirty = store.dirty.lock().unwrap();
                while !*dirty {
                    dirty = store.dirty_cv.wait(dirty).unwrap();
                }
                drop(dirty);

                // Batch dirty state changes and flush to ~/.winfinder/config.json every 5 seconds
                std::thread::sleep(flush_interval);

                let mut dirty = store.dirty.lock().unwrap();
                if *dirty {
                    *dirty = false;
                    drop(dirty);
                    store.save_now();
                }
            }
        });
    }

    fn schedule_save(&self) {
        let mut dirty = self.dirty.lock().unwrap();
        *dirty = true;
        self.dirty_cv.notify_one();
    }

    fn save_now(&self) {
        let Some(path) = &self.state_path else {
            return;
        };
        let snapshot = self.state.lock().unwrap().clone();
        let Ok(json) = serde_json::to_string_pretty(&snapshot) else {
            return;
        };
        if let Some(parent) = path.parent() {
            if parent.is_file() {
                let _ = fs::remove_file(parent);
            }
            if fs::create_dir_all(parent).is_err() {
                return;
            }
        }
        let tmp_path = path.with_file_name("config.json.tmp");
        if fs::write(&tmp_path, &json).is_ok() {
            if fs::rename(&tmp_path, path).is_ok() {
                return;
            }
            let _ = fs::remove_file(&tmp_path);
        }
        let _ = fs::write(path, json);
    }

    fn snapshot(&self) -> PersistedAppState {
        self.state.lock().unwrap().clone()
    }

    fn update_window_size(&self, width: u32, height: u32, maximized: bool) {
        let mut guard = self.state.lock().unwrap();
        let win = guard.window.get_or_insert_with(WindowState::default);
        win.maximized = maximized;
        if !maximized && width >= 200 && height >= 200 {
            win.width = width;
            win.height = height;
        }
        drop(guard);
        self.schedule_save();
    }

    fn update_window_position(&self, x: i32, y: i32) {
        let mut guard = self.state.lock().unwrap();
        let win = guard.window.get_or_insert_with(WindowState::default);
        win.x = Some(x);
        win.y = Some(y);
        drop(guard);
        self.schedule_save();
    }

    fn update_panels(&self, active_panel: String, panels: BTreeMap<String, PanelState>) {
        let mut guard = self.state.lock().unwrap();
        if is_tracked_panel(&active_panel) {
            guard.active_panel = active_panel;
        }
        guard.panels = panels
            .into_iter()
            .filter(|(k, _)| is_tracked_panel(k))
            .collect();
        guard.sanitize();
        drop(guard);
        self.schedule_save();
    }

    fn update_custom_favorites(&self, favorites: Vec<FavoriteFolder>) {
        let mut guard = self.state.lock().unwrap();
        guard.custom_favorites = favorites;
        guard.sanitize();
        drop(guard);
        self.save_now();
    }

    fn update_show_hidden_paths(&self, paths: Vec<String>) {
        let mut guard = self.state.lock().unwrap();
        guard.show_hidden_paths = paths;
        guard.sanitize();
        drop(guard);
        self.save_now();
    }

    fn update_settings(&self, mut settings: AppSettings) {
        settings.theme = sanitize_theme(&settings.theme);
        if !settings.keep_running_in_background {
            settings.launch_on_startup = false;
        }
        let mut guard = self.state.lock().unwrap();
        guard.settings = settings;
        drop(guard);
        self.save_now();
    }
}

fn is_rect_visible_on_monitors(
    window: &tauri::WebviewWindow,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> bool {
    let Ok(monitors) = window.available_monitors() else {
        return true;
    };
    if monitors.is_empty() {
        return true;
    }

    let win_right = x.saturating_add(width as i32);
    let win_bottom = y.saturating_add(height as i32);

    monitors.iter().any(|m| {
        let pos = m.position();
        let size = m.size();
        let mon_left = pos.x;
        let mon_top = pos.y;
        let mon_right = mon_left.saturating_add(size.width as i32);
        let mon_bottom = mon_top.saturating_add(size.height as i32);

        let overlap_x = win_right.min(mon_right) - x.max(mon_left);
        let overlap_y = win_bottom.min(mon_bottom) - y.max(mon_top);
        overlap_x >= 80 && overlap_y >= 60
    })
}

fn clamped_window_dimensions(state: &WindowState) -> (u32, u32) {
    (state.width.max(700), state.height.max(420))
}

fn restore_window_state(window: &tauri::WebviewWindow, state: &WindowState) {
    let (width, height) = clamped_window_dimensions(state);

    let positioned = match (state.x, state.y) {
        (Some(x), Some(y)) if is_rect_visible_on_monitors(window, x, y, width, height) => {
            // Move to the target monitor before sizing so cross-DPI WM_DPICHANGED
            // does not rescale the saved physical dimensions.
            let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(
                x, y,
            )));
            true
        }
        _ => false,
    };

    let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize::new(
        width, height,
    )));

    if !positioned {
        let _ = window.center();
    }

    if state.maximized {
        let _ = window.maximize();
    }
}

fn resolve_existing_dir(saved_path: Option<&str>, root_path: &str) -> String {
    if root_path.starts_with("virtual://") {
        return root_path.to_string();
    }

    if let Some(raw) = saved_path {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("virtual://")
            && is_path_within_root(trimmed, root_path)
        {
            let mut candidate = PathBuf::from(trimmed);
            loop {
                let candidate_str = candidate.to_string_lossy();
                if !is_path_within_root(&candidate_str, root_path) {
                    break;
                }
                if candidate.is_dir() {
                    return candidate_str.into_owned();
                }
                match candidate.parent() {
                    Some(parent) if parent != candidate.as_path() => {
                        candidate = parent.to_path_buf();
                    }
                    _ => break,
                }
            }
        }
    }

    let root = Path::new(root_path);
    if root.is_dir() {
        return root_path.to_string();
    }

    dirs::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_else(|| root_path.to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BreadcrumbItem {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    /// One of: "folder", "file", "app", "drive"
    pub entry_kind: String,
    pub extension: Option<String>,
    pub size: u64,
    pub modified_ms: Option<u64>,
    pub icon_data_url: Option<String>,
    pub is_locked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnlockDriveResult {
    pub unlocked: bool,
    pub cancelled: bool,
    pub drive_root: String,
    pub message: Option<String>,
}

/// Extracts a normalized Windows drive root (e.g. `D:\`) from a drive path or subfolder path.
fn extract_windows_drive_root(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix(r"\\.\"))
        .unwrap_or(trimmed);
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        if bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/' {
            let letter = (bytes[0] as char).to_ascii_uppercase();
            return Some(format!("{}:\\", letter));
        }
    }
    None
}

/// Returns `true` only when `std::fs::metadata(path)` definitively reports `ErrorKind::NotFound`.
/// Fails open (`false`) on `PermissionDenied` (e.g. `C:\Program Files\WindowsApps`) or any other I/O error.
fn local_target_is_missing(path: &Path) -> bool {
    matches!(fs::metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Returns `true` if `raw` is a local Windows drive path (e.g. `C:\foo` or `\\?\C:\foo`),
/// excluding UNC paths (`\\server\share`), UWP AUMIDs, and known-folder GUID prefixes.
fn is_local_windows_drive_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    let bytes = stripped.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

/// Parses a Windows `AppsFolder` known-folder GUID prefix of the form
/// `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}\relative\path` into `(guid_u128, relative_path)`.
fn parse_known_folder_guid_prefix(raw: &str) -> Option<(u128, &str)> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 40 || bytes[0] != b'{' || bytes[37] != b'}' {
        return None;
    }
    if bytes[38] != b'\\' && bytes[38] != b'/' {
        return None;
    }
    let guid_str = &trimmed[1..37];
    let gb = guid_str.as_bytes();
    if gb[8] != b'-' || gb[13] != b'-' || gb[18] != b'-' || gb[23] != b'-' {
        return None;
    }
    let mut hex = String::with_capacity(32);
    for (i, ch) in guid_str.chars().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            continue;
        }
        if !ch.is_ascii_hexdigit() {
            return None;
        }
        hex.push(ch);
    }
    let guid_u128 = u128::from_str_radix(&hex, 16).ok()?;
    let rel = trimmed[39..].trim_start_matches(|c| c == '\\' || c == '/');
    if rel.is_empty() {
        return None;
    }
    Some((guid_u128, rel))
}

const APPS_CACHE_VERSION: u32 = 2;

fn sort_app_entries(entries: &mut Vec<FileEntry>) {
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.path.cmp(&b.path))
    });
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppsDiskCache {
    version: u32,
    entries: Vec<FileEntry>,
}

fn apps_cache_file_path_for_home(home: &Path) -> PathBuf {
    home.join(".winfinder").join("applications-cache.json")
}

fn load_apps_disk_cache(path: &Path) -> Option<Vec<FileEntry>> {
    let raw = fs::read_to_string(path).ok()?;
    let cache: AppsDiskCache = serde_json::from_str(&raw).ok()?;
    if cache.version != APPS_CACHE_VERSION {
        return None;
    }
    let mut entries = cache.entries;
    sort_app_entries(&mut entries);
    Some(entries)
}

fn save_apps_disk_cache(path: &Path, entries: &[FileEntry]) {
    let payload = AppsDiskCache {
        version: APPS_CACHE_VERSION,
        entries: entries.to_vec(),
    };
    let Ok(json) = serde_json::to_string(&payload) else {
        return;
    };
    if let Some(parent) = path.parent() {
        if parent.is_file() {
            let _ = fs::remove_file(parent);
        }
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let tmp_path = path.with_file_name("applications-cache.json.tmp");
    if fs::write(&tmp_path, &json).is_ok() {
        if fs::rename(&tmp_path, path).is_ok() {
            return;
        }
        let _ = fs::remove_file(&tmp_path);
    }
    let _ = fs::write(path, json);
}

enum AppsLoadState {
    Loading,
    Ready(Vec<FileEntry>),
    Failed(String),
}

struct AppsCache {
    cache_path: Option<PathBuf>,
    state: Mutex<AppsLoadState>,
    ready: Condvar,
}

impl AppsCache {
    fn from_home(home: Option<PathBuf>) -> Arc<Self> {
        let cache_path = home.map(|h| apps_cache_file_path_for_home(&h));
        let initial_state = cache_path
            .as_deref()
            .and_then(load_apps_disk_cache)
            .map(AppsLoadState::Ready)
            .unwrap_or(AppsLoadState::Loading);

        Arc::new(Self {
            cache_path,
            state: Mutex::new(initial_state),
            ready: Condvar::new(),
        })
    }

    fn new() -> Arc<Self> {
        Self::from_home(dirs::home_dir())
    }

    fn apply_refresh_result(&self, result: Result<Vec<FileEntry>, String>) -> bool {
        let mut guard = self.state.lock().unwrap();
        let (should_save, should_emit, entries_to_save) = match result {
            Ok(fresh_entries) => {
                let (had_cached, changed) = match &*guard {
                    AppsLoadState::Ready(prev) => (true, *prev != fresh_entries),
                    AppsLoadState::Loading | AppsLoadState::Failed(_) => (false, true),
                };
                *guard = AppsLoadState::Ready(fresh_entries.clone());
                self.ready.notify_all();
                let should_save = !had_cached || changed;
                let should_emit = changed;
                (
                    should_save,
                    should_emit,
                    if should_save {
                        Some(fresh_entries)
                    } else {
                        None
                    },
                )
            }
            Err(err) => {
                if !matches!(*guard, AppsLoadState::Ready(_)) {
                    *guard = AppsLoadState::Failed(err);
                }
                self.ready.notify_all();
                (false, false, None)
            }
        };
        drop(guard);

        if should_save {
            if let (Some(path), Some(entries)) =
                (self.cache_path.as_deref(), entries_to_save.as_deref())
            {
                save_apps_disk_cache(path, entries);
            }
        }
        should_emit
    }

    fn start_preload(self: &Arc<Self>, app_handle: Option<tauri::AppHandle>) {
        let cache = Arc::clone(self);
        std::thread::spawn(move || {
            let result = load_applications_entries();
            let should_emit = cache.apply_refresh_result(result);
            if should_emit {
                if let Some(handle) = app_handle {
                    let _ = handle.emit("applications-updated", ());
                }
            }
        });
    }

    fn get_or_wait(&self) -> Result<Vec<FileEntry>, String> {
        let mut guard = self.state.lock().unwrap();
        while matches!(*guard, AppsLoadState::Loading) {
            guard = self.ready.wait(guard).unwrap();
        }
        match &*guard {
            AppsLoadState::Ready(entries) => Ok(entries.clone()),
            AppsLoadState::Failed(err) => Err(err.clone()),
            AppsLoadState::Loading => unreachable!(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListing {
    pub current_path: String,
    pub current_name: String,
    pub home_path: String,
    pub home_name: String,
    pub breadcrumbs: Vec<BreadcrumbItem>,
    pub entries: Vec<FileEntry>,
    pub empty_message: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarLocations {
    pub home_path: String,
    pub home_name: String,
    pub desktop_path: Option<String>,
    pub documents_path: Option<String>,
    pub downloads_path: Option<String>,
}

fn is_hidden_entry(name: &str, metadata: &fs::Metadata) -> bool {
    if name.starts_with('.') {
        return true;
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
        let attrs = metadata.file_attributes();
        if (attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0 {
            return true;
        }
    }

    let _ = metadata;
    false
}

fn display_name_for_path(path: &Path) -> String {
    if let Some(name) = path.file_name() {
        let s = name.to_string_lossy().into_owned();
        if !s.is_empty() {
            return s;
        }
    }
    path.to_string_lossy().into_owned()
}

fn build_breadcrumbs(current: &Path) -> Vec<BreadcrumbItem> {
    // Always build the full path from filesystem root (e.g. C:\ > Users > chris > Documents or / > Users > chris > Documents)
    let mut crumbs = Vec::new();
    let mut running = PathBuf::new();

    for comp in current.components() {
        match comp {
            Component::Prefix(prefix) => {
                running.push(prefix.as_os_str());
            }
            Component::RootDir => {
                running.push(comp.as_os_str());
                let label = running.to_string_lossy().into_owned();
                crumbs.push(BreadcrumbItem {
                    name: label,
                    path: running.to_string_lossy().into_owned(),
                });
            }
            Component::Normal(seg) => {
                running.push(seg);
                crumbs.push(BreadcrumbItem {
                    name: seg.to_string_lossy().into_owned(),
                    path: running.to_string_lossy().into_owned(),
                });
            }
            _ => {}
        }
    }

    if crumbs.is_empty() {
        crumbs.push(BreadcrumbItem {
            name: display_name_for_path(current),
            path: current.to_string_lossy().into_owned(),
        });
    }

    crumbs
}

fn home_info() -> Result<(PathBuf, String, String), String> {
    let home = dirs::home_dir().ok_or_else(|| "Could not locate home directory".to_string())?;
    let home_path = home.to_string_lossy().into_owned();
    let home_name = display_name_for_path(&home);
    Ok((home, home_path, home_name))
}

fn list_fs_directory(target: &Path, show_hidden: bool) -> Result<DirectoryListing, String> {
    let (_home, home_path, home_name) = home_info()?;

    let read_dir = fs::read_dir(target).map_err(|e| {
        #[cfg(target_os = "windows")]
        {
            if let Some(drive_root) = win_shell::check_bitlocker_locked_error(target, &e) {
                return format!("BITLOCKER_LOCKED:{}", drive_root);
            }
        }
        format!("Unable to read folder contents: {}", e)
    })?;

    let mut entries = Vec::new();
    for item in read_dir.flatten() {
        let entry_path = item.path();
        let name = item.file_name().to_string_lossy().into_owned();

        let metadata = match item.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };

        if !show_hidden && is_hidden_entry(&name, &metadata) {
            continue;
        }

        let is_dir = metadata.is_dir();
        let extension = if is_dir {
            None
        } else {
            entry_path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
        };
        let modified_ms = metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64);

        entries.push(FileEntry {
            name,
            path: entry_path.to_string_lossy().into_owned(),
            is_dir,
            entry_kind: if is_dir {
                "folder".to_string()
            } else {
                "file".to_string()
            },
            extension,
            size: if is_dir { 0 } else { metadata.len() },
            modified_ms,
            icon_data_url: None,
            is_locked: false,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let breadcrumbs = build_breadcrumbs(target);

    Ok(DirectoryListing {
        current_path: target.to_string_lossy().into_owned(),
        current_name: display_name_for_path(target),
        home_path,
        home_name,
        breadcrumbs,
        entries,
        empty_message: None,
    })
}

fn list_recents(show_hidden: bool) -> Result<DirectoryListing, String> {
    let (home, home_path, home_name) = home_info()?;

    let mut search_dirs: Vec<PathBuf> = vec![home.clone()];
    for maybe_dir in [
        dirs::desktop_dir(),
        dirs::document_dir(),
        dirs::download_dir(),
        dirs::picture_dir(),
        dirs::audio_dir(),
        dirs::video_dir(),
    ] {
        if let Some(d) = maybe_dir {
            if !search_dirs.contains(&d) {
                search_dirs.push(d);
            }
        }
    }

    let mut collected: Vec<(u128, FileEntry)> = Vec::new();
    for dir in search_dirs {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for item in read_dir.flatten() {
            let entry_path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            let Ok(metadata) = item.metadata() else {
                continue;
            };
            if metadata.is_dir() || (!show_hidden && is_hidden_entry(&name, &metadata)) {
                continue;
            }
            let modified_ms = metadata
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let extension = entry_path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase());

            collected.push((
                modified_ms,
                FileEntry {
                    name,
                    path: entry_path.to_string_lossy().into_owned(),
                    is_dir: false,
                    entry_kind: "file".to_string(),
                    extension,
                    size: metadata.len(),
                    modified_ms: if modified_ms > 0 { Some(modified_ms as u64) } else { None },
                    icon_data_url: None,
                    is_locked: false,
                },
            ));
        }
    }

    collected.sort_by(|a, b| b.0.cmp(&a.0));
    let entries: Vec<FileEntry> = collected.into_iter().take(60).map(|(_, e)| e).collect();

    Ok(DirectoryListing {
        current_path: "virtual://recents".to_string(),
        current_name: "Recents".to_string(),
        home_path,
        home_name,
        breadcrumbs: vec![BreadcrumbItem {
            name: "Recents".to_string(),
            path: "virtual://recents".to_string(),
        }],
        entries,
        empty_message: Some("No recent files found".to_string()),
    })
}

#[cfg(target_os = "windows")]
mod win_shell {
    use super::{
        extract_windows_drive_root, is_local_windows_drive_path, local_target_is_missing,
        parse_known_folder_guid_prefix, ContextMenuResult, FileEntry, UnlockDriveResult,
    };
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    use std::collections::HashSet;
    use std::mem::size_of;
    use std::path::Path;
    use windows::ApplicationModel::DataTransfer::{
        DataRequestedEventArgs, DataTransferManager,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::{IStorageItem, StorageFile};
    use windows::core::{GUID, HSTRING, Interface, PCSTR, PCWSTR, PSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, E_UNEXPECTED, GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, POINT,
        PROPERTYKEY, SIZE, WAIT_EVENT, WAIT_OBJECT_0, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    };
    use windows::Win32::Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, FILE_NOTIFY_CHANGE_ATTRIBUTES,
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_NOTIFY_CHANGE_SIZE,
    };
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IDataObject, IPersistFile,
        CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        STGM_READWRITE,
    };
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
        SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    use windows::Win32::System::Ole::{
        OleInitialize, OleUninitialize, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
        DROPEFFECT_MOVE,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreForWindow,
    };
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        BHID_DataObject, BHID_EnumItems, BHID_SFUIObject, DragQueryFileW, FileOperation,
        FOLDERID_AppsFolder, FOLDERID_RecycleBinFolder, IContextMenu, IDataTransferManagerInterop,
        IEnumShellItems, IFileOperation, ILCreateFromPathW, ILFree, IShellItem, IShellItem2,
        IShellItemArray, IShellItemImageFactory, IShellLinkW, SHChangeNotify,
        SHCreateItemFromParsingName, SHCreateItemFromRelativeName,
        SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHEmptyRecycleBinW, SHGetKnownFolderItem,
        SHGetKnownFolderPath, ShellExecuteExW, ShellLink, CMF_CANRENAME, CMF_EXPLORE, CMF_NORMAL,
        CMIC_MASK_PTINVOKE, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, DROPFILES,
        FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        GCS_VERBA, GCS_VERBW, HDROP, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI,
        SEE_MASK_NOCLOSEPROCESS, SEE_MASK_UNICODE, SHCNE_ASSOCCHANGED, SHCNE_UPDATEITEM,
        SHCNF_IDLIST, SHCNF_PATHW, SHELLEXECUTEINFOW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI,
        SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
        SIGDN_PARENTRELATIVEPARSING, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetCursorPos, InsertMenuW, PostMessageW, SetForegroundWindow,
        TrackPopupMenuEx, MF_BYPOSITION, MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, TPM_RETURNCMD,
        TPM_RIGHTBUTTON, WM_NULL,
    };

    const DRIVE_REMOTE: u32 = 4;
    /// `FVE_E_LOCKED_VOLUME` (`0x80310000` / `2150694912`): This drive is locked by BitLocker Drive Encryption.
    pub(super) const FVE_E_LOCKED_VOLUME: u32 = 0x8031_0000;
    const ERROR_ACCESS_DENIED_CODE: u32 = 5;
    /// `System.Volume.BitLockerProtection` property key (`{49691C90-7E17-101A-A91C-08002B2ECDA9}`, pid 2).
    /// Value `6` indicates the volume is BitLocker-encrypted and currently locked.
    const PKEY_VOLUME_BITLOCKER_PROTECTION: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x49691c90_7e17_101a_a91c_08002b2ecda9),
        pid: 2,
    };
    const BITLOCKER_PROTECTION_LOCKED: i32 = 6;

    /// `System.AppUserModel.*` property keys (`{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}`).
    const APPUSERMODEL_FMTID: GUID = GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3);
    const PKEY_APPUSERMODEL_RELAUNCH_COMMAND: PROPERTYKEY = PROPERTYKEY {
        fmtid: APPUSERMODEL_FMTID,
        pid: 2,
    };
    const PKEY_APPUSERMODEL_RELAUNCH_ICON_RESOURCE: PROPERTYKEY = PROPERTYKEY {
        fmtid: APPUSERMODEL_FMTID,
        pid: 3,
    };
    const PKEY_APPUSERMODEL_RELAUNCH_DISPLAY_NAME_RESOURCE: PROPERTYKEY = PROPERTYKEY {
        fmtid: APPUSERMODEL_FMTID,
        pid: 4,
    };
    const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: APPUSERMODEL_FMTID,
        pid: 5,
    };
    const APP_USER_MODEL_ID_DEFAULT: &str = "com.winfinder.app";
    const APP_USER_MODEL_ID_BEIGE: &str = "com.winfinder.app.beige";

    unsafe fn pwstr_to_string(ptr: PWSTR) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        let s = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0 as *const _));
        s
    }

    unsafe fn hbitmap_to_png_data_url(hbmp: HBITMAP) -> Option<String> {
        let mut bm = BITMAP::default();
        if GetObjectW(hbmp.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _))
            == 0
        {
            return None;
        }

        let width = bm.bmWidth;
        let height = bm.bmHeight;
        if width <= 0 || height <= 0 || width > 256 || height > 256 {
            return None;
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }

        let lines = GetDIBits(
            hdc,
            hbmp,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);

        if lines == 0 {
            return None;
        }

        // Convert BGRA -> RGBA and check if alpha channel is completely zero
        let mut any_alpha = false;
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
            if px[3] != 0 {
                any_alpha = true;
            }
        }
        if !any_alpha {
            for px in pixels.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }

        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&pixels).ok()?;
        }

        Some(format!("data:image/png;base64,{}", BASE64.encode(&png_bytes)))
    }

    fn should_include_app(name: &str, aumid: &str) -> bool {
        let n = name.trim().to_lowercase();
        let p = aumid.trim().to_lowercase();

        if n.is_empty() {
            return false;
        }

        // 1. Web links, docs, help files, manuals, licenses, config files
        if p.starts_with("http://") || p.starts_with("https://") {
            return false;
        }
        for ext in [".url", ".chm", ".html", ".htm", ".pdf", ".rtf", ".ini", ".txt", ".md"] {
            if p.ends_with(ext) {
                return false;
            }
        }
        if n == "website"
            || n == "faq"
            || n.ends_with(" help")
            || n.contains("documentation")
            || n.contains("user manual")
            || n.contains("user guide")
            || n.contains("getting started")
            || n.contains("release notes")
            || n.contains("module docs")
            || n.contains("license (")
            || n.contains("on the web")
            || n.contains("config file")
            || n.contains("faqs")
        {
            return false;
        }

        // 2. WSL Linux GUI app shortcuts (keep the distro terminal itself)
        if p.starts_with("microsoft.autogenerated.")
            && (n.contains("(ubuntu")
                || n.contains("(debian")
                || n.contains("(kali")
                || n.contains("(fedora")
                || n.contains("(opensuse")
                || n.contains("(arch"))
        {
            return false;
        }

        // 3. Uninstallers, updaters, error reporters, install helpers
        if p.contains("uninstall")
            || p.ends_with("updater.exe")
            || p.ends_with("errorreporter.exe")
            || n.starts_with("uninstall ")
            || n.starts_with("install additional tools")
            || n.ends_with(" updater")
            || n.contains("error reporter")
            || n.contains("redeem launcher")
        {
            return false;
        }

        // 4. Steam / Epic / GeForce NOW game shortcuts
        if p.starts_with("steam://")
            || p.starts_with("com.epicgames.launcher://")
            || n.contains(" on geforce now")
        {
            return false;
        }

        // 5. Driver control panels, MMC snap-ins, CPLs, batch scripts, dev prompts & admin tools
        if p.ends_with(".msc") || p.ends_with(".cpl") || p.ends_with(".bat") {
            return false;
        }
        if p.contains("driver\\") && n.ends_with("control panel") {
            return false;
        }
        if n.contains("system tray icon")
            || n.contains("command prompt for vs")
            || n.contains("powershell for vs")
            || n == "node.js command prompt"
            || n.starts_with("odbc data sources")
            || n.starts_with("application verifier")
            || n.ends_with(" (x86)")
            || matches!(
                n.as_str(),
                "iscsi initiator"
                    | "local security policy"
                    | "event viewer"
                    | "computer management"
                    | "task scheduler"
                    | "performance monitor"
                    | "resource monitor"
                    | "defragment and optimise drives"
                    | "defragment and optimize drives"
                    | "disk clean-up"
                    | "disk cleanup"
                    | "windows memory diagnostic"
                    | "recovery drive"
                    | "steps recorder"
                    | "windows app cert kit"
                    | "debuggable package manager"
                    | "windows software development kit"
                    | "app recovery"
            )
        {
            return false;
        }

        true
    }

    const PKEY_LINK_TARGET_PARSING_PATH: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xB9B4B3FC_2B51_4A42_B5D8_324146AFCF25),
        pid: 2,
    };

    unsafe fn app_target_exists(item: &IShellItem, aumid: &str) -> bool {
        if let Ok(item2) = item.cast::<IShellItem2>() {
            if let Ok(pwstr) = item2.GetString(&PKEY_LINK_TARGET_PARSING_PATH) {
                if let Some(target) = pwstr_to_string(pwstr) {
                    if is_local_windows_drive_path(&target)
                        && local_target_is_missing(Path::new(&target))
                    {
                        return false;
                    }
                }
            }
        }

        if is_local_windows_drive_path(aumid) {
            if local_target_is_missing(Path::new(aumid)) {
                return false;
            }
        } else if let Some((guid_u128, rel)) = parse_known_folder_guid_prefix(aumid) {
            let guid = GUID::from_u128(guid_u128);
            if let Ok(folder_pwstr) = SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None) {
                if let Some(folder_path) = pwstr_to_string(folder_pwstr) {
                    if local_target_is_missing(&Path::new(&folder_path).join(rel)) {
                        return false;
                    }
                }
            }
        }

        true
    }

    pub fn enumerate_apps() -> Result<Vec<FileEntry>, String> {
        unsafe {
            let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = co_hr.is_ok();

            let result = (|| -> Result<Vec<FileEntry>, String> {
                let apps_folder: IShellItem =
                    SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
                        .map_err(|e| format!("Could not open Windows Applications folder: {}", e))?;

                let enum_items: IEnumShellItems = apps_folder
                    .BindToHandler(None, &BHID_EnumItems)
                    .map_err(|e| format!("Could not enumerate installed applications: {}", e))?;

                let mut entries = Vec::new();
                let mut seen_names = HashSet::new();
                loop {
                    let mut batch: [Option<IShellItem>; 32] = Default::default();
                    let mut fetched = 0u32;
                    let hr = enum_items.Next(&mut batch, Some(&mut fetched));
                    if fetched == 0 {
                        break;
                    }

                    for item in batch.into_iter().take(fetched as usize).flatten() {
                        let name = item
                            .GetDisplayName(SIGDN_NORMALDISPLAY)
                            .ok()
                            .and_then(|p| pwstr_to_string(p));
                        let aumid = item
                            .GetDisplayName(SIGDN_PARENTRELATIVEPARSING)
                            .ok()
                            .and_then(|p| pwstr_to_string(p));

                        let (Some(name), Some(aumid)) = (name, aumid) else {
                            continue;
                        };
                        if !should_include_app(&name, &aumid) {
                            continue;
                        }
                        if !app_target_exists(&item, &aumid) {
                            continue;
                        }
                        if !seen_names.insert(name.trim().to_lowercase()) {
                            continue;
                        }

                        let icon_data_url = item
                            .cast::<IShellItemImageFactory>()
                            .ok()
                            .and_then(|factory| {
                                factory
                                    .GetImage(
                                        SIZE { cx: 64, cy: 64 },
                                        SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
                                    )
                                    .ok()
                            })
                            .and_then(|hbmp| {
                                let url = hbitmap_to_png_data_url(hbmp);
                                let _ = DeleteObject(hbmp.into());
                                url
                            });

                        entries.push(FileEntry {
                            name,
                            path: format!("app://{}", aumid),
                            is_dir: false,
                            entry_kind: "app".to_string(),
                            extension: None,
                            size: 0,
                            modified_ms: None,
                            icon_data_url,
                            is_locked: false,
                        });
                    }

                    if hr.is_err() || fetched < 32 {
                        break;
                    }
                }

                entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                Ok(entries)
            })();

            if should_uninit {
                CoUninitialize();
            }

            result
        }
    }

    fn is_drive_bitlocker_locked_via_shell_prop(root: &str) -> bool {
        unsafe {
            let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = co_hr.is_ok();

            let locked = (|| -> bool {
                let Ok(item): Result<IShellItem2, _> =
                    SHCreateItemFromParsingName(&HSTRING::from(root), None)
                else {
                    return false;
                };
                match item.GetInt32(&PKEY_VOLUME_BITLOCKER_PROTECTION) {
                    Ok(status) => status == BITLOCKER_PROTECTION_LOCKED,
                    Err(_) => false,
                }
            })();

            if should_uninit {
                CoUninitialize();
            }
            locked
        }
    }

    pub fn is_drive_bitlocker_locked(root: &str) -> bool {
        let wide = HSTRING::from(root);
        let vol_res = unsafe { GetVolumeInformationW(&wide, None, None, None, None, None) };
        if vol_res.is_ok() {
            return false;
        }
        let err_code = unsafe { GetLastError().0 };
        if err_code == FVE_E_LOCKED_VOLUME {
            return true;
        }
        if err_code == ERROR_ACCESS_DENIED_CODE {
            return is_drive_bitlocker_locked_via_shell_prop(root);
        }
        false
    }

    pub fn check_bitlocker_locked_error(target: &Path, err: &std::io::Error) -> Option<String> {
        let raw = err.raw_os_error()? as u32;
        let drive_root = extract_windows_drive_root(&target.to_string_lossy())?;
        if raw == FVE_E_LOCKED_VOLUME {
            return Some(drive_root);
        }
        if raw == ERROR_ACCESS_DENIED_CODE && is_drive_bitlocker_locked(&drive_root) {
            return Some(drive_root);
        }
        None
    }

    pub fn prompt_bitlocker_unlock(hwnd_raw: isize, path: &str) -> Result<UnlockDriveResult, String> {
        let drive_root = extract_windows_drive_root(path)
            .ok_or_else(|| "Only Windows drive volumes can be unlocked with BitLocker.".to_string())?;

        if !is_drive_bitlocker_locked(&drive_root) && std::fs::read_dir(&drive_root).is_ok() {
            return Ok(UnlockDriveResult {
                unlocked: true,
                cancelled: false,
                drive_root,
                message: None,
            });
        }

        let hwnd = HWND(hwnd_raw as *mut _);
        unsafe {
            let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = co_hr.is_ok();

            let result = (|| -> Result<UnlockDriveResult, String> {
                // Primary: invoke the native Windows Shell "unlock-bde" verb on the drive root (e.g. D:\)
                let verb = HSTRING::from("unlock-bde");
                let file = HSTRING::from(&drive_root);
                let mut sei = SHELLEXECUTEINFOW {
                    cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                    fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_UNICODE | SEE_MASK_FLAG_NO_UI,
                    hwnd,
                    lpVerb: PCWSTR(verb.as_ptr()),
                    lpFile: PCWSTR(file.as_ptr()),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };

                let launched_primary = ShellExecuteExW(&mut sei).is_ok();
                let mut proc_handle = sei.hProcess;

                if !launched_primary {
                    // Fallback: launch native bdeunlock.exe directly with drive letter (e.g. "D:")
                    let drive_arg = drive_root.trim_end_matches('\\').to_string();
                    let open_verb = HSTRING::from("open");
                    let exe_name = HSTRING::from("bdeunlock.exe");
                    let params = HSTRING::from(&drive_arg);
                    let mut sei_fallback = SHELLEXECUTEINFOW {
                        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_UNICODE,
                        hwnd,
                        lpVerb: PCWSTR(open_verb.as_ptr()),
                        lpFile: PCWSTR(exe_name.as_ptr()),
                        lpParameters: PCWSTR(params.as_ptr()),
                        nShow: SW_SHOWNORMAL.0,
                        ..Default::default()
                    };

                    ShellExecuteExW(&mut sei_fallback).map_err(|e| {
                        format!(
                            "Failed to open Windows BitLocker unlock prompt for {}: {}",
                            drive_root, e
                        )
                    })?;
                    proc_handle = sei_fallback.hProcess;
                }

                let waited_for_process = !proc_handle.is_invalid() && !proc_handle.0.is_null();
                if waited_for_process {
                    let _ = WaitForSingleObject(proc_handle, INFINITE);
                    let _ = CloseHandle(proc_handle);
                }

                let is_unlocked =
                    !is_drive_bitlocker_locked(&drive_root) && std::fs::read_dir(&drive_root).is_ok();
                if is_unlocked {
                    Ok(UnlockDriveResult {
                        unlocked: true,
                        cancelled: false,
                        drive_root,
                        message: None,
                    })
                } else if waited_for_process {
                    Ok(UnlockDriveResult {
                        unlocked: false,
                        cancelled: true,
                        drive_root: drive_root.clone(),
                        message: Some(format!(
                            "Drive {} is still locked with BitLocker.",
                            drive_root
                        )),
                    })
                } else {
                    Ok(UnlockDriveResult {
                        unlocked: false,
                        cancelled: false,
                        drive_root: drive_root.clone(),
                        message: Some(format!(
                            "BitLocker unlock prompt opened for {}. Open the drive again once unlocked.",
                            drive_root
                        )),
                    })
                }
            })();

            if should_uninit {
                CoUninitialize();
            }

            result
        }
    }

    pub fn enumerate_drives(network_only: bool) -> Vec<FileEntry> {
        let mask = unsafe { GetLogicalDrives() };
        let mut drives = Vec::new();

        for i in 0..26u8 {
            if (mask & (1 << i)) == 0 {
                continue;
            }
            let letter = (b'A' + i) as char;
            let root = format!("{}:\\", letter);
            let wide = HSTRING::from(&root);
            let drive_type = unsafe { GetDriveTypeW(&wide) };
            let is_remote = drive_type == DRIVE_REMOTE;

            if network_only != is_remote {
                continue;
            }

            let is_locked = if is_remote {
                false
            } else {
                is_drive_bitlocker_locked(&root)
            };

            let label = if is_remote {
                format!("Network Drive ({}:)", letter)
            } else {
                format!("Local Disk ({}:)", letter)
            };

            drives.push(FileEntry {
                name: label,
                path: root,
                is_dir: true,
                entry_kind: "drive".to_string(),
                extension: None,
                size: 0,
                modified_ms: None,
                icon_data_url: None,
                is_locked,
            });
        }

        drives
    }

    fn to_wide_null(s: &std::ffi::OsStr) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub(super) fn sync_window_app_user_model_properties(
        hwnd_raw: isize,
        use_beige: bool,
        beige_ico_path: Option<&Path>,
    ) {
        if hwnd_raw == 0 {
            return;
        }
        let Ok(exe_path) = std::env::current_exe() else {
            return;
        };
        let exe_str = exe_path.to_string_lossy();
        let aumid = if use_beige {
            APP_USER_MODEL_ID_BEIGE
        } else {
            APP_USER_MODEL_ID_DEFAULT
        };
        let relaunch_icon = if use_beige {
            match beige_ico_path {
                Some(ico) => format!("{},0", ico.to_string_lossy()),
                None => format!("{},0", exe_str),
            }
        } else {
            format!("{},0", exe_str)
        };
        let relaunch_cmd = format!("\"{}\"", exe_str);

        unsafe {
            let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
            if let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd) {
                let pv_id = PROPVARIANT::from(aumid);
                let _ = store.SetValue(&PKEY_APPUSERMODEL_ID, &pv_id);
                let pv_icon = PROPVARIANT::from(relaunch_icon.as_str());
                let _ = store.SetValue(&PKEY_APPUSERMODEL_RELAUNCH_ICON_RESOURCE, &pv_icon);
                let pv_cmd = PROPVARIANT::from(relaunch_cmd.as_str());
                let _ = store.SetValue(&PKEY_APPUSERMODEL_RELAUNCH_COMMAND, &pv_cmd);
                let pv_name = PROPVARIANT::from("WinFinder");
                let _ = store.SetValue(&PKEY_APPUSERMODEL_RELAUNCH_DISPLAY_NAME_RESOURCE, &pv_name);
            }
        }
    }

    pub(super) fn sync_launch_on_startup(enabled: bool, command_line: Option<&str>) {
        const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
        const VALUE_NAME: &str = "WinFinder";
        let subkey_wide: Vec<u16> = RUN_SUBKEY.encode_utf16().chain(Some(0)).collect();
        let value_name_wide: Vec<u16> = VALUE_NAME.encode_utf16().chain(Some(0)).collect();

        unsafe {
            let mut hkey = HKEY::default();
            if enabled {
                let Some(cmd) = command_line else {
                    return;
                };
                if RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey_wide.as_ptr()),
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    None,
                    &mut hkey,
                    None,
                )
                .is_ok()
                {
                    let data_wide: Vec<u16> = cmd.encode_utf16().chain(Some(0)).collect();
                    let data_bytes: &[u8] = std::slice::from_raw_parts(
                        data_wide.as_ptr() as *const u8,
                        data_wide.len() * std::mem::size_of::<u16>(),
                    );
                    let _ = RegSetValueExW(
                        hkey,
                        PCWSTR(value_name_wide.as_ptr()),
                        None,
                        REG_SZ,
                        Some(data_bytes),
                    );
                    let _ = RegCloseKey(hkey);
                }
            } else if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey_wide.as_ptr()),
                None,
                KEY_SET_VALUE,
                &mut hkey,
            )
            .is_ok()
            {
                let _ = RegDeleteValueW(hkey, PCWSTR(value_name_wide.as_ptr()));
                let _ = RegCloseKey(hkey);
            }
        }
    }

    pub(super) fn sync_windows_shortcuts_icon(
        use_beige: bool,
        beige_ico_path: Option<&Path>,
    ) {
        if use_beige && beige_ico_path.is_none() {
            return;
        }
        let Ok(appdata) = std::env::var("APPDATA") else {
            return;
        };
        let appdata_dir = std::path::PathBuf::from(appdata);
        let mut candidates = vec![
            appdata_dir
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Scoop Apps")
                .join("WinFinder.lnk"),
            appdata_dir
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("WinFinder.lnk"),
        ];

        // Also scan all pinned taskbar .lnk files in case Windows named it e.g. "WinFinder (2).lnk"
        let taskbar_pinned_dir = appdata_dir
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch")
            .join("User Pinned")
            .join("TaskBar");
        if let Ok(entries) = std::fs::read_dir(&taskbar_pinned_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("lnk"))
                    .unwrap_or(false)
                {
                    candidates.push(path);
                }
            }
        } else {
            candidates.push(taskbar_pinned_dir.join("WinFinder.lnk"));
        }

        let existing: Vec<_> = candidates.into_iter().filter(|p| p.is_file()).collect();
        if existing.is_empty() {
            return;
        }

        let fallback_exe = std::env::current_exe().ok();
        let aumid = if use_beige {
            APP_USER_MODEL_ID_BEIGE
        } else {
            APP_USER_MODEL_ID_DEFAULT
        };

        unsafe {
            let co_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = co_init.is_ok();
            let mut updated_any = false;

            for lnk_path in &existing {
                let lnk_wide = to_wide_null(lnk_path.as_os_str());
                let Ok(link) = CoCreateInstance::<_, IShellLinkW>(
                    &ShellLink,
                    None,
                    CLSCTX_INPROC_SERVER,
                ) else {
                    continue;
                };
                let Ok(persist) = link.cast::<IPersistFile>() else {
                    continue;
                };
                if persist
                    .Load(PCWSTR(lnk_wide.as_ptr()), STGM_READWRITE)
                    .is_err()
                {
                    continue;
                }

                // Read the shortcut's target path and verify it points to winfinder.exe
                let mut target_buf = vec![0u16; 1024];
                let has_target = link
                    .GetPath(&mut target_buf, std::ptr::null_mut(), 0)
                    .is_ok()
                    && target_buf.first().copied().unwrap_or(0) != 0;
                let target_string = if has_target {
                    let len = target_buf
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(target_buf.len());
                    target_buf.truncate(len);
                    let s = String::from_utf16_lossy(&target_buf);
                    target_buf.push(0);
                    Some(s)
                } else {
                    None
                };

                // Skip unrelated pinned taskbar shortcuts
                if let Some(ref target) = target_string {
                    let lower = target.to_ascii_lowercase();
                    if !lower.ends_with("\\winfinder.exe") && lower != "winfinder.exe" {
                        continue;
                    }
                } else {
                    let fname = lnk_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if !fname.contains("winfinder") {
                        continue;
                    }
                }

                let icon_wide = if use_beige {
                    let Some(ico) = beige_ico_path else {
                        continue;
                    };
                    to_wide_null(ico.as_os_str())
                } else if has_target {
                    target_buf
                } else if let Some(ref exe) = fallback_exe {
                    to_wide_null(exe.as_os_str())
                } else {
                    continue;
                };

                if link
                    .SetIconLocation(PCWSTR(icon_wide.as_ptr()), 0)
                    .is_err()
                {
                    continue;
                }
                if let Ok(prop_store) = link.cast::<IPropertyStore>() {
                    let pv_id = PROPVARIANT::from(aumid);
                    let _ = prop_store.SetValue(&PKEY_APPUSERMODEL_ID, &pv_id);
                    let _ = prop_store.Commit();
                }
                if persist.Save(PCWSTR(lnk_wide.as_ptr()), true).is_ok() {
                    updated_any = true;
                    SHChangeNotify(
                        SHCNE_UPDATEITEM,
                        SHCNF_PATHW,
                        Some(lnk_wide.as_ptr() as *const _),
                        None,
                    );
                }
            }

            if updated_any {
                SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
            }

            if should_uninit {
                CoUninitialize();
            }
        }
    }

    pub(super) fn is_recycle_bin_path(path: &str) -> bool {
        let lower = path.replace('/', "\\").to_lowercase();
        lower.contains("\\$recycle.bin\\")
            || lower.contains("::{645ff040-5081-101b-9f08-00aa002f954e}")
            || lower.starts_with("trash://")
    }

    unsafe fn resolve_recycle_bin_shell_item(path: &str) -> Result<IShellItem, String> {
        let recycle_bin: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)
                .map_err(|e| format!("Could not open Windows Recycle Bin: {}", e))?;

        let relative_item: Result<IShellItem, _> =
            SHCreateItemFromRelativeName(&recycle_bin, &HSTRING::from(path), None);
        if let Ok(item) = relative_item {
            return Ok(item);
        }

        let target_key = super::normalize_path_key(path);
        let enum_items: IEnumShellItems = recycle_bin
            .BindToHandler(None, &BHID_EnumItems)
            .map_err(|e| format!("Could not enumerate Recycle Bin items: {}", e))?;

        loop {
            let mut batch: [Option<IShellItem>; 32] = Default::default();
            let mut fetched = 0u32;
            let hr = enum_items.Next(&mut batch, Some(&mut fetched));
            if fetched == 0 {
                break;
            }

            for item in batch.into_iter().take(fetched as usize).flatten() {
                let matches_candidate = [
                    SIGDN_FILESYSPATH,
                    SIGDN_DESKTOPABSOLUTEPARSING,
                    SIGDN_PARENTRELATIVEPARSING,
                ]
                .into_iter()
                .any(|sigdn| {
                    item.GetDisplayName(sigdn)
                        .ok()
                        .and_then(|p| pwstr_to_string(p))
                        .map(|candidate| super::normalize_path_key(&candidate) == target_key)
                        .unwrap_or(false)
                });

                if matches_candidate {
                    return Ok(item);
                }
            }

            if hr.is_err() || fetched < 32 {
                break;
            }
        }

        Err("Could not locate the selected item in the Recycle Bin".to_string())
    }

    unsafe fn get_context_menu_verb(
        context_menu: &IContextMenu,
        verb_id: usize,
    ) -> Option<String> {
        let mut wide_buf = [0u16; 128];
        if context_menu
            .GetCommandString(
                verb_id,
                GCS_VERBW,
                None,
                PSTR(wide_buf.as_mut_ptr() as *mut u8),
                wide_buf.len() as u32,
            )
            .is_ok()
        {
            let len = wide_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(wide_buf.len());
            if len > 0 {
                return Some(String::from_utf16_lossy(&wide_buf[..len]));
            }
        }

        let mut ansi_buf = [0u8; 128];
        if context_menu
            .GetCommandString(
                verb_id,
                GCS_VERBA,
                None,
                PSTR(ansi_buf.as_mut_ptr()),
                ansi_buf.len() as u32,
            )
            .is_ok()
        {
            let len = ansi_buf
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(ansi_buf.len());
            if len > 0 {
                return Some(String::from_utf8_lossy(&ansi_buf[..len]).into_owned());
            }
        }

        None
    }

    pub fn show_shell_context_menu(
        hwnd_raw: isize,
        path: &str,
        entry_kind: &str,
        is_dir: bool,
        is_trash: bool,
    ) -> Result<ContextMenuResult, String> {
        const CUSTOM_OPEN_IN_NEW_TAB_ID: usize = 0x7FFF;
        let is_trash_item = is_trash || is_recycle_bin_path(path);
        let can_rename = !is_trash_item
            && (entry_kind == "file" || entry_kind == "folder")
            && !path.starts_with("virtual://")
            && !path.starts_with("app://")
            && !path.starts_with("trash://");
        unsafe {
            let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = co_hr.is_ok();

            let result = (|| -> Result<ContextMenuResult, String> {
                let shell_item: IShellItem = if is_trash_item {
                    resolve_recycle_bin_shell_item(path)?
                } else if entry_kind == "app" {
                    let aumid = path.strip_prefix("app://").unwrap_or(path);
                    let apps_folder: IShellItem =
                        SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
                            .map_err(|e| format!("Failed to open AppsFolder: {}", e))?;
                    SHCreateItemFromRelativeName(&apps_folder, &HSTRING::from(aumid), None)
                        .map_err(|e| format!("Failed to resolve app item: {}", e))?
                } else {
                    SHCreateItemFromParsingName(&HSTRING::from(path), None)
                        .map_err(|e| format!("Failed to resolve shell item: {}", e))?
                };

                let context_menu: IContextMenu = shell_item
                    .BindToHandler(None, &BHID_SFUIObject)
                    .map_err(|e| format!("Failed to bind context menu: {}", e))?;

                let hmenu = CreatePopupMenu()
                    .map_err(|e| format!("Failed to create popup menu: {}", e))?;

                let mut query_flags = CMF_NORMAL | CMF_EXPLORE;
                if can_rename {
                    query_flags |= CMF_CANRENAME;
                }

                let query_res = context_menu.QueryContextMenu(
                    hmenu,
                    0,
                    1,
                    0x7FFE,
                    query_flags,
                );
                if query_res.is_err() {
                    let _ = DestroyMenu(hmenu);
                    return Err("Failed to populate context menu".to_string());
                }

                if is_dir && !is_trash_item && !path.starts_with("virtual://") {
                    let open_tab_label = HSTRING::from("Open in New Tab");
                    let _ = InsertMenuW(
                        hmenu,
                        0,
                        MF_BYPOSITION | MF_STRING,
                        CUSTOM_OPEN_IN_NEW_TAB_ID,
                        PCWSTR(open_tab_label.as_ptr()),
                    );
                    let _ = InsertMenuW(
                        hmenu,
                        1,
                        MF_BYPOSITION | MF_SEPARATOR,
                        0,
                        PCWSTR::null(),
                    );
                }

                let hwnd = HWND(hwnd_raw as *mut _);
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(hwnd);

                let cmd = TrackPopupMenuEx(
                    hmenu,
                    (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                    pt.x,
                    pt.y,
                    hwnd,
                    None,
                );

                let mut invoked = false;
                let mut open_in_new_tab = false;
                let mut rename_requested = false;
                if cmd.0 as usize == CUSTOM_OPEN_IN_NEW_TAB_ID {
                    open_in_new_tab = true;
                } else if cmd.0 > 0 {
                    let verb_id = (cmd.0 as usize) - 1;
                    let is_rename_verb = can_rename
                        && get_context_menu_verb(&context_menu, verb_id)
                            .map(|verb| verb.trim().eq_ignore_ascii_case("rename"))
                            .unwrap_or(false);
                    if is_rename_verb {
                        rename_requested = true;
                    } else {
                        let ici = CMINVOKECOMMANDINFOEX {
                            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                            fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
                            hwnd,
                            lpVerb: PCSTR(verb_id as *const u8),
                            lpVerbW: PCWSTR(verb_id as *const u16),
                            nShow: SW_SHOWNORMAL.0,
                            ptInvoke: pt,
                            ..Default::default()
                        };
                        let _ = context_menu
                            .InvokeCommand(&ici as *const _ as *const CMINVOKECOMMANDINFO);
                        invoked = true;
                    }
                }

                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                let _ = DestroyMenu(hmenu);
                Ok(ContextMenuResult {
                    invoked,
                    open_in_new_tab,
                    rename_requested,
                })
            })();

            if should_uninit {
                CoUninitialize();
            }

            result
        }
    }

    pub fn set_clipboard_files(paths: &[String], is_cut: bool) -> Result<(), String> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        const DROPEFFECT_COPY: u32 = 1;
        const DROPEFFECT_MOVE: u32 = 2;

        if paths.is_empty() {
            return Err(if is_cut {
                "No items to cut.".to_string()
            } else {
                "No items to copy.".to_string()
            });
        }

        let mut wide: Vec<u16> = Vec::new();
        for path in paths {
            wide.extend(OsStr::new(path).encode_wide());
            wide.push(0);
        }
        wide.push(0); // double null-terminated

        let header_size = size_of::<DROPFILES>();
        let total_bytes = header_size + wide.len() * size_of::<u16>();

        unsafe {
            let hglobal = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes)
                .map_err(|e| format!("Failed to allocate clipboard memory: {}", e))?;

            let ptr = GlobalLock(hglobal);
            if ptr.is_null() {
                let _ = GlobalFree(Some(hglobal));
                return Err("Failed to lock clipboard memory".to_string());
            }

            let dropfiles = ptr as *mut DROPFILES;
            (*dropfiles).pFiles = header_size as u32;
            (*dropfiles).fWide = true.into();

            let dest = (ptr as *mut u8).add(header_size) as *mut u16;
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dest, wide.len());
            let _ = GlobalUnlock(hglobal);

            let format_name = HSTRING::from("Preferred DropEffect");
            let drop_effect_fmt = RegisterClipboardFormatW(PCWSTR(format_name.as_ptr()));
            let effect_hglobal = if drop_effect_fmt != 0 {
                let eff_mem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size_of::<u32>())
                    .map_err(|e| {
                        let _ = GlobalFree(Some(hglobal));
                        format!("Failed to allocate clipboard drop effect memory: {}", e)
                    })?;
                let eff_ptr = GlobalLock(eff_mem);
                if eff_ptr.is_null() {
                    let _ = GlobalFree(Some(eff_mem));
                    let _ = GlobalFree(Some(hglobal));
                    return Err("Failed to lock clipboard drop effect memory".to_string());
                }
                *(eff_ptr as *mut u32) = if is_cut {
                    DROPEFFECT_MOVE
                } else {
                    DROPEFFECT_COPY
                };
                let _ = GlobalUnlock(eff_mem);
                Some(eff_mem)
            } else {
                None
            };

            if OpenClipboard(None).is_err() {
                let _ = GlobalFree(Some(hglobal));
                if let Some(eff_mem) = effect_hglobal {
                    let _ = GlobalFree(Some(eff_mem));
                }
                return Err("Failed to open clipboard".to_string());
            }

            let _ = EmptyClipboard();
            let set_res = SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(hglobal.0)));
            let effect_res = if set_res.is_ok() {
                if let Some(eff_mem) = effect_hglobal {
                    let res = SetClipboardData(drop_effect_fmt, Some(HANDLE(eff_mem.0)));
                    if res.is_err() {
                        let _ = GlobalFree(Some(eff_mem));
                    }
                    res
                } else {
                    Ok(HANDLE::default())
                }
            } else {
                if let Some(eff_mem) = effect_hglobal {
                    let _ = GlobalFree(Some(eff_mem));
                }
                Ok(HANDLE::default())
            };
            let _ = CloseClipboard();

            if set_res.is_err() {
                let _ = GlobalFree(Some(hglobal));
                return Err(if is_cut {
                    "Failed to cut files to clipboard".to_string()
                } else {
                    "Failed to copy files to clipboard".to_string()
                });
            }
            if is_cut && effect_res.is_err() {
                return Err("Failed to set move effect on clipboard".to_string());
            }
        }

        Ok(())
    }

    pub fn copy_files_to_clipboard(paths: &[String]) -> Result<(), String> {
        set_clipboard_files(paths, false)
    }

    pub fn cut_files_to_clipboard(paths: &[String]) -> Result<(), String> {
        set_clipboard_files(paths, true)
    }

    pub fn show_windows_share_sheet(hwnd_raw: isize, path: &str) -> Result<(), String> {
        let file_path = path.to_string();
        let file_name = std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "File".to_string());

        unsafe {
            let interop: IDataTransferManagerInterop =
                windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()
                    .map_err(|e| format!("Windows Share is unavailable: {}", e))?;

            let hwnd = HWND(hwnd_raw as *mut _);
            let dtm: DataTransferManager = interop
                .GetForWindow(hwnd)
                .map_err(|e| format!("Failed to initialize Windows Share: {}", e))?;

            let handler = TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(
                move |_sender, args| {
                    if let Some(args) = args.as_ref() {
                        let request = args.Request()?;
                        let deferral = request.GetDeferral()?;
                        let data = request.Data()?;
                        data.Properties()?.SetTitle(&HSTRING::from(&file_name))?;

                        let storage_file =
                            StorageFile::GetFileFromPathAsync(&HSTRING::from(&file_path))?.join()?;
                        let storage_item: IStorageItem = storage_file.cast()?;
                        let list = windows_collections::IIterable::<IStorageItem>::from(vec![Some(
                            storage_item,
                        )]);
                        data.SetStorageItems(&list, true)?;
                        deferral.Complete()?;
                    }
                    Ok(())
                },
            );

            let _token = dtm
                .DataRequested(&handler)
                .map_err(|e| format!("Failed to attach share handler: {}", e))?;

            interop
                .ShowShareUIForWindow(hwnd)
                .map_err(|e| format!("Failed to open Windows Share dialog: {}", e))?;
        }

        Ok(())
    }

    pub fn enumerate_recycle_bin() -> Result<Vec<FileEntry>, String> {
        use std::path::Path;
        use std::time::UNIX_EPOCH;

        unsafe {
            let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = co_hr.is_ok();

            let result = (|| -> Result<Vec<FileEntry>, String> {
                let recycle_bin: IShellItem =
                    SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)
                        .map_err(|e| format!("Could not open Windows Recycle Bin: {}", e))?;

                let enum_items: IEnumShellItems = recycle_bin
                    .BindToHandler(None, &BHID_EnumItems)
                    .map_err(|e| format!("Could not enumerate Recycle Bin items: {}", e))?;

                let mut entries = Vec::new();
                let mut index = 0usize;

                loop {
                    let mut batch: [Option<IShellItem>; 32] = Default::default();
                    let mut fetched = 0u32;
                    let hr = enum_items.Next(&mut batch, Some(&mut fetched));
                    if fetched == 0 {
                        break;
                    }

                    for item in batch.into_iter().take(fetched as usize).flatten() {
                        index += 1;
                        let name = item
                            .GetDisplayName(SIGDN_NORMALDISPLAY)
                            .ok()
                            .and_then(|p| pwstr_to_string(p))
                            .filter(|s| !s.trim().is_empty());

                        let fs_path = item
                            .GetDisplayName(SIGDN_FILESYSPATH)
                            .ok()
                            .and_then(|p| pwstr_to_string(p));

                        let parsing_path = fs_path.clone().or_else(|| {
                            item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
                                .ok()
                                .and_then(|p| pwstr_to_string(p))
                        });

                        let path = parsing_path.unwrap_or_else(|| format!("trash://item-{}", index));
                        let display_name = name.unwrap_or_else(|| {
                            Path::new(&path)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| format!("Item {}", index))
                        });

                        let meta = fs_path.as_deref().and_then(|p| std::fs::metadata(p).ok());
                        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                        let size = if is_dir {
                            0
                        } else {
                            meta.as_ref().map(|m| m.len()).unwrap_or(0)
                        };
                        let modified_ms = meta.as_ref().and_then(|m| {
                            m.modified()
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as u64)
                        });
                        let extension = if is_dir {
                            None
                        } else {
                            Path::new(&display_name)
                                .extension()
                                .map(|e| e.to_string_lossy().to_lowercase())
                        };

                        entries.push(FileEntry {
                            name: display_name,
                            path,
                            is_dir,
                            entry_kind: if is_dir {
                                "folder".to_string()
                            } else {
                                "file".to_string()
                            },
                            extension,
                            size,
                            modified_ms,
                            icon_data_url: None,
                            is_locked: false,
                        });
                    }

                    if hr.is_err() || fetched < 32 {
                        break;
                    }
                }

                entries.sort_by(|a, b| {
                    b.is_dir
                        .cmp(&a.is_dir)
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                Ok(entries)
            })();

            if should_uninit {
                CoUninitialize();
            }

            result
        }
    }

    pub fn empty_recycle_bin() -> Result<(), String> {
        unsafe {
            let res = SHEmptyRecycleBinW(
                None,
                PCWSTR::null(),
                SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI,
            );
            match res {
                Ok(()) => Ok(()),
                Err(e) if e.code() == E_UNEXPECTED => Ok(()),
                Err(e) => Err(format!("Failed to empty Recycle Bin: {}", e)),
            }
        }
    }

    pub struct WinDirWatchHandle {
        stop_event_raw: isize,
        join: Option<std::thread::JoinHandle<()>>,
    }

    impl WinDirWatchHandle {
        pub fn stop(&mut self) {
            if self.stop_event_raw != 0 {
                unsafe {
                    let _ = SetEvent(HANDLE(self.stop_event_raw as *mut _));
                }
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
            if self.stop_event_raw != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(self.stop_event_raw as *mut _));
                }
                self.stop_event_raw = 0;
            }
        }
    }

    impl Drop for WinDirWatchHandle {
        fn drop(&mut self) {
            self.stop();
        }
    }

    pub fn start_directory_watcher<F>(path: String, on_change: F) -> Result<WinDirWatchHandle, String>
    where
        F: Fn(&str) + Send + 'static,
    {
        let stop_event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(|e| format!("Failed to create watcher stop event: {}", e))?;
        let stop_event_raw = stop_event.0 as isize;

        let wide_path = HSTRING::from(&path);
        let notify_filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_ATTRIBUTES;

        let change_handle = unsafe {
            FindFirstChangeNotificationW(PCWSTR(wide_path.as_ptr()), false, notify_filter)
        };
        let change_handle = match change_handle {
            Ok(h) => h,
            Err(e) => {
                unsafe {
                    let _ = CloseHandle(stop_event);
                }
                return Err(format!("Failed to watch directory: {}", e));
            }
        };
        let change_handle_raw = change_handle.0 as isize;

        let join = std::thread::spawn(move || {
            let stop_h = HANDLE(stop_event_raw as *mut _);
            let change_h = HANDLE(change_handle_raw as *mut _);
            let handles = [stop_h, change_h];

            loop {
                let wait_res = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                if wait_res == WAIT_OBJECT_0 {
                    // Stop signaled
                    break;
                }
                if wait_res == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                    // Drain rapid burst of changes for ~220ms before notifying UI
                    if unsafe { FindNextChangeNotification(change_h) }.is_err() {
                        on_change(&path);
                        break;
                    }
                    let mut stopped = false;
                    loop {
                        let drain_res = unsafe { WaitForMultipleObjects(&handles, false, 220) };
                        if drain_res == WAIT_OBJECT_0 {
                            stopped = true;
                            break;
                        }
                        if drain_res == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                            if unsafe { FindNextChangeNotification(change_h) }.is_err() {
                                break;
                            }
                            continue;
                        }
                        // WAIT_TIMEOUT: burst settled
                        break;
                    }
                    if stopped {
                        break;
                    }
                    on_change(&path);
                } else {
                    break;
                }
            }

            unsafe {
                let _ = FindCloseChangeNotification(change_h);
            }
        });

        Ok(WinDirWatchHandle {
            stop_event_raw,
            join: Some(join),
        })
    }

    pub struct ClipboardFiles {
        pub paths: Vec<String>,
        pub is_cut: bool,
    }

    pub fn get_clipboard_files() -> Result<ClipboardFiles, String> {
        const DROPEFFECT_MOVE: u32 = 2;
        unsafe {
            if OpenClipboard(None).is_err() {
                return Err("Failed to open clipboard".to_string());
            }

            let result = (|| -> Result<ClipboardFiles, String> {
                let Ok(handle) = GetClipboardData(CF_HDROP.0 as u32) else {
                    return Ok(ClipboardFiles {
                        paths: Vec::new(),
                        is_cut: false,
                    });
                };

                let hdrop = HDROP(handle.0);
                let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
                let mut paths = Vec::with_capacity(count as usize);
                for idx in 0..count {
                    let needed = DragQueryFileW(hdrop, idx, None);
                    if needed == 0 {
                        continue;
                    }
                    let mut buf = vec![0u16; (needed as usize) + 1];
                    let written = DragQueryFileW(hdrop, idx, Some(&mut buf));
                    if written > 0 {
                        let s = String::from_utf16_lossy(&buf[..written as usize]);
                        if !s.trim().is_empty() {
                            paths.push(s);
                        }
                    }
                }

                let mut is_cut = false;
                let format_name = HSTRING::from("Preferred DropEffect");
                let drop_effect_fmt = RegisterClipboardFormatW(PCWSTR(format_name.as_ptr()));
                if drop_effect_fmt != 0 {
                    if let Ok(effect_handle) = GetClipboardData(drop_effect_fmt) {
                        let hglobal = HGLOBAL(effect_handle.0);
                        let ptr = GlobalLock(hglobal);
                        if !ptr.is_null() {
                            let effect = *(ptr as *const u32);
                            is_cut = (effect & DROPEFFECT_MOVE) != 0;
                            let _ = GlobalUnlock(hglobal);
                        }
                    }
                }

                Ok(ClipboardFiles { paths, is_cut })
            })();

            let _ = CloseClipboard();
            result
        }
    }

    pub fn clear_clipboard() {
        unsafe {
            if OpenClipboard(None).is_ok() {
                let _ = EmptyClipboard();
                let _ = CloseClipboard();
            }
        }
    }

    pub(super) fn normalize_win_shell_path(raw: &str) -> String {
        let trimmed = raw.trim();
        let without_verbatim = if let Some(rest) = trimmed.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{}", rest)
        } else if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
            rest.to_string()
        } else {
            trimmed.to_string()
        };
        let backslashed = without_verbatim.replace('/', "\\");
        let stripped = backslashed.trim_end_matches('\\');
        if stripped.is_empty() {
            backslashed
        } else if stripped.len() == 2 && stripped.as_bytes()[1] == b':' {
            format!("{}\\", stripped)
        } else {
            stripped.to_string()
        }
    }

    pub fn move_items_to_recycle_bin(paths: &[String]) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }

        unsafe {
            let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let should_uninit = co_hr.is_ok();

            let result = (|| -> Result<(), String> {
                let file_op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
                    .map_err(|e| format!("Failed to initialize file operation: {}", e))?;

                let flags = FOF_ALLOWUNDO
                    | FOFX_RECYCLEONDELETE
                    | FOF_NOCONFIRMATION
                    | FOF_NOERRORUI
                    | FOF_SILENT;
                file_op
                    .SetOperationFlags(flags)
                    .map_err(|e| format!("Failed to configure delete operation: {}", e))?;

                for path in paths {
                    let normalized = normalize_win_shell_path(path);
                    let item: IShellItem =
                        SHCreateItemFromParsingName(&HSTRING::from(&normalized), None).map_err(
                            |e| format!("Failed to resolve item '{}': {}", normalized, e),
                        )?;
                    file_op
                        .DeleteItem(&item, None)
                        .map_err(|e| format!("Failed to queue '{}' for deletion: {}", normalized, e))?;
                }

                file_op
                    .PerformOperations()
                    .map_err(|e| format!("Failed to move items to Recycle Bin: {}", e))?;

                let aborted = file_op.GetAnyOperationsAborted().unwrap_or(false.into());
                if aborted.as_bool() {
                    return Err(
                        "Delete operation was cancelled or could not complete for all items."
                            .to_string(),
                    );
                }

                Ok(())
            })();

            if should_uninit {
                CoUninitialize();
            }

            result
        }
    }

    /// Starts a native Windows OLE drag-and-drop session for one or more real filesystem paths.
    /// Must be called on the main STA UI thread.
    pub(super) fn start_ole_file_drag(
        hwnd_raw: isize,
        paths: &[String],
    ) -> Result<super::ExternalDragResult, String> {
        let mut seen = HashSet::new();
        let mut normalized_paths = Vec::new();
        for raw in paths {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || trimmed.starts_with("virtual://")
                || trimmed.starts_with("app://")
                || trimmed.starts_with("trash://")
            {
                continue;
            }
            let normalized = trimmed.replace('/', "\\");
            if !Path::new(&normalized).exists() {
                continue;
            }
            let key = normalized.to_lowercase();
            if seen.insert(key) {
                normalized_paths.push(normalized);
            }
        }

        if normalized_paths.is_empty() {
            return Ok(super::ExternalDragResult {
                effect: "none".to_string(),
            });
        }

        unsafe {
            let ole_hr = OleInitialize(None);
            let should_uninit = ole_hr.is_ok();

            let result = (|| -> Result<super::ExternalDragResult, String> {
                let mut pidls: Vec<*const ITEMIDLIST> = Vec::with_capacity(normalized_paths.len());
                for p in &normalized_paths {
                    let wide = HSTRING::from(p);
                    let pidl = ILCreateFromPathW(&wide);
                    if !pidl.is_null() {
                        pidls.push(pidl as *const ITEMIDLIST);
                    }
                }

                if pidls.is_empty() {
                    return Ok(super::ExternalDragResult {
                        effect: "none".to_string(),
                    });
                }

                let item_array_res: windows::core::Result<IShellItemArray> =
                    SHCreateShellItemArrayFromIDLists(&pidls);

                for pidl in pidls {
                    ILFree(Some(pidl));
                }

                let item_array = item_array_res
                    .map_err(|e| format!("Failed to create shell item array for drag: {}", e))?;

                let data_object: IDataObject = item_array
                    .BindToHandler(None, &BHID_DataObject)
                    .map_err(|e| format!("Failed to create OLE data object for drag: {}", e))?;

                let allowed_effects =
                    DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);

                let final_effect = SHDoDragDrop(
                    Some(HWND(hwnd_raw as *mut _)),
                    &data_object,
                    None,
                    allowed_effects,
                )
                .map_err(|e| format!("Windows OLE drag-and-drop failed: {}", e))?;

                let effect_str = if (final_effect.0 & DROPEFFECT_MOVE.0) != 0 {
                    "move"
                } else if (final_effect.0 & DROPEFFECT_COPY.0) != 0 {
                    "copy"
                } else if (final_effect.0 & DROPEFFECT_LINK.0) != 0 {
                    "link"
                } else {
                    "none"
                };

                Ok(super::ExternalDragResult {
                    effect: effect_str.to_string(),
                })
            })();

            if should_uninit {
                OleUninitialize();
            }

            result
        }
    }
}

fn load_applications_entries() -> Result<Vec<FileEntry>, String> {
    #[cfg(target_os = "windows")]
    let mut entries = win_shell::enumerate_apps()?;

    #[cfg(target_os = "macos")]
    let mut entries = {
        let listing = list_fs_directory(Path::new("/Applications"), false)?;
        listing
            .entries
            .into_iter()
            .map(|mut e| {
                e.entry_kind = "app".to_string();
                e.is_dir = false;
                e
            })
            .collect::<Vec<_>>()
    };

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut entries = Vec::new();

    sort_app_entries(&mut entries);
    Ok(entries)
}

fn list_applications(cache: &AppsCache) -> Result<DirectoryListing, String> {
    let (_home, home_path, home_name) = home_info()?;
    let entries = cache.get_or_wait()?;

    Ok(DirectoryListing {
        current_path: "virtual://applications".to_string(),
        current_name: "Applications".to_string(),
        home_path,
        home_name,
        breadcrumbs: vec![BreadcrumbItem {
            name: "Applications".to_string(),
            path: "virtual://applications".to_string(),
        }],
        entries,
        empty_message: Some("No applications found".to_string()),
    })
}

fn list_computer() -> Result<DirectoryListing, String> {
    #[cfg(target_os = "windows")]
    {
        let (_home, home_path, home_name) = home_info()?;
        let entries = win_shell::enumerate_drives(false);
        Ok(DirectoryListing {
            current_path: "virtual://computer".to_string(),
            current_name: "Drives".to_string(),
            home_path,
            home_name,
            breadcrumbs: vec![BreadcrumbItem {
                name: "Drives".to_string(),
                path: "virtual://computer".to_string(),
            }],
            entries,
            empty_message: Some("No drives found".to_string()),
        })
    }

    #[cfg(not(target_os = "windows"))]
    {
        list_fs_directory(Path::new("/"), false)
    }
}

fn list_network() -> Result<DirectoryListing, String> {
    let (_home, home_path, home_name) = home_info()?;

    #[cfg(target_os = "windows")]
    let entries = win_shell::enumerate_drives(true);

    #[cfg(not(target_os = "windows"))]
    let entries = Vec::new();

    Ok(DirectoryListing {
        current_path: "virtual://network".to_string(),
        current_name: "Network".to_string(),
        home_path,
        home_name,
        breadcrumbs: vec![BreadcrumbItem {
            name: "Network".to_string(),
            path: "virtual://network".to_string(),
        }],
        entries,
        empty_message: Some("No network drives connected".to_string()),
    })
}

fn list_trash(show_hidden: bool) -> Result<DirectoryListing, String> {
    let (_home, home_path, home_name) = home_info()?;

    #[cfg(target_os = "windows")]
    let entries = {
        let _ = show_hidden;
        win_shell::enumerate_recycle_bin()?
    };

    #[cfg(target_os = "macos")]
    let entries = {
        let trash_dir = dirs::home_dir().map(|h| h.join(".Trash"));
        match trash_dir {
            Some(dir) if dir.is_dir() => list_fs_directory(&dir, show_hidden)?.entries,
            _ => Vec::new(),
        }
    };

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let entries = {
        let trash_files = dirs::data_local_dir().map(|d| d.join("Trash").join("files"));
        match trash_files {
            Some(dir) if dir.is_dir() => list_fs_directory(&dir, show_hidden)?.entries,
            _ => Vec::new(),
        }
    };

    Ok(DirectoryListing {
        current_path: "virtual://trash".to_string(),
        current_name: "Trash".to_string(),
        home_path,
        home_name,
        breadcrumbs: vec![BreadcrumbItem {
            name: "Trash".to_string(),
            path: "virtual://trash".to_string(),
        }],
        entries,
        empty_message: Some("Trash is empty".to_string()),
    })
}

#[cfg(not(target_os = "windows"))]
fn clear_dir_contents(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    let read_dir = fs::read_dir(dir).map_err(|e| format!("Unable to access Trash: {}", e))?;
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.is_dir() {
            fs::remove_dir_all(&path)
                .map_err(|e| format!("Failed to remove trashed folder: {}", e))?;
        } else {
            fs::remove_file(&path)
                .map_err(|e| format!("Failed to remove trashed file: {}", e))?;
        }
    }
    Ok(())
}

#[tauri::command]
fn get_home_dir() -> Result<String, String> {
    let (_, home_path, _) = home_info()?;
    Ok(home_path)
}

#[tauri::command]
fn get_sidebar_locations() -> Result<SidebarLocations, String> {
    let (_, home_path, home_name) = home_info()?;
    Ok(SidebarLocations {
        home_path,
        home_name,
        desktop_path: dirs::desktop_dir().map(|p| p.to_string_lossy().into_owned()),
        documents_path: dirs::document_dir().map(|p| p.to_string_lossy().into_owned()),
        downloads_path: dirs::download_dir().map(|p| p.to_string_lossy().into_owned()),
    })
}

const MAX_SEARCH_RESULTS: usize = 200;
const MAX_SEARCH_WALK_DIRS: usize = 4000;
const MAX_SEARCH_WALK_DURATION: Duration = Duration::from_secs(4);

fn file_entry_from_metadata(entry_path: &Path, name: String, metadata: &fs::Metadata) -> FileEntry {
    let is_dir = metadata.is_dir();
    let extension = if is_dir {
        None
    } else {
        entry_path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
    };
    let modified_ms = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);

    FileEntry {
        name,
        path: entry_path.to_string_lossy().into_owned(),
        is_dir,
        entry_kind: if is_dir {
            "folder".to_string()
        } else {
            "file".to_string()
        },
        extension,
        size: if is_dir { 0 } else { metadata.len() },
        modified_ms,
        icon_data_url: None,
        is_locked: false,
    }
}

fn resolve_search_scope(scope_path: Option<&str>) -> Result<PathBuf, String> {
    if let Some(raw) = scope_path {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !trimmed.starts_with("virtual://") {
            let candidate = PathBuf::from(trimmed);
            if candidate.is_dir() {
                return Ok(candidate);
            }
        }
    }
    let (home, _, _) = home_info()?;
    Ok(home)
}

#[cfg(target_os = "windows")]
fn escape_windows_search_sql_literal(value: &str) -> String {
    value.replace('\'', "''")
}

#[cfg(target_os = "windows")]
fn build_windows_search_sql(scope: &Path, query: &str) -> String {
    let mut scope_slash = scope.to_string_lossy().replace('\\', "/");
    while scope_slash.len() > 3 && scope_slash.ends_with('/') {
        scope_slash.pop();
    }
    format!(
        "SELECT TOP {} System.ItemPathDisplay FROM SystemIndex WHERE SCOPE='file:{}' AND System.FileName LIKE '%{}%'",
        MAX_SEARCH_RESULTS,
        escape_windows_search_sql_literal(&scope_slash),
        escape_windows_search_sql_literal(query)
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EsQueryToken {
    Arg(String),
    NegatedQuoted(String),
}

fn tokenize_everything_query(query: &str) -> Vec<EsQueryToken> {
    let chars: Vec<char> = query.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }

        // Handle negated quoted phrase: !"some folder"
        if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '"' {
            i += 2;
            let mut inner = String::new();
            while i < chars.len() && chars[i] != '"' {
                inner.push(chars[i]);
                i += 1;
            }
            if i < chars.len() && chars[i] == '"' {
                i += 1;
            }
            if !inner.is_empty() {
                tokens.push(EsQueryToken::NegatedQuoted(inner));
            }
            continue;
        }

        // Handle quoted phrase: "some file"
        if chars[i] == '"' {
            i += 1;
            let mut inner = String::new();
            while i < chars.len() && chars[i] != '"' {
                inner.push(chars[i]);
                i += 1;
            }
            if i < chars.len() && chars[i] == '"' {
                i += 1;
            }
            if !inner.is_empty() {
                tokens.push(EsQueryToken::Arg(inner));
            }
            continue;
        }

        let mut token = String::new();
        while i < chars.len() && !chars[i].is_whitespace() {
            token.push(chars[i]);
            i += 1;
        }
        if !token.is_empty() {
            tokens.push(EsQueryToken::Arg(token));
        }
    }

    tokens
}

fn wildcard_match_lower(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn match_walk_term(term_lower: &str, name_lower: &str, rel_path_lower: &str, is_dir: bool) -> bool {
    if term_lower == "folder:" || term_lower == "dir:" {
        return is_dir;
    }
    if term_lower == "file:" {
        return !is_dir;
    }
    if let Some(exts) = term_lower.strip_prefix("ext:") {
        if is_dir {
            return false;
        }
        let file_ext = Path::new(name_lower)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        return exts.split(';').any(|e| !e.is_empty() && e == file_ext);
    }
    let normalized_term = term_lower.replace('\\', "/");
    let target = if normalized_term.contains('/') {
        rel_path_lower
    } else {
        name_lower
    };
    if normalized_term.contains('*') || normalized_term.contains('?') {
        wildcard_match_lower(&normalized_term, target)
    } else {
        target.contains(&normalized_term)
    }
}

fn matches_walk_query(query: &str, name: &str, rel_path: &str, is_dir: bool) -> bool {
    let tokens = tokenize_everything_query(query);
    if tokens.is_empty() {
        return false;
    }
    let name_lower = name.to_lowercase();
    let rel_lower = rel_path.replace('\\', "/").to_lowercase();

    for tok in tokens {
        match tok {
            EsQueryToken::NegatedQuoted(inner) => {
                let term = inner.to_lowercase();
                if term.is_empty() {
                    continue;
                }
                if match_walk_term(&term, &name_lower, &rel_lower, is_dir)
                    || rel_lower.contains(&term.replace('\\', "/"))
                {
                    return false;
                }
            }
            EsQueryToken::Arg(raw) => {
                if let Some(neg) = raw.strip_prefix('!') {
                    let term = neg.to_lowercase();
                    if term.is_empty() {
                        continue;
                    }
                    if match_walk_term(&term, &name_lower, &rel_lower, is_dir)
                        || rel_lower.contains(&term.replace('\\', "/"))
                    {
                        return false;
                    }
                } else {
                    let term = raw.to_lowercase();
                    if !match_walk_term(&term, &name_lower, &rel_lower, is_dir) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn is_direct_child_of(entry_path: &Path, scope_key: &str) -> bool {
    entry_path
        .parent()
        .map(|p| normalize_path_key(&p.to_string_lossy()) == scope_key)
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn query_windows_search_index(
    scope: &Path,
    query: &str,
    show_hidden: bool,
    include_subfolders: bool,
) -> Result<Vec<FileEntry>, String> {
    // Windows Search LIKE '%query%' does not support negation/wildcards/multi-term syntax
    if query.contains('!') || query.contains('*') || query.contains('?') || query.contains(' ') {
        return Err("Advanced query requires Everything CLI or filesystem walk".to_string());
    }

    use std::collections::HashSet;
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let sql = build_windows_search_sql(scope, query);
    let ps_script = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$sql = $env:WINFINDER_SEARCH_SQL
$conn = New-Object System.Data.OleDb.OleDbConnection("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")
try {
  $conn.Open()
  $cmd = $conn.CreateCommand()
  $cmd.CommandTimeout = 4
  $cmd.CommandText = $sql
  $reader = $cmd.ExecuteReader()
  while ($reader.Read()) {
    $p = $reader.GetValue(0)
    if ($p -and $p -is [string] -and $p.Length -gt 0) {
      [Console]::Out.WriteLine($p)
    }
  }
  $reader.Close()
} finally {
  if ($conn.State -ne 'Closed') { $conn.Close() }
}
"#;

    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            ps_script,
        ])
        .env("WINFINDER_SEARCH_SQL", sql)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to query Windows Search: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Windows Search query failed: {}", stderr.trim()));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let scope_key = normalize_path_key(&scope.to_string_lossy());
    let mut seen = HashSet::new();
    let mut entries = Vec::new();

    for line in stdout.lines() {
        let raw_path = line.trim();
        if raw_path.is_empty() {
            continue;
        }
        let key = normalize_path_key(raw_path);
        if key == scope_key || !seen.insert(key) {
            continue;
        }
        let entry_path = Path::new(raw_path);
        if !include_subfolders && !is_direct_child_of(entry_path, &scope_key) {
            continue;
        }
        let Ok(metadata) = fs::metadata(entry_path) else {
            continue;
        };
        let name = display_name_for_path(entry_path);
        if !show_hidden && is_hidden_entry(&name, &metadata) {
            continue;
        }
        entries.push(file_entry_from_metadata(entry_path, name, &metadata));
        if entries.len() >= MAX_SEARCH_RESULTS {
            break;
        }
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(entries)
}

fn walk_search_directory(
    scope: &Path,
    query: &str,
    show_hidden: bool,
    include_subfolders: bool,
) -> Vec<FileEntry> {
    use std::collections::VecDeque;
    use std::time::Instant;

    let started = Instant::now();
    let mut queue = VecDeque::new();
    queue.push_back(scope.to_path_buf());

    let mut entries = Vec::new();
    let mut visited_dirs = 0usize;

    while let Some(dir) = queue.pop_front() {
        if entries.len() >= MAX_SEARCH_RESULTS
            || visited_dirs >= MAX_SEARCH_WALK_DIRS
            || started.elapsed() >= MAX_SEARCH_WALK_DURATION
        {
            break;
        }
        visited_dirs += 1;

        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };

        for item in read_dir.flatten() {
            let entry_path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            let Ok(metadata) = fs::symlink_metadata(&entry_path) else {
                continue;
            };
            if !show_hidden && is_hidden_entry(&name, &metadata) {
                continue;
            }

            let is_symlink = metadata.file_type().is_symlink();
            let effective_meta = if is_symlink {
                fs::metadata(&entry_path).unwrap_or(metadata)
            } else {
                metadata
            };
            let is_dir = effective_meta.is_dir();
            let rel_path = entry_path
                .strip_prefix(scope)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| name.clone());

            if matches_walk_query(query, &name, &rel_path, is_dir) {
                entries.push(file_entry_from_metadata(&entry_path, name, &effective_meta));
                if entries.len() >= MAX_SEARCH_RESULTS {
                    break;
                }
            }

            if include_subfolders && is_dir && !is_symlink {
                queue.push_back(entry_path);
            }
        }
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    entries
}

fn find_executable_in_paths<I, P>(dirs: I, names: &[&str]) -> Option<PathBuf>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    for dir in dirs {
        let dir_path = dir.as_ref();
        if dir_path.as_os_str().is_empty() {
            continue;
        }
        for name in names {
            let candidate = dir_path.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn find_everything_cli_in_path() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    find_executable_in_paths(
        std::env::split_paths(&path_var),
        &["es.exe", "es.cmd", "es.bat"],
    )
}

fn build_search_entries_from_paths(
    scope: &Path,
    raw_lines: &str,
    show_hidden: bool,
    include_subfolders: bool,
) -> Vec<FileEntry> {
    use std::collections::HashSet;

    let scope_key = normalize_path_key(&scope.to_string_lossy());
    let mut seen = HashSet::new();
    let mut entries = Vec::new();

    for line in raw_lines.lines() {
        let raw_path = line.trim();
        if raw_path.is_empty() {
            continue;
        }
        let key = normalize_path_key(raw_path);
        if key == scope_key || !seen.insert(key) {
            continue;
        }
        let entry_path = Path::new(raw_path);
        if !include_subfolders && !is_direct_child_of(entry_path, &scope_key) {
            continue;
        }
        let Ok(metadata) = fs::metadata(entry_path) else {
            continue;
        };
        let name = display_name_for_path(entry_path);
        if !show_hidden && is_hidden_entry(&name, &metadata) {
            continue;
        }
        entries.push(file_entry_from_metadata(entry_path, name, &metadata));
        if entries.len() >= MAX_SEARCH_RESULTS {
            break;
        }
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    entries
}

#[cfg(target_os = "windows")]
fn query_everything_cli(
    scope: &Path,
    query: &str,
    show_hidden: bool,
    include_subfolders: bool,
) -> Result<Vec<FileEntry>, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let es_path = find_everything_cli_in_path()
        .ok_or_else(|| "Everything CLI (es) is not installed in PATH".to_string())?;
    let fetch_limit = if show_hidden {
        MAX_SEARCH_RESULTS
    } else {
        MAX_SEARCH_RESULTS * 3
    };

    let mut cmd = Command::new(&es_path);
    cmd.arg("-n").arg(fetch_limit.to_string());
    if include_subfolders {
        cmd.arg("-path").arg(scope);
    } else {
        cmd.arg("-parent").arg(scope);
    }

    for token in tokenize_everything_query(query) {
        match token {
            EsQueryToken::Arg(arg) => {
                cmd.arg(arg);
            }
            EsQueryToken::NegatedQuoted(inner) => {
                let sanitized = inner.replace('"', "");
                cmd.raw_arg(format!("!\"{}\"", sanitized));
            }
        }
    }

    let output = cmd
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to run Everything CLI: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        return Err(format!("Everything CLI exited with error: {}", detail));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(build_search_entries_from_paths(
        scope,
        &stdout,
        show_hidden,
        include_subfolders,
    ))
}

fn perform_search(
    query: &str,
    scope_path: Option<&str>,
    show_hidden: bool,
    use_everything_cli: bool,
    include_subfolders: bool,
) -> Result<DirectoryListing, String> {
    let trimmed = query.trim();
    let (_home, home_path, home_name) = home_info()?;
    let scope = resolve_search_scope(scope_path)?;
    let breadcrumbs = build_breadcrumbs(&scope);

    if trimmed.is_empty() {
        return Ok(DirectoryListing {
            current_path: format!("virtual://search?q="),
            current_name: "Search".to_string(),
            home_path,
            home_name,
            breadcrumbs,
            entries: Vec::new(),
            empty_message: Some("Type to search files and folders".to_string()),
        });
    }

    #[cfg(target_os = "windows")]
    let entries = if use_everything_cli {
        match query_everything_cli(&scope, trimmed, show_hidden, include_subfolders) {
            Ok(found) => found,
            Err(_) => match query_windows_search_index(
                &scope,
                trimmed,
                show_hidden,
                include_subfolders,
            ) {
                Ok(found) if !found.is_empty() => found,
                _ => walk_search_directory(&scope, trimmed, show_hidden, include_subfolders),
            },
        }
    } else {
        match query_windows_search_index(&scope, trimmed, show_hidden, include_subfolders) {
            Ok(found) if !found.is_empty() => found,
            _ => walk_search_directory(&scope, trimmed, show_hidden, include_subfolders),
        }
    };

    #[cfg(not(target_os = "windows"))]
    let entries = {
        let _ = use_everything_cli;
        walk_search_directory(&scope, trimmed, show_hidden, include_subfolders)
    };

    Ok(DirectoryListing {
        current_path: format!("virtual://search?q={}", trimmed),
        current_name: format!("Search: \"{}\"", trimmed),
        home_path,
        home_name,
        breadcrumbs,
        entries,
        empty_message: Some(format!("No items matching \"{}\"", trimmed)),
    })
}

#[tauri::command]
async fn search_directory(
    query: String,
    scope_path: Option<String>,
    show_hidden: Option<bool>,
    include_subfolders: Option<bool>,
    store: tauri::State<'_, Arc<AppStateStore>>,
) -> Result<DirectoryListing, String> {
    let include_hidden = show_hidden.unwrap_or(false);
    let recurse_subfolders = include_subfolders.unwrap_or(true);
    let use_everything_cli = store.snapshot().settings.use_everything_cli.unwrap_or(true);
    tauri::async_runtime::spawn_blocking(move || {
        perform_search(
            &query,
            scope_path.as_deref(),
            include_hidden,
            use_everything_cli,
            recurse_subfolders,
        )
    })
    .await
    .map_err(|e| format!("Search failed: {}", e))?
}

#[tauri::command]
async fn list_directory(
    path: Option<String>,
    show_hidden: Option<bool>,
    apps_cache: tauri::State<'_, Arc<AppsCache>>,
) -> Result<DirectoryListing, String> {
    let target = path.unwrap_or_default();
    let include_hidden = show_hidden.unwrap_or(false);
    let cache = Arc::clone(apps_cache.inner());

    tauri::async_runtime::spawn_blocking(move || match target.as_str() {
        "" => {
            let (home, _, _) = home_info()?;
            list_fs_directory(&home, include_hidden)
        }
        "virtual://recents" => list_recents(include_hidden),
        "virtual://applications" => list_applications(&cache),
        "virtual://computer" => list_computer(),
        "virtual://network" => list_network(),
        "virtual://trash" => list_trash(include_hidden),
        raw => list_fs_directory(Path::new(raw), include_hidden),
    })
    .await
    .map_err(|e| format!("Failed to load location: {}", e))?
}

#[tauri::command]
fn open_item(path: String, entry_kind: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        if entry_kind == "app" {
            let aumid = path.strip_prefix("app://").unwrap_or(&path);
            Command::new("explorer.exe")
                .arg(format!("shell:AppsFolder\\{}", aumid))
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|e| format!("Failed to launch application: {}", e))?;
            return Ok(());
        }

        Command::new("cmd")
            .args(["/C", "start", "", &path])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to open item: {}", e))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let _ = entry_kind;
        std::process::Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("Failed to open item: {}", e))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = entry_kind;
        std::process::Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("Failed to open item: {}", e))?;
        Ok(())
    }
}

fn validate_external_url(raw_url: &str) -> Result<String, String> {
    let trimmed = raw_url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("Only http:// and https:// URLs can be opened.".to_string());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Invalid URL.".to_string());
    }
    Ok(trimmed.to_string())
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let safe_url = validate_external_url(&url)?;

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        Command::new("explorer.exe")
            .arg(&safe_url)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to open URL: {}", e))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&safe_url)
            .spawn()
            .map_err(|e| format!("Failed to open URL: {}", e))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&safe_url)
            .spawn()
            .map_err(|e| format!("Failed to open URL: {}", e))?;
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExternalDragResult {
    effect: String,
}

#[tauri::command]
async fn start_external_drag(
    window: tauri::Window,
    paths: Vec<String>,
) -> Result<ExternalDragResult, String> {
    if paths.is_empty() {
        return Ok(ExternalDragResult {
            effect: "none".to_string(),
        });
    }

    #[cfg(target_os = "windows")]
    {
        let hwnd_raw = window
            .hwnd()
            .map_err(|e| format!("Failed to get window handle: {}", e))?
            .0 as isize;
        let (tx, rx) = std::sync::mpsc::channel();
        window
            .run_on_main_thread(move || {
                let res = win_shell::start_ole_file_drag(hwnd_raw, &paths);
                let _ = tx.send(res);
            })
            .map_err(|e| format!("Failed to dispatch OLE drag: {}", e))?;

        tauri::async_runtime::spawn_blocking(move || {
            rx.recv()
                .map_err(|_| "OLE drag task cancelled".to_string())?
        })
        .await
        .map_err(|e| format!("OLE drag failed: {}", e))?
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, paths);
        Ok(ExternalDragResult {
            effect: "none".to_string(),
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ContextMenuResult {
    invoked: bool,
    open_in_new_tab: bool,
    rename_requested: bool,
}

#[tauri::command]
async fn show_context_menu(
    window: tauri::Window,
    path: String,
    entry_kind: String,
    is_dir: Option<bool>,
    is_trash: Option<bool>,
) -> Result<ContextMenuResult, String> {
    let dir_flag = is_dir.unwrap_or_else(|| entry_kind == "folder" || entry_kind == "drive");
    let trash_flag = is_trash.unwrap_or(false);
    #[cfg(target_os = "windows")]
    {
        let hwnd_raw = window
            .hwnd()
            .map_err(|e| format!("Failed to get window handle: {}", e))?
            .0 as isize;
        let (tx, rx) = std::sync::mpsc::channel();
        window
            .run_on_main_thread(move || {
                let res = win_shell::show_shell_context_menu(
                    hwnd_raw,
                    &path,
                    &entry_kind,
                    dir_flag,
                    trash_flag,
                );
                let _ = tx.send(res);
            })
            .map_err(|e| format!("Failed to dispatch context menu: {}", e))?;

        tauri::async_runtime::spawn_blocking(move || {
            rx.recv()
                .map_err(|_| "Context menu task cancelled".to_string())?
        })
        .await
        .map_err(|e| format!("Context menu failed: {}", e))?
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, path, entry_kind, dir_flag, trash_flag);
        Ok(ContextMenuResult {
            invoked: false,
            open_in_new_tab: false,
            rename_requested: false,
        })
    }
}

#[cfg(not(target_os = "windows"))]
static FALLBACK_CLIPBOARD: std::sync::OnceLock<Mutex<(Vec<String>, bool)>> =
    std::sync::OnceLock::new();

#[tauri::command]
fn copy_file_to_clipboard(path: String) -> Result<(), String> {
    copy_files_to_clipboard(vec![path])
}

#[tauri::command]
fn copy_files_to_clipboard(paths: Vec<String>) -> Result<(), String> {
    let valid: Vec<String> = paths
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|trimmed| {
            !trimmed.is_empty()
                && !trimmed.starts_with("virtual://")
                && !trimmed.starts_with("app://")
                && !trimmed.starts_with("trash://")
        })
        .collect();

    if valid.is_empty() {
        return Err("These items cannot be copied.".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        win_shell::copy_files_to_clipboard(&valid)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let store = FALLBACK_CLIPBOARD.get_or_init(|| Mutex::new((Vec::new(), false)));
        let mut guard = store.lock().unwrap();
        guard.0 = valid;
        guard.1 = false;
        Ok(())
    }
}

#[tauri::command]
fn cut_files_to_clipboard(paths: Vec<String>) -> Result<(), String> {
    let valid: Vec<String> = paths
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|trimmed| {
            !trimmed.is_empty()
                && !trimmed.starts_with("virtual://")
                && !trimmed.starts_with("app://")
                && !trimmed.starts_with("trash://")
                && Path::new(trimmed).file_name().is_some()
        })
        .collect();

    if valid.is_empty() {
        return Err("These items cannot be cut.".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        win_shell::cut_files_to_clipboard(&valid)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let store = FALLBACK_CLIPBOARD.get_or_init(|| Mutex::new((Vec::new(), false)));
        let mut guard = store.lock().unwrap();
        guard.0 = valid;
        guard.1 = true;
        Ok(())
    }
}

fn unique_copy_destination(dest_dir: &Path, file_name: &str, is_dir: bool) -> Result<PathBuf, String> {
    let initial = dest_dir.join(file_name);
    if fs::symlink_metadata(&initial).is_err() {
        return Ok(initial);
    }

    let (stem, ext) = if is_dir {
        (file_name.to_string(), None)
    } else if let Some(dot) = file_name.rfind('.') {
        if dot > 0 {
            (file_name[..dot].to_string(), Some(&file_name[dot..]))
        } else {
            (file_name.to_string(), None)
        }
    } else {
        (file_name.to_string(), None)
    };

    for idx in 1..=999u32 {
        let candidate_name = match (idx, ext) {
            (1, Some(e)) => format!("{} - Copy{}", stem, e),
            (1, None) => format!("{} - Copy", stem),
            (n, Some(e)) => format!("{} - Copy ({}){}", stem, n, e),
            (n, None) => format!("{} - Copy ({})", stem, n),
        };
        let candidate = dest_dir.join(candidate_name);
        if fs::symlink_metadata(&candidate).is_err() {
            return Ok(candidate);
        }
    }

    Err(format!("Too many copies of \"{}\" already exist.", file_name))
}
fn copy_dir_recursive(src: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest)
        .map_err(|e| format!("Failed to create folder \"{}\": {}", dest.display(), e))?;
    let entries = fs::read_dir(src)
        .map_err(|e| format!("Failed to read folder \"{}\": {}", src.display(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed to read entry: {}", e))?;
        let src_path = entry.path();
        let dest_path = dest.join(entry.file_name());
        let meta = fs::symlink_metadata(&src_path)
            .map_err(|e| format!("Failed to read metadata for \"{}\": {}", src_path.display(), e))?;
        if meta.is_dir() {
            copy_dir_recursive(&src_path, &dest_path)?;
        } else {
            fs::copy(&src_path, &dest_path)
                .map_err(|e| format!("Failed to copy \"{}\": {}", src_path.display(), e))?;
        }
    }
    Ok(())
}

fn copy_fs_item_to_dir(source: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    if !dest_dir.is_dir() {
        return Err("Destination is not a valid folder.".to_string());
    }
    let meta = fs::symlink_metadata(source)
        .map_err(|_| format!("Source item \"{}\" no longer exists.", source.display()))?;
    let file_name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| "Cannot determine item name.".to_string())?;
    let is_dir = meta.is_dir();

    if is_dir && is_path_within_root(&dest_dir.to_string_lossy(), &source.to_string_lossy()) {
        return Err(format!(
            "Cannot copy \"{}\" into itself or one of its subfolders.",
            file_name
        ));
    }

    let dest = unique_copy_destination(dest_dir, &file_name, is_dir)?;
    if is_dir {
        copy_dir_recursive(source, &dest)?;
    } else {
        fs::copy(source, &dest)
            .map_err(|e| format!("Failed to copy \"{}\": {}", file_name, e))?;
    }
    Ok(dest)
}

fn move_fs_item_to_dir(
    source: &Path,
    dest_dir: &Path,
    allow_unique_name: bool,
) -> Result<PathBuf, String> {
    if !dest_dir.is_dir() {
        return Err("Destination is not a valid folder.".to_string());
    }
    let meta = fs::symlink_metadata(source)
        .map_err(|_| format!("Item \"{}\" could not be found.", source.display()))?;
    let file_name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| "Cannot determine item name.".to_string())?;
    let is_dir = meta.is_dir();

    if is_dir && is_path_within_root(&dest_dir.to_string_lossy(), &source.to_string_lossy()) {
        return Err(format!(
            "Cannot move \"{}\" into itself or one of its subfolders.",
            file_name
        ));
    }

    // No-op if already in dest_dir
    if let Some(parent) = source.parent() {
        if normalize_path_key(&parent.to_string_lossy())
            == normalize_path_key(&dest_dir.to_string_lossy())
        {
            return Ok(source.to_path_buf());
        }
    }

    let target = if allow_unique_name {
        unique_copy_destination(dest_dir, &file_name, is_dir)?
    } else {
        let direct = dest_dir.join(&file_name);
        if fs::symlink_metadata(&direct).is_ok() {
            return Err(format!(
                "An item named \"{}\" already exists in \"{}\".",
                file_name,
                display_name_for_path(dest_dir)
            ));
        }
        direct
    };

    if fs::rename(source, &target).is_ok() {
        return Ok(target);
    }

    // Cross-volume fallback: copy then remove source
    if is_dir {
        copy_dir_recursive(source, &target)?;
        fs::remove_dir_all(source)
            .map_err(|e| format!("Moved \"{}\", but failed to remove original: {}", file_name, e))?;
    } else {
        fs::copy(source, &target)
            .map_err(|e| format!("Failed to move \"{}\": {}", file_name, e))?;
        fs::remove_file(source)
            .map_err(|e| format!("Moved \"{}\", but failed to remove original: {}", file_name, e))?;
    }
    Ok(target)
}

#[tauri::command]
async fn paste_from_clipboard(destination_dir: String) -> Result<Vec<String>, String> {
    let trimmed_dest = destination_dir.trim().to_string();
    if trimmed_dest.is_empty() || trimmed_dest.starts_with("virtual://") {
        return Err("Cannot paste items into this location.".to_string());
    }

    tauri::async_runtime::spawn_blocking(move || {
        let dest_dir = PathBuf::from(&trimmed_dest);
        if !dest_dir.is_dir() {
            return Err("Destination folder does not exist.".to_string());
        }

        #[cfg(target_os = "windows")]
        let (paths, is_cut) = {
            let clip = win_shell::get_clipboard_files()?;
            (clip.paths, clip.is_cut)
        };

        #[cfg(not(target_os = "windows"))]
        let (paths, is_cut) = {
            let store = FALLBACK_CLIPBOARD.get_or_init(|| Mutex::new((Vec::new(), false)));
            let guard = store.lock().unwrap();
            (guard.0.clone(), guard.1)
        };

        if paths.is_empty() {
            return Ok(Vec::new());
        }

        let mut created = Vec::with_capacity(paths.len());
        for raw_src in &paths {
            let src = Path::new(raw_src);
            let target = if is_cut {
                move_fs_item_to_dir(src, &dest_dir, true)?
            } else {
                copy_fs_item_to_dir(src, &dest_dir)?
            };
            created.push(target.to_string_lossy().into_owned());
        }

        if is_cut && !created.is_empty() {
            #[cfg(target_os = "windows")]
            win_shell::clear_clipboard();

            #[cfg(not(target_os = "windows"))]
            {
                let store = FALLBACK_CLIPBOARD.get_or_init(|| Mutex::new((Vec::new(), false)));
                let mut guard = store.lock().unwrap();
                guard.0.clear();
                guard.1 = false;
            }
        }

        Ok(created)
    })
    .await
    .map_err(|e| format!("Paste failed: {}", e))?
}

fn prune_redundant_delete_paths(paths: Vec<String>) -> Vec<String> {
    let mut deduped: Vec<(String, String)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    for raw in paths {
        let norm = normalize_for_subtree_check(&raw);
        if norm.is_empty() || !seen.insert(norm.clone()) {
            continue;
        }
        deduped.push((raw, norm));
    }

    let mut result: Vec<String> = Vec::with_capacity(deduped.len());
    for (idx, (path, norm)) in deduped.iter().enumerate() {
        let has_ancestor = deduped.iter().enumerate().any(|(other_idx, (other_path, other_norm))| {
            other_idx != idx && other_norm != norm && is_path_within_root(path, other_path)
        });
        if !has_ancestor {
            result.push(path.clone());
        }
    }

    result
}

#[tauri::command]
async fn delete_item(path: String) -> Result<(), String> {
    delete_items(vec![path]).await
}

#[tauri::command]
async fn delete_items(paths: Vec<String>) -> Result<(), String> {
    let valid: Vec<String> = prune_redundant_delete_paths(
        paths
            .into_iter()
            .map(|p| p.trim().to_string())
            .filter(|trimmed| {
                !trimmed.is_empty()
                    && !trimmed.starts_with("virtual://")
                    && !trimmed.starts_with("app://")
                    && !trimmed.starts_with("trash://")
            })
            .collect(),
    );

    if valid.is_empty() {
        return Err("These items cannot be deleted.".to_string());
    }

    tauri::async_runtime::spawn_blocking(move || {
        let existing: Vec<String> = valid
            .into_iter()
            .filter(|p| fs::symlink_metadata(Path::new(p)).is_ok())
            .collect();
        if existing.is_empty() {
            return Err("The items to delete could not be found.".to_string());
        }

        #[cfg(target_os = "windows")]
        {
            win_shell::move_items_to_recycle_bin(&existing)
        }

        #[cfg(target_os = "macos")]
        {
            let trash_dir = dirs::home_dir()
                .map(|h| h.join(".Trash"))
                .ok_or_else(|| "Could not locate Trash folder.".to_string())?;
            fs::create_dir_all(&trash_dir)
                .map_err(|e| format!("Could not access Trash folder: {}", e))?;
            for p in &existing {
                move_fs_item_to_dir(Path::new(p), &trash_dir, true)?;
            }
            Ok(())
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let trash_dir = dirs::data_local_dir()
                .map(|d| d.join("Trash").join("files"))
                .ok_or_else(|| "Could not locate Trash folder.".to_string())?;
            fs::create_dir_all(&trash_dir)
                .map_err(|e| format!("Could not access Trash folder: {}", e))?;
            for p in &existing {
                move_fs_item_to_dir(Path::new(p), &trash_dir, true)?;
            }
            Ok(())
        }
    })
    .await
    .map_err(|e| format!("Delete failed: {}", e))?
}

#[tauri::command]
async fn move_item(source_path: String, destination_dir: String) -> Result<String, String> {
    let mut moved = move_items(vec![source_path], destination_dir).await?;
    moved
        .pop()
        .ok_or_else(|| "Move failed.".to_string())
}

#[tauri::command]
async fn move_items(
    source_paths: Vec<String>,
    destination_dir: String,
) -> Result<Vec<String>, String> {
    let dest_trimmed = destination_dir.trim().to_string();
    if dest_trimmed.is_empty() || dest_trimmed.starts_with("virtual://") {
        return Err("Cannot move items into this location.".to_string());
    }

    let valid: Vec<String> = source_paths
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|src| {
            !src.is_empty()
                && !src.starts_with("virtual://")
                && !src.starts_with("app://")
                && !src.starts_with("trash://")
        })
        .collect();

    if valid.is_empty() {
        return Err("These items cannot be moved.".to_string());
    }

    tauri::async_runtime::spawn_blocking(move || {
        let dest_path = Path::new(&dest_trimmed);
        let mut moved = Vec::with_capacity(valid.len());
        let mut first_err: Option<String> = None;

        for src in &valid {
            match move_fs_item_to_dir(Path::new(src), dest_path, false) {
                Ok(target) => moved.push(target.to_string_lossy().into_owned()),
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
        }

        if let Some(err) = first_err {
            if moved.is_empty() {
                return Err(err);
            }
        }

        Ok(moved)
    })
    .await
    .map_err(|e| format!("Move failed: {}", e))?
}

#[tauri::command]
fn reveal_in_file_manager(path: String, select: Option<bool>) -> Result<(), String> {
    let should_select = select.unwrap_or(true);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let mut cmd = Command::new("explorer.exe");
        if should_select {
            cmd.arg(format!("/select,{}", path));
        } else {
            cmd.arg(&path);
        }
        cmd.creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to open File Explorer: {}", e))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("open");
        if should_select {
            cmd.args(["-R", &path]);
        } else {
            cmd.arg(&path);
        }
        cmd.spawn()
            .map_err(|e| format!("Failed to reveal in Finder: {}", e))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let target = if should_select {
            Path::new(&path)
                .parent()
                .unwrap_or_else(|| Path::new(&path))
        } else {
            Path::new(&path)
        };
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("Failed to open file manager: {}", e))?;
        Ok(())
    }
}

#[tauri::command]
fn create_new_folder(parent_path: String) -> Result<String, String> {
    let parent = Path::new(&parent_path);
    if !parent.is_dir() {
        return Err("Cannot create a folder in this location".to_string());
    }

    let mut candidate = parent.join("New folder");
    let mut index = 2u32;
    while candidate.exists() {
        if index > 999 {
            return Err("Too many folders named 'New folder' already exist".to_string());
        }
        candidate = parent.join(format!("New folder ({})", index));
        index += 1;
    }

    fs::create_dir(&candidate).map_err(|e| format!("Failed to create folder: {}", e))?;
    Ok(candidate.to_string_lossy().into_owned())
}

fn create_new_file_in_dir(
    parent_path: &Path,
    base_name: &str,
    extension: Option<&str>,
) -> Result<String, String> {
    if !parent_path.is_dir() {
        return Err("Cannot create a file in this location".to_string());
    }

    let stem = base_name.trim();
    let stem = if stem.is_empty() {
        "New Text Document"
    } else {
        stem
    };
    let clean_ext = extension
        .map(|e| e.trim().trim_start_matches('.'))
        .filter(|e| !e.is_empty());

    let make_name = |idx: u32| -> String {
        match (idx, clean_ext) {
            (1, Some(ext)) => format!("{}.{}", stem, ext),
            (1, None) => stem.to_string(),
            (n, Some(ext)) => format!("{} ({}).{}", stem, n, ext),
            (n, None) => format!("{} ({})", stem, n),
        }
    };

    let mut candidate = parent_path.join(make_name(1));
    let mut index = 2u32;
    while fs::symlink_metadata(&candidate).is_ok() {
        if index > 999 {
            return Err(format!("Too many files named '{}' already exist", stem));
        }
        candidate = parent_path.join(make_name(index));
        index += 1;
    }

    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&candidate)
        .map_err(|e| format!("Failed to create file: {}", e))?;

    Ok(candidate.to_string_lossy().into_owned())
}

#[tauri::command]
fn create_new_file(
    parent_path: String,
    base_name: Option<String>,
    extension: Option<String>,
) -> Result<String, String> {
    create_new_file_in_dir(
        Path::new(&parent_path),
        base_name.as_deref().unwrap_or("New Text Document"),
        extension.as_deref(),
    )
}

#[cfg(target_os = "windows")]
fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn validate_rename_name(raw_name: &str) -> Result<String, String> {
    let name = raw_name.trim();
    if name.is_empty() {
        return Err("Name cannot be empty.".to_string());
    }
    if name == "." || name == ".." {
        return Err("Invalid name.".to_string());
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err("Name cannot contain path separators.".to_string());
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("Name contains invalid control characters.".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        const INVALID_WIN_CHARS: &[char] = &['<', '>', ':', '"', '|', '?', '*'];
        if name.chars().any(|c| INVALID_WIN_CHARS.contains(&c)) {
            return Err(
                "Name cannot contain any of the following characters: < > : \" / \\ | ? *"
                    .to_string(),
            );
        }
        if name.ends_with('.') {
            return Err("Name cannot end with a period.".to_string());
        }
        if is_windows_reserved_name(name) {
            return Err(format!("\"{}\" is a reserved device name on Windows.", name));
        }
    }

    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(name.to_string()),
        _ => Err("Invalid name.".to_string()),
    }
}

fn rename_fs_item(path: &str, new_name: &str) -> Result<String, String> {
    let trimmed_path = path.trim();
    if trimmed_path.is_empty()
        || trimmed_path.starts_with("virtual://")
        || trimmed_path.starts_with("app://")
        || trimmed_path.starts_with("trash://")
    {
        return Err("This item cannot be renamed.".to_string());
    }

    let source = Path::new(trimmed_path);
    let source_meta = fs::symlink_metadata(source)
        .map_err(|_| "The item to rename could not be found.".to_string())?;

    let parent = source
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "Cannot rename a root drive or folder.".to_string())?;

    let current_name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| "Cannot determine current item name.".to_string())?;

    let validated = validate_rename_name(new_name)?;
    if validated == current_name {
        return Ok(source.to_string_lossy().into_owned());
    }

    let target = parent.join(&validated);
    let is_case_only = current_name.to_lowercase() == validated.to_lowercase();

    if is_case_only {
        #[cfg(not(target_os = "windows"))]
        {
            if let Ok(target_meta) = fs::symlink_metadata(&target) {
                use std::os::unix::fs::MetadataExt;
                if target_meta.dev() != source_meta.dev() || target_meta.ino() != source_meta.ino()
                {
                    return Err(format!(
                        "An item named \"{}\" already exists in this location.",
                        validated
                    ));
                }
            }
        }
        #[cfg(target_os = "windows")]
        let _ = &source_meta;

        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut temp_path = parent.join(format!(".winfinder-rename-tmp-{}-{}", pid, nanos));
        let mut attempt = 0u32;
        while fs::symlink_metadata(&temp_path).is_ok() {
            attempt += 1;
            temp_path = parent.join(format!(
                ".winfinder-rename-tmp-{}-{}-{}",
                pid, nanos, attempt
            ));
        }

        fs::rename(source, &temp_path)
            .map_err(|e| format!("Failed to rename \"{}\": {}", current_name, e))?;
        if let Err(e) = fs::rename(&temp_path, &target) {
            let _ = fs::rename(&temp_path, source);
            return Err(format!("Failed to rename \"{}\": {}", current_name, e));
        }
        return Ok(target.to_string_lossy().into_owned());
    }

    if fs::symlink_metadata(&target).is_ok() {
        return Err(format!(
            "An item named \"{}\" already exists in this location.",
            validated
        ));
    }

    fs::rename(source, &target)
        .map_err(|e| format!("Failed to rename \"{}\": {}", current_name, e))?;
    Ok(target.to_string_lossy().into_owned())
}

#[tauri::command]
fn rename_item(path: String, new_name: String) -> Result<String, String> {
    rename_fs_item(&path, &new_name)
}

#[tauri::command]
fn open_in_terminal(path: String) -> Result<(), String> {
    let raw = Path::new(&path);
    let dir = if raw.is_dir() {
        raw.to_path_buf()
    } else if raw.exists() {
        raw.parent()
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .ok_or_else(|| "Cannot determine parent folder for this item".to_string())?
    } else {
        return Err("Cannot open terminal for this location".to_string());
    };
    let dir_str = dir.to_string_lossy().into_owned();

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        // Prefer Windows Terminal if installed, otherwise fall back to PowerShell
        if Command::new("wt.exe")
            .args(["-d", &dir_str])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .is_ok()
        {
            return Ok(());
        }

        Command::new("cmd")
            .args(["/C", "start", "powershell.exe", "-NoExit"])
            .current_dir(&dir)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to open Terminal: {}", e))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-a", "Terminal", &dir_str])
            .spawn()
            .map_err(|e| format!("Failed to open Terminal: {}", e))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = dir_str;
        std::process::Command::new("x-terminal-emulator")
            .current_dir(&dir)
            .spawn()
            .map_err(|e| format!("Failed to open Terminal: {}", e))?;
        Ok(())
    }
}

#[tauri::command]
async fn share_with_os(window: tauri::Window, path: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let hwnd_raw = window
            .hwnd()
            .map_err(|e| format!("Failed to get window handle: {}", e))?
            .0 as isize;
        let (tx, rx) = std::sync::mpsc::channel();
        window
            .run_on_main_thread(move || {
                let res = win_shell::show_windows_share_sheet(hwnd_raw, &path);
                let _ = tx.send(res);
            })
            .map_err(|e| format!("Failed to open Windows Share: {}", e))?;

        tauri::async_runtime::spawn_blocking(move || {
            rx.recv()
                .map_err(|_| "Windows Share task cancelled".to_string())?
        })
        .await
        .map_err(|e| format!("Windows Share failed: {}", e))?
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, path);
        Err("Native OS Share is not yet implemented on this OS".to_string())
    }
}

struct InitialPath(Option<String>);

fn resolve_path_from_args_in_dir<I, S>(args: I, cwd: Option<&Path>) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let raw = cli::extract_cli_path_arg(args)?;
    let home = dirs::home_dir();
    cli::resolve_cli_path_with(&raw, home.as_deref(), cwd)
}

fn resolve_initial_path_from_args<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let cwd = std::env::current_dir().ok();
    resolve_path_from_args_in_dir(args, cwd.as_deref())
}

struct AppQuitFlag(AtomicBool);

fn capture_window_bounds(window: &tauri::WebviewWindow, store: &AppStateStore) {
    if !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    if let Ok(size) = window.inner_size() {
        if size.width > 0 && size.height > 0 {
            store.update_window_size(size.width, size.height, maximized);
        }
    }
    if !maximized {
        if let Ok(pos) = window.outer_position() {
            store.update_window_position(pos.x, pos.y);
        }
    }
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    exit_application(&app);
}

#[tauri::command]
fn get_initial_path(initial_path: tauri::State<'_, InitialPath>) -> Option<String> {
    initial_path.0.clone()
}

#[tauri::command]
fn load_app_state(store: tauri::State<'_, Arc<AppStateStore>>) -> PersistedAppState {
    store.snapshot()
}

#[tauri::command]
fn save_panel_states(
    active_panel: String,
    panels: BTreeMap<String, PanelState>,
    store: tauri::State<'_, Arc<AppStateStore>>,
) {
    store.update_panels(active_panel, panels);
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedGoToPath {
    pub directory_path: String,
    pub select_file_path: Option<String>,
}

fn strip_wrapping_quotes(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return trimmed[1..trimmed.len() - 1].trim();
        }
    }
    trimmed
}

fn expand_env_vars(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '%') {
                let end = i + 1 + rel_end;
                let var_name: String = chars[i + 1..end].iter().collect();
                if !var_name.is_empty()
                    && !var_name.contains('/')
                    && !var_name.contains('\\')
                {
                    if let Ok(val) = std::env::var(&var_name) {
                        out.push_str(&val);
                        i = end + 1;
                        continue;
                    }
                }
            }
            out.push('%');
            i += 1;
        } else if chars[i] == '$' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                if let Some(rel_end) = chars[i + 2..].iter().position(|&c| c == '}') {
                    let end = i + 2 + rel_end;
                    let var_name: String = chars[i + 2..end].iter().collect();
                    if !var_name.is_empty() {
                        if let Ok(val) = std::env::var(&var_name) {
                            out.push_str(&val);
                            i = end + 1;
                            continue;
                        }
                    }
                }
                out.push('$');
                i += 1;
            } else if i + 1 < chars.len() && (chars[i + 1].is_ascii_alphabetic() || chars[i + 1] == '_') {
                let mut end = i + 2;
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                let var_name: String = chars[i + 1..end].iter().collect();
                if let Ok(val) = std::env::var(&var_name) {
                    out.push_str(&val);
                    i = end;
                    continue;
                }
                out.push('$');
                i += 1;
            } else {
                out.push('$');
                i += 1;
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }

    out
}

fn normalize_path_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    let mut has_root = false;

    for comp in path.components() {
        match comp {
            Component::Prefix(prefix) => {
                out.push(prefix.as_os_str());
            }
            Component::RootDir => {
                has_root = true;
                out.push(comp.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !has_root {
                    out.push(comp.as_os_str());
                }
            }
            Component::Normal(seg) => {
                out.push(seg);
            }
        }
    }

    if out.as_os_str().is_empty() {
        path.to_path_buf()
    } else {
        out
    }
}

fn resolve_user_path(raw_path: &str, base_dir: Option<&str>) -> Result<ResolvedGoToPath, String> {
    let cleaned = strip_wrapping_quotes(raw_path);
    if cleaned.is_empty() {
        return Err("Please enter a folder or file path.".to_string());
    }

    let expanded = expand_env_vars(cleaned);
    let expanded = expanded.trim();
    if expanded.is_empty() {
        return Err("Please enter a folder or file path.".to_string());
    }

    let mut candidate = if expanded == "~" {
        dirs::home_dir().ok_or_else(|| "Could not locate home directory.".to_string())?
    } else if let Some(rest) = expanded.strip_prefix("~/").or_else(|| expanded.strip_prefix("~\\")) {
        let home = dirs::home_dir().ok_or_else(|| "Could not locate home directory.".to_string())?;
        home.join(rest)
    } else {
        #[cfg(target_os = "windows")]
        let adjusted = if expanded.len() == 2
            && expanded.as_bytes()[0].is_ascii_alphabetic()
            && expanded.as_bytes()[1] == b':'
        {
            format!("{}\\", expanded)
        } else {
            expanded.to_string()
        };

        #[cfg(not(target_os = "windows"))]
        let adjusted = expanded.to_string();

        PathBuf::from(adjusted)
    };

    if !candidate.is_absolute() {
        let base = base_dir
            .map(str::trim)
            .filter(|b| !b.is_empty() && !b.starts_with("virtual://"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(dirs::home_dir)
            .ok_or_else(|| "Could not determine base folder for relative path.".to_string())?;
        candidate = base.join(candidate);
    }

    let resolved = normalize_path_lexical(&candidate);

    let metadata = fs::metadata(&resolved)
        .map_err(|_| format!("The folder \"{}\" can't be found.", cleaned))?;

    if metadata.is_dir() {
        Ok(ResolvedGoToPath {
            directory_path: resolved.to_string_lossy().into_owned(),
            select_file_path: None,
        })
    } else {
        let parent = resolved
            .parent()
            .filter(|p| p.is_dir())
            .ok_or_else(|| format!("Cannot open parent folder for \"{}\".", cleaned))?;
        Ok(ResolvedGoToPath {
            directory_path: parent.to_string_lossy().into_owned(),
            select_file_path: Some(resolved.to_string_lossy().into_owned()),
        })
    }
}

#[tauri::command]
fn resolve_go_to_path(
    raw_path: String,
    base_dir: Option<String>,
) -> Result<ResolvedGoToPath, String> {
    resolve_user_path(&raw_path, base_dir.as_deref())
}

#[tauri::command]
fn resolve_panel_path(saved_path: Option<String>, root_path: String) -> String {
    resolve_existing_dir(saved_path.as_deref(), &root_path)
}

#[tauri::command]
fn save_custom_favorites(
    favorites: Vec<FavoriteFolder>,
    store: tauri::State<'_, Arc<AppStateStore>>,
) {
    store.update_custom_favorites(favorites);
}

#[tauri::command]
fn save_show_hidden_paths(
    paths: Vec<String>,
    store: tauri::State<'_, Arc<AppStateStore>>,
) {
    store.update_show_hidden_paths(paths);
}

#[tauri::command]
fn save_settings(
    app: tauri::AppHandle,
    settings: AppSettings,
    store: tauri::State<'_, Arc<AppStateStore>>,
) {
    let use_beige = settings.use_beige_app_icon;
    let keep_in_bg = settings.keep_running_in_background;
    let launch_on_startup = keep_in_bg && settings.launch_on_startup;
    store.update_settings(settings);
    if let Some(window) = app.get_webview_window("main") {
        apply_app_icon(&window, use_beige, true);
    }
    sync_tray_icon(&app, keep_in_bg, use_beige);
    sync_launch_on_startup(launch_on_startup);
}

struct DirWatcherManager {
    state: Mutex<DirWatcherState>,
}

enum ActiveWatcher {
    #[cfg(target_os = "windows")]
    Win(win_shell::WinDirWatchHandle),
    Poll {
        stop: Arc<(Mutex<bool>, Condvar)>,
        join: Option<std::thread::JoinHandle<()>>,
    },
}

impl ActiveWatcher {
    fn stop(mut self) {
        match &mut self {
            #[cfg(target_os = "windows")]
            ActiveWatcher::Win(h) => h.stop(),
            ActiveWatcher::Poll { stop, join } => {
                {
                    let mut stopped = stop.0.lock().unwrap();
                    *stopped = true;
                    stop.1.notify_all();
                }
                if let Some(j) = join.take() {
                    let _ = j.join();
                }
            }
        }
    }
}

struct DirWatcherState {
    watched_path: Option<String>,
    handle: Option<ActiveWatcher>,
}

fn dir_fingerprint(path: &Path) -> Option<(Option<std::time::SystemTime>, usize)> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok();
    let count = fs::read_dir(path).ok()?.count();
    Some((modified, count))
}

impl DirWatcherManager {
    fn new() -> Self {
        Self {
            state: Mutex::new(DirWatcherState {
                watched_path: None,
                handle: None,
            }),
        }
    }

    fn stop(&self) {
        let old = {
            let mut guard = self.state.lock().unwrap();
            guard.watched_path = None;
            guard.handle.take()
        };
        if let Some(h) = old {
            h.stop();
        }
    }

    fn watch(&self, app: tauri::AppHandle, target_path: Option<String>) {
        let next_path = target_path
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty() && !p.starts_with("virtual://") && Path::new(p).is_dir());

        let old = {
            let mut guard = self.state.lock().unwrap();
            let same = match (&guard.watched_path, &next_path) {
                (Some(a), Some(b)) => normalize_path_key(a) == normalize_path_key(b),
                (None, None) => true,
                _ => false,
            };
            if same {
                return;
            }
            guard.watched_path = next_path.clone();
            guard.handle.take()
        };

        if let Some(h) = old {
            h.stop();
        }

        let Some(watch_path) = next_path else {
            return;
        };

        let watcher = Self::spawn_watcher(app, watch_path.clone());
        let mut guard = self.state.lock().unwrap();
        if guard
            .watched_path
            .as_deref()
            .map(|p| normalize_path_key(p) == normalize_path_key(&watch_path))
            .unwrap_or(false)
        {
            guard.handle = Some(watcher);
        } else {
            drop(guard);
            watcher.stop();
        }
    }

    fn spawn_watcher(app: tauri::AppHandle, path: String) -> ActiveWatcher {
        #[cfg(target_os = "windows")]
        {
            let app_clone = app.clone();
            if let Ok(handle) = win_shell::start_directory_watcher(path.clone(), move |changed| {
                let _ = app_clone.emit("directory-changed", changed.to_string());
            }) {
                return ActiveWatcher::Win(handle);
            }
        }

        // Cross-platform / fallback lightweight polling watcher
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let stop_clone = Arc::clone(&stop);
        let join = std::thread::spawn(move || {
            let p = PathBuf::from(&path);
            let mut last = dir_fingerprint(&p);
            let interval = Duration::from_secs(2);
            loop {
                let guard = stop_clone.0.lock().unwrap();
                if *guard {
                    break;
                }
                let (guard, _) = stop_clone.1.wait_timeout(guard, interval).unwrap();
                if *guard {
                    break;
                }
                drop(guard);

                let current = dir_fingerprint(&p);
                if current != last {
                    last = current;
                    let _ = app.emit("directory-changed", path.clone());
                }
            }
        });

        ActiveWatcher::Poll {
            stop,
            join: Some(join),
        }
    }
}

#[tauri::command]
fn watch_directory(
    app: tauri::AppHandle,
    path: Option<String>,
    watcher: tauri::State<'_, Arc<DirWatcherManager>>,
) {
    if let Some(window) = app.get_webview_window("main") {
        if !window.is_visible().unwrap_or(true) {
            watcher.stop();
            return;
        }
    }
    watcher.watch(app, path);
}

#[tauri::command]
fn check_everything_cli_installed() -> bool {
    #[cfg(target_os = "windows")]
    {
        find_everything_cli_in_path().is_some()
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[tauri::command]
fn check_directory_exists(path: String) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.starts_with("virtual://") {
        return false;
    }
    Path::new(trimmed).is_dir()
}

#[tauri::command]
fn validate_favorite_dirs(paths: Vec<String>) -> Vec<FavoriteFolder> {
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for raw in paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("virtual://") {
            continue;
        }
        let p = Path::new(trimmed);
        if !p.is_dir() {
            continue;
        }
        let key = normalize_path_key(trimmed);
        if !seen.insert(key) {
            continue;
        }
        result.push(FavoriteFolder {
            name: display_name_for_path(p),
            path: trimmed.to_string(),
        });
    }
    result
}

#[tauri::command]
async fn unlock_bitlocker_drive(
    window: tauri::Window,
    path: String,
) -> Result<UnlockDriveResult, String> {
    #[cfg(target_os = "windows")]
    {
        let hwnd_raw = window
            .hwnd()
            .map_err(|e| format!("Failed to get window handle: {}", e))?
            .0 as isize;
        tauri::async_runtime::spawn_blocking(move || {
            win_shell::prompt_bitlocker_unlock(hwnd_raw, &path)
        })
        .await
        .map_err(|e| format!("BitLocker unlock task failed: {}", e))?
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        Ok(UnlockDriveResult {
            unlocked: false,
            cancelled: false,
            drive_root: path,
            message: Some("BitLocker unlock is only supported on Windows.".to_string()),
        })
    }
}

#[tauri::command]
async fn empty_trash() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(target_os = "windows")]
        {
            win_shell::empty_recycle_bin()
        }

        #[cfg(target_os = "macos")]
        {
            if let Some(trash_dir) = dirs::home_dir().map(|h| h.join(".Trash")) {
                clear_dir_contents(&trash_dir)?;
            }
            Ok(())
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            if let Some(base) = dirs::data_local_dir().map(|d| d.join("Trash")) {
                clear_dir_contents(&base.join("files"))?;
                clear_dir_contents(&base.join("info"))?;
            }
            Ok(())
        }
    })
    .await
    .map_err(|e| format!("Failed to empty Trash: {}", e))?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let apps_cache = AppsCache::new();
    let apps_cache_for_setup = Arc::clone(&apps_cache);
    let state_store = AppStateStore::load();
    let dir_watcher = Arc::new(DirWatcherManager::new());
    let launch_in_background = cli::has_background_flag(std::env::args().skip(1));
    let initial_path_value = resolve_initial_path_from_args(std::env::args().skip(1));
    let has_initial_path = initial_path_value.is_some();
    let initial_path = InitialPath(initial_path_value);
    let window_ready = Arc::new(AtomicBool::new(false));
    let window_ready_for_setup = Arc::clone(&window_ready);
    let window_ready_for_events = Arc::clone(&window_ready);

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            let cwd_path = if cwd.trim().is_empty() {
                None
            } else {
                Some(Path::new(&cwd))
            };
            let target_path = resolve_path_from_args_in_dir(args.iter().skip(1), cwd_path);
            let is_background_launch = cli::has_background_flag(args.iter().skip(1));
            if is_background_launch && target_path.is_none() {
                return;
            }

            reveal_main_window(app);

            if let Some(path) = target_path {
                let _ = app.emit("open-path", path);
            }
        }))
        .manage(apps_cache)
        .manage(Arc::clone(&state_store))
        .manage(Arc::clone(&dir_watcher))
        .manage(initial_path)
        .manage(AppQuitFlag(AtomicBool::new(false)))
        .setup(move |app| {
            apps_cache_for_setup.start_preload(Some(app.handle().clone()));
            if let Some(window) = app.get_webview_window("main") {
                let store = app.state::<Arc<AppStateStore>>();
                let snapshot = store.snapshot();
                if let Some(win_state) = &snapshot.window {
                    restore_window_state(&window, win_state);
                }
                if snapshot.settings.use_beige_app_icon {
                    apply_app_icon(&window, true, false);
                } else {
                    #[cfg(target_os = "windows")]
                    if let Ok(hwnd) = window.hwnd() {
                        win_shell::sync_window_app_user_model_properties(
                            hwnd.0 as isize,
                            false,
                            None,
                        );
                    }
                }
                let start_hidden = launch_in_background
                    && snapshot.settings.keep_running_in_background
                    && !has_initial_path;
                if !start_hidden {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
                if snapshot.settings.use_beige_app_icon {
                    apply_app_icon(&window, true, true);
                }
                sync_tray_icon(
                    app.handle(),
                    snapshot.settings.keep_running_in_background,
                    snapshot.settings.use_beige_app_icon,
                );
                sync_launch_on_startup(
                    snapshot.settings.keep_running_in_background
                        && snapshot.settings.launch_on_startup,
                );
            }
            window_ready_for_setup.store(true, Ordering::Release);
            Ok(())
        })
        .on_window_event(move |window, event| {
            if window.label() != "main" {
                return;
            }
            let store = window.state::<Arc<AppStateStore>>();
            match event {
                tauri::WindowEvent::Resized(size) => {
                    if !window_ready_for_events.load(Ordering::Acquire) {
                        return;
                    }
                    if size.width == 0 || size.height == 0 {
                        return;
                    }
                    if window.is_minimized().unwrap_or(false) {
                        return;
                    }
                    let maximized = window.is_maximized().unwrap_or(false);
                    store.update_window_size(size.width, size.height, maximized);
                }
                tauri::WindowEvent::Moved(pos) => {
                    if !window_ready_for_events.load(Ordering::Acquire) {
                        return;
                    }
                    if window.is_minimized().unwrap_or(false) {
                        return;
                    }
                    let maximized = window.is_maximized().unwrap_or(false);
                    if !maximized {
                        store.update_window_position(pos.x, pos.y);
                    }
                }
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    // Capture current bounds if window is visible and not minimized
                    if window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false)
                    {
                        let maximized = window.is_maximized().unwrap_or(false);
                        if let Ok(size) = window.inner_size() {
                            if size.width > 0 && size.height > 0 {
                                store.update_window_size(size.width, size.height, maximized);
                            }
                        }
                        if !maximized {
                            if let Ok(pos) = window.outer_position() {
                                store.update_window_position(pos.x, pos.y);
                            }
                        }
                    }
                    store.save_now();
                    let watcher = window.state::<Arc<DirWatcherManager>>();
                    watcher.stop();

                    let quit_flag = window.state::<AppQuitFlag>();
                    if !quit_flag.0.load(Ordering::Acquire)
                        && store.snapshot().settings.keep_running_in_background
                    {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
                tauri::WindowEvent::Destroyed => {
                    store.save_now();
                    let watcher = window.state::<Arc<DirWatcherManager>>();
                    watcher.stop();
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_home_dir,
            get_sidebar_locations,
            get_initial_path,
            list_directory,
            search_directory,
            open_item,
            open_external_url,
            show_context_menu,
            start_external_drag,
            copy_file_to_clipboard,
            copy_files_to_clipboard,
            cut_files_to_clipboard,
            paste_from_clipboard,
            delete_item,
            delete_items,
            move_item,
            move_items,
            reveal_in_file_manager,
            create_new_folder,
            create_new_file,
            rename_item,
            open_in_terminal,
            share_with_os,
            watch_directory,
            load_app_state,
            save_panel_states,
            resolve_panel_path,
            resolve_go_to_path,
            save_custom_favorites,
            save_show_hidden_paths,
            save_settings,
            check_everything_cli_installed,
            check_directory_exists,
            validate_favorite_dirs,
            unlock_bitlocker_drive,
            empty_trash,
            read_file_preview,
            quit_app
        ])
        .run(tauri::generate_context!())
        .expect("error while running WinFinder");
}

const MAX_TEXT_PREVIEW_BYTES: usize = 512 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextFilePreview {
    pub content: String,
    pub truncated: bool,
    pub total_bytes: u64,
    pub bytes_read: usize,
    pub is_binary: bool,
}

fn read_file_preview_impl(path_str: &str, max_bytes: usize) -> Result<TextFilePreview, String> {
    use std::io::Read;

    let trimmed = path_str.trim();
    if trimmed.is_empty() || trimmed.starts_with("virtual://") {
        return Err("Cannot preview virtual or empty path.".to_string());
    }

    let path = Path::new(trimmed);
    let meta = fs::metadata(path).map_err(|e| format!("Unable to read file metadata: {e}"))?;
    if meta.is_dir() {
        return Err("Cannot preview a directory as text.".to_string());
    }

    let total_bytes = meta.len();
    let cap = max_bytes.clamp(1024, 2 * 1024 * 1024);
    let mut file = fs::File::open(path).map_err(|e| format!("Unable to open file: {e}"))?;
    let mut buf = Vec::with_capacity((total_bytes as usize).min(cap));
    file.by_ref()
        .take(cap as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Unable to read file: {e}"))?;

    let bytes_read = buf.len();
    let truncated = total_bytes > bytes_read as u64;

    let sample_len = bytes_read.min(8192);
    let is_utf16_le = bytes_read >= 2 && buf[0] == 0xFF && buf[1] == 0xFE;
    let is_utf16_be = bytes_read >= 2 && buf[0] == 0xFE && buf[1] == 0xFF;

    if !is_utf16_le && !is_utf16_be && buf[..sample_len].contains(&0) {
        return Ok(TextFilePreview {
            content: String::new(),
            truncated,
            total_bytes,
            bytes_read,
            is_binary: true,
        });
    }

    let content = if is_utf16_le {
        let u16s: Vec<u16> = buf[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else if is_utf16_be {
        let u16s: Vec<u16> = buf[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        let slice = buf.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&buf);
        String::from_utf8_lossy(slice).into_owned()
    };

    Ok(TextFilePreview {
        content,
        truncated,
        total_bytes,
        bytes_read,
        is_binary: false,
    })
}

#[tauri::command]
fn read_file_preview(path: String, max_bytes: Option<usize>) -> Result<TextFilePreview, String> {
    read_file_preview_impl(&path, max_bytes.unwrap_or(MAX_TEXT_PREVIEW_BYTES))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_app_state_defaults_settings_when_missing() {
        let legacy_json = r#"{"activePanel":"home","panels":{}}"#;
        let state: PersistedAppState = serde_json::from_str(legacy_json).unwrap();
        assert!(!state.settings.use_windows_window_controls);
        assert_eq!(state.settings.use_everything_cli, None);
        assert_eq!(state.settings.theme, "light");
        assert_eq!(
            state.settings.sidebar_visibility,
            SidebarVisibilitySettings::default()
        );
        assert!(state.settings.sidebar_visibility.recents);
        assert!(state.settings.sidebar_visibility.home);
        assert!(state.settings.sidebar_visibility.trash);

        let explicit_json =
            r#"{"activePanel":"home","panels":{},"settings":{"useEverythingCli":false}}"#;
        let explicit_state: PersistedAppState = serde_json::from_str(explicit_json).unwrap();
        assert_eq!(explicit_state.settings.use_everything_cli, Some(false));
    }

    #[test]
    fn persisted_app_state_defaults_partial_sidebar_visibility() {
        let partial_json = r#"{"activePanel":"home","panels":{},"settings":{"sidebarVisibility":{"recents":false,"network":false}}}"#;
        let state: PersistedAppState = serde_json::from_str(partial_json).unwrap();
        assert!(!state.settings.sidebar_visibility.recents);
        assert!(!state.settings.sidebar_visibility.network);
        assert!(state.settings.sidebar_visibility.applications);
        assert!(state.settings.sidebar_visibility.desktop);
        assert!(state.settings.sidebar_visibility.documents);
        assert!(state.settings.sidebar_visibility.downloads);
        assert!(state.settings.sidebar_visibility.home);
        assert!(state.settings.sidebar_visibility.drives);
        assert!(state.settings.sidebar_visibility.trash);
    }

    #[test]
    fn find_executable_in_paths_locates_matching_binary() {
        let unique = format!(
            "winfinder-es-path-test-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let base = std::env::temp_dir().join(unique);
        let dir_a = base.join("a");
        let dir_b = base.join("b");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        let es_file = dir_b.join("es.exe");
        fs::write(&es_file, b"").unwrap();

        let found = find_executable_in_paths([&dir_a, &dir_b], &["es.exe", "es.cmd"]);
        assert_eq!(found, Some(es_file));

        let missing = find_executable_in_paths([&dir_a], &["es.exe", "es.cmd"]);
        assert_eq!(missing, None);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn build_search_entries_from_paths_filters_hidden_scope_and_deduplicates() {
        let unique = format!(
            "winfinder-es-parse-test-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let sub = root.join("Reports");
        fs::create_dir_all(&sub).unwrap();
        let visible_file = sub.join("quarterly.txt");
        let hidden_file = sub.join(".secret.txt");
        fs::write(&visible_file, "ok").unwrap();
        fs::write(&hidden_file, "hidden").unwrap();

        let output = format!(
            "{}\n{}\n{}\n{}\n{}\n",
            root.display(),
            visible_file.display(),
            visible_file.display(),
            sub.display(),
            hidden_file.display(),
        );

        let visible = build_search_entries_from_paths(&root, &output, false, true);
        let visible_names: Vec<&str> = visible.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(visible_names, vec!["Reports", "quarterly.txt"]);

        let with_hidden = build_search_entries_from_paths(&root, &output, true, true);
        let all_names: Vec<&str> = with_hidden.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(all_names, vec!["Reports", ".secret.txt", "quarterly.txt"]);

        let top_only = build_search_entries_from_paths(&root, &output, false, false);
        let top_names: Vec<&str> = top_only.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(top_names, vec!["Reports"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn persisted_app_state_roundtrips_settings() {
        let mut state = PersistedAppState::default();
        state.settings.use_windows_window_controls = true;
        state.settings.theme = "dark".to_string();
        state.settings.sidebar_visibility.recents = false;
        state.settings.sidebar_visibility.trash = false;
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("useWindowsWindowControls"));
        assert!(json.contains(r#""theme":"dark""#));
        assert!(json.contains("sidebarVisibility"));
        let decoded: PersistedAppState = serde_json::from_str(&json).unwrap();
        assert!(decoded.settings.use_windows_window_controls);
        assert_eq!(decoded.settings.theme, "dark");
        assert!(!decoded.settings.sidebar_visibility.recents);
        assert!(!decoded.settings.sidebar_visibility.trash);
        assert!(decoded.settings.sidebar_visibility.home);
    }

    #[test]
    fn persisted_app_state_sanitizes_invalid_theme() {
        let mut state = PersistedAppState::default();
        state.settings.theme = "neon".to_string();
        state.sanitize();
        assert_eq!(state.settings.theme, "light");

        state.settings.theme = "DARK".to_string();
        state.sanitize();
        assert_eq!(state.settings.theme, "dark");
    }

    #[test]
    fn clamped_window_dimensions_enforces_minimums() {
        let too_small = WindowState {
            width: 300,
            height: 200,
            x: Some(100),
            y: Some(100),
            maximized: false,
        };
        assert_eq!(clamped_window_dimensions(&too_small), (700, 420));

        let normal = WindowState {
            width: 1440,
            height: 900,
            x: Some(50),
            y: Some(60),
            maximized: true,
        };
        assert_eq!(clamped_window_dimensions(&normal), (1440, 900));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn build_breadcrumbs_full_windows_path_inside_home() {
        let crumbs = build_breadcrumbs(Path::new(r"C:\Users\chris\Documents"));
        let pairs: Vec<(&str, &str)> = crumbs
            .iter()
            .map(|c| (c.name.as_str(), c.path.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                (r"C:\", r"C:\"),
                ("Users", r"C:\Users"),
                ("chris", r"C:\Users\chris"),
                ("Documents", r"C:\Users\chris\Documents"),
            ]
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn build_breadcrumbs_windows_root_and_deep_path() {
        let root = build_breadcrumbs(Path::new(r"C:\"));
        assert_eq!(root.len(), 1);
        assert_eq!(root[0].name, r"C:\");
        assert_eq!(root[0].path, r"C:\");

        let deep = build_breadcrumbs(Path::new(r"C:\Users\chris\Documents\GitHub\WinFinder\src\components"));
        let names: Vec<&str> = deep.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec![r"C:\", "Users", "chris", "Documents", "GitHub", "WinFinder", "src", "components"]
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn build_breadcrumbs_full_unix_path() {
        let crumbs = build_breadcrumbs(Path::new("/Users/chris/Documents"));
        let pairs: Vec<(&str, &str)> = crumbs
            .iter()
            .map(|c| (c.name.as_str(), c.path.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("/", "/"),
                ("Users", "/Users"),
                ("chris", "/Users/chris"),
                ("Documents", "/Users/chris/Documents"),
            ]
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn is_path_within_root_windows_cases() {
        let root = r"C:\Users\chris\Downloads";
        assert!(is_path_within_root(r"C:\Users\chris\Downloads", root));
        assert!(is_path_within_root(r"c:\users\chris\downloads\", root));
        assert!(is_path_within_root(r"C:\Users\chris\Downloads\Sub\Deep", root));
        assert!(is_path_within_root("C:/Users/chris/Downloads/Sub", root));
        assert!(!is_path_within_root(r"C:\Users\chris\Downloads2", root));
        assert!(!is_path_within_root(r"C:\Users\chris", root));
        assert!(!is_path_within_root(r"C:\", root));
        assert!(!is_path_within_root(r"D:\Users\chris\Downloads", root));
        assert!(is_path_within_root(r"C:\Users", r"C:\"));
        assert!(!is_path_within_root(r"D:\Users", r"C:\"));
        assert!(is_path_within_root("virtual://recents", "virtual://recents"));
        assert!(!is_path_within_root(r"C:\", "virtual://recents"));
    }

    #[test]
    fn resolve_existing_dir_rejects_saved_path_outside_root() {
        let base = std::env::temp_dir().join(format!(
            "winfinder_test_root_reset_{}",
            std::process::id()
        ));
        let root = base.join("downloads");
        let sub = root.join("sub");
        let outside = base.join("outside");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let root_str = root.to_string_lossy().into_owned();
        let sub_str = sub.to_string_lossy().into_owned();
        let outside_str = outside.to_string_lossy().into_owned();
        let missing_sub_str = sub.join("deleted_child").to_string_lossy().into_owned();

        // Out-of-root saved path resets to root
        assert_eq!(resolve_existing_dir(Some(&outside_str), &root_str), root_str);
        // Valid subfolder is preserved
        assert_eq!(resolve_existing_dir(Some(&sub_str), &root_str), sub_str);
        // Missing child inside root walks up to existing parent inside root
        assert_eq!(resolve_existing_dir(Some(&missing_sub_str), &root_str), sub_str);

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_search_sql_escapes_quotes_and_normalizes_scope() {
        let sql = build_windows_search_sql(Path::new(r"C:\Users\O'Brien\Docs\"), "john's");
        assert!(sql.contains("SCOPE='file:C:/Users/O''Brien/Docs'"));
        assert!(sql.contains("System.FileName LIKE '%john''s%'"));
    }

    #[test]
    fn walk_search_directory_finds_nested_matches_and_respects_hidden() {
        let unique = format!(
            "winfinder-search-test-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let sub = root.join("SubFolder");
        fs::create_dir_all(&sub).unwrap();
        fs::write(root.join("AlphaReport.txt"), "hello").unwrap();
        fs::write(sub.join("beta_report.md"), "world").unwrap();
        fs::write(sub.join(".hidden_report.txt"), "secret").unwrap();

        let visible = walk_search_directory(&root, "report", false, true);
        let visible_names: Vec<&str> = visible.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(visible_names, vec!["AlphaReport.txt", "beta_report.md"]);

        let with_hidden = walk_search_directory(&root, "report", true, true);
        let hidden_names: Vec<&str> = with_hidden.iter().map(|e| e.name.as_str()).collect();
        assert!(hidden_names.contains(&".hidden_report.txt"));

        let top_only = walk_search_directory(&root, "report", false, false);
        let top_names: Vec<&str> = top_only.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(top_names, vec!["AlphaReport.txt"]);

        let negated = walk_search_directory(&root, "*report* !SubFolder", false, true);
        let neg_names: Vec<&str> = negated.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(neg_names, vec!["AlphaReport.txt"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_windows_drive_root_parses_drive_and_subfolders() {
        assert_eq!(extract_windows_drive_root("D:"), Some("D:\\".to_string()));
        assert_eq!(extract_windows_drive_root("d:\\"), Some("D:\\".to_string()));
        assert_eq!(extract_windows_drive_root("e:/Projects/WinFinder"), Some("E:\\".to_string()));
        assert_eq!(extract_windows_drive_root(r"\\?\F:\Secret"), Some("F:\\".to_string()));
        assert_eq!(extract_windows_drive_root("virtual://computer"), None);
        assert_eq!(extract_windows_drive_root("/Users/chris"), None);
        assert_eq!(extract_windows_drive_root(r"\\server\share"), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn check_bitlocker_locked_error_detects_fve_locked_volume() {
        let err = std::io::Error::from_raw_os_error(win_shell::FVE_E_LOCKED_VOLUME as i32);
        assert_eq!(
            win_shell::check_bitlocker_locked_error(Path::new(r"D:\"), &err),
            Some("D:\\".to_string())
        );
        assert_eq!(
            win_shell::check_bitlocker_locked_error(Path::new(r"D:\Work"), &err),
            Some("D:\\".to_string())
        );
        let not_ready = std::io::Error::from_raw_os_error(21); // ERROR_NOT_READY
        assert_eq!(
            win_shell::check_bitlocker_locked_error(Path::new(r"D:\"), &not_ready),
            None
        );
    }

    #[test]
    fn path_within_root_checks_segment_boundaries() {
        #[cfg(target_os = "windows")]
        {
            assert!(is_path_within_root(
                r"C:\Users\chris\Projects",
                r"C:\Users\chris\Projects"
            ));
            assert!(is_path_within_root(
                r"C:\Users\chris\Projects\WinFinder",
                r"C:\Users\chris\Projects"
            ));
            assert!(is_path_within_root(
                r"c:\users\chris\projects\winfinder",
                r"C:\Users\chris\Projects"
            ));
            assert!(!is_path_within_root(
                r"C:\Users\chris\Projects2",
                r"C:\Users\chris\Projects"
            ));
            assert!(!is_path_within_root(r"C:\", r"C:\Users\chris\Projects"));
            assert!(is_path_within_root(r"C:\Users", r"C:\"));
        }

        #[cfg(not(target_os = "windows"))]
        {
            assert!(is_path_within_root("/Users/chris/Projects", "/Users/chris/Projects"));
            assert!(is_path_within_root("/Users/chris/Projects/WinFinder", "/Users/chris/Projects"));
            assert!(!is_path_within_root("/Users/chris/Projects2", "/Users/chris/Projects"));
            assert!(!is_path_within_root("/", "/Users/chris/Projects"));
            assert!(is_path_within_root("/Users", "/"));
        }
    }

    #[test]
    fn sanitize_keeps_valid_custom_favorite_state_and_prunes_removed() {
        let fav_root = if cfg!(target_os = "windows") {
            r"C:\Users\chris\Projects"
        } else {
            "/Users/chris/Projects"
        };
        let fav_sub = if cfg!(target_os = "windows") {
            r"C:\Users\chris\Projects\WinFinder"
        } else {
            "/Users/chris/Projects/WinFinder"
        };
        let outside = if cfg!(target_os = "windows") {
            r"C:\"
        } else {
            "/"
        };
        let removed_root = if cfg!(target_os = "windows") {
            r"C:\Users\chris\OldFav"
        } else {
            "/Users/chris/OldFav"
        };

        let fav_panel = format!("fav:{}", fav_root);
        let removed_panel = format!("fav:{}", removed_root);

        let mut panels = BTreeMap::new();
        panels.insert(
            fav_panel.clone(),
            PanelState {
                view_mode: "list".to_string(),
                sort: PersistedSortConfig::default(),
                last_path: Some(fav_sub.to_string()),
                expanded_paths: vec![fav_sub.to_string()],
                column_paths: vec![],
            },
        );
        panels.insert(
            removed_panel.clone(),
            PanelState {
                view_mode: "columns".to_string(),
                sort: PersistedSortConfig::default(),
                last_path: Some(removed_root.to_string()),
                expanded_paths: vec![],
                column_paths: vec![],
            },
        );

        let mut state = PersistedAppState {
            window: None,
            active_panel: fav_panel.clone(),
            panels,
            custom_favorites: vec![FavoriteFolder {
                name: "Projects".to_string(),
                path: fav_root.to_string(),
            }],
            show_hidden_paths: vec![],
            settings: AppSettings::default(),
        };

        state.sanitize();
        assert_eq!(state.active_panel, fav_panel);
        assert!(state.panels.contains_key(&fav_panel));
        assert!(!state.panels.contains_key(&removed_panel));
        assert_eq!(
            state.panels.get(&fav_panel).unwrap().last_path.as_deref(),
            Some(fav_sub)
        );

        // Outside last_path resets to favorite root
        state.panels.get_mut(&fav_panel).unwrap().last_path = Some(outside.to_string());
        state.sanitize();
        assert_eq!(
            state.panels.get(&fav_panel).unwrap().last_path.as_deref(),
            Some(fav_root)
        );
        assert!(state.panels.get(&fav_panel).unwrap().expanded_paths.is_empty());

        // Removing the favorite prunes its panel state and resets active_panel to home
        state.custom_favorites.clear();
        state.sanitize();
        assert_eq!(state.active_panel, "home");
        assert!(!state.panels.contains_key(&fav_panel));
    }

    #[test]
    fn strip_wrapping_quotes_handles_double_and_single() {
        assert_eq!(strip_wrapping_quotes("  \"C:\\Users\\test\"  "), "C:\\Users\\test");
        assert_eq!(strip_wrapping_quotes("'~/Documents'"), "~/Documents");
        assert_eq!(strip_wrapping_quotes("\"unmatched"), "\"unmatched");
    }

    #[test]
    fn expand_env_vars_supports_windows_and_unix_syntax() {
        std::env::set_var("WINFINDER_TEST_VAR", "WinFinderVal");
        assert_eq!(expand_env_vars("%WINFINDER_TEST_VAR%/sub"), "WinFinderVal/sub");
        assert_eq!(expand_env_vars("$WINFINDER_TEST_VAR/sub"), "WinFinderVal/sub");
        assert_eq!(expand_env_vars("${WINFINDER_TEST_VAR}/sub"), "WinFinderVal/sub");
        assert_eq!(expand_env_vars("%WINFINDER_NONEXISTENT_XYZ%"), "%WINFINDER_NONEXISTENT_XYZ%");
        std::env::remove_var("WINFINDER_TEST_VAR");
    }

    #[test]
    fn resolve_user_path_handles_dir_file_relative_quotes_and_missing() {
        let temp_root = std::env::temp_dir().join(format!(
            "winfinder_goto_test_{}",
            std::process::id()
        ));
        let sub_dir = temp_root.join("nested");
        let file_path = sub_dir.join("hello.txt");
        let _ = fs::remove_dir_all(&temp_root);
        fs::create_dir_all(&sub_dir).unwrap();
        fs::write(&file_path, "hi").unwrap();

        // Quoted directory path
        let quoted_dir = format!("\"{}\"", sub_dir.to_string_lossy());
        let res_dir = resolve_user_path(&quoted_dir, None).unwrap();
        assert_eq!(PathBuf::from(&res_dir.directory_path), sub_dir);
        assert!(res_dir.select_file_path.is_none());

        // File path resolves to parent dir + select_file_path
        let res_file = resolve_user_path(&file_path.to_string_lossy(), None).unwrap();
        assert_eq!(PathBuf::from(&res_file.directory_path), sub_dir);
        assert_eq!(res_file.select_file_path.map(PathBuf::from), Some(file_path.clone()));

        // Relative path against base_dir
        let res_rel = resolve_user_path("nested", Some(&temp_root.to_string_lossy())).unwrap();
        assert_eq!(PathBuf::from(&res_rel.directory_path), sub_dir);
        assert!(res_rel.select_file_path.is_none());

        // Tilde resolves to home directory
        if let Some(home) = dirs::home_dir() {
            let res_home = resolve_user_path("~", None).unwrap();
            assert_eq!(PathBuf::from(&res_home.directory_path), home);
        }

        // Missing path returns error
        let missing = temp_root.join("does_not_exist_12345");
        let err = resolve_user_path(&missing.to_string_lossy(), None).unwrap_err();
        assert!(err.contains("can't be found"));

        // Empty input returns error
        assert!(resolve_user_path("   \"\"   ", None).is_err());

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn config_store_creates_dot_winfinder_dir_and_saves_config_json() {
        let unique = format!(
            "winfinder_config_fresh_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let fake_home = std::env::temp_dir().join(unique);
        let _ = fs::remove_dir_all(&fake_home);
        fs::create_dir_all(&fake_home).unwrap();

        let store = AppStateStore::from_home(Some(fake_home.clone()));
        assert_eq!(
            store.state_path.as_deref(),
            Some(fake_home.join(".winfinder").join("config.json").as_path())
        );

        store.update_settings(AppSettings {
            use_windows_window_controls: true,
            ..AppSettings::default()
        });

        let config_path = fake_home.join(".winfinder").join("config.json");
        assert!(fake_home.join(".winfinder").is_dir());
        assert!(config_path.is_file());

        let reloaded = AppStateStore::from_home(Some(fake_home.clone()));
        assert!(reloaded.snapshot().settings.use_windows_window_controls);

        let _ = fs::remove_dir_all(&fake_home);
    }

    #[test]
    fn show_hidden_paths_sanitizes_deduplicates_and_persists() {
        let unique = format!(
            "winfinder_show_hidden_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let fake_home = std::env::temp_dir().join(unique);
        let _ = fs::remove_dir_all(&fake_home);
        fs::create_dir_all(&fake_home).unwrap();

        // Legacy config without showHiddenPaths deserializes with empty list
        let legacy: PersistedAppState = serde_json::from_str(r#"{"activePanel":"home"}"#).unwrap();
        assert!(legacy.show_hidden_paths.is_empty());

        let store = AppStateStore::from_home(Some(fake_home.clone()));
        #[cfg(target_os = "windows")]
        let input = vec![
            "  ".to_string(),
            "virtual://recents".to_string(),
            r"C:\Users\Alice\Projects\".to_string(),
            r"c:\users\alice\projects".to_string(),
            r"D:\Secrets".to_string(),
        ];
        #[cfg(not(target_os = "windows"))]
        let input = vec![
            "  ".to_string(),
            "virtual://recents".to_string(),
            "/home/alice/projects/".to_string(),
            "/home/alice/projects".to_string(),
            "/home/alice/secrets".to_string(),
        ];

        store.update_show_hidden_paths(input);

        let reloaded = AppStateStore::from_home(Some(fake_home.clone()));
        let paths = reloaded.snapshot().show_hidden_paths;
        assert_eq!(paths.len(), 2);
        #[cfg(target_os = "windows")]
        {
            assert_eq!(paths[0], r"c:\users\alice\projects");
            assert_eq!(paths[1], r"D:\Secrets");
        }
        #[cfg(not(target_os = "windows"))]
        {
            assert_eq!(paths[0], "/home/alice/projects");
            assert_eq!(paths[1], "/home/alice/secrets");
        }

        // Cap at MAX_SHOW_HIDDEN_PATHS keeping the most recent entries
        let overflow: Vec<String> = (0..(MAX_SHOW_HIDDEN_PATHS + 15))
            .map(|i| format!("/folder/{}", i))
            .collect();
        store.update_show_hidden_paths(overflow);
        let capped = store.snapshot().show_hidden_paths;
        assert_eq!(capped.len(), MAX_SHOW_HIDDEN_PATHS);
        assert_eq!(capped.first().map(String::as_str), Some("/folder/15"));
        assert_eq!(
            capped.last().map(String::as_str),
            Some(format!("/folder/{}", MAX_SHOW_HIDDEN_PATHS + 14).as_str())
        );

        let _ = fs::remove_dir_all(&fake_home);
    }

    #[test]
    fn config_store_migrates_legacy_dot_winfinder_file() {
        let unique = format!(
            "winfinder_config_migrate_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let fake_home = std::env::temp_dir().join(unique);
        let _ = fs::remove_dir_all(&fake_home);
        fs::create_dir_all(&fake_home).unwrap();

        let legacy_file = fake_home.join(".winfinder");
        let legacy_json = r#"{"activePanel":"documents","panels":{},"settings":{"useWindowsWindowControls":true}}"#;
        fs::write(&legacy_file, legacy_json).unwrap();

        let store = AppStateStore::from_home(Some(fake_home.clone()));
        let snap = store.snapshot();
        assert_eq!(snap.active_panel, "documents");
        assert!(snap.settings.use_windows_window_controls);
        assert!(fake_home.join(".winfinder").is_dir());
        assert!(fake_home.join(".winfinder").join("config.json").is_file());
        assert!(!fake_home.join(".winfinder.legacy.tmp").exists());

        let _ = fs::remove_dir_all(&fake_home);
    }

    #[test]
    fn config_store_handles_corrupt_legacy_dot_winfinder_file() {
        let unique = format!(
            "winfinder_config_corrupt_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let fake_home = std::env::temp_dir().join(unique);
        let _ = fs::remove_dir_all(&fake_home);
        fs::create_dir_all(&fake_home).unwrap();

        let legacy_file = fake_home.join(".winfinder");
        fs::write(&legacy_file, "{ not valid json").unwrap();

        let store = AppStateStore::from_home(Some(fake_home.clone()));
        let snap = store.snapshot();
        assert_eq!(snap.active_panel, "home");
        assert!(!snap.settings.use_windows_window_controls);
        assert!(fake_home.join(".winfinder").is_dir());
        assert!(!fake_home.join(".winfinder.legacy.tmp").exists());

        // Subsequent save succeeds into ~/.winfinder/config.json
        store.update_settings(AppSettings {
            use_windows_window_controls: true,
            ..AppSettings::default()
        });
        assert!(fake_home.join(".winfinder").join("config.json").is_file());

        let _ = fs::remove_dir_all(&fake_home);
    }

    #[test]
    fn rename_fs_item_validates_renames_and_prevents_overwrites() {
        let unique = format!(
            "winfinder_rename_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let file_a = root.join("notes.txt");
        let file_b = root.join("existing.txt");
        fs::write(&file_a, "hello").unwrap();
        fs::write(&file_b, "world").unwrap();

        // Validation errors
        assert!(rename_fs_item(&file_a.to_string_lossy(), "   ").is_err());
        assert!(rename_fs_item(&file_a.to_string_lossy(), "sub/name.txt").is_err());
        assert!(rename_fs_item(&file_a.to_string_lossy(), r"sub\name.txt").is_err());
        assert!(rename_fs_item(&file_a.to_string_lossy(), "..").is_err());
        assert!(rename_fs_item("virtual://recents", "other").is_err());

        #[cfg(target_os = "windows")]
        {
            assert!(rename_fs_item(&file_a.to_string_lossy(), "bad:name.txt").is_err());
            assert!(rename_fs_item(&file_a.to_string_lossy(), "CON.txt").is_err());
            assert!(rename_fs_item(&file_a.to_string_lossy(), "trailing.").is_err());
        }

        // Prevent overwriting a different existing entry
        let overwrite_err = rename_fs_item(&file_a.to_string_lossy(), "existing.txt").unwrap_err();
        assert!(overwrite_err.contains("already exists"));

        // Normal rename
        let renamed_path = rename_fs_item(&file_a.to_string_lossy(), "renamed.txt").unwrap();
        assert_eq!(PathBuf::from(&renamed_path), root.join("renamed.txt"));
        assert!(root.join("renamed.txt").is_file());
        assert!(!file_a.exists());

        // No-op rename returns same path
        let noop_path = rename_fs_item(&renamed_path, "renamed.txt").unwrap();
        assert_eq!(noop_path, renamed_path);

        // Case-only rename
        let cased_path = rename_fs_item(&renamed_path, "Renamed.TXT").unwrap();
        assert_eq!(PathBuf::from(&cased_path), root.join("Renamed.TXT"));
        let actual_names: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(actual_names.contains(&"Renamed.TXT".to_string()));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn is_recycle_bin_path_detects_recycle_bin_variants() {
        assert!(win_shell::is_recycle_bin_path(
            r"C:\$Recycle.Bin\S-1-5-21-12345\$RABCDEF.txt"
        ));
        assert!(win_shell::is_recycle_bin_path(
            r"d:/$RECYCLE.BIN/S-1-5-21-12345/$RFOLDER"
        ));
        assert!(win_shell::is_recycle_bin_path(
            r"::{645FF040-5081-101B-9F08-00AA002F954E}\C:\$Recycle.Bin\S-1-5-21-12345\$R1.txt"
        ));
        assert!(win_shell::is_recycle_bin_path("trash://item-1"));
        assert!(!win_shell::is_recycle_bin_path(r"C:\Users\chris\Documents\notes.txt"));
        assert!(!win_shell::is_recycle_bin_path("virtual://trash"));
    }

    #[test]
    fn read_file_preview_handles_text_truncation_binary_and_errors() {
        let unique = format!(
            "winfinder_preview_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        // Normal UTF-8 file with BOM
        let txt_path = root.join("hello.txt");
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(b"Hello WinFinder!\nLine 2");
        fs::write(&txt_path, utf8_bom).unwrap();
        let res = read_file_preview_impl(&txt_path.to_string_lossy(), MAX_TEXT_PREVIEW_BYTES).unwrap();
        assert_eq!(res.content, "Hello WinFinder!\nLine 2");
        assert!(!res.truncated);
        assert!(!res.is_binary);

        // Truncation at cap (min clamp is 1024 bytes)
        let big_path = root.join("big.log");
        fs::write(&big_path, "a".repeat(2048)).unwrap();
        let big_res = read_file_preview_impl(&big_path.to_string_lossy(), 1024).unwrap();
        assert!(big_res.truncated);
        assert_eq!(big_res.bytes_read, 1024);
        assert_eq!(big_res.total_bytes, 2048);
        assert!(!big_res.is_binary);

        // Binary detection
        let bin_path = root.join("data.bin");
        fs::write(&bin_path, [0x7F, 0x45, 0x4C, 0x46, 0x00, 0x01, 0x02]).unwrap();
        let bin_res = read_file_preview_impl(&bin_path.to_string_lossy(), MAX_TEXT_PREVIEW_BYTES).unwrap();
        assert!(bin_res.is_binary);
        assert!(bin_res.content.is_empty());

        // Rejects directory & virtual paths
        assert!(read_file_preview_impl(&root.to_string_lossy(), MAX_TEXT_PREVIEW_BYTES).is_err());
        assert!(read_file_preview_impl("virtual://recents", MAX_TEXT_PREVIEW_BYTES).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn beige_app_icon_recolor_transforms_embedded_png() {
        let (mut rgba, w, h) = decode_png_rgba(APP_ICON_PNG).unwrap();
        assert!(w >= 128 && h >= 128);
        recolor_icon_to_explorer_beige(&mut rgba, w, h);
        // Sample a pixel in top-left square interior (around 20%, 20%): should be warm beige (R > G > B)
        let sx = (w / 5) as usize;
        let sy = (h / 5) as usize;
        let idx = (sy * (w as usize) + sx) * 4;
        assert!(rgba[idx + 3] > 200);
        assert!(rgba[idx] > rgba[idx + 1] && rgba[idx + 1] > rgba[idx + 2]);
    }

    #[test]
    fn beige_app_icon_ico_encoding_produces_valid_ico_header() {
        let (mut rgba, w, h) = decode_png_rgba(APP_ICON_PNG).unwrap();
        recolor_icon_to_explorer_beige(&mut rgba, w, h);
        let ico = encode_rgba_to_ico(&rgba, w, h).unwrap();
        // ICONDIR: reserved=0, type=1, count=1
        assert!(ico.len() > 30);
        assert_eq!(&ico[0..6], &[0, 0, 1, 0, 1, 0]);
        // Offset to embedded PNG is 22 and starts with PNG signature
        assert_eq!(u32::from_le_bytes(ico[18..22].try_into().unwrap()), 22);
        assert_eq!(&ico[22..30], &[137, 80, 78, 71, 13, 10, 26, 10]);
    }

    #[test]
    fn app_settings_defaults_beige_icon_false() {
        let legacy: PersistedAppState =
            serde_json::from_str(r#"{"activePanel":"home","panels":{}}"#).unwrap();
        assert!(!legacy.settings.use_beige_app_icon);
        assert!(!legacy.settings.keep_running_in_background);
        assert!(!legacy.settings.launch_on_startup);
        let toggled: PersistedAppState = serde_json::from_str(
            r#"{"activePanel":"home","panels":{},"settings":{"useBeigeAppIcon":true,"keepRunningInBackground":true,"launchOnStartup":true}}"#,
        )
        .unwrap();
        assert!(toggled.settings.use_beige_app_icon);
        assert!(toggled.settings.keep_running_in_background);
        assert!(toggled.settings.launch_on_startup);

        // launchOnStartup must be coerced to false when keepRunningInBackground is false
        let mut invalid: PersistedAppState = serde_json::from_str(
            r#"{"activePanel":"home","panels":{},"settings":{"keepRunningInBackground":false,"launchOnStartup":true}}"#,
        )
        .unwrap();
        invalid.sanitize();
        assert!(!invalid.settings.keep_running_in_background);
        assert!(!invalid.settings.launch_on_startup);
    }

    #[test]
    fn tokenize_everything_query_handles_negation_and_quotes() {
        assert_eq!(
            tokenize_everything_query("*.md !archive !\"old specs\" \"my notes\""),
            vec![
                EsQueryToken::Arg("*.md".to_string()),
                EsQueryToken::Arg("!archive".to_string()),
                EsQueryToken::NegatedQuoted("old specs".to_string()),
                EsQueryToken::Arg("my notes".to_string()),
            ]
        );
    }

    #[test]
    fn copy_and_create_file_helpers_work_safely() {
        let unique = format!(
            "winfinder_fileops_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        // Create new file with unique numbering
        let f1 = create_new_file_in_dir(&src_dir, "New Text Document", Some("txt")).unwrap();
        let f2 = create_new_file_in_dir(&src_dir, "New Text Document", Some("txt")).unwrap();
        assert!(f1.ends_with("New Text Document.txt"));
        assert!(f2.ends_with("New Text Document (2).txt"));

        // Copy file into same directory generates " - Copy"
        let copied_same = copy_fs_item_to_dir(Path::new(&f1), &src_dir).unwrap();
        assert!(copied_same.file_name().unwrap().to_string_lossy() == "New Text Document - Copy.txt");

        // Copy folder recursively
        let nested = src_dir.join("Nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("child.md"), "# hi").unwrap();
        let copied_dir = copy_fs_item_to_dir(&nested, &dst_dir).unwrap();
        assert!(copied_dir.join("child.md").is_file());

        // Reject copying folder into itself/descendant
        assert!(copy_fs_item_to_dir(&nested, &nested).is_err());

        // Cut-paste move with unique naming into dst_dir
        let moved = move_fs_item_to_dir(Path::new(&f2), &dst_dir, true).unwrap();
        assert!(moved.is_file());
        assert!(!Path::new(&f2).exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn move_fs_item_to_dir_moves_files_and_folders_safely() {
        let unique = format!(
            "winfinder_dragdrop_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        // Move file into dst_dir
        let file_src = src_dir.join("notes.txt");
        fs::write(&file_src, "hello").unwrap();
        let moved_file = move_fs_item_to_dir(&file_src, &dst_dir, false).unwrap();
        assert!(moved_file.is_file());
        assert!(!file_src.exists());

        // No-op when moving an item into its own parent directory
        let same_parent = move_fs_item_to_dir(&moved_file, &dst_dir, false).unwrap();
        assert_eq!(same_parent, moved_file);

        // Reject moving when a conflicting item already exists in destination
        let conflict_file = src_dir.join("notes.txt");
        fs::write(&conflict_file, "duplicate").unwrap();
        assert!(move_fs_item_to_dir(&conflict_file, &dst_dir, false).is_err());

        // Move folder with nested contents into dst_dir
        let nested = src_dir.join("Nested");
        let child_dir = nested.join("Deep");
        fs::create_dir_all(&child_dir).unwrap();
        fs::write(child_dir.join("child.md"), "# hi").unwrap();

        // Reject moving folder into itself or a descendant
        assert!(move_fs_item_to_dir(&nested, &nested, false).is_err());
        assert!(move_fs_item_to_dir(&nested, &child_dir, false).is_err());

        let moved_dir = move_fs_item_to_dir(&nested, &dst_dir, false).unwrap();
        assert!(moved_dir.join("Deep").join("child.md").is_file());
        assert!(!nested.exists());

        let _ = fs::remove_dir_all(&root);
    }

    fn sample_app_entry(name: &str, path: &str) -> FileEntry {
        FileEntry {
            name: name.to_string(),
            path: path.to_string(),
            is_dir: false,
            entry_kind: "app".to_string(),
            extension: None,
            size: 0,
            modified_ms: None,
            icon_data_url: Some("data:image/png;base64,AAAA".to_string()),
            is_locked: false,
        }
    }

    #[test]
    fn apps_disk_cache_round_trip_and_invalid_fallbacks() {
        let unique = format!(
            "winfinder_apps_cache_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let fake_home = std::env::temp_dir().join(unique);
        let cache_path = apps_cache_file_path_for_home(&fake_home);

        // Missing file returns None
        assert!(load_apps_disk_cache(&cache_path).is_none());

        // Save and load round-trip
        let mut entries = vec![
            sample_app_entry("Zoom", "app://zoom"),
            sample_app_entry("Calculator", "app://calc"),
        ];
        sort_app_entries(&mut entries);
        save_apps_disk_cache(&cache_path, &entries);
        assert!(cache_path.is_file());

        let loaded = load_apps_disk_cache(&cache_path).expect("should load valid cache");
        assert_eq!(loaded, entries);

        // Version mismatch returns None
        let wrong_version = serde_json::json!({
            "version": APPS_CACHE_VERSION + 1,
            "entries": entries,
        });
        fs::write(&cache_path, wrong_version.to_string()).unwrap();
        assert!(load_apps_disk_cache(&cache_path).is_none());

        // Corrupt JSON returns None
        fs::write(&cache_path, "{ not valid json").unwrap();
        assert!(load_apps_disk_cache(&cache_path).is_none());

        let _ = fs::remove_dir_all(&fake_home);
    }

    #[test]
    fn apps_cache_from_home_seeds_immediately_and_handles_refresh() {
        let unique = format!(
            "winfinder_apps_cache_refresh_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let fake_home = std::env::temp_dir().join(unique);
        let cache_path = apps_cache_file_path_for_home(&fake_home);

        let mut initial = vec![sample_app_entry("Alpha", "app://alpha")];
        sort_app_entries(&mut initial);
        save_apps_disk_cache(&cache_path, &initial);

        // Seeded immediately from disk without waiting for preload
        let cache = AppsCache::from_home(Some(fake_home.clone()));
        assert_eq!(cache.get_or_wait().unwrap(), initial);

        // Identical refresh does not emit update
        assert!(!cache.apply_refresh_result(Ok(initial.clone())));
        assert_eq!(cache.get_or_wait().unwrap(), initial);

        // Error refresh preserves existing cached data
        assert!(!cache.apply_refresh_result(Err("shell failed".to_string())));
        assert_eq!(cache.get_or_wait().unwrap(), initial);

        // Changed refresh updates in-memory state, persists to disk, and signals emit
        let mut updated = vec![
            sample_app_entry("Alpha", "app://alpha"),
            sample_app_entry("Beta", "app://beta"),
        ];
        sort_app_entries(&mut updated);
        assert!(cache.apply_refresh_result(Ok(updated.clone())));
        assert_eq!(cache.get_or_wait().unwrap(), updated);
        assert_eq!(load_apps_disk_cache(&cache_path).unwrap(), updated);

        // Cold cache with no file starts in Loading and fails cleanly if refresh fails
        let cold_home = fake_home.join("cold");
        let cold_cache = AppsCache::from_home(Some(cold_home));
        assert!(matches!(
            *cold_cache.state.lock().unwrap(),
            AppsLoadState::Loading
        ));
        assert!(!cold_cache.apply_refresh_result(Err("boom".to_string())));
        assert_eq!(cold_cache.get_or_wait().unwrap_err(), "boom");

        let _ = fs::remove_dir_all(&fake_home);
    }

    #[test]
    fn app_target_path_and_known_folder_guid_helpers() {
        assert!(is_local_windows_drive_path(r"C:\Apps\ComfyUI\ComfyUI.exe"));
        assert!(is_local_windows_drive_path(r"\\?\D:\Tools\app.exe"));
        assert!(is_local_windows_drive_path("c:/Program Files/App/app.exe"));
        assert!(!is_local_windows_drive_path(r"\\server\share\app.exe"));
        assert!(!is_local_windows_drive_path(
            "Microsoft.WindowsStore_8wekyb3d8bbwe!App"
        ));
        assert!(!is_local_windows_drive_path(
            r"{6D809377-6AF0-444B-8957-A3773F02200E}\App\app.exe"
        ));
        assert!(!is_local_windows_drive_path("C:"));

        let parsed = parse_known_folder_guid_prefix(
            r"{6D809377-6AF0-444B-8957-A3773F02200E}\ComfyUI\ComfyUI.exe",
        );
        assert_eq!(
            parsed,
            Some((
                0x6D809377_6AF0_444B_8957_A3773F02200E,
                r"ComfyUI\ComfyUI.exe"
            ))
        );

        assert!(parse_known_folder_guid_prefix(
            "Microsoft.WindowsStore_8wekyb3d8bbwe!App"
        )
        .is_none());
        assert!(parse_known_folder_guid_prefix(r"{6D809377-6AF0-444B-8957-A3773F02200E}\").is_none());
        assert!(parse_known_folder_guid_prefix(
            r"{ZZZZZZZZ-6AF0-444B-8957-A3773F02200E}\app.exe"
        )
        .is_none());

        // local_target_is_missing returns false for existing paths and true for missing paths
        let unique = format!(
            "winfinder_missing_target_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let temp_dir = std::env::temp_dir().join(unique);
        fs::create_dir_all(&temp_dir).unwrap();
        let existing_file = temp_dir.join("present.exe");
        fs::write(&existing_file, b"ok").unwrap();
        assert!(!local_target_is_missing(&existing_file));
        assert!(local_target_is_missing(&temp_dir.join("gone.exe")));
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn cut_files_to_clipboard_rejects_non_movable_paths() {
        assert!(cut_files_to_clipboard(vec![]).is_err());
        assert!(cut_files_to_clipboard(vec![
            "".to_string(),
            "   ".to_string(),
            "virtual://computer".to_string(),
            "app://notepad".to_string(),
            "trash://item".to_string(),
            r"C:\".to_string(),
        ])
        .is_err());
    }

    #[test]
    fn validate_external_url_allows_http_https_and_rejects_others() {
        assert_eq!(
            validate_external_url("https://github.com/yetanotherchris/WinFinder").unwrap(),
            "https://github.com/yetanotherchris/WinFinder"
        );
        assert_eq!(
            validate_external_url("  http://example.com/path  ").unwrap(),
            "http://example.com/path"
        );
        assert!(validate_external_url("").is_err());
        assert!(validate_external_url("file:///C:/Windows/System32/calc.exe").is_err());
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("https://example.com/has space").is_err());
        assert!(validate_external_url("https://example.com/\nnewline").is_err());
    }

    #[test]
    fn prune_redundant_delete_paths_deduplicates_and_drops_descendants() {
        let input = vec![
            r"C:\Test\DirA\file1.txt".to_string(),
            r"C:\Test\DirA".to_string(),
            r"C:\Test\DirA\SubB\file2.txt".to_string(),
            r"c:\test\dira\".to_string(),
            r"C:\Test\DirA2\file3.txt".to_string(),
            r"C:\Test\sibling.txt".to_string(),
        ];
        let pruned = prune_redundant_delete_paths(input);
        assert_eq!(
            pruned,
            vec![
                r"C:\Test\DirA".to_string(),
                r"C:\Test\DirA2\file3.txt".to_string(),
                r"C:\Test\sibling.txt".to_string(),
            ]
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn normalize_win_shell_path_cleans_verbatim_and_slashes() {
        assert_eq!(
            win_shell::normalize_win_shell_path(r"\\?\C:\Users\chris\Docs\"),
            r"C:\Users\chris\Docs"
        );
        assert_eq!(
            win_shell::normalize_win_shell_path("C:/Users/chris/Docs/"),
            r"C:\Users\chris\Docs"
        );
        assert_eq!(
            win_shell::normalize_win_shell_path(r"\\?\UNC\server\share\dir\"),
            r"\\server\share\dir"
        );
        assert_eq!(win_shell::normalize_win_shell_path(r"C:\"), r"C:\");
    }
}
