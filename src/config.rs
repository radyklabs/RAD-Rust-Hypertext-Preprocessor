use serde::Deserialize;
use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RadrConfig {
    /// Mode default jika radr.exe dijalankan tanpa argumen ("desktop" | "serve" | "cli")
    pub mode: String,
    pub desktop: DesktopConfig,
    pub server: ServerConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct DesktopConfig {
    pub entry: String,
    pub host: String, // default "127.0.0.1", ubah ke "0.0.0.0" jika ingin diakses device lain
    pub port: u16,    // default 0 (cari port kosong otomatis)
    pub title: String,
    pub dynamic_title: bool,
    pub icon: Option<String>,
    pub width: f64,
    pub height: f64,
    pub frameless: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    pub resizable: bool,
    pub always_on_top: bool,
    pub theme: String,
    pub devtools: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub host: String, // "127.0.0.1" atau "0.0.0.0"
    pub root: String,
    pub port: u16,
}

impl Default for RadrConfig {
    fn default() -> Self {
        Self {
            mode: "cli".to_string(),
            desktop: DesktopConfig::default(),
            server: ServerConfig::default(),
        }
    }
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            entry: "app/main.radr".to_string(),
            host: "127.0.0.1".to_string(),
            port: 0,
            title: "Radr Desktop App".to_string(),
            dynamic_title: true,
            icon: None,
            width: 1024.0,
            height: 720.0,
            frameless: false,
            maximized: false,
            fullscreen: false,
            resizable: true,
            always_on_top: false,
            theme: "dark".to_string(),
            devtools: false,
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            root: "public".to_string(),
            port: 8080,
        }
    }
}

impl RadrConfig {
    /// Cek ./settings.json (folder proyek) terlebih dahulu, lalu cek di samping radr.exe
    pub fn load_from_exe_dir() -> Self {
        let local_path = PathBuf::from("settings.json");
        let config_path = if local_path.exists() {
            Some(local_path)
        } else {
            Self::exe_config_path()
        };

        let Some(path) = config_path else {
            return Self::default();
        };

        if !path.exists() {
            return Self::default();
        }

        match fs::read_to_string(&path) {
            Ok(content) => match serde_json::from_str::<RadrConfig>(&content) {
                Ok(cfg) => cfg,
                Err(e) => {
                    eprintln!(
                        "[Config Warning] Format '{}' tidak valid ({}), memakai pengaturan default.",
                        path.display(),
                        e
                    );
                    Self::default()
                }
            },
            Err(e) => {
                eprintln!(
                    "[Config Warning] Gagal membaca '{}': {}",
                    path.display(),
                    e
                );
                Self::default()
            }
        }
    }

    /// Resolusi path relatif: utamakan folder kerja saat ini jika ada, jika tidak gunakan folder radr.exe
    pub fn resolve_relative_to_exe(path_str: &str) -> PathBuf {
        let p = PathBuf::from(path_str);
        if p.is_absolute() || p.exists() {
            return p;
        }
        if let Ok(exe_path) = env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                return exe_dir.join(p);
            }
        }
        p
    }

    fn exe_config_path() -> Option<PathBuf> {
        let exe_path = env::current_exe().ok()?;
        let exe_dir = exe_path.parent()?;
        Some(exe_dir.join("settings.json"))
    }
}