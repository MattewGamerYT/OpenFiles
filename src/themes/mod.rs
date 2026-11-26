use crate::configuration::ThemeKind;

#[derive(Clone, Copy, Debug)]
pub struct Color(pub f32, pub f32, pub f32, pub f32);

impl Color {
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a)
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 1.0)
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self(self.0, self.1, self.2, a)
    }
}

#[derive(Clone, Debug)]
pub struct ThemePalette {
    pub kind: ThemeKind,
    pub bg_window: Color,
    pub bg_sidebar: Color,
    pub bg_toolbar: Color,
    pub bg_statusbar: Color,
    pub bg_card: Color,
    pub bg_hover: Color,
    pub bg_input: Color,
    pub bg_popover: Color,
    pub bg_selection: Color,
    pub border_subtle: Color,
    pub border_strong: Color,
    pub border_accent: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub text_on_accent: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub folder_color: Color,
    pub file_color: Color,
    pub exe_color: Color,
    pub danger: Color,
    pub warning: Color,
    pub shadow: Color,
}

impl ThemePalette {
    pub fn for_kind(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Dark => Self::dark(),
            ThemeKind::Light => Self::light(),
        }
    }

    pub fn dark() -> Self {
        Self {
            kind: ThemeKind::Dark,
            bg_window: Color::rgb(19, 21, 25),
            bg_sidebar: Color::rgb(24, 27, 32),
            bg_toolbar: Color::rgb(29, 33, 39),
            bg_statusbar: Color::rgb(22, 25, 30),
            bg_card: Color::rgb(29, 34, 42),
            bg_hover: Color::rgb(37, 43, 53),
            bg_input: Color::rgb(18, 21, 26),
            bg_popover: Color::rgb(32, 36, 44),
            bg_selection: Color::rgba(75, 139, 255, 0.18),
            border_subtle: Color::rgb(43, 49, 60),
            border_strong: Color::rgb(62, 70, 86),
            border_accent: Color::rgba(75, 139, 255, 0.65),
            text_primary: Color::rgb(236, 239, 244),
            text_secondary: Color::rgb(154, 164, 178),
            text_muted: Color::rgb(108, 118, 134),
            text_on_accent: Color::rgb(255, 255, 255),
            accent: Color::rgb(69, 133, 244),
            accent_hover: Color::rgb(92, 150, 250),
            folder_color: Color::rgb(94, 162, 255),
            file_color: Color::rgb(168, 178, 194),
            exe_color: Color::rgb(74, 222, 128),
            danger: Color::rgb(248, 113, 113),
            warning: Color::rgb(251, 191, 36),
            shadow: Color::rgba(0, 0, 0, 0.45),
        }
    }

    pub fn light() -> Self {
        Self {
            kind: ThemeKind::Light,
            bg_window: Color::rgb(247, 248, 250),
            bg_sidebar: Color::rgb(237, 240, 245),
            bg_toolbar: Color::rgb(255, 255, 255),
            bg_statusbar: Color::rgb(241, 243, 247),
            bg_card: Color::rgb(255, 255, 255),
            bg_hover: Color::rgb(228, 232, 239),
            bg_input: Color::rgb(243, 245, 248),
            bg_popover: Color::rgb(255, 255, 255),
            bg_selection: Color::rgba(37, 99, 235, 0.12),
            border_subtle: Color::rgb(218, 222, 230),
            border_strong: Color::rgb(186, 193, 206),
            border_accent: Color::rgba(37, 99, 235, 0.55),
            text_primary: Color::rgb(24, 28, 36),
            text_secondary: Color::rgb(90, 99, 114),
            text_muted: Color::rgb(136, 145, 160),
            text_on_accent: Color::rgb(255, 255, 255),
            accent: Color::rgb(37, 99, 235),
            accent_hover: Color::rgb(29, 78, 216),
            folder_color: Color::rgb(45, 125, 235),
            file_color: Color::rgb(98, 108, 124),
            exe_color: Color::rgb(22, 163, 74),
            danger: Color::rgb(220, 38, 38),
            warning: Color::rgb(217, 119, 6),
            shadow: Color::rgba(15, 23, 42, 0.18),
        }
    }
}
