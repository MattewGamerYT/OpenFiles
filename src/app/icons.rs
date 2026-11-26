use crate::filesystem::FileCategory;
use crate::gfx_ffi::{DrawCmd, GfxBackend, TexCmd};
use crate::themes::Color;
use crate::thumbnails::rasterize_svg_bytes;
use image::ImageReader;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UiIcon {
    Back,
    Forward,
    Refresh,
    Search,
    EyeOpen,
    EyeClosed,
    Sun,
    Moon,
    Grid,
    List,
    Details,
    Preview,
    Menu,
    SidebarToggle,
    NewFolder,
    Home,
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
    Drive,
    Trash,
    Folder,
    FileGeneric,
    FileImage,
    FileCode,
    FileText,
    FileDocument,
    FileAudio,
    FileVideo,
    FileArchive,
    FileExec,
    ChevronRight,
    Close,
}

pub struct IconBank {
    slots: HashMap<UiIcon, u32>,
    pub app_icon_slot: Option<u32>,
}

impl IconBank {
    pub fn new(gfx: &GfxBackend, scale: f32) -> Self {
        let mut slots = HashMap::new();
        let px = ((24.0 * scale.max(1.0)).round() as u32).clamp(24, 64);
        let big_px = ((64.0 * scale.max(1.0)).round() as u32).clamp(64, 128);

        let all_icons = [
            (UiIcon::Back, px),
            (UiIcon::Forward, px),
            (UiIcon::Refresh, px),
            (UiIcon::Search, px),
            (UiIcon::EyeOpen, px),
            (UiIcon::EyeClosed, px),
            (UiIcon::Sun, px),
            (UiIcon::Moon, px),
            (UiIcon::Grid, px),
            (UiIcon::List, px),
            (UiIcon::Details, px),
            (UiIcon::Preview, px),
            (UiIcon::Menu, px),
            (UiIcon::SidebarToggle, px),
            (UiIcon::NewFolder, px),
            (UiIcon::Home, px),
            (UiIcon::Desktop, px),
            (UiIcon::Downloads, px),
            (UiIcon::Documents, px),
            (UiIcon::Pictures, px),
            (UiIcon::Music, px),
            (UiIcon::Videos, px),
            (UiIcon::Drive, px),
            (UiIcon::Trash, px),
            (UiIcon::ChevronRight, px),
            (UiIcon::Close, px),
            (UiIcon::Folder, big_px),
            (UiIcon::FileGeneric, big_px),
            (UiIcon::FileImage, big_px),
            (UiIcon::FileCode, big_px),
            (UiIcon::FileText, big_px),
            (UiIcon::FileDocument, big_px),
            (UiIcon::FileAudio, big_px),
            (UiIcon::FileVideo, big_px),
            (UiIcon::FileArchive, big_px),
            (UiIcon::FileExec, big_px),
        ];

        for (icon, size) in all_icons {
            let svg = svg_for_icon(icon);
            if let Some((w, h, rgba)) = rasterize_svg_bytes(svg.as_bytes(), size) {
                let slot = gfx.upload_texture(0, w, h, &rgba, false);
                if slot > 0 {
                    slots.insert(icon, slot);
                }
            }
        }

        let app_icon_slot = load_supplied_official_icon(gfx);

        Self {
            slots,
            app_icon_slot,
        }
    }

    pub fn icon_for_category(cat: FileCategory) -> UiIcon {
        match cat {
            FileCategory::Folder => UiIcon::Folder,
            FileCategory::Image => UiIcon::FileImage,
            FileCategory::Text => UiIcon::FileText,
            FileCategory::Code => UiIcon::FileCode,
            FileCategory::Document => UiIcon::FileDocument,
            FileCategory::Audio => UiIcon::FileAudio,
            FileCategory::Video => UiIcon::FileVideo,
            FileCategory::Archive => UiIcon::FileArchive,
            FileCategory::Executable => UiIcon::FileExec,
            FileCategory::Other => UiIcon::FileGeneric,
        }
    }

    pub fn draw(
        &self,
        cmds: &mut Vec<DrawCmd>,
        icon: UiIcon,
        x: f32,
        y: f32,
        size: f32,
        tint: Color,
        clip: [f32; 4],
    ) {
        if let Some(&slot) = self.slots.get(&icon) {
            cmds.push(DrawCmd::tex(TexCmd {
                x,
                y,
                w: size,
                h: size,
                u0: 0.0,
                v0: 0.0,
                u1: 1.0,
                v1: 1.0,
                r: tint.0,
                g: tint.1,
                b: tint.2,
                a: tint.3,
                mode: 1, // RGBA8
                tex_slot: slot,
                corner_radius: 0.0,
                _pad: 0.0,
                clip_x: clip[0],
                clip_y: clip[1],
                clip_w: clip[2],
                clip_h: clip[3],
            }));
        }
    }
}

/// Integrates the user-supplied official OpenFiles icon if present on disk,
/// without generating, modifying, or replacing any icon asset.
fn load_supplied_official_icon(gfx: &GfxBackend) -> Option<u32> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("OPENFILES_ICON_PATH") {
        candidates.push(PathBuf::from(p));
    }
    candidates.push(PathBuf::from("assets/icons/openfiles.svg"));
    candidates.push(PathBuf::from("assets/icons/openfiles.png"));
    candidates.push(PathBuf::from("/usr/share/icons/hicolor/scalable/apps/openfiles.svg"));
    candidates.push(PathBuf::from("/usr/share/icons/hicolor/256x256/apps/openfiles.png"));
    candidates.push(PathBuf::from("/usr/share/pixmaps/openfiles.png"));

    for path in candidates {
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "svg" {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Some((w, h, rgba)) = rasterize_svg_bytes(&bytes, 128) {
                    let slot = gfx.upload_texture(0, w, h, &rgba, false);
                    if slot > 0 {
                        return Some(slot);
                    }
                }
            }
        } else if let Ok(reader) = ImageReader::open(&path) {
            if let Ok(img) = reader.decode() {
                let rgba = img.to_rgba8();
                let slot = gfx.upload_texture(0, rgba.width(), rgba.height(), &rgba.into_raw(), false);
                if slot > 0 {
                    return Some(slot);
                }
            }
        }
    }
    None
}

fn svg_for_icon(icon: UiIcon) -> String {
    let body = match icon {
        UiIcon::Back => r#"<path d="M15 18l-6-6 6-6"/>"#,
        UiIcon::Forward => r#"<path d="M9 18l6-6-6-6"/>"#,
        UiIcon::ChevronRight => r#"<path d="M9 18l6-6-6-6"/>"#,
        UiIcon::Refresh => r#"<path d="M21 12a9 9 0 1 1-2.64-6.36"/><polyline points="21 3 21 9 15 9"/>"#,
        UiIcon::Search => r#"<circle cx="11" cy="11" r="7"/><line x1="20" y1="20" x2="16" y2="16"/>"#,
        UiIcon::EyeOpen => r#"<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7z"/><circle cx="12" cy="12" r="3"/>"#,
        UiIcon::EyeClosed => r#"<path d="M17.94 17.94A10.07 10.07 0 0 1 12 19c-6.5 0-10-7-10-7a18.45 18.45 0 0 1 5.06-5.94"/><path d="M9.9 5.24A9.12 9.12 0 0 1 12 5c6.5 0 10 7 10 7a18.5 18.5 0 0 1-2.16 3.19"/><line x1="2" y1="2" x2="22" y2="22"/>"#,
        UiIcon::Sun => r#"<circle cx="12" cy="12" r="4"/><line x1="12" y1="2" x2="12" y2="4"/><line x1="12" y1="20" x2="12" y2="22"/><line x1="4.93" y1="4.93" x2="6.34" y2="6.34"/><line x1="17.66" y1="17.66" x2="19.07" y2="19.07"/><line x1="2" y1="12" x2="4" y2="12"/><line x1="20" y1="12" x2="22" y2="12"/><line x1="4.93" y1="19.07" x2="6.34" y2="17.66"/><line x1="17.66" y1="6.34" x2="19.07" y2="4.93"/>"#,
        UiIcon::Moon => r#"<path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/>"#,
        UiIcon::Grid => r#"<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/>"#,
        UiIcon::List => r#"<line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><circle cx="4" cy="6" r="1"/><circle cx="4" cy="12" r="1"/><circle cx="4" cy="18" r="1"/>"#,
        UiIcon::Details => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><line x1="3" y1="9" x2="21" y2="9"/><line x1="11" y1="9" x2="11" y2="20"/>"#,
        UiIcon::Preview => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><line x1="14" y1="4" x2="14" y2="20"/>"#,
        UiIcon::Menu => r#"<circle cx="12" cy="5" r="1.4" fill="white"/><circle cx="12" cy="12" r="1.4" fill="white"/><circle cx="12" cy="19" r="1.4" fill="white"/>"#,
        UiIcon::SidebarToggle => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><line x1="9" y1="4" x2="9" y2="20"/>"#,
        UiIcon::NewFolder => r#"<path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/><line x1="12" y1="11" x2="12" y2="17"/><line x1="9" y1="14" x2="15" y2="14"/>"#,
        UiIcon::Home => r#"<path d="M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z"/>"#,
        UiIcon::Desktop => r#"<rect x="2" y="3" width="20" height="14" rx="2"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/>"#,
        UiIcon::Downloads => r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>"#,
        UiIcon::Documents => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="8" y1="13" x2="16" y2="13"/><line x1="8" y1="17" x2="14" y2="17"/>"#,
        UiIcon::Pictures => r#"<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="8.5" cy="8.5" r="1.5"/><polyline points="21 15 16 10 5 21"/>"#,
        UiIcon::Music => r#"<path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/>"#,
        UiIcon::Videos => r#"<polygon points="5 3 19 12 5 21 5 3"/>"#,
        UiIcon::Drive => r#"<rect x="2" y="6" width="20" height="12" rx="2"/><line x1="2" y1="13" x2="22" y2="13"/><circle cx="17" cy="15.5" r="0.8"/>"#,
        UiIcon::Trash => r#"<polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/><path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/>"#,
        UiIcon::Close => r#"<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>"#,
        UiIcon::Folder => {
            return r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="white" fill-opacity="0.2" stroke="white" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>"#.to_string();
        }
        UiIcon::FileGeneric => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/>"#,
        UiIcon::FileImage => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><circle cx="9" cy="13" r="1.4"/><polyline points="19 18 14 14 7 20"/>"#,
        UiIcon::FileCode => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><polyline points="10 13 8 15 10 17"/><polyline points="14 13 16 15 14 17"/>"#,
        UiIcon::FileText => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="8" y1="13" x2="16" y2="13"/><line x1="8" y1="17" x2="13" y2="17"/>"#,
        UiIcon::FileDocument => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><rect x="8" y="12" width="8" height="6" rx="1"/>"#,
        UiIcon::FileAudio => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><circle cx="10" cy="17" r="2"/><polyline points="12 17 12 12 16 11"/>"#,
        UiIcon::FileVideo => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><polygon points="10 12 15 15 10 18 10 12"/>"#,
        UiIcon::FileArchive => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><rect x="10" y="12" width="4" height="6" rx="0.5"/>"#,
        UiIcon::FileExec => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><polyline points="8 13 11 15.5 8 18"/><line x1="12" y1="18" x2="16" y2="18"/>"#,
    };

    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    )
}
