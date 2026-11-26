use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileCategory {
    Folder,
    Image,
    Text,
    Code,
    Document,
    Audio,
    Video,
    Archive,
    Executable,
    Other,
}

impl FileCategory {
    pub fn type_label(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::Image => "Image",
            Self::Text => "Text",
            Self::Code => "Source Code",
            Self::Document => "Document",
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::Archive => "Archive",
            Self::Executable => "Executable",
            Self::Other => "File",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Type,
    Modified,
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
    pub size: u64,
    pub size_label: String,
    pub modified_secs: i64,
    pub modified_label: String,
    pub mode: u32,
    pub permissions_rwx: String,
    pub owner: String,
    pub group: String,
    pub category: FileCategory,
    pub is_executable: bool,
    pub trash_original_path: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct PlaceEntry {
    pub id: &'static str,
    pub label: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct DeviceEntry {
    pub label: String,
    pub mount_point: PathBuf,
    #[allow(dead_code)]
    pub fs_type: String,
    pub total_bytes: u64,
    pub avail_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictAction {
    Overwrite,
    Skip,
    KeepBoth,
}

#[derive(Clone, Debug)]
pub struct FileOpOutcome {
    pub completed: usize,
    pub conflicts: Vec<(PathBuf, PathBuf)>, // (source, destination)
    pub errors: Vec<String>,
}

pub fn categorize_path(path: &Path, is_dir: bool, mode: u32) -> (FileCategory, bool) {
    if is_dir {
        return (FileCategory::Folder, false);
    }
    let is_exec = (mode & 0o111) != 0;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let cat = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "tiff" | "avif" => {
            FileCategory::Image
        }
        "txt" | "md" | "markdown" | "log" | "csv" | "tsv" | "conf" | "cfg" | "ini" | "env" => {
            FileCategory::Text
        }
        "rs" | "c" | "h" | "cpp" | "hpp" | "py" | "js" | "ts" | "tsx" | "jsx" | "go" | "sh"
        | "bash" | "zsh" | "fish" | "toml" | "json" | "yaml" | "yml" | "xml" | "html" | "css"
        | "vert" | "frag" | "glsl" | "sql" | "lua" | "java" | "kt" => FileCategory::Code,
        "pdf" | "odt" | "ods" | "odp" | "doc" | "docx" | "rtf" | "epub" => FileCategory::Document,
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "aac" | "m4a" => FileCategory::Audio,
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "flv" => FileCategory::Video,
        "zip" | "tar" | "gz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "pkg" => FileCategory::Archive,
        _ if is_exec => FileCategory::Executable,
        _ => FileCategory::Other,
    };
    (cat, is_exec)
}

pub fn format_mode_rwx(mode: u32, is_dir: bool, is_symlink: bool) -> String {
    let mut s = String::with_capacity(10);
    s.push(if is_symlink {
        'l'
    } else if is_dir {
        'd'
    } else {
        '-'
    });
    let bits = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    for (mask, ch) in bits {
        s.push(if (mode & mask) != 0 { ch } else { '-' });
    }
    s
}

pub fn lookup_owner_group(uid: u32, gid: u32) -> (String, String) {
    let user = unsafe {
        let pw = libc::getpwuid(uid);
        if !pw.is_null() && !(*pw).pw_name.is_null() {
            CStr::from_ptr((*pw).pw_name).to_string_lossy().to_string()
        } else {
            uid.to_string()
        }
    };
    let group = unsafe {
        let gr = libc::getgrgid(gid);
        if !gr.is_null() && !(*gr).gr_name.is_null() {
            CStr::from_ptr((*gr).gr_name).to_string_lossy().to_string()
        } else {
            gid.to_string()
        }
    };
    (user, group)
}

pub fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MIB {
        format!("{:.1} KiB", b / KIB)
    } else if b < GIB {
        format!("{:.1} MiB", b / MIB)
    } else if b < TIB {
        format!("{:.2} GiB", b / GIB)
    } else {
        format!("{:.2} TiB", b / TIB)
    }
}

pub fn format_timestamp(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return "-".to_string();
    }
    unsafe {
        let t = unix_secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return unix_secs.to_string();
        }
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min
        )
    }
}

pub fn is_dot_hidden_name(name: &str) -> bool {
    name.starts_with('.') && name != "." && name != ".."
}

struct IdNameCache {
    users: HashMap<u32, String>,
    groups: HashMap<u32, String>,
}

impl IdNameCache {
    fn new() -> Self {
        Self {
            users: HashMap::with_capacity(8),
            groups: HashMap::with_capacity(8),
        }
    }

    fn resolve(&mut self, uid: u32, gid: u32) -> (String, String) {
        let user = self
            .users
            .entry(uid)
            .or_insert_with(|| lookup_owner_group(uid, gid).0)
            .clone();
        let group = self
            .groups
            .entry(gid)
            .or_insert_with(|| lookup_owner_group(uid, gid).1)
            .clone();
        (user, group)
    }
}

pub fn build_file_entry(path: &Path) -> io::Result<FileEntry> {
    build_file_entry_with_cache(path, None)
}

fn build_file_entry_with_cache(path: &Path, id_cache: Option<&mut IdNameCache>) -> io::Result<FileEntry> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());

    let sym_meta = fs::symlink_metadata(path)?;
    let is_symlink = sym_meta.file_type().is_symlink();
    // Avoid redundant second stat syscall on regular files and directories
    let meta = if is_symlink {
        fs::metadata(path).unwrap_or(sym_meta)
    } else {
        sym_meta
    };

    let is_dir = meta.is_dir();
    let mode = meta.permissions().mode();
    let size = if is_dir { 0 } else { meta.len() };
    let modified_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let (owner, group) = match id_cache {
        Some(cache) => cache.resolve(meta.uid(), meta.gid()),
        None => lookup_owner_group(meta.uid(), meta.gid()),
    };
    let permissions_rwx = format_mode_rwx(mode, is_dir, is_symlink);
    let (category, is_executable) = categorize_path(path, is_dir, mode);
    let size_label = if is_dir { "--".to_string() } else { format_size(size) };
    let modified_label = format_timestamp(modified_secs);

    Ok(FileEntry {
        is_hidden: is_dot_hidden_name(&name),
        name,
        path: path.to_path_buf(),
        is_dir,
        is_symlink,
        size,
        size_label,
        modified_secs,
        modified_label,
        mode,
        permissions_rwx,
        owner,
        group,
        category,
        is_executable,
        trash_original_path: None,
    })
}

pub fn load_directory(
    dir: &Path,
    show_hidden: bool,
    sort_key: SortKey,
    sort_asc: bool,
) -> io::Result<Vec<FileEntry>> {
    let mut entries = Vec::with_capacity(64);
    let mut id_cache = IdNameCache::new();
    for item in fs::read_dir(dir)? {
        let entry = match item {
            Ok(e) => e,
            Err(_) => continue,
        };
        let file_name = entry.file_name();
        let hidden = file_name
            .to_str()
            .map(is_dot_hidden_name)
            .unwrap_or_else(|| is_dot_hidden_name(&file_name.to_string_lossy()));
        if !show_hidden && hidden {
            continue;
        }
        if let Ok(fe) = build_file_entry_with_cache(&entry.path(), Some(&mut id_cache)) {
            entries.push(fe);
        }
    }
    sort_entries(&mut entries, sort_key, sort_asc);
    Ok(entries)
}

#[inline]
fn cmp_ignore_case_fast(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        let ab = a.as_bytes();
        let bb = b.as_bytes();
        let len = ab.len().min(bb.len());
        for i in 0..len {
            let ca = ab[i].to_ascii_lowercase();
            let cb = bb[i].to_ascii_lowercase();
            if ca != cb {
                return ca.cmp(&cb);
            }
        }
        ab.len().cmp(&bb.len())
    } else {
        a.to_lowercase().cmp(&b.to_lowercase())
    }
}

pub fn sort_entries(entries: &mut [FileEntry], sort_key: SortKey, sort_asc: bool) {
    entries.sort_by(|a, b| {
        // Directories always precede files
        match (a.is_dir, b.is_dir) {
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            _ => {}
        }
        let ord = match sort_key {
            SortKey::Name => cmp_ignore_case_fast(&a.name, &b.name),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Type => a
                .category
                .type_label()
                .cmp(b.category.type_label())
                .then_with(|| cmp_ignore_case_fast(&a.name, &b.name)),
            SortKey::Modified => a.modified_secs.cmp(&b.modified_secs),
        };
        if sort_asc { ord } else { ord.reverse() }
    });
}

pub fn discover_places() -> Vec<PlaceEntry> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));

    let mut xdg_dirs: HashMap<String, PathBuf> = HashMap::new();
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));

    if let Ok(contents) = fs::read_to_string(config_home.join("user-dirs.dirs")) {
        for line in contents.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') || !trimmed.starts_with("XDG_") {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                let val = v.trim().trim_matches('"');
                let expanded = if let Some(rest) = val.strip_prefix("$HOME/") {
                    home.join(rest)
                } else if val == "$HOME" {
                    home.clone()
                } else {
                    PathBuf::from(val)
                };
                xdg_dirs.insert(k.trim().to_string(), expanded);
            }
        }
    }

    let specs = [
        ("home", "Home", None, ""),
        ("desktop", "Desktop", Some("XDG_DESKTOP_DIR"), "Desktop"),
        ("downloads", "Downloads", Some("XDG_DOWNLOAD_DIR"), "Downloads"),
        ("documents", "Documents", Some("XDG_DOCUMENTS_DIR"), "Documents"),
        ("pictures", "Pictures", Some("XDG_PICTURES_DIR"), "Pictures"),
        ("music", "Music", Some("XDG_MUSIC_DIR"), "Music"),
        ("videos", "Videos", Some("XDG_VIDEOS_DIR"), "Videos"),
    ];

    let mut out = Vec::new();
    for (id, label, xdg_key, fallback_rel) in specs {
        let p = if id == "home" {
            home.clone()
        } else {
            xdg_key
                .and_then(|k| xdg_dirs.get(k).cloned())
                .unwrap_or_else(|| home.join(fallback_rel))
        };
        if p.exists() || id == "home" {
            out.push(PlaceEntry {
                id,
                label: label.to_string(),
                path: p,
            });
        }
    }
    out
}

pub fn discover_mounted_devices() -> Vec<DeviceEntry> {
    let mut out = Vec::new();
    let mounts_raw = match fs::read_to_string("/proc/mounts") {
        Ok(s) => s,
        Err(_) => return out,
    };

    let interesting_fs = [
        "ext4", "ext3", "btrfs", "xfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "fuseblk", "zfs",
    ];
    let mut seen_mounts = std::collections::HashSet::new();

    for line in mounts_raw.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let dev = parts[0];
        let mount = unescape_proc_mount(parts[1]);
        let fs_type = parts[2];

        let is_real_block = dev.starts_with("/dev/");
        let is_user_media = mount.starts_with("/run/media/") || mount.starts_with("/mnt/") || mount.starts_with("/media/");
        if !interesting_fs.contains(&fs_type) && !is_user_media {
            continue;
        }
        if !is_real_block && !is_user_media {
            continue;
        }
        // Skip internal sub-mounts like /boot/efi or docker/snap overlays
        if mount.starts_with("/boot") || mount.starts_with("/var/lib/") || mount.starts_with("/sys") || mount.starts_with("/proc") {
            continue;
        }
        if !seen_mounts.insert(mount.clone()) {
            continue;
        }

        let mount_path = PathBuf::from(&mount);
        let (total_bytes, avail_bytes) = statvfs_space(&mount_path);
        let label = if mount == "/" {
            "Root Filesystem".to_string()
        } else if mount == "/home" {
            "Home Volume".to_string()
        } else {
            mount_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| mount.clone())
        };

        out.push(DeviceEntry {
            label,
            mount_point: mount_path,
            fs_type: fs_type.to_string(),
            total_bytes,
            avail_bytes,
        });
    }
    out
}

fn unescape_proc_mount(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

fn statvfs_space(path: &Path) -> (u64, u64) {
    let c_path = match CString::new(path.to_string_lossy().as_bytes()) {
        Ok(c) => c,
        Err(_) => return (0, 0),
    };
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c_path.as_ptr(), &mut st) == 0 {
            let frsize = st.f_frsize as u64;
            let total = (st.f_blocks as u64).saturating_mul(frsize);
            let avail = (st.f_bavail as u64).saturating_mul(frsize);
            (total, avail)
        } else {
            (0, 0)
        }
    }
}

pub fn open_with_default_app(path: &Path) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed launching xdg-open: {e}"))?;
    Ok(())
}

pub fn spawn_new_window(dir: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Failed locating openfiles binary: {e}"))?;
    Command::new(exe)
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed opening new window: {e}"))?;
    Ok(())
}

pub fn create_folder(parent: &Path, name: &str) -> Result<PathBuf, String> {
    validate_entry_name(name)?;
    let target = parent.join(name);
    if target.exists() {
        return Err(format!("'{}' already exists", name));
    }
    fs::create_dir(&target).map_err(|e| format!("Failed creating folder: {e}"))?;
    Ok(target)
}

pub fn create_empty_file(parent: &Path, name: &str) -> Result<PathBuf, String> {
    validate_entry_name(name)?;
    let target = parent.join(name);
    if target.exists() {
        return Err(format!("'{}' already exists", name));
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|e| format!("Failed creating file: {e}"))?;
    Ok(target)
}

pub fn rename_entry(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    validate_entry_name(new_name)?;
    let parent = path.parent().ok_or_else(|| "Invalid path parent".to_string())?;
    let target = parent.join(new_name);
    if target.exists() {
        return Err(format!("Destination '{}' already exists", new_name));
    }
    fs::rename(path, &target).map_err(|e| format!("Rename failed: {e}"))?;
    Ok(target)
}

fn validate_entry_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains('/') {
        return Err("Invalid file or folder name".to_string());
    }
    Ok(())
}

pub fn unique_copy_name(dest_dir: &Path, base_name: &str) -> PathBuf {
    let candidate = dest_dir.join(base_name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(base_name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(base_name);
    let ext = path.extension().and_then(|e| e.to_str());
    for idx in 1..10000 {
        let next_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} (copy {idx}).{e}"),
            _ => format!("{base_name} (copy {idx})"),
        };
        let p = dest_dir.join(next_name);
        if !p.exists() {
            return p;
        }
    }
    dest_dir.join(format!("{base_name}.copy"))
}

pub fn copy_entries(
    sources: &[PathBuf],
    dest_dir: &Path,
    conflict_policy: Option<ConflictAction>,
) -> FileOpOutcome {
    let mut outcome = FileOpOutcome {
        completed: 0,
        conflicts: Vec::new(),
        errors: Vec::new(),
    };
    for src in sources {
        let Some(name) = src.file_name() else {
            continue;
        };
        let mut dst = dest_dir.join(name);
        if dst == *src || dst.starts_with(src) {
            if dst == *src && conflict_policy == Some(ConflictAction::KeepBoth) {
                dst = unique_copy_name(dest_dir, &name.to_string_lossy());
            } else if dst == *src {
                outcome.conflicts.push((src.clone(), dst));
                continue;
            } else {
                outcome.errors.push(format!("Cannot copy '{}' into itself", src.display()));
                continue;
            }
        }
        if dst.exists() {
            match conflict_policy {
                None => {
                    outcome.conflicts.push((src.clone(), dst));
                    continue;
                }
                Some(ConflictAction::Skip) => continue,
                Some(ConflictAction::KeepBoth) => {
                    dst = unique_copy_name(dest_dir, &name.to_string_lossy());
                }
                Some(ConflictAction::Overwrite) => {
                    if let Err(e) = remove_path_any(&dst) {
                        outcome.errors.push(format!("Overwrite failed for {}: {e}", dst.display()));
                        continue;
                    }
                }
            }
        }
        match copy_recursive(src, &dst) {
            Ok(()) => outcome.completed += 1,
            Err(e) => outcome.errors.push(format!("Copy '{}' failed: {e}", src.display())),
        }
    }
    outcome
}

pub fn move_entries(
    sources: &[PathBuf],
    dest_dir: &Path,
    conflict_policy: Option<ConflictAction>,
) -> FileOpOutcome {
    let mut outcome = FileOpOutcome {
        completed: 0,
        conflicts: Vec::new(),
        errors: Vec::new(),
    };
    for src in sources {
        let Some(name) = src.file_name() else {
            continue;
        };
        let mut dst = dest_dir.join(name);
        if dst == *src {
            continue;
        }
        if dst.starts_with(src) {
            outcome.errors.push(format!("Cannot move '{}' into itself", src.display()));
            continue;
        }
        if dst.exists() {
            match conflict_policy {
                None => {
                    outcome.conflicts.push((src.clone(), dst));
                    continue;
                }
                Some(ConflictAction::Skip) => continue,
                Some(ConflictAction::KeepBoth) => {
                    dst = unique_copy_name(dest_dir, &name.to_string_lossy());
                }
                Some(ConflictAction::Overwrite) => {
                    if let Err(e) = remove_path_any(&dst) {
                        outcome.errors.push(format!("Overwrite failed for {}: {e}", dst.display()));
                        continue;
                    }
                }
            }
        }
        match fs::rename(src, &dst) {
            Ok(()) => outcome.completed += 1,
            Err(_) => {
                // Cross-filesystem move fallback: copy then remove source
                match copy_recursive(src, &dst).and_then(|_| remove_path_any(src)) {
                    Ok(()) => outcome.completed += 1,
                    Err(e) => outcome.errors.push(format!("Move '{}' failed: {e}", src.display())),
                }
            }
        }
    }
    outcome
}

fn copy_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src)?;
        std::os::unix::fs::symlink(target, dst)?;
        return Ok(());
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
        let _ = fs::set_permissions(dst, meta.permissions());
    } else {
        fs::copy(src, dst)?;
        let _ = fs::set_permissions(dst, meta.permissions());
    }
    Ok(())
}

fn remove_path_any(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

pub fn delete_permanently(paths: &[PathBuf]) -> Result<usize, String> {
    let mut count = 0;
    for p in paths {
        remove_path_any(p).map_err(|e| format!("Delete '{}' failed: {e}", p.display()))?;
        count += 1;
    }
    Ok(count)
}

pub fn move_to_trash(paths: &[PathBuf], trash_dir: &Path) -> Result<usize, String> {
    let files_dir = trash_dir.join("files");
    let info_dir = trash_dir.join("info");
    fs::create_dir_all(&files_dir).map_err(|e| format!("Trash files dir error: {e}"))?;
    fs::create_dir_all(&info_dir).map_err(|e| format!("Trash info dir error: {e}"))?;

    let mut trashed = 0;
    let deletion_ts = iso8601_local_now();

    for src in paths {
        let orig_name = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| "Invalid filename for trash".to_string())?;

        let mut candidate_name = orig_name.clone();
        let mut idx = 1u32;
        while files_dir.join(&candidate_name).exists()
            || info_dir.join(format!("{candidate_name}.trashinfo")).exists()
        {
            candidate_name = format!("{orig_name}.{idx}");
            idx += 1;
        }

        let dst_file = files_dir.join(&candidate_name);
        let dst_info = info_dir.join(format!("{candidate_name}.trashinfo"));
        let encoded_path = percent_encode_trash_path(&src.to_string_lossy());
        let info_content = format!("[Trash Info]\nPath={encoded_path}\nDeletionDate={deletion_ts}\n");

        fs::write(&dst_info, info_content).map_err(|e| format!("Failed writing trashinfo: {e}"))?;
        if let Err(_e) = fs::rename(src, &dst_file) {
            if let Err(copy_err) = copy_recursive(src, &dst_file).and_then(|_| remove_path_any(src)) {
                let _ = fs::remove_file(&dst_info);
                return Err(format!("Failed moving '{}' to Trash: {copy_err}", src.display()));
            }
        }
        trashed += 1;
    }
    Ok(trashed)
}

pub fn list_trash(trash_dir: &Path, sort_key: SortKey, sort_asc: bool) -> io::Result<Vec<FileEntry>> {
    let files_dir = trash_dir.join("files");
    let info_dir = trash_dir.join("info");
    if !files_dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut id_cache = IdNameCache::new();
    for item in fs::read_dir(&files_dir)? {
        let entry = match item {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        if let Ok(mut fe) = build_file_entry_with_cache(&path, Some(&mut id_cache)) {
            let info_path = info_dir.join(format!("{}.trashinfo", fe.name));
            if let Ok(info) = fs::read_to_string(info_path) {
                for line in info.lines() {
                    if let Some(p) = line.strip_prefix("Path=") {
                        fe.trash_original_path = Some(PathBuf::from(percent_decode_trash_path(p)));
                    }
                }
            }
            out.push(fe);
        }
    }
    sort_entries(&mut out, sort_key, sort_asc);
    Ok(out)
}

pub fn restore_from_trash(trash_entries: &[PathBuf], trash_dir: &Path) -> Result<usize, String> {
    let info_dir = trash_dir.join("info");
    let mut restored = 0;
    for trash_file in trash_entries {
        let name = trash_file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| "Invalid trash entry".to_string())?;
        let info_path = info_dir.join(format!("{name}.trashinfo"));
        let info_text = fs::read_to_string(&info_path)
            .map_err(|_| format!("Missing .trashinfo metadata for '{name}'"))?;
        let orig_path = info_text
            .lines()
            .find_map(|l| l.strip_prefix("Path="))
            .map(|p| PathBuf::from(percent_decode_trash_path(p)))
            .ok_or_else(|| format!("Invalid .trashinfo for '{name}'"))?;

        if orig_path.exists() {
            return Err(format!("Cannot restore '{}': destination already exists", orig_path.display()));
        }
        if let Some(parent) = orig_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Restore parent error: {e}"))?;
        }
        if fs::rename(trash_file, &orig_path).is_err() {
            copy_recursive(trash_file, &orig_path)
                .and_then(|_| remove_path_any(trash_file))
                .map_err(|e| format!("Restore failed: {e}"))?;
        }
        let _ = fs::remove_file(&info_path);
        restored += 1;
    }
    Ok(restored)
}

pub fn empty_trash(trash_dir: &Path) -> Result<usize, String> {
    let files_dir = trash_dir.join("files");
    let info_dir = trash_dir.join("info");
    let mut count = 0;
    if files_dir.exists() {
        for entry in fs::read_dir(&files_dir).map_err(|e| e.to_string())? {
            if let Ok(e) = entry {
                remove_path_any(&e.path()).map_err(|err| err.to_string())?;
                count += 1;
            }
        }
    }
    if info_dir.exists() {
        if let Ok(rd) = fs::read_dir(&info_dir) {
            for e in rd.flatten() {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    Ok(count)
}

fn iso8601_local_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

fn percent_encode_trash_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn percent_decode_trash_path(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_dotfiles_filtered_when_disabled_and_visible_when_enabled() {
        let base = std::env::temp_dir().join(format!("openfiles_hidden_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join(".config")).unwrap();
        fs::write(base.join(".bashrc"), "export PATH=$PATH").unwrap();
        fs::write(base.join("notes.txt"), "hello").unwrap();

        let hidden_off = load_directory(&base, false, SortKey::Name, true).unwrap();
        assert_eq!(hidden_off.len(), 1);
        assert_eq!(hidden_off[0].name, "notes.txt");

        let hidden_on = load_directory(&base, true, SortKey::Name, true).unwrap();
        assert_eq!(hidden_on.len(), 3);
        assert!(hidden_on.iter().any(|e| e.name == ".config" && e.is_hidden && e.is_dir));
        assert!(hidden_on.iter().any(|e| e.name == ".bashrc" && e.is_hidden && !e.is_dir));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn copy_never_silently_overwrites_existing_destination() {
        let base = std::env::temp_dir().join(format!("openfiles_copy_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src_dir = base.join("src");
        let dst_dir = base.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        fs::write(src_dir.join("a.txt"), "new").unwrap();
        fs::write(dst_dir.join("a.txt"), "original").unwrap();

        let outcome = copy_entries(&[src_dir.join("a.txt")], &dst_dir, None);
        assert_eq!(outcome.completed, 0);
        assert_eq!(outcome.conflicts.len(), 1);
        assert_eq!(fs::read_to_string(dst_dir.join("a.txt")).unwrap(), "original");

        let keep_both = copy_entries(&[src_dir.join("a.txt")], &dst_dir, Some(ConflictAction::KeepBoth));
        assert_eq!(keep_both.completed, 1);
        assert!(dst_dir.join("a (copy 1).txt").exists());
        assert_eq!(fs::read_to_string(dst_dir.join("a.txt")).unwrap(), "original");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn trash_move_and_restore_roundtrip() {
        let base = std::env::temp_dir().join(format!("openfiles_trash_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let work = base.join("work");
        let trash = base.join("Trash");
        fs::create_dir_all(&work).unwrap();
        let file = work.join("demo.txt");
        fs::write(&file, "hello trash").unwrap();

        let moved = move_to_trash(&[file.clone()], &trash).unwrap();
        assert_eq!(moved, 1);
        assert!(!file.exists());

        let trashed_items = list_trash(&trash, SortKey::Name, true).unwrap();
        assert_eq!(trashed_items.len(), 1);
        assert_eq!(trashed_items[0].trash_original_path.as_ref(), Some(&file));

        let restored = restore_from_trash(&[trashed_items[0].path.clone()], &trash).unwrap();
        assert_eq!(restored, 1);
        assert_eq!(fs::read_to_string(&file).unwrap(), "hello trash");

        let _ = fs::remove_dir_all(&base);
    }
}
