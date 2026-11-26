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

impl UiIcon {
    pub const fn is_multicolor(self) -> bool {
        matches!(
            self,
            Self::Folder
                | Self::FileGeneric
                | Self::FileImage
                | Self::FileCode
                | Self::FileText
                | Self::FileDocument
                | Self::FileAudio
                | Self::FileVideo
                | Self::FileArchive
                | Self::FileExec
        )
    }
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
            let c = if icon.is_multicolor() {
                Color::rgba(255, 255, 255, tint.3)
            } else {
                tint
            };
            cmds.push(DrawCmd::tex(TexCmd {
                x,
                y,
                w: size,
                h: size,
                u0: 0.0,
                v0: 0.0,
                u1: 1.0,
                v1: 1.0,
                r: c.0,
                g: c.1,
                b: c.2,
                a: c.3,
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

fn doc_svg(sheet_fill: &str, corner_fill: &str, glyph: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><path d="M9 5h20l10 10v28a1.5 1.5 0 0 1-1.5 1.5h-28A1.5 1.5 0 0 1 8 43V6.5A1.5 1.5 0 0 1 9.5 5z" fill="{sheet_fill}"/><path d="M29 5v10h10z" fill="{corner_fill}"/><path d="M8 42h31v1.5a1.5 1.5 0 0 1-1.5 1.5h-28A1.5 1.5 0 0 1 8 43.5z" fill="black" fill-opacity="0.16"/>{glyph}</svg>"##
    )
}

fn svg_for_icon(icon: UiIcon) -> String {
    match icon {
        UiIcon::Folder => {
            return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><path d="M4 9.5C4 8.67 4.67 8 5.5 8h13.2l3.8 4H42.5c.83 0 1.5.67 1.5 1.5v5H4z" fill="#2374AE"/><path d="M4 15.5h15.5l3.2-2.5H42.5c.83 0 1.5.67 1.5 1.5v24c0 .83-.67 1.5-1.5 1.5h-37c-.83 0-1.5-.67-1.5-1.5z" fill="#3DAEE9"/><rect x="4" y="15.5" width="15.5" height="1" fill="#77CCF5" fill-opacity="0.55"/><rect x="4" y="38.5" width="40" height="1.5" rx="0.5" fill="#1B5B8A" fill-opacity="0.65"/></svg>"##.to_string();
        }
        UiIcon::FileGeneric => {
            return doc_svg(
                "#CFD5DD",
                "#9AA3AF",
                r##"<rect x="14" y="21" width="20" height="2.4" rx="0.5" fill="#6F7783"/><rect x="14" y="26.5" width="14" height="2.4" rx="0.5" fill="#848D99"/>"##,
            );
        }
        UiIcon::FileText => {
            return doc_svg(
                "#EAECEF",
                "#BDC4CE",
                r##"<rect x="14" y="20" width="20" height="2.2" fill="#5D6673"/><rect x="14" y="25" width="20" height="2.2" fill="#5D6673"/><rect x="14" y="30" width="13" height="2.2" fill="#7D8694"/>"##,
            );
        }
        UiIcon::FileCode => {
            return doc_svg(
                "#EAECEF",
                "#BDC4CE",
                r##"<rect x="8" y="21" width="31" height="13" fill="#8E44AD"/><path d="M18.5 24.2L14 27.5l4.5 3.3v-1.8L16.3 27.5l2.2-1.5zM28.5 24.2l4.5 3.3-4.5 3.3v-1.8l2.2-1.5-2.2-1.5zM24.8 23.5l-2.6 8h1.5l2.6-8z" fill="white"/>"##,
            );
        }
        UiIcon::FileDocument => {
            return doc_svg(
                "#EAECEF",
                "#BDC4CE",
                r##"<rect x="8" y="21" width="31" height="13" fill="#2980B9"/><rect x="14" y="24.5" width="19" height="2" fill="white"/><rect x="14" y="28.5" width="13" height="2" fill="white" fill-opacity="0.85"/>"##,
            );
        }
        UiIcon::FileImage => {
            return doc_svg(
                "#EAECEF",
                "#BDC4CE",
                r##"<rect x="12" y="19" width="23" height="16" rx="1" fill="#27AE60"/><circle cx="17.5" cy="24" r="2.1" fill="#F9E79F"/><path d="M13 33l6.5-6.5 4.2 4.2 3.3-3.2L34 33z" fill="#D5F5E3"/>"##,
            );
        }
        UiIcon::FileAudio => {
            return doc_svg(
                "#EAECEF",
                "#BDC4CE",
                r##"<rect x="8" y="21" width="31" height="13" fill="#E67E22"/><circle cx="19" cy="30" r="2.3" fill="white"/><circle cx="27" cy="28.8" r="2.3" fill="white"/><path d="M20.8 30V23.5l7.5-1.2v6.5" stroke="white" stroke-width="1.8" fill="none"/>"##,
            );
        }
        UiIcon::FileVideo => {
            return doc_svg(
                "#EAECEF",
                "#BDC4CE",
                r##"<rect x="8" y="21" width="31" height="13" fill="#C0392B"/><polygon points="20,23.5 20,31.5 28,27.5" fill="white"/>"##,
            );
        }
        UiIcon::FileArchive => {
            return doc_svg(
                "#F0D69A",
                "#C9A861",
                r##"<rect x="21" y="5" width="5" height="3.5" fill="#6E5322"/><rect x="21" y="10.5" width="5" height="3.5" fill="#6E5322"/><rect x="21" y="16" width="5" height="3.5" fill="#6E5322"/><rect x="19.5" y="22" width="8" height="9" rx="1" fill="#5D441B"/><rect x="21.5" y="25" width="4" height="3.5" fill="#F0D69A"/>"##,
            );
        }
        UiIcon::FileExec => {
            return doc_svg(
                "#36404A",
                "#232A31",
                r##"<rect x="12" y="19" width="23" height="15" rx="1" fill="#1E242A" stroke="#2ECC71" stroke-width="1.4"/><polyline points="16,24 20,26.5 16,29" fill="none" stroke="#2ECC71" stroke-width="2" stroke-linecap="square"/><line x1="22" y1="29" x2="29" y2="29" stroke="#2ECC71" stroke-width="2"/>"##,
            );
        }
        _ => {}
    }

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
        UiIcon::Grid => r#"<rect x="3" y="3" width="7" height="7" rx="0.8"/><rect x="14" y="3" width="7" height="7" rx="0.8"/><rect x="3" y="14" width="7" height="7" rx="0.8"/><rect x="14" y="14" width="7" height="7" rx="0.8"/>"#,
        UiIcon::List => r#"<line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><rect x="3.5" y="5" width="2" height="2"/><rect x="3.5" y="11" width="2" height="2"/><rect x="3.5" y="17" width="2" height="2"/>"#,
        UiIcon::Details => r#"<rect x="3" y="4" width="18" height="16" rx="1"/><line x1="3" y1="9" x2="21" y2="9"/><line x1="11" y1="9" x2="11" y2="20"/>"#,
        UiIcon::Preview => r#"<rect x="3" y="4" width="18" height="16" rx="1"/><line x1="14" y1="4" x2="14" y2="20"/>"#,
        UiIcon::Menu => r#"<line x1="4" y1="6" x2="20" y2="6"/><line x1="4" y1="12" x2="20" y2="12"/><line x1="4" y1="18" x2="20" y2="18"/>"#,
        UiIcon::SidebarToggle => r#"<rect x="3" y="4" width="18" height="16" rx="1"/><line x1="9" y1="4" x2="9" y2="20"/>"#,
        UiIcon::NewFolder => r#"<path d="M22 19a1.5 1.5 0 0 1-1.5 1.5h-17A1.5 1.5 0 0 1 2 19V5a1.5 1.5 0 0 1 1.5-1.5h5.5l2 3h9.5A1.5 1.5 0 0 1 22 8z"/><line x1="12" y1="11" x2="12" y2="17"/><line x1="9" y1="14" x2="15" y2="14"/>"#,
        UiIcon::Home => r#"<path d="M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z"/>"#,
        UiIcon::Desktop => r#"<rect x="2" y="3" width="20" height="14" rx="1"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/>"#,
        UiIcon::Downloads => r#"<path d="M21 15v4a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>"#,
        UiIcon::Documents => r#"<path d="M14 2H6a1 1 0 0 0-1 1v18a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V7z"/><polyline points="14 2 14 7 19 7"/><line x1="8" y1="13" x2="16" y2="13"/><line x1="8" y1="17" x2="14" y2="17"/>"#,
        UiIcon::Pictures => r#"<rect x="3" y="3" width="18" height="18" rx="1"/><circle cx="8.5" cy="8.5" r="1.5"/><polyline points="21 15 16 10 5 21"/>"#,
        UiIcon::Music => r#"<path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/>"#,
        UiIcon::Videos => r#"<polygon points="5 3 19 12 5 21 5 3"/>"#,
        UiIcon::Drive => r#"<rect x="2" y="6" width="20" height="12" rx="1"/><line x1="2" y1="13" x2="22" y2="13"/><circle cx="17" cy="15.5" r="0.8"/>"#,
        UiIcon::Trash => r#"<polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/><path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/>"#,
        UiIcon::Close => r#"<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>"#,
        _ => "",
    };

    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.8" stroke-linecap="square" stroke-linejoin="miter">{body}</svg>"#
    )
}
