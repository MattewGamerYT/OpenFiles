use crate::filesystem::{ConflictAction, FileEntry};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn as_clip(&self) -> [f32; 4] {
        [self.x, self.y, self.w, self.h]
    }
}

#[derive(Clone, Debug)]
pub enum HitAction {
    WindowMinimize,
    WindowMaximize,
    WindowClose,
    WindowDragMove,
    SidebarToggle,
    NavBack,
    NavForward,
    NavRefresh,
    LocationFocus,
    BreadcrumbClick(PathBuf),
    SearchToggle,
    SearchRecursiveToggle,
    SearchClear,
    HiddenToggle,
    ViewGrid,
    ViewList,
    ViewDetails,
    GridSizeDown,
    GridSizeUp,
    PreviewToggle,
    ThemeToggle,
    MainMenuToggle,
    SidebarPlace(PathBuf),
    SidebarDevice(PathBuf),
    SidebarTrash,
    SortBy(crate::filesystem::SortKey),
    FileItem(usize),
    MenuCommand(MenuCmd),
    ModalConfirm,
    ModalCancel,
    ModalConflictChoice(ConflictAction),
    ModalToggleExecBit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuCmd {
    Open,
    OpenNewWindow,
    NewFolder,
    NewFile,
    Cut,
    Copy,
    Paste,
    Rename,
    MoveToTrash,
    RestoreFromTrash,
    DeletePermanent,
    EmptyTrash,
    Properties,
    ToggleHidden,
    TogglePreview,
    ShowAbout,
    NewWindowHere,
    Refresh,
}

#[derive(Clone, Debug)]
pub struct HitBox {
    pub rect: Rect,
    pub action: HitAction,
    pub cursor: u32,
}

#[derive(Clone, Debug, Default)]
pub struct TextInputState {
    pub text: String,
    pub cursor: usize, // byte index on char boundary
}

impl TextInputState {
    pub fn from_str(s: &str) -> Self {
        Self {
            text: s.to_string(),
            cursor: s.len(),
        }
    }

    pub fn insert_str(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let filtered: String = s.chars().filter(|c| !c.is_control()).collect();
        if filtered.is_empty() {
            return;
        }
        self.text.insert_str(self.cursor, &filtered);
        self.cursor += filtered.len();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        if let Some((prev_idx, _)) = self.text[..self.cursor].char_indices().last() {
            self.text.remove(prev_idx);
            self.cursor = prev_idx;
        }
    }

    pub fn delete_forward(&mut self) {
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    pub fn move_left(&mut self) {
        if self.cursor > 0 {
            if let Some((prev_idx, _)) = self.text[..self.cursor].char_indices().last() {
                self.cursor = prev_idx;
            }
        }
    }

    pub fn move_right(&mut self) {
        if self.cursor < self.text.len() {
            if let Some((_, ch)) = self.text[self.cursor..].char_indices().next() {
                self.cursor += ch.len_utf8();
            }
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.text.len();
    }
}

#[derive(Clone, Debug)]
pub struct ContextMenuState {
    pub x: f32,
    pub y: f32,
    pub items: Vec<(String, Option<String>, MenuCmd, bool)>, // (label, shortcut, cmd, danger)
}

#[derive(Clone, Debug)]
pub enum PendingOpKind {
    Copy,
    Move,
}

#[derive(Clone, Debug)]
pub enum ModalState {
    NewFolder(TextInputState),
    NewFile(TextInputState),
    Rename {
        target: PathBuf,
        input: TextInputState,
    },
    ConfirmDelete {
        paths: Vec<PathBuf>,
        permanent: bool,
    },
    ConfirmEmptyTrash,
    ConflictPrompt {
        op: PendingOpKind,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        conflict_sample: (PathBuf, PathBuf),
    },
    Properties(FileEntry),
    About,
}
