use crate::filesystem::{FileCategory, FileEntry, format_size, format_timestamp};
use crate::thumbnails::rasterize_svg_bytes;
use image::ImageReader;
use image::imageops::FilterType;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::thread;

#[derive(Clone, Debug)]
pub enum PreviewContent {
    None,
    Loading(PathBuf),
    Image {
        path: PathBuf,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Text {
        path: PathBuf,
        lines: Vec<String>,
        truncated: bool,
    },
    DocumentSummary {
        path: PathBuf,
        header: String,
        extracted_lines: Vec<String>,
    },
    InfoOnly {
        path: PathBuf,
        details: Vec<(String, String)>,
    },
}

pub struct PreviewLoader {
    active_rx: Option<(PathBuf, Receiver<PreviewContent>)>,
    pub current: PreviewContent,
    pub gpu_tex_slot: u32,
    pub gpu_tex_size: (u32, u32),
}

impl PreviewLoader {
    pub fn new() -> Self {
        Self {
            active_rx: None,
            current: PreviewContent::None,
            gpu_tex_slot: 0,
            gpu_tex_size: (0, 0),
        }
    }

    pub fn request(&mut self, entry: Option<&FileEntry>, gfx: &crate::gfx_ffi::GfxBackend) {
        let Some(entry) = entry else {
            self.clear(gfx);
            return;
        };

        let target = entry.path.clone();
        match &self.current {
            PreviewContent::Loading(p)
            | PreviewContent::Image { path: p, .. }
            | PreviewContent::Text { path: p, .. }
            | PreviewContent::DocumentSummary { path: p, .. }
            | PreviewContent::InfoOnly { path: p, .. }
                if p == &target =>
            {
                return;
            }
            _ => {}
        }

        if self.gpu_tex_slot > 0 {
            gfx.free_texture(self.gpu_tex_slot);
            self.gpu_tex_slot = 0;
            self.gpu_tex_size = (0, 0);
        }

        self.current = PreviewContent::Loading(target.clone());
        let entry_clone = entry.clone();
        let (tx, rx) = mpsc::channel();
        self.active_rx = Some((target, rx));

        thread::spawn(move || {
            let content = build_preview(&entry_clone);
            let _ = tx.send(content);
        });
    }

    pub fn clear(&mut self, gfx: &crate::gfx_ffi::GfxBackend) {
        self.active_rx = None;
        self.current = PreviewContent::None;
        if self.gpu_tex_slot > 0 {
            gfx.free_texture(self.gpu_tex_slot);
            self.gpu_tex_slot = 0;
            self.gpu_tex_size = (0, 0);
        }
    }

    pub fn poll(&mut self, gfx: &crate::gfx_ffi::GfxBackend) -> bool {
        let Some((expected, rx)) = &self.active_rx else {
            return false;
        };
        if let Ok(content) = rx.try_recv() {
            let matches = match &content {
                PreviewContent::Image { path, .. }
                | PreviewContent::Text { path, .. }
                | PreviewContent::DocumentSummary { path, .. }
                | PreviewContent::InfoOnly { path, .. } => path == expected,
                _ => false,
            };
            if matches {
                if let PreviewContent::Image { width, height, rgba, .. } = &content {
                    let slot = gfx.upload_texture(self.gpu_tex_slot, *width, *height, rgba, false);
                    self.gpu_tex_slot = slot;
                    self.gpu_tex_size = (*width, *height);
                }
                self.current = content;
                self.active_rx = None;
                return true;
            }
            self.active_rx = None;
        }
        false
    }
}

pub fn build_preview(entry: &FileEntry) -> PreviewContent {
    let path = &entry.path;
    if entry.is_dir {
        let count = fs::read_dir(path).map(|rd| rd.count()).unwrap_or(0);
        return PreviewContent::InfoOnly {
            path: path.clone(),
            details: vec![
                ("Kind".into(), "Folder".into()),
                ("Items".into(), count.to_string()),
                ("Permissions".into(), entry.permissions_rwx.clone()),
                ("Owner".into(), format!("{}:{}", entry.owner, entry.group)),
                ("Modified".into(), format_timestamp(entry.modified_secs)),
            ],
        };
    }

    match entry.category {
        FileCategory::Image => {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if ext == "svg" {
                if let Ok(bytes) = fs::read(path) {
                    if let Some((w, h, rgba)) = rasterize_svg_bytes(&bytes, 640) {
                        return PreviewContent::Image {
                            path: path.clone(),
                            width: w,
                            height: h,
                            rgba,
                        };
                    }
                }
            } else if let Ok(reader) = ImageReader::open(path).and_then(|r| Ok(r.with_guessed_format())) {
                if let Ok(r2) = reader {
                    if let Ok(img) = r2.decode() {
                        let resized = img.resize(640, 640, FilterType::Triangle);
                        let rgba = resized.to_rgba8();
                        return PreviewContent::Image {
                            path: path.clone(),
                            width: rgba.width(),
                            height: rgba.height(),
                            rgba: rgba.into_raw(),
                        };
                    }
                }
            }
        }
        FileCategory::Text | FileCategory::Code => {
            if let Some((lines, truncated)) = read_text_preview(path, 32 * 1024, 120) {
                return PreviewContent::Text {
                    path: path.clone(),
                    lines,
                    truncated,
                };
            }
        }
        FileCategory::Document => {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if ext == "pdf" {
                let extracted = extract_pdf_text_via_pdftotext(path);
                return PreviewContent::DocumentSummary {
                    path: path.clone(),
                    header: format!("PDF Document • {}", format_size(entry.size)),
                    extracted_lines: extracted,
                };
            }
        }
        _ => {}
    }

    PreviewContent::InfoOnly {
        path: path.clone(),
        details: vec![
            ("Type".into(), entry.category.type_label().into()),
            ("Size".into(), format_size(entry.size)),
            ("Permissions".into(), format!("{} ({:04o})", entry.permissions_rwx, entry.mode & 0o7777)),
            ("Owner".into(), format!("{}:{}", entry.owner, entry.group)),
            ("Modified".into(), format_timestamp(entry.modified_secs)),
        ],
    }
}

fn read_text_preview(path: &Path, max_bytes: usize, max_lines: usize) -> Option<(Vec<String>, bool)> {
    let mut f = File::open(path).ok()?;
    let mut buf = vec![0u8; max_bytes];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    // Reject binary files containing NUL bytes
    if buf.iter().take(512).any(|&b| b == 0) {
        return None;
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text.lines().take(max_lines).map(|l| l.replace('\t', "    ")).collect();
    let truncated = n == max_bytes || text.lines().count() > max_lines;
    if lines.is_empty() {
        lines.push("(empty file)".to_string());
    }
    Some((lines, truncated))
}

fn extract_pdf_text_via_pdftotext(path: &Path) -> Vec<String> {
    let out = Command::new("pdftotext")
        .arg("-f")
        .arg("1")
        .arg("-l")
        .arg("2")
        .arg(path)
        .arg("-")
        .output();

    match out {
        Ok(res) if res.status.success() => {
            let text = String::from_utf8_lossy(&res.stdout);
            let lines: Vec<String> = text
                .lines()
                .map(str::trim_end)
                .filter(|l| !l.is_empty())
                .take(40)
                .map(ToString::to_string)
                .collect();
            if lines.is_empty() {
                vec!["(No extractable text on first pages)".to_string()]
            } else {
                lines
            }
        }
        _ => vec![
            "Install 'poppler' for inline PDF text preview,".to_string(),
            "or double-click to open in your default viewer.".to_string(),
        ],
    }
}
