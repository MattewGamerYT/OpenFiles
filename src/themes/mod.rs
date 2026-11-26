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
    #[allow(dead_code)]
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
            bg_window: Color::rgb(20, 22, 25),
            bg_sidebar: Color::rgb(29, 32, 36),
            bg_toolbar: Color::rgb(35, 38, 43),
            bg_statusbar: Color::rgb(27, 30, 34),
            bg_card: Color::rgb(33, 36, 41),
            bg_hover: Color::rgb(46, 51, 59),
            bg_input: Color::rgb(22, 25, 29),
            bg_popover: Color::rgb(35, 39, 45),
            bg_selection: Color::rgba(61, 174, 233, 0.22),
            border_subtle: Color::rgb(47, 52, 61),
            border_strong: Color::rgb(68, 75, 87),
            border_accent: Color::rgba(61, 174, 233, 0.78),
            text_primary: Color::rgb(239, 240, 241),
            text_secondary: Color::rgb(174, 180, 190),
            text_muted: Color::rgb(122, 129, 140),
            text_on_accent: Color::rgb(255, 255, 255),
            accent: Color::rgb(61, 174, 233),
            accent_hover: Color::rgb(82, 188, 242),
            folder_color: Color::rgb(61, 174, 233),
            file_color: Color::rgb(186, 192, 202),
            exe_color: Color::rgb(46, 204, 113),
            danger: Color::rgb(218, 68, 83),
            warning: Color::rgb(246, 116, 0),
            shadow: Color::rgba(0, 0, 0, 0.32),
        }
    }

    pub fn light() -> Self {
        Self {
            kind: ThemeKind::Light,
            bg_window: Color::rgb(252, 252, 252),
            bg_sidebar: Color::rgb(239, 240, 241),
            bg_toolbar: Color::rgb(245, 246, 247),
            bg_statusbar: Color::rgb(239, 240, 241),
            bg_card: Color::rgb(255, 255, 255),
            bg_hover: Color::rgb(226, 229, 233),
            bg_input: Color::rgb(255, 255, 255),
            bg_popover: Color::rgb(250, 250, 251),
            bg_selection: Color::rgba(61, 174, 233, 0.20),
            border_subtle: Color::rgb(213, 217, 222),
            border_strong: Color::rgb(180, 186, 194),
            border_accent: Color::rgba(30, 136, 229, 0.72),
            text_primary: Color::rgb(35, 38, 41),
            text_secondary: Color::rgb(94, 101, 109),
            text_muted: Color::rgb(138, 145, 154),
            text_on_accent: Color::rgb(255, 255, 255),
            accent: Color::rgb(30, 136, 229),
            accent_hover: Color::rgb(25, 118, 210),
            folder_color: Color::rgb(46, 147, 224),
            file_color: Color::rgb(96, 104, 116),
            exe_color: Color::rgb(39, 174, 96),
            danger: Color::rgb(218, 68, 83),
            warning: Color::rgb(246, 116, 0),
            shadow: Color::rgba(15, 23, 42, 0.14),
        }
    }
}
