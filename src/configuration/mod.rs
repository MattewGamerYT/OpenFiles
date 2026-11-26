use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeKind {
    Dark,
    Light,
}

impl ThemeKind {
    pub fn toggle(self) -> Self {
        match self {
            ThemeKind::Dark => ThemeKind::Light,
            ThemeKind::Light => ThemeKind::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeKind::Dark => "Dark",
            ThemeKind::Light => "Light",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    Grid,
    List,
    Details,
}

impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Grid => "Grid",
            ViewMode::List => "List",
            ViewMode::Details => "Details",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenFilesConfig {
    pub theme: ThemeKind,
    pub view_mode: ViewMode,
    pub grid_icon_size: u32,
    pub show_hidden: bool,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub show_preview_pane: bool,
    pub search_recursive: bool,
    pub window_width: u32,
    pub window_height: u32,
    pub last_directory: Option<String>,
}

impl Default for OpenFilesConfig {
    fn default() -> Self {
        Self {
            theme: ThemeKind::Dark,
            view_mode: ViewMode::Grid,
            grid_icon_size: 72,
            show_hidden: false,
            sidebar_collapsed: false,
            sidebar_width: 228.0,
            show_preview_pane: false,
            search_recursive: false,
            window_width: 1240,
            window_height: 780,
            last_directory: None,
        }
    }
}

pub struct XdgPaths {
    pub config_dir: PathBuf,
    pub config_file: PathBuf,
    pub data_dir: PathBuf,
    pub db_file: PathBuf,
    #[allow(dead_code)]
    pub cache_dir: PathBuf,
    pub thumb_dir: PathBuf,
    pub trash_dir: PathBuf,
}

impl XdgPaths {
    pub fn resolve() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));

        let config_base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));

        let data_base = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));

        let cache_base = std::env::var_os("XDG_CACHE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"));

        let config_dir = config_base.join("openfiles");
        let data_dir = data_base.join("openfiles");
        let cache_dir = cache_base.join("openfiles");

        Self {
            config_file: config_dir.join("config.toml"),
            config_dir,
            db_file: data_dir.join("openfiles.db"),
            data_dir,
            thumb_dir: cache_dir.join("thumbnails"),
            cache_dir,
            trash_dir: data_base.join("Trash"),
        }
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        fs::create_dir_all(&self.config_dir)?;
        fs::create_dir_all(&self.data_dir)?;
        fs::create_dir_all(&self.thumb_dir)?;
        fs::create_dir_all(self.trash_dir.join("files"))?;
        fs::create_dir_all(self.trash_dir.join("info"))?;
        Ok(())
    }
}

impl OpenFilesConfig {
    pub fn load_from(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => toml::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed creating config dir: {e}"))?;
        }
        let encoded = toml::to_string_pretty(self)
            .map_err(|e| format!("Failed serializing TOML config: {e}"))?;
        fs::write(path, encoded).map_err(|e| format!("Failed writing config.toml: {e}"))
    }
}

pub struct AppDatabase {
    conn: Connection,
}

impl AppDatabase {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("DB dir error: {e}"))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("SQLite open error: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS thumbnails (
                 path TEXT PRIMARY KEY,
                 mtime_secs INTEGER NOT NULL,
                 size_bytes INTEGER NOT NULL,
                 cache_key TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS recent_locations (
                 path TEXT PRIMARY KEY,
                 visit_count INTEGER NOT NULL DEFAULT 1,
                 last_visited INTEGER NOT NULL
             );",
        )
        .map_err(|e| format!("SQLite schema error: {e}"))?;
        Ok(Self { conn })
    }

    pub fn record_visit(&self, path: &str, timestamp: i64) {
        let _ = self.conn.execute(
            "INSERT INTO recent_locations (path, visit_count, last_visited)
             VALUES (?1, 1, ?2)
             ON CONFLICT(path) DO UPDATE SET
               visit_count = visit_count + 1,
               last_visited = excluded.last_visited",
            rusqlite::params![path, timestamp],
        );
    }

    pub fn lookup_thumbnail(&self, path: &str, mtime_secs: i64, size_bytes: i64) -> Option<String> {
        self.conn
            .query_row(
                "SELECT cache_key FROM thumbnails WHERE path = ?1 AND mtime_secs = ?2 AND size_bytes = ?3",
                rusqlite::params![path, mtime_secs, size_bytes],
                |row| row.get::<_, String>(0),
            )
            .ok()
    }

    pub fn store_thumbnail(&self, path: &str, mtime_secs: i64, size_bytes: i64, cache_key: &str, now: i64) {
        let _ = self.conn.execute(
            "INSERT INTO thumbnails (path, mtime_secs, size_bytes, cache_key, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(path) DO UPDATE SET
               mtime_secs = excluded.mtime_secs,
               size_bytes = excluded.size_bytes,
               cache_key = excluded.cache_key,
               updated_at = excluded.updated_at",
            rusqlite::params![path, mtime_secs, size_bytes, cache_key, now],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_persists_theme_and_hidden() {
        let tmp = std::env::temp_dir().join(format!("openfiles_cfg_test_{}.toml", std::process::id()));
        let mut cfg = OpenFilesConfig::default();
        cfg.theme = ThemeKind::Light;
        cfg.show_hidden = true;
        cfg.view_mode = ViewMode::Details;
        cfg.grid_icon_size = 96;
        cfg.save_to(&tmp).expect("save_to failed");

        let loaded = OpenFilesConfig::load_from(&tmp);
        assert_eq!(loaded.theme, ThemeKind::Light);
        assert!(loaded.show_hidden);
        assert_eq!(loaded.view_mode, ViewMode::Details);
        assert_eq!(loaded.grid_icon_size, 96);
        let _ = fs::remove_file(tmp);
    }

    #[test]
    fn sqlite_database_tracks_thumbnails_and_visits() {
        let tmp = std::env::temp_dir().join(format!("openfiles_db_test_{}.db", std::process::id()));
        let db = AppDatabase::open(&tmp).expect("open db failed");
        db.record_visit("/home/test", 100);
        db.store_thumbnail("/home/test/pic.png", 42, 1024, "abc123.png", 100);
        assert_eq!(
            db.lookup_thumbnail("/home/test/pic.png", 42, 1024),
            Some("abc123.png".to_string())
        );
        assert_eq!(db.lookup_thumbnail("/home/test/pic.png", 43, 1024), None);
        let _ = fs::remove_file(tmp);
    }
}
