pub mod icons;
pub mod text;
pub mod widgets;

use self::icons::{IconBank, UiIcon};
use self::text::{TextRenderer, TextStyle};
use self::widgets::{ContextMenuState, HitAction, HitBox, MenuCmd, ModalState, PendingOpKind, Rect, TextInputState};

use crate::configuration::{AppDatabase, OpenFilesConfig, ThemeKind, ViewMode, XdgPaths};
use crate::filesystem::{
    self, ConflictAction, DeviceEntry, FileCategory, FileEntry, PlaceEntry, SortKey,
};
use crate::gfx_ffi::{
    DrawCmd, GfxBackend, OF_BTN_BACK, OF_BTN_FWD, OF_BTN_LEFT, OF_BTN_MIDDLE, OF_BTN_RIGHT,
    OF_CURSOR_DEFAULT, OF_CURSOR_POINTER, OF_CURSOR_TEXT, OF_EVENT_CLOSE, OF_EVENT_DND_DROP,
    OF_EVENT_KEY, OF_EVENT_POINTER_AXIS, OF_EVENT_POINTER_BUTTON, OF_EVENT_POINTER_MOTION,
    OF_EVENT_RESIZE, OF_MOD_ALT, OF_MOD_CTRL, OF_MOD_SHIFT, RawEvent, RectCmd, TexCmd,
};
use crate::navigation::{Location, NavigationState, resolve_user_path};
use crate::previews::{PreviewContent, PreviewLoader};
use crate::search::{SearchHandle, SearchUpdate, start_search};
use crate::themes::{Color, ThemePalette};
use crate::thumbnails::ThumbnailManager;

use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

// XKB keysyms used across native Linux Wayland keymaps
const XKB_KEY_BACKSPACE: u32 = 0xff08;
const XKB_KEY_TAB: u32 = 0xff09;
const XKB_KEY_RETURN: u32 = 0xff0d;
const XKB_KEY_ESCAPE: u32 = 0xff1b;
const XKB_KEY_DELETE: u32 = 0xffff;
const XKB_KEY_HOME: u32 = 0xff50;
const XKB_KEY_LEFT: u32 = 0xff51;
const XKB_KEY_UP: u32 = 0xff52;
const XKB_KEY_RIGHT: u32 = 0xff53;
const XKB_KEY_DOWN: u32 = 0xff54;
const XKB_KEY_END: u32 = 0xff57;
const XKB_KEY_F2: u32 = 0xffbf;
const XKB_KEY_F5: u32 = 0xffc2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClipboardMode {
    Copy,
    Cut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusTarget {
    FileList,
    LocationBar,
    SearchBar,
}

struct DirLoadResult {
    generation: u64,
    #[allow(dead_code)]
    location: Location,
    result: Result<Vec<FileEntry>, String>,
}

struct OpResult {
    outcome: filesystem::FileOpOutcome,
    op: PendingOpKind,
    #[allow(dead_code)]
    sources: Vec<PathBuf>,
    dest_dir: PathBuf,
}

pub struct OpenFilesApp {
    gfx: GfxBackend,
    paths: XdgPaths,
    config: OpenFilesConfig,
    palette: ThemePalette,
    db: Option<AppDatabase>,

    text: TextRenderer,
    icons: IconBank,
    thumbnails: ThumbnailManager,
    previews: PreviewLoader,

    nav: NavigationState,
    places: Vec<PlaceEntry>,
    devices: Vec<DeviceEntry>,
    entries: Vec<FileEntry>,
    selected: HashSet<usize>,
    last_clicked_idx: Option<usize>,

    sort_key: SortKey,
    sort_asc: bool,
    scroll_y: f32,
    content_height: f32,
    content_rect: Rect,

    focus: FocusTarget,
    location_input: TextInputState,
    search_active: bool,
    search_input: TextInputState,
    search_handle: Option<SearchHandle>,
    search_gen: u64,
    search_scanning: bool,
    search_scanned_count: usize,

    dir_rx: Option<Receiver<DirLoadResult>>,
    dir_gen: u64,
    loading_dir: bool,
    op_rx: Option<Receiver<OpResult>>,

    clipboard_paths: Vec<PathBuf>,
    clipboard_mode: Option<ClipboardMode>,

    context_menu: Option<ContextMenuState>,
    main_menu_open: bool,
    modal: Option<ModalState>,
    status_toast: Option<(String, Instant)>,

    // Pointer / drag state
    mouse_x: f32,
    mouse_y: f32,
    pointer_down: bool,
    drag_start: (f32, f32),
    marquee_rect: Option<Rect>,
    dragging_items: bool,
    last_click_time: Instant,
    last_click_idx: Option<usize>,

    hit_boxes: Vec<HitBox>,
    hovered_hit_idx: Option<usize>,
    draw_cmds: Vec<DrawCmd>,
    gpu_name: String,
    dirty: bool,
    running: bool,
}

impl OpenFilesApp {
    pub fn new(start_dir: Option<PathBuf>) -> Result<Self, String> {
        let paths = XdgPaths::resolve();
        let _ = paths.ensure_dirs();
        let config = OpenFilesConfig::load_from(&paths.config_file);
        let db = AppDatabase::open(&paths.db_file).ok();

        let initial_dir = start_dir
            .filter(|p| p.is_dir())
            .or_else(|| {
                config
                    .last_directory
                    .as_ref()
                    .map(PathBuf::from)
                    .filter(|p| p.is_dir())
            })
            .unwrap_or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/"))
            });

        let gfx = GfxBackend::new(
            "org.openfiles.OpenFiles",
            "OpenFiles",
            config.window_width.max(760),
            config.window_height.max(500),
        )?;
        let (_w, _h, scale) = gfx.size();
        let gpu_name = gfx.gpu_name();

        let palette = ThemePalette::for_kind(config.theme);
        let text = TextRenderer::new(scale);
        let icons = IconBank::new(&gfx, scale);
        let thumbnails = ThumbnailManager::new(paths.thumb_dir.clone(), paths.db_file.clone());
        let previews = PreviewLoader::new();

        let nav = NavigationState::new(initial_dir);
        let places = filesystem::discover_places();
        let devices = filesystem::discover_mounted_devices();

        let mut app = Self {
            gfx,
            paths,
            config,
            palette,
            db,
            text,
            icons,
            thumbnails,
            previews,
            nav,
            places,
            devices,
            entries: Vec::new(),
            selected: HashSet::new(),
            last_clicked_idx: None,
            sort_key: SortKey::Name,
            sort_asc: true,
            scroll_y: 0.0,
            content_height: 0.0,
            content_rect: Rect::default(),
            focus: FocusTarget::FileList,
            location_input: TextInputState::default(),
            search_active: false,
            search_input: TextInputState::default(),
            search_handle: None,
            search_gen: 0,
            search_scanning: false,
            search_scanned_count: 0,
            dir_rx: None,
            dir_gen: 0,
            loading_dir: false,
            op_rx: None,
            clipboard_paths: Vec::new(),
            clipboard_mode: None,
            context_menu: None,
            main_menu_open: false,
            modal: None,
            status_toast: None,
            mouse_x: 0.0,
            mouse_y: 0.0,
            pointer_down: false,
            drag_start: (0.0, 0.0),
            marquee_rect: None,
            dragging_items: false,
            last_click_time: Instant::now(),
            last_click_idx: None,
            hit_boxes: Vec::with_capacity(256),
            hovered_hit_idx: None,
            draw_cmds: Vec::with_capacity(4096),
            gpu_name,
            dirty: true,
            running: true,
        };

        app.reload_current_location();
        Ok(app)
    }

    pub fn run(&mut self) {
        let mut events = [RawEvent::default(); 64];
        while self.running {
            let timeout = if self.dirty || self.loading_dir || self.search_scanning {
                8
            } else if self.thumbnails.has_pending() || self.status_toast.is_some() {
                60
            } else {
                250
            };
            let n = self.gfx.poll_events(&mut events, timeout);
            if n < 0 {
                break;
            }
            for ev in &events[..n as usize] {
                self.handle_event(*ev);
            }

            self.poll_background_tasks();

            if self.dirty {
                self.render();
                self.dirty = false;
            }
        }
        self.thumbnails.clear_gpu_slots(&self.gfx);
        self.previews.clear(&self.gfx);
        self.save_config();
    }

    fn save_config(&mut self) {
        let (w, h, _) = self.gfx.size();
        if w >= 720 && h >= 480 {
            self.config.window_width = w;
            self.config.window_height = h;
        }
        if let Location::Directory(ref p) = self.nav.current {
            self.config.last_directory = Some(p.to_string_lossy().to_string());
        }
        let _ = self.config.save_to(&self.paths.config_file);
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
        self.dirty = true;
    }

    fn reload_current_location(&mut self) {
        self.cancel_search_worker();
        self.selected.clear();
        self.last_clicked_idx = None;
        self.scroll_y = 0.0;
        self.gfx.set_title(&self.nav.current.title());
        self.location_input = TextInputState::from_str(&self.nav.current.display_path());

        self.dir_gen += 1;
        let dir_gen = self.dir_gen;
        let loc = self.nav.current.clone();
        let show_hidden = self.config.show_hidden;
        let sort_key = self.sort_key;
        let sort_asc = self.sort_asc;
        let trash_dir = self.paths.trash_dir.clone();

        if let (Some(db), Location::Directory(p)) = (&self.db, &loc) {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            db.record_visit(&p.to_string_lossy(), ts);
        }

        let (tx, rx) = mpsc::channel();
        self.dir_rx = Some(rx);
        self.loading_dir = true;
        self.dirty = true;

        thread::spawn(move || {
            let res = match &loc {
                Location::Directory(p) => {
                    filesystem::load_directory(p, show_hidden, sort_key, sort_asc)
                        .map_err(|e| format!("Unable to open '{}': {e}", p.display()))
                }
                Location::Trash => filesystem::list_trash(&trash_dir, sort_key, sort_asc)
                    .map_err(|e| format!("Unable to read Trash: {e}")),
            };
            let _ = tx.send(DirLoadResult {
                generation: dir_gen,
                location: loc,
                result: res,
            });
        });
    }

    fn trigger_search(&mut self) {
        self.cancel_search_worker();
        let query = self.search_input.text.trim().to_string();
        if query.is_empty() {
            self.reload_current_location();
            return;
        }
        let root = match &self.nav.current {
            Location::Directory(p) => p.clone(),
            Location::Trash => self.paths.trash_dir.join("files"),
        };
        self.entries.clear();
        self.selected.clear();
        self.scroll_y = 0.0;
        self.search_gen += 1;
        self.search_scanning = true;
        self.search_scanned_count = 0;
        self.search_handle = Some(start_search(
            root,
            query,
            self.config.search_recursive,
            self.config.show_hidden,
            self.search_gen,
        ));
        self.dirty = true;
    }

    fn cancel_search_worker(&mut self) {
        if let Some(h) = self.search_handle.take() {
            h.cancel();
        }
        self.search_scanning = false;
    }

    fn poll_background_tasks(&mut self) {
        if let Some(rx) = &self.dir_rx {
            if let Ok(msg) = rx.try_recv() {
                if msg.generation == self.dir_gen {
                    self.loading_dir = false;
                    self.dir_rx = None;
                    match msg.result {
                        Ok(list) => {
                            self.entries = list;
                            self.update_preview_for_selection();
                        }
                        Err(e) => {
                            self.entries.clear();
                            self.show_toast(e);
                        }
                    }
                    self.dirty = true;
                }
            }
        }

        if let Some(h) = &self.search_handle {
            let mut got_any = false;
            let mut finished = false;
            while let Ok(upd) = h.rx.try_recv() {
                match upd {
                    SearchUpdate::Batch { generation, mut entries } if generation == self.search_gen => {
                        self.entries.append(&mut entries);
                        got_any = true;
                    }
                    SearchUpdate::Finished { generation, total_scanned } if generation == self.search_gen => {
                        self.search_scanning = false;
                        self.search_scanned_count = total_scanned;
                        finished = true;
                    }
                    _ => {}
                }
            }
            if finished {
                self.search_handle = None;
                filesystem::sort_entries(&mut self.entries, self.sort_key, self.sort_asc);
                got_any = true;
            }
            if got_any {
                self.dirty = true;
            }
        }

        if let Some(rx) = &self.op_rx {
            if let Ok(res) = rx.try_recv() {
                self.op_rx = None;
                if !res.outcome.errors.is_empty() {
                    self.show_toast(res.outcome.errors[0].clone());
                } else if !res.outcome.conflicts.is_empty() {
                    let sample = res.outcome.conflicts[0].clone();
                    let remaining: Vec<PathBuf> = res.outcome.conflicts.into_iter().map(|(s, _)| s).collect();
                    self.modal = Some(ModalState::ConflictPrompt {
                        op: res.op,
                        sources: remaining,
                        dest_dir: res.dest_dir,
                        conflict_sample: sample,
                    });
                } else {
                    self.show_toast(format!("Completed {} item(s)", res.outcome.completed));
                }
                self.reload_current_location();
            }
        }

        if self.thumbnails.poll_uploads(&self.gfx) {
            self.dirty = true;
        }
        if self.previews.poll(&self.gfx) {
            self.dirty = true;
        }
        if let Some((_, t)) = &self.status_toast {
            if t.elapsed().as_secs() >= 4 {
                self.status_toast = None;
                self.dirty = true;
            }
        }
    }

    fn update_preview_for_selection(&mut self) {
        if !self.config.show_preview_pane {
            return;
        }
        let target = self
            .selected
            .iter()
            .next()
            .and_then(|&idx| self.entries.get(idx));
        self.previews.request(target, &self.gfx);
    }

    fn toggle_theme(&mut self) {
        self.config.theme = self.config.theme.toggle();
        self.palette = ThemePalette::for_kind(self.config.theme);
        self.save_config();
        self.dirty = true;
    }

    fn toggle_hidden(&mut self) {
        self.config.show_hidden = !self.config.show_hidden;
        self.save_config();
        if self.search_active && !self.search_input.text.trim().is_empty() {
            self.trigger_search();
        } else {
            self.reload_current_location();
        }
        self.show_toast(if self.config.show_hidden {
            "Hidden files visible"
        } else {
            "Hidden files hidden"
        });
    }

    fn set_view_mode(&mut self, mode: ViewMode) {
        self.config.view_mode = mode;
        self.save_config();
        self.dirty = true;
    }

    fn toggle_preview_pane(&mut self) {
        self.config.show_preview_pane = !self.config.show_preview_pane;
        if self.config.show_preview_pane {
            self.update_preview_for_selection();
        } else {
            self.previews.clear(&self.gfx);
        }
        self.save_config();
        self.dirty = true;
    }

    fn navigate_to_dir(&mut self, path: PathBuf) {
        self.search_active = false;
        self.search_input = TextInputState::default();
        if self.nav.navigate_to(Location::Directory(path)) {
            self.reload_current_location();
        }
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        let mut idxs: Vec<usize> = self.selected.iter().copied().collect();
        idxs.sort_unstable();
        idxs.into_iter()
            .filter_map(|i| self.entries.get(i).map(|e| e.path.clone()))
            .collect()
    }

    fn open_item(&mut self, idx: usize) {
        let Some(entry) = self.entries.get(idx).cloned() else {
            return;
        };
        if entry.is_dir {
            self.navigate_to_dir(entry.path);
        } else if let Err(e) = filesystem::open_with_default_app(&entry.path) {
            self.show_toast(e);
        }
    }

    fn start_file_op(&mut self, op: PendingOpKind, sources: Vec<PathBuf>, dest_dir: PathBuf, policy: Option<ConflictAction>) {
        if sources.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.op_rx = Some(rx);
        thread::spawn(move || {
            let outcome = match op {
                PendingOpKind::Copy => filesystem::copy_entries(&sources, &dest_dir, policy),
                PendingOpKind::Move => filesystem::move_entries(&sources, &dest_dir, policy),
            };
            let _ = tx.send(OpResult {
                outcome,
                op,
                sources,
                dest_dir,
            });
        });
    }

    fn copy_selection(&mut self, cut: bool) {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        self.clipboard_paths = paths.clone();
        self.clipboard_mode = Some(if cut { ClipboardMode::Cut } else { ClipboardMode::Copy });
        let uri_list: String = paths
            .iter()
            .map(|p| format!("file://{}\n", p.to_string_lossy()))
            .collect();
        self.gfx.set_clipboard("text/uri-list", &uri_list);
        self.show_toast(format!(
            "{} {} item(s)",
            if cut { "Cut" } else { "Copied" },
            paths.len()
        ));
    }

    fn paste_into_current(&mut self) {
        let Location::Directory(ref dest) = self.nav.current else {
            self.show_toast("Cannot paste inside Trash");
            return;
        };
        let dest_dir = dest.clone();

        // Check external Wayland clipboard first so copies from other apps override stale local paths
        let external = self
            .gfx
            .get_clipboard("x-special/gnome-copied-files")
            .and_then(|raw| parse_gnome_copied_files(&raw))
            .or_else(|| {
                self.gfx
                    .get_clipboard("text/uri-list")
                    .map(|raw| (PendingOpKind::Copy, parse_uri_list(&raw)))
                    .filter(|(_, p)| !p.is_empty())
            })
            .or_else(|| {
                self.gfx
                    .get_clipboard("text/plain;charset=utf-8")
                    .map(|raw| (PendingOpKind::Copy, parse_uri_list(&raw)))
                    .filter(|(_, p)| !p.is_empty())
            });

        if !self.clipboard_paths.is_empty() {
            let matches_internal = external
                .as_ref()
                .map(|(_, ext_paths)| ext_paths == &self.clipboard_paths)
                .unwrap_or(true);
            if matches_internal {
                let op = match self.clipboard_mode {
                    Some(ClipboardMode::Cut) => PendingOpKind::Move,
                    _ => PendingOpKind::Copy,
                };
                let srcs = self.clipboard_paths.clone();
                if op_is_cut(&self.clipboard_mode) {
                    self.clipboard_paths.clear();
                    self.clipboard_mode = None;
                }
                self.start_file_op(op, srcs, dest_dir, None);
                return;
            }
        }

        if let Some((op, paths)) = external {
            self.clipboard_paths.clear();
            self.clipboard_mode = None;
            self.start_file_op(op, paths, dest_dir, None);
        } else {
            self.show_toast("Clipboard has no files to paste");
        }
    }

    fn copy_text_to_clipboard(&self, text: &str) {
        if !text.is_empty() {
            self.gfx.set_clipboard("text/plain;charset=utf-8", text);
        }
    }

    fn paste_text_from_clipboard(&self) -> Option<String> {
        self.gfx
            .get_clipboard("text/plain;charset=utf-8")
            .or_else(|| self.gfx.get_clipboard("text/plain"))
            .map(|s| s.lines().next().unwrap_or("").trim_end_matches('\r').to_string())
            .filter(|s| !s.is_empty())
    }

    fn handle_event(&mut self, ev: RawEvent) {
        match ev.kind {
            OF_EVENT_CLOSE => self.running = false,
            OF_EVENT_RESIZE => {
                self.text.set_scale(ev.scale, &self.gfx);
                self.dirty = true;
            }
            OF_EVENT_POINTER_MOTION => {
                self.mouse_x = ev.x;
                self.mouse_y = ev.y;
                if self.pointer_down && self.modal.is_none() && self.context_menu.is_none() {
                    let dx = (ev.x - self.drag_start.0).abs();
                    let dy = (ev.y - self.drag_start.1).abs();
                    if dx > 6.0 || dy > 6.0 {
                        if self.dragging_items {
                            self.dirty = true;
                        } else if self.content_rect.contains(self.drag_start.0, self.drag_start.1) {
                            let x0 = self.drag_start.0.min(ev.x);
                            let y0 = self.drag_start.1.min(ev.y);
                            let x1 = self.drag_start.0.max(ev.x);
                            let y1 = self.drag_start.1.max(ev.y);
                            self.marquee_rect = Some(Rect::new(x0, y0, x1 - x0, y1 - y0));
                            self.dirty = true;
                        }
                    }
                } else {
                    self.update_hover_cursor();
                }
            }
            OF_EVENT_POINTER_BUTTON => self.handle_pointer_button(ev),
            OF_EVENT_POINTER_AXIS => self.handle_pointer_axis(ev),
            OF_EVENT_KEY => self.handle_key(ev),
            OF_EVENT_DND_DROP => {
                if let Some((uris, _x, _y)) = self.gfx.take_dropped_uris() {
                    let paths = parse_uri_list(&uris.join("\n"));
                    if let Location::Directory(ref dest) = self.nav.current {
                        let d = dest.clone();
                        self.start_file_op(PendingOpKind::Copy, paths, d, None);
                    }
                }
            }
            _ => {}
        }
    }

    fn update_hover_cursor(&mut self) {
        let mut cursor = OF_CURSOR_DEFAULT;
        let mut hit_idx = None;
        for (i, hb) in self.hit_boxes.iter().enumerate().rev() {
            if hb.rect.contains(self.mouse_x, self.mouse_y) {
                cursor = hb.cursor;
                hit_idx = Some(i);
                break;
            }
        }
        self.gfx.set_cursor(cursor);
        if hit_idx != self.hovered_hit_idx {
            self.hovered_hit_idx = hit_idx;
            self.dirty = true;
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<HitAction> {
        for hb in self.hit_boxes.iter().rev() {
            if hb.rect.contains(x, y) {
                return Some(hb.action.clone());
            }
        }
        None
    }

    fn handle_pointer_button(&mut self, ev: RawEvent) {
        if ev.button_or_key == OF_BTN_BACK && ev.pressed == 1 {
            if self.nav.go_back() {
                self.reload_current_location();
            }
            return;
        }
        if ev.button_or_key == OF_BTN_FWD && ev.pressed == 1 {
            if self.nav.go_forward() {
                self.reload_current_location();
            }
            return;
        }

        if ev.button_or_key == OF_BTN_LEFT {
            if ev.pressed == 1 {
                self.pointer_down = true;
                self.drag_start = (ev.x, ev.y);
                self.marquee_rect = None;
                self.dragging_items = false;

                let hit = self.hit_test(ev.x, ev.y);
                if self.context_menu.is_some() {
                    if let Some(HitAction::MenuCommand(cmd)) = hit {
                        self.context_menu = None;
                        self.main_menu_open = false;
                        self.execute_menu_cmd(cmd);
                        return;
                    }
                    self.context_menu = None;
                    self.dirty = true;
                }
                if self.main_menu_open {
                    if let Some(HitAction::MenuCommand(cmd)) = hit {
                        self.main_menu_open = false;
                        self.execute_menu_cmd(cmd);
                        return;
                    }
                    if !matches!(hit, Some(HitAction::MainMenuToggle)) {
                        self.main_menu_open = false;
                        self.dirty = true;
                    }
                }

                if let Some(action) = hit {
                    if let HitAction::FileItem(idx) = action {
                        if self.selected.contains(&idx) && !self.selected.is_empty() && (ev.modifiers & (OF_MOD_CTRL | OF_MOD_SHIFT)) == 0 {
                            self.dragging_items = true;
                        }
                    }
                    self.dispatch_hit_action(action, ev.modifiers);
                } else if self.content_rect.contains(ev.x, ev.y) && self.modal.is_none() {
                    if (ev.modifiers & OF_MOD_CTRL) == 0 {
                        self.selected.clear();
                        self.update_preview_for_selection();
                    }
                    self.focus = FocusTarget::FileList;
                    self.dirty = true;
                }
            } else {
                // Mouse button released
                if let Some(mrect) = self.marquee_rect.take() {
                    self.select_items_in_marquee(mrect, (ev.modifiers & OF_MOD_CTRL) != 0);
                } else if self.dragging_items {
                    self.complete_internal_drop(ev.x, ev.y);
                }
                self.pointer_down = false;
                self.dragging_items = false;
                self.dirty = true;
            }
        } else if ev.button_or_key == OF_BTN_RIGHT && ev.pressed == 1 && self.modal.is_none() {
            self.main_menu_open = false;
            if let Some(HitAction::FileItem(idx)) = self.hit_test(ev.x, ev.y) {
                if !self.selected.contains(&idx) {
                    self.selected.clear();
                    self.selected.insert(idx);
                    self.last_clicked_idx = Some(idx);
                    self.update_preview_for_selection();
                }
                self.open_item_context_menu(ev.x, ev.y);
            } else if self.content_rect.contains(ev.x, ev.y) {
                self.open_background_context_menu(ev.x, ev.y);
            }
        } else if ev.button_or_key == OF_BTN_MIDDLE && ev.pressed == 1 && self.modal.is_none() {
            if let Some(HitAction::FileItem(idx)) = self.hit_test(ev.x, ev.y) {
                if let Some(entry) = self.entries.get(idx) {
                    if entry.is_dir {
                        let _ = filesystem::spawn_new_window(&entry.path);
                    }
                }
            }
        }
    }

    fn complete_internal_drop(&mut self, x: f32, y: f32) {
        let sources = self.selected_paths();
        if sources.is_empty() {
            return;
        }
        let target_dir = match self.hit_test(x, y) {
            Some(HitAction::FileItem(idx)) => self
                .entries
                .get(idx)
                .filter(|e| e.is_dir && !sources.contains(&e.path))
                .map(|e| e.path.clone()),
            Some(HitAction::SidebarPlace(p)) | Some(HitAction::SidebarDevice(p)) => Some(p),
            Some(HitAction::SidebarTrash) => {
                if let Err(e) = filesystem::move_to_trash(&sources, &self.paths.trash_dir) {
                    self.show_toast(e);
                } else {
                    self.show_toast(format!("Moved {} item(s) to Trash", sources.len()));
                    self.reload_current_location();
                }
                return;
            }
            _ => None,
        };
        if let Some(dst) = target_dir {
            self.start_file_op(PendingOpKind::Move, sources, dst, None);
        }
    }

    fn select_items_in_marquee(&mut self, mrect: Rect, additive: bool) {
        if !additive {
            self.selected.clear();
        }
        for hb in &self.hit_boxes {
            if let HitAction::FileItem(idx) = hb.action {
                let r = hb.rect;
                let overlaps = r.x < mrect.x + mrect.w
                    && r.x + r.w > mrect.x
                    && r.y < mrect.y + mrect.h
                    && r.y + r.h > mrect.y;
                if overlaps {
                    self.selected.insert(idx);
                }
            }
        }
        self.update_preview_for_selection();
    }

    fn handle_pointer_axis(&mut self, ev: RawEvent) {
        if self.modal.is_some() || self.context_menu.is_some() {
            return;
        }
        if self.content_rect.contains(ev.x, ev.y) {
            let max_scroll = (self.content_height - self.content_rect.h).max(0.0);
            self.scroll_y = (self.scroll_y + ev.dy * 3.2).clamp(0.0, max_scroll);
            self.dirty = true;
        }
    }

    fn dispatch_hit_action(&mut self, action: HitAction, mods: u32) {
        match action {
            HitAction::WindowMinimize => self.gfx.minimize(),
            HitAction::WindowMaximize => self.gfx.toggle_maximize(),
            HitAction::WindowClose => {
                self.gfx.close();
                self.running = false;
            }
            HitAction::WindowDragMove => self.gfx.begin_move(),
            HitAction::SidebarToggle => {
                self.config.sidebar_collapsed = !self.config.sidebar_collapsed;
                self.save_config();
            }
            HitAction::NavBack => {
                if self.nav.go_back() {
                    self.reload_current_location();
                }
            }
            HitAction::NavForward => {
                if self.nav.go_forward() {
                    self.reload_current_location();
                }
            }
            HitAction::NavRefresh => self.reload_current_location(),
            HitAction::LocationFocus => {
                self.focus = FocusTarget::LocationBar;
                self.location_input = TextInputState::from_str(&self.nav.current.display_path());
            }
            HitAction::BreadcrumbClick(p) => self.navigate_to_dir(p),
            HitAction::SearchToggle => {
                self.search_active = !self.search_active;
                if self.search_active {
                    self.focus = FocusTarget::SearchBar;
                } else {
                    self.focus = FocusTarget::FileList;
                    self.search_input = TextInputState::default();
                    self.reload_current_location();
                }
            }
            HitAction::SearchRecursiveToggle => {
                self.config.search_recursive = !self.config.search_recursive;
                self.save_config();
                if self.search_active && !self.search_input.text.trim().is_empty() {
                    self.trigger_search();
                }
            }
            HitAction::SearchClear => {
                self.search_input = TextInputState::default();
                self.search_active = false;
                self.focus = FocusTarget::FileList;
                self.reload_current_location();
            }
            HitAction::HiddenToggle => self.toggle_hidden(),
            HitAction::ViewGrid => self.set_view_mode(ViewMode::Grid),
            HitAction::ViewList => self.set_view_mode(ViewMode::List),
            HitAction::ViewDetails => self.set_view_mode(ViewMode::Details),
            HitAction::GridSizeDown => {
                self.config.grid_icon_size = self.config.grid_icon_size.saturating_sub(12).max(48);
                self.save_config();
            }
            HitAction::GridSizeUp => {
                self.config.grid_icon_size = (self.config.grid_icon_size + 12).min(128);
                self.save_config();
            }
            HitAction::PreviewToggle => self.toggle_preview_pane(),
            HitAction::ThemeToggle => self.toggle_theme(),
            HitAction::MainMenuToggle => {
                self.main_menu_open = !self.main_menu_open;
            }
            HitAction::SidebarPlace(p) | HitAction::SidebarDevice(p) => self.navigate_to_dir(p),
            HitAction::SidebarTrash => {
                self.search_active = false;
                if self.nav.navigate_to(Location::Trash) {
                    self.reload_current_location();
                }
            }
            HitAction::SortBy(key) => {
                if self.sort_key == key {
                    self.sort_asc = !self.sort_asc;
                } else {
                    self.sort_key = key;
                    self.sort_asc = true;
                }
                filesystem::sort_entries(&mut self.entries, self.sort_key, self.sort_asc);
            }
            HitAction::FileItem(idx) => {
                self.focus = FocusTarget::FileList;
                let now = Instant::now();
                let is_double = self.last_click_idx == Some(idx)
                    && now.duration_since(self.last_click_time).as_millis() < 360
                    && (mods & (OF_MOD_CTRL | OF_MOD_SHIFT)) == 0;
                self.last_click_time = now;
                self.last_click_idx = Some(idx);

                if is_double {
                    self.open_item(idx);
                    return;
                }

                if (mods & OF_MOD_SHIFT) != 0 {
                    if let Some(anchor) = self.last_clicked_idx {
                        let lo = anchor.min(idx);
                        let hi = anchor.max(idx);
                        if (mods & OF_MOD_CTRL) == 0 {
                            self.selected.clear();
                        }
                        for i in lo..=hi {
                            self.selected.insert(i);
                        }
                    } else {
                        self.selected.insert(idx);
                        self.last_clicked_idx = Some(idx);
                    }
                } else if (mods & OF_MOD_CTRL) != 0 {
                    if self.selected.contains(&idx) {
                        self.selected.remove(&idx);
                    } else {
                        self.selected.insert(idx);
                    }
                    self.last_clicked_idx = Some(idx);
                } else if !self.selected.contains(&idx) || self.selected.len() > 1 {
                    self.selected.clear();
                    self.selected.insert(idx);
                    self.last_clicked_idx = Some(idx);
                }
                self.update_preview_for_selection();
            }
            HitAction::MenuCommand(cmd) => self.execute_menu_cmd(cmd),
            HitAction::ModalConfirm => self.confirm_modal(),
            HitAction::ModalCancel => self.modal = None,
            HitAction::ModalConflictChoice(policy) => self.resolve_conflict_modal(policy),
            HitAction::ModalToggleExecBit => {
                if let Some(ModalState::Properties(ref mut entry)) = self.modal {
                    let new_mode = if (entry.mode & 0o100) != 0 {
                        entry.mode & !0o111
                    } else {
                        entry.mode | 0o100
                    };
                    if std::fs::set_permissions(&entry.path, std::fs::Permissions::from_mode(new_mode)).is_ok() {
                        entry.mode = new_mode;
                        entry.permissions_rwx = filesystem::format_mode_rwx(new_mode, entry.is_dir, entry.is_symlink);
                        self.reload_current_location();
                    }
                }
            }
        }
        self.dirty = true;
    }

    fn execute_menu_cmd(&mut self, cmd: MenuCmd) {
        match cmd {
            MenuCmd::Open => {
                if let Some(&idx) = self.selected.iter().next() {
                    self.open_item(idx);
                }
            }
            MenuCmd::OpenNewWindow => {
                if let Some(&idx) = self.selected.iter().next() {
                    if let Some(e) = self.entries.get(idx) {
                        if e.is_dir {
                            let _ = filesystem::spawn_new_window(&e.path);
                        }
                    }
                }
            }
            MenuCmd::NewWindowHere => {
                let p = match &self.nav.current {
                    Location::Directory(d) => d.clone(),
                    Location::Trash => self.paths.trash_dir.clone(),
                };
                let _ = filesystem::spawn_new_window(&p);
            }
            MenuCmd::NewFolder => {
                if matches!(self.nav.current, Location::Directory(_)) {
                    self.modal = Some(ModalState::NewFolder(TextInputState::from_str("New Folder")));
                }
            }
            MenuCmd::NewFile => {
                if matches!(self.nav.current, Location::Directory(_)) {
                    self.modal = Some(ModalState::NewFile(TextInputState::from_str("untitled.txt")));
                }
            }
            MenuCmd::Cut => self.copy_selection(true),
            MenuCmd::Copy => self.copy_selection(false),
            MenuCmd::Paste => self.paste_into_current(),
            MenuCmd::Rename => {
                if let Some(&idx) = self.selected.iter().next() {
                    if let Some(e) = self.entries.get(idx) {
                        self.modal = Some(ModalState::Rename {
                            target: e.path.clone(),
                            input: TextInputState::from_str(&e.name),
                        });
                    }
                }
            }
            MenuCmd::MoveToTrash => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    let permanent = matches!(self.nav.current, Location::Trash);
                    self.modal = Some(ModalState::ConfirmDelete { paths, permanent });
                }
            }
            MenuCmd::RestoreFromTrash => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    match filesystem::restore_from_trash(&paths, &self.paths.trash_dir) {
                        Ok(n) => {
                            self.show_toast(format!("Restored {n} item(s)"));
                            self.reload_current_location();
                        }
                        Err(e) => self.show_toast(e),
                    }
                }
            }
            MenuCmd::DeletePermanent => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    self.modal = Some(ModalState::ConfirmDelete { paths, permanent: true });
                }
            }
            MenuCmd::EmptyTrash => {
                self.modal = Some(ModalState::ConfirmEmptyTrash);
            }
            MenuCmd::Properties => {
                if let Some(&idx) = self.selected.iter().next() {
                    if let Some(e) = self.entries.get(idx) {
                        self.modal = Some(ModalState::Properties(e.clone()));
                    }
                }
            }
            MenuCmd::ToggleHidden => self.toggle_hidden(),
            MenuCmd::TogglePreview => self.toggle_preview_pane(),
            MenuCmd::ShowAbout => self.modal = Some(ModalState::About),
            MenuCmd::Refresh => self.reload_current_location(),
        }
        self.dirty = true;
    }

    fn confirm_modal(&mut self) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal {
            ModalState::NewFolder(input) => {
                if let Location::Directory(ref dir) = self.nav.current {
                    match filesystem::create_folder(dir, &input.text) {
                        Ok(_) => self.reload_current_location(),
                        Err(e) => self.show_toast(e),
                    }
                }
            }
            ModalState::NewFile(input) => {
                if let Location::Directory(ref dir) = self.nav.current {
                    match filesystem::create_empty_file(dir, &input.text) {
                        Ok(_) => self.reload_current_location(),
                        Err(e) => self.show_toast(e),
                    }
                }
            }
            ModalState::Rename { target, input } => {
                match filesystem::rename_entry(&target, &input.text) {
                    Ok(_) => self.reload_current_location(),
                    Err(e) => self.show_toast(e),
                }
            }
            ModalState::ConfirmDelete { paths, permanent } => {
                let res = if permanent {
                    filesystem::delete_permanently(&paths)
                } else {
                    filesystem::move_to_trash(&paths, &self.paths.trash_dir)
                };
                match res {
                    Ok(n) => {
                        self.show_toast(if permanent {
                            format!("Permanently deleted {n} item(s)")
                        } else {
                            format!("Moved {n} item(s) to Trash")
                        });
                        self.reload_current_location();
                    }
                    Err(e) => self.show_toast(e),
                }
            }
            ModalState::ConfirmEmptyTrash => {
                match filesystem::empty_trash(&self.paths.trash_dir) {
                    Ok(n) => {
                        self.show_toast(format!("Emptied Trash ({n} item(s))"));
                        self.reload_current_location();
                    }
                    Err(e) => self.show_toast(e),
                }
            }
            ModalState::Properties(_) | ModalState::About | ModalState::ConflictPrompt { .. } => {}
        }
        self.dirty = true;
    }

    fn resolve_conflict_modal(&mut self, policy: ConflictAction) {
        if let Some(ModalState::ConflictPrompt { op, sources, dest_dir, .. }) = self.modal.take() {
            self.start_file_op(op, sources, dest_dir, Some(policy));
        }
        self.dirty = true;
    }

    fn open_item_context_menu(&mut self, x: f32, y: f32) {
        let in_trash = matches!(self.nav.current, Location::Trash);
        let single_dir = self.selected.len() == 1
            && self
                .selected
                .iter()
                .next()
                .and_then(|&i| self.entries.get(i))
                .map(|e| e.is_dir)
                .unwrap_or(false);

        let mut items = Vec::new();
        if in_trash {
            items.push(("Restore from Trash".into(), None, MenuCmd::RestoreFromTrash, false));
            items.push(("Delete Permanently".into(), Some("Shift+Del".into()), MenuCmd::DeletePermanent, true));
            items.push(("Properties".into(), None, MenuCmd::Properties, false));
        } else {
            items.push(("Open".into(), Some("Enter".into()), MenuCmd::Open, false));
            if single_dir {
                items.push(("Open in New Window".into(), None, MenuCmd::OpenNewWindow, false));
            }
            items.push(("Cut".into(), Some("Ctrl+X".into()), MenuCmd::Cut, false));
            items.push(("Copy".into(), Some("Ctrl+C".into()), MenuCmd::Copy, false));
            items.push(("Rename".into(), Some("F2".into()), MenuCmd::Rename, false));
            items.push(("Move to Trash".into(), Some("Del".into()), MenuCmd::MoveToTrash, true));
            items.push(("Delete Permanently".into(), Some("Shift+Del".into()), MenuCmd::DeletePermanent, true));
            items.push(("Properties".into(), None, MenuCmd::Properties, false));
        }
        self.context_menu = Some(ContextMenuState { x, y, items });
        self.dirty = true;
    }

    fn open_background_context_menu(&mut self, x: f32, y: f32) {
        let in_trash = matches!(self.nav.current, Location::Trash);
        let mut items = Vec::new();
        if in_trash {
            items.push(("Empty Trash".into(), None, MenuCmd::EmptyTrash, true));
            items.push(("Refresh".into(), Some("F5".into()), MenuCmd::Refresh, false));
        } else {
            items.push(("New Folder".into(), Some("Ctrl+Shift+N".into()), MenuCmd::NewFolder, false));
            items.push(("New Empty File".into(), None, MenuCmd::NewFile, false));
            items.push(("Paste".into(), Some("Ctrl+V".into()), MenuCmd::Paste, false));
            items.push(("Refresh".into(), Some("F5".into()), MenuCmd::Refresh, false));
            items.push((
                if self.config.show_hidden { "Hide Hidden Files".into() } else { "Show Hidden Files".into() },
                Some("Ctrl+H".into()),
                MenuCmd::ToggleHidden,
                false,
            ));
        }
        self.context_menu = Some(ContextMenuState { x, y, items });
        self.dirty = true;
    }

    fn handle_key(&mut self, ev: RawEvent) {
        if ev.pressed == 0 {
            return;
        }
        let ctrl = (ev.modifiers & OF_MOD_CTRL) != 0;
        let shift = (ev.modifiers & OF_MOD_SHIFT) != 0;
        let alt = (ev.modifiers & OF_MOD_ALT) != 0;
        let sym = ev.keysym;
        let ascii = key_shortcut_char(&ev);

        // Handle active text modal first
        if let Some(ref mut modal) = self.modal {
            match modal {
                ModalState::NewFolder(inp) | ModalState::NewFile(inp) | ModalState::Rename { input: inp, .. } => {
                    if ctrl && !alt {
                        match ascii {
                            Some('c') => {
                                let txt = inp.text.clone();
                                self.copy_text_to_clipboard(&txt);
                                return;
                            }
                            Some('v') => {
                                if let Some(clip) = self.paste_text_from_clipboard() {
                                    if let Some(ModalState::NewFolder(i) | ModalState::NewFile(i) | ModalState::Rename { input: i, .. }) = self.modal.as_mut() {
                                        i.insert_str(&clip);
                                    }
                                    self.dirty = true;
                                }
                                return;
                            }
                            Some('a') => {
                                inp.end();
                                self.dirty = true;
                                return;
                            }
                            _ => {}
                        }
                    }
                    match sym {
                        XKB_KEY_ESCAPE => {
                            self.modal = None;
                            self.dirty = true;
                            return;
                        }
                        XKB_KEY_RETURN => {
                            self.confirm_modal();
                            return;
                        }
                        XKB_KEY_BACKSPACE => inp.backspace(),
                        XKB_KEY_DELETE => inp.delete_forward(),
                        XKB_KEY_LEFT => inp.move_left(),
                        XKB_KEY_RIGHT => inp.move_right(),
                        XKB_KEY_HOME => inp.home(),
                        XKB_KEY_END => inp.end(),
                        _ => {
                            if !ctrl && !alt {
                                inp.insert_str(ev.utf8_str());
                            }
                        }
                    }
                    self.dirty = true;
                    return;
                }
                ModalState::ConfirmDelete { .. } | ModalState::ConfirmEmptyTrash => {
                    if sym == XKB_KEY_ESCAPE {
                        self.modal = None;
                        self.dirty = true;
                    } else if sym == XKB_KEY_RETURN {
                        self.confirm_modal();
                    }
                    return;
                }
                ModalState::ConflictPrompt { .. } => {
                    if sym == XKB_KEY_ESCAPE {
                        self.modal = None;
                        self.dirty = true;
                    } else if sym == XKB_KEY_RETURN {
                        self.resolve_conflict_modal(ConflictAction::KeepBoth);
                    }
                    return;
                }
                ModalState::Properties(_) | ModalState::About => {
                    if sym == XKB_KEY_ESCAPE || sym == XKB_KEY_RETURN {
                        self.modal = None;
                        self.dirty = true;
                    }
                    return;
                }
            }
        }

        // Global shortcuts
        if ctrl && !alt {
            match ascii {
                Some('l') => {
                    self.focus = FocusTarget::LocationBar;
                    self.location_input = TextInputState::from_str(&self.nav.current.display_path());
                    self.dirty = true;
                    return;
                }
                Some('f') => {
                    self.search_active = true;
                    self.focus = FocusTarget::SearchBar;
                    self.dirty = true;
                    return;
                }
                Some('h') => {
                    self.toggle_hidden();
                    return;
                }
                Some('n') if shift => {
                    self.execute_menu_cmd(MenuCmd::NewFolder);
                    return;
                }
                Some('n') => {
                    self.execute_menu_cmd(MenuCmd::NewWindowHere);
                    return;
                }
                Some('1') => {
                    self.set_view_mode(ViewMode::Grid);
                    return;
                }
                Some('2') => {
                    self.set_view_mode(ViewMode::List);
                    return;
                }
                Some('3') => {
                    self.set_view_mode(ViewMode::Details);
                    return;
                }
                Some('r') => {
                    self.reload_current_location();
                    return;
                }
                _ => {}
            }
        }

        if alt {
            match sym {
                XKB_KEY_LEFT => {
                    if self.nav.go_back() {
                        self.reload_current_location();
                    }
                    return;
                }
                XKB_KEY_RIGHT => {
                    if self.nav.go_forward() {
                        self.reload_current_location();
                    }
                    return;
                }
                XKB_KEY_UP => {
                    if self.nav.go_up() {
                        self.reload_current_location();
                    }
                    return;
                }
                _ => {}
            }
        }

        // Location / Search text bar input
        if self.focus == FocusTarget::LocationBar {
            if ctrl && !alt {
                match ascii {
                    Some('c') => {
                        let txt = self.location_input.text.clone();
                        self.copy_text_to_clipboard(&txt);
                        return;
                    }
                    Some('v') => {
                        if let Some(clip) = self.paste_text_from_clipboard() {
                            self.location_input.insert_str(&clip);
                            self.dirty = true;
                        }
                        return;
                    }
                    Some('a') => {
                        self.location_input.end();
                        self.dirty = true;
                        return;
                    }
                    _ => {}
                }
            }
            match sym {
                XKB_KEY_ESCAPE => {
                    self.focus = FocusTarget::FileList;
                }
                XKB_KEY_RETURN => {
                    let cur = match &self.nav.current {
                        Location::Directory(p) => Some(p.as_path()),
                        _ => None,
                    };
                    let target = resolve_user_path(&self.location_input.text, cur);
                    if target.is_dir() {
                        self.focus = FocusTarget::FileList;
                        self.navigate_to_dir(target);
                    } else if target.is_file() {
                        let _ = filesystem::open_with_default_app(&target);
                        self.focus = FocusTarget::FileList;
                    } else {
                        self.show_toast(format!("Path not found: {}", target.display()));
                    }
                }
                XKB_KEY_BACKSPACE => self.location_input.backspace(),
                XKB_KEY_DELETE => self.location_input.delete_forward(),
                XKB_KEY_LEFT => self.location_input.move_left(),
                XKB_KEY_RIGHT => self.location_input.move_right(),
                XKB_KEY_HOME => self.location_input.home(),
                XKB_KEY_END => self.location_input.end(),
                _ if !ctrl && !alt => self.location_input.insert_str(ev.utf8_str()),
                _ => {}
            }
            self.dirty = true;
            return;
        }

        if self.focus == FocusTarget::SearchBar {
            if ctrl && !alt {
                match ascii {
                    Some('c') => {
                        let txt = self.search_input.text.clone();
                        self.copy_text_to_clipboard(&txt);
                        return;
                    }
                    Some('v') => {
                        if let Some(clip) = self.paste_text_from_clipboard() {
                            self.search_input.insert_str(&clip);
                            self.trigger_search();
                        }
                        return;
                    }
                    Some('a') => {
                        self.search_input.end();
                        self.dirty = true;
                        return;
                    }
                    _ => {}
                }
            }
            let mut changed = false;
            match sym {
                XKB_KEY_ESCAPE => {
                    self.search_active = false;
                    self.search_input = TextInputState::default();
                    self.focus = FocusTarget::FileList;
                    self.reload_current_location();
                    return;
                }
                XKB_KEY_RETURN => {
                    self.trigger_search();
                    return;
                }
                XKB_KEY_BACKSPACE => {
                    self.search_input.backspace();
                    changed = true;
                }
                XKB_KEY_DELETE => {
                    self.search_input.delete_forward();
                    changed = true;
                }
                XKB_KEY_LEFT => self.search_input.move_left(),
                XKB_KEY_RIGHT => self.search_input.move_right(),
                XKB_KEY_HOME => self.search_input.home(),
                XKB_KEY_END => self.search_input.end(),
                _ if !ctrl && !alt => {
                    let s = ev.utf8_str();
                    if !s.is_empty() && s.chars().any(|c| !c.is_control()) {
                        self.search_input.insert_str(s);
                        changed = true;
                    }
                }
                _ => {}
            }
            if changed {
                self.trigger_search();
            } else {
                self.dirty = true;
            }
            return;
        }

        // FileList focus shortcuts
        if ctrl {
            match ascii {
                Some('c') => self.copy_selection(false),
                Some('x') => self.copy_selection(true),
                Some('v') => self.paste_into_current(),
                Some('a') => {
                    self.selected = (0..self.entries.len()).collect();
                    self.update_preview_for_selection();
                    self.dirty = true;
                }
                _ => {}
            }
            return;
        }

        match sym {
            XKB_KEY_DELETE => {
                if shift {
                    self.execute_menu_cmd(MenuCmd::DeletePermanent);
                } else {
                    self.execute_menu_cmd(MenuCmd::MoveToTrash);
                }
            }
            XKB_KEY_F2 => self.execute_menu_cmd(MenuCmd::Rename),
            XKB_KEY_F5 => self.reload_current_location(),
            XKB_KEY_RETURN => {
                if let Some(&idx) = self.selected.iter().next() {
                    self.open_item(idx);
                }
            }
            XKB_KEY_BACKSPACE => {
                if self.nav.go_up() {
                    self.reload_current_location();
                }
            }
            XKB_KEY_ESCAPE => {
                self.context_menu = None;
                self.main_menu_open = false;
                self.selected.clear();
                self.dirty = true;
            }
            XKB_KEY_UP | XKB_KEY_DOWN | XKB_KEY_LEFT | XKB_KEY_RIGHT => {
                self.move_selection_arrow(sym);
            }
            XKB_KEY_TAB => self.toggle_preview_pane(),
            _ => {
                if ev.utf8_str() == " " {
                    self.toggle_preview_pane();
                }
            }
        }
    }

    fn move_selection_arrow(&mut self, sym: u32) {
        if self.entries.is_empty() {
            return;
        }
        let cur = self.last_clicked_idx.unwrap_or(0).min(self.entries.len() - 1);
        let cols = if self.config.view_mode == ViewMode::Grid {
            let tile_w = (self.config.grid_icon_size as f32 + 44.0).max(116.0);
            ((self.content_rect.w - 24.0) / tile_w).floor().max(1.0) as usize
        } else {
            1
        };

        let next = match sym {
            XKB_KEY_LEFT => cur.saturating_sub(1),
            XKB_KEY_RIGHT => (cur + 1).min(self.entries.len() - 1),
            XKB_KEY_UP => cur.saturating_sub(cols),
            XKB_KEY_DOWN => (cur + cols).min(self.entries.len() - 1),
            _ => cur,
        };
        self.selected.clear();
        self.selected.insert(next);
        self.last_clicked_idx = Some(next);
        self.update_preview_for_selection();
        self.dirty = true;
    }

    fn render(&mut self) {
        let (win_w, win_h, _scale) = self.gfx.size();
        let w = win_w as f32;
        let h = win_h as f32;
        if w < 10.0 || h < 10.0 {
            return;
        }

        self.hit_boxes.clear();
        self.draw_cmds.clear();

        let pal = self.palette.clone();
        let full_clip = [0.0, 0.0, w, h];

        let mut cur_y = 0.0f32;
        // Optional clean CSD header bar when compositor doesn't provide server decorations
        if !self.gfx.has_server_decorations() {
            let hdr_h = 30.0;
            self.push_rect(Rect::new(0.0, 0.0, w, hdr_h), pal.bg_toolbar, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, full_clip);
            if let Some(slot) = self.icons.app_icon_slot {
                self.draw_cmds.push(DrawCmd::tex(TexCmd {
                    x: 10.0,
                    y: 6.0,
                    w: 18.0,
                    h: 18.0,
                    u0: 0.0, v0: 0.0, u1: 1.0, v1: 1.0,
                    r: 1.0, g: 1.0, b: 1.0, a: 1.0,
                    mode: 1,
                    tex_slot: slot,
                    corner_radius: 2.0,
                    _pad: 0.0,
                    clip_x: 0.0, clip_y: 0.0, clip_w: w, clip_h: h,
                }));
            }
            let title_x = if self.icons.app_icon_slot.is_some() { 34.0 } else { 12.0 };
            let title = self.nav.current.title();
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, &title, title_x, 7.0, pal.text_secondary, full_clip);
            self.hit_boxes.push(HitBox {
                rect: Rect::new(0.0, 0.0, (w - 98.0).max(40.0), hdr_h),
                action: HitAction::WindowDragMove,
                cursor: OF_CURSOR_DEFAULT,
            });

            // Window controls (right)
            let btns = [
                (w - 92.0, "−", HitAction::WindowMinimize, false),
                (w - 62.0, "□", HitAction::WindowMaximize, false),
                (w - 32.0, "×", HitAction::WindowClose, true),
            ];
            for (bx, lbl, act, danger) in btns {
                let r = Rect::new(bx, 4.0, 26.0, 22.0);
                let hov = r.contains(self.mouse_x, self.mouse_y);
                let bg = if hov && danger {
                    pal.danger
                } else if hov {
                    pal.bg_hover
                } else {
                    Color::rgba(0, 0, 0, 0.0)
                };
                self.push_rect(r, bg, Color::rgba(0, 0, 0, 0.0), 3.0, 0.0, 0.0, full_clip);
                let tw = self.text.measure(TextStyle::UiBody, lbl);
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, lbl, bx + (26.0 - tw) * 0.5, 6.0, pal.text_primary, full_clip);
                self.hit_boxes.push(HitBox { rect: r, action: act, cursor: OF_CURSOR_POINTER });
            }
            self.push_rect(Rect::new(0.0, hdr_h - 1.0, w, 1.0), pal.border_subtle, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, full_clip);
            cur_y = hdr_h;
        }

        let toolbar_h = 40.0;
        let status_h = 24.0;

        self.render_toolbar(Rect::new(0.0, cur_y, w, toolbar_h), &pal);
        cur_y += toolbar_h;

        let body_h = (h - cur_y - status_h).max(120.0);
        let sidebar_w = if self.config.sidebar_collapsed { 0.0 } else { self.config.sidebar_width.clamp(168.0, 300.0) };
        let preview_w = if self.config.show_preview_pane && w > 820.0 { 268.0 } else { 0.0 };

        if sidebar_w > 0.0 {
            self.render_sidebar(Rect::new(0.0, cur_y, sidebar_w, body_h), &pal);
        }

        let main_w = (w - sidebar_w - preview_w).max(260.0);
        self.content_rect = Rect::new(sidebar_w, cur_y, main_w, body_h);
        self.render_main_content(self.content_rect, &pal);

        if preview_w > 0.0 {
            self.render_preview_pane(Rect::new(sidebar_w + main_w, cur_y, preview_w, body_h), &pal);
        }

        self.render_statusbar(Rect::new(0.0, h - status_h, w, status_h), &pal);

        if self.main_menu_open {
            self.render_main_menu(w, cur_y - toolbar_h + toolbar_h, &pal);
        }
        if let Some(cm) = self.context_menu.clone() {
            self.render_context_menu(w, h, &cm, &pal);
        }
        if let Some(modal) = self.modal.clone() {
            self.render_modal(w, h, &modal, &pal);
        }

        // Upload any newly rasterized glyphs before submitting Vulkan frame
        self.text.upload_if_dirty(&self.gfx);

        let _ = self.gfx.render_frame(
            [pal.bg_window.0, pal.bg_window.1, pal.bg_window.2],
            &self.draw_cmds,
        );
    }

    fn push_rect(
        &mut self,
        r: Rect,
        fill: Color,
        border: Color,
        radius: f32,
        border_w: f32,
        shadow: f32,
        clip: [f32; 4],
    ) {
        self.draw_cmds.push(DrawCmd::rect(RectCmd {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
            r: fill.0,
            g: fill.1,
            b: fill.2,
            a: fill.3,
            border_r: border.0,
            border_g: border.1,
            border_b: border.2,
            border_a: border.3,
            corner_radius: radius,
            border_width: border_w,
            shadow_softness: shadow,
            _pad: 0.0,
            clip_x: clip[0],
            clip_y: clip[1],
            clip_w: clip[2],
            clip_h: clip[3],
        }));
    }

    fn draw_icon_btn(
        &mut self,
        r: Rect,
        icon: UiIcon,
        active: bool,
        enabled: bool,
        action: HitAction,
        pal: &ThemePalette,
        clip: [f32; 4],
    ) {
        let hov = enabled && r.contains(self.mouse_x, self.mouse_y);
        let fill = if active {
            pal.bg_selection
        } else if hov {
            pal.bg_hover
        } else {
            Color::rgba(0, 0, 0, 0.0)
        };
        let border = if active { pal.border_accent } else { Color::rgba(0, 0, 0, 0.0) };
        self.push_rect(r, fill, border, 3.0, if active { 1.0 } else { 0.0 }, 0.0, clip);

        let tint = if !enabled {
            pal.text_muted.with_alpha(0.42)
        } else if active {
            pal.accent
        } else {
            pal.text_primary
        };
        let isz = 15.0;
        self.icons.draw(
            &mut self.draw_cmds,
            icon,
            r.x + (r.w - isz) * 0.5,
            r.y + (r.h - isz) * 0.5,
            isz,
            tint,
            clip,
        );
        if enabled {
            self.hit_boxes.push(HitBox {
                rect: r,
                action,
                cursor: OF_CURSOR_POINTER,
            });
        }
    }

    fn render_toolbar(&mut self, bar: Rect, pal: &ThemePalette) {
        let clip = bar.as_clip();
        self.push_rect(bar, pal.bg_toolbar, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);
        self.push_rect(Rect::new(bar.x, bar.y + bar.h - 1.0, bar.w, 1.0), pal.border_subtle, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);

        let by = bar.y + 6.0;
        let bs = 28.0;
        let mut x = bar.x + 8.0;

        self.draw_icon_btn(Rect::new(x, by, bs, bs), UiIcon::SidebarToggle, !self.config.sidebar_collapsed, true, HitAction::SidebarToggle, pal, clip);
        x += bs + 3.0;
        self.draw_icon_btn(Rect::new(x, by, bs, bs), UiIcon::Back, false, self.nav.can_go_back(), HitAction::NavBack, pal, clip);
        x += bs + 2.0;
        self.draw_icon_btn(Rect::new(x, by, bs, bs), UiIcon::Forward, false, self.nav.can_go_forward(), HitAction::NavForward, pal, clip);
        x += bs + 2.0;
        self.draw_icon_btn(Rect::new(x, by, bs, bs), UiIcon::Refresh, false, true, HitAction::NavRefresh, pal, clip);
        x += bs + 8.0;

        // Right-side controls reservation
        let mut rx = bar.x + bar.w - 8.0;
        let right_menu = Rect::new(rx - bs, by, bs, bs);
        rx -= bs + 3.0;
        let theme_btn = Rect::new(rx - bs, by, bs, bs);
        rx -= bs + 3.0;
        let preview_btn = Rect::new(rx - bs, by, bs, bs);
        rx -= bs + 5.0;

        // View mode segmented group
        let seg_w = bs * 3.0 + 4.0;
        let seg_rect = Rect::new(rx - seg_w, by, seg_w, bs);
        self.push_rect(seg_rect, pal.bg_input, pal.border_subtle, 3.0, 1.0, 0.0, clip);
        self.draw_icon_btn(Rect::new(seg_rect.x + 2.0, by + 2.0, bs - 2.0, bs - 4.0), UiIcon::Grid, self.config.view_mode == ViewMode::Grid, true, HitAction::ViewGrid, pal, clip);
        self.draw_icon_btn(Rect::new(seg_rect.x + bs + 1.0, by + 2.0, bs - 2.0, bs - 4.0), UiIcon::List, self.config.view_mode == ViewMode::List, true, HitAction::ViewList, pal, clip);
        self.draw_icon_btn(Rect::new(seg_rect.x + bs * 2.0, by + 2.0, bs - 2.0, bs - 4.0), UiIcon::Details, self.config.view_mode == ViewMode::Details, true, HitAction::ViewDetails, pal, clip);
        rx -= seg_w + 5.0;

        // Grid size +/- when in Grid mode
        if self.config.view_mode == ViewMode::Grid {
            let dec_r = Rect::new(rx - 48.0, by, 23.0, bs);
            let inc_r = Rect::new(rx - 23.0, by, 23.0, bs);
            self.push_rect(dec_r, pal.bg_input, pal.border_subtle, 3.0, 1.0, 0.0, clip);
            self.push_rect(inc_r, pal.bg_input, pal.border_subtle, 3.0, 1.0, 0.0, clip);
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, "-", dec_r.x + 8.5, by + 5.0, pal.text_primary, clip);
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, "+", inc_r.x + 7.0, by + 5.0, pal.text_primary, clip);
            self.hit_boxes.push(HitBox { rect: dec_r, action: HitAction::GridSizeDown, cursor: OF_CURSOR_POINTER });
            self.hit_boxes.push(HitBox { rect: inc_r, action: HitAction::GridSizeUp, cursor: OF_CURSOR_POINTER });
            rx -= 53.0;
        }

        // Hidden files toggle (Eye)
        let eye_icon = if self.config.show_hidden { UiIcon::EyeOpen } else { UiIcon::EyeClosed };
        self.draw_icon_btn(Rect::new(rx - bs, by, bs, bs), eye_icon, self.config.show_hidden, true, HitAction::HiddenToggle, pal, clip);
        rx -= bs + 3.0;

        // Search input or search button
        let search_w = if self.search_active { 220.0 } else { bs };
        let search_r = Rect::new(rx - search_w, by, search_w, bs);
        if self.search_active {
            let border = if self.focus == FocusTarget::SearchBar { pal.border_accent } else { pal.border_subtle };
            self.push_rect(search_r, pal.bg_input, border, 3.0, 1.0, 0.0, clip);
            self.icons.draw(&mut self.draw_cmds, UiIcon::Search, search_r.x + 7.0, by + 7.0, 14.0, pal.text_muted, clip);
            let query_disp = if self.search_input.text.is_empty() {
                "Search files..."
            } else {
                &self.search_input.text
            };
            let qcol = if self.search_input.text.is_empty() { pal.text_muted } else { pal.text_primary };
            let txt_clip = [search_r.x + 25.0, search_r.y, search_r.w - 86.0, search_r.h];
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, query_disp, search_r.x + 27.0, by + 7.0, qcol, txt_clip);

            // Recursive subdirs toggle badge inside search bar
            let sub_r = Rect::new(search_r.x + search_r.w - 58.0, by + 4.0, 34.0, 20.0);
            self.push_rect(
                sub_r,
                if self.config.search_recursive { pal.bg_selection } else { pal.bg_hover },
                if self.config.search_recursive { pal.border_accent } else { Color::rgba(0, 0, 0, 0.0) },
                2.0,
                1.0,
                0.0,
                clip,
            );
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, "Sub", sub_r.x + 5.0, by + 6.0, pal.text_secondary, clip);
            self.hit_boxes.push(HitBox { rect: sub_r, action: HitAction::SearchRecursiveToggle, cursor: OF_CURSOR_POINTER });

            let clr_r = Rect::new(search_r.x + search_r.w - 21.0, by + 4.0, 18.0, 20.0);
            self.icons.draw(&mut self.draw_cmds, UiIcon::Close, clr_r.x + 3.0, clr_r.y + 4.0, 12.0, pal.text_muted, clip);
            self.hit_boxes.push(HitBox { rect: clr_r, action: HitAction::SearchClear, cursor: OF_CURSOR_POINTER });
            self.hit_boxes.push(HitBox {
                rect: Rect::new(search_r.x, search_r.y, search_r.w - 62.0, search_r.h),
                action: HitAction::SearchToggle,
                cursor: OF_CURSOR_TEXT,
            });
        } else {
            self.draw_icon_btn(search_r, UiIcon::Search, false, true, HitAction::SearchToggle, pal, clip);
        }
        rx -= search_w + 6.0;

        // Draw right-aligned controls
        self.draw_icon_btn(preview_btn, UiIcon::Preview, self.config.show_preview_pane, true, HitAction::PreviewToggle, pal, clip);
        let theme_icon = match self.config.theme {
            ThemeKind::Dark => UiIcon::Sun,
            ThemeKind::Light => UiIcon::Moon,
        };
        self.draw_icon_btn(theme_btn, theme_icon, false, true, HitAction::ThemeToggle, pal, clip);
        self.draw_icon_btn(right_menu, UiIcon::Menu, self.main_menu_open, true, HitAction::MainMenuToggle, pal, clip);

        // Breadcrumb / Location bar fills space between x and rx
        let loc_w = (rx - x).max(120.0);
        let loc_r = Rect::new(x, by, loc_w, bs);
        let loc_border = if self.focus == FocusTarget::LocationBar { pal.border_accent } else { pal.border_subtle };
        self.push_rect(loc_r, pal.bg_input, loc_border, 3.0, 1.0, 0.0, clip);

        if self.focus == FocusTarget::LocationBar {
            let loc_clip = [loc_r.x + 8.0, loc_r.y, loc_r.w - 16.0, loc_r.h];
            let txt = &self.location_input.text;
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, txt, loc_r.x + 8.0, by + 5.0, pal.text_primary, loc_clip);
            let pre = &txt[..self.location_input.cursor.min(txt.len())];
            let cx = loc_r.x + 8.0 + self.text.measure(TextStyle::UiBody, pre);
            self.push_rect(Rect::new(cx, by + 5.0, 1.5, 18.0), pal.accent, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, loc_clip);
        } else {
            let loc_clip = [loc_r.x + 4.0, loc_r.y, loc_r.w - 8.0, loc_r.h];
            self.hit_boxes.push(HitBox { rect: loc_r, action: HitAction::LocationFocus, cursor: OF_CURSOR_TEXT });

            let segs = self.nav.breadcrumbs();
            let mut bx = loc_r.x + 6.0;
            for (i, seg) in segs.iter().enumerate() {
                if bx > loc_r.x + loc_r.w - 22.0 {
                    break;
                }
                let tw = self.text.measure(TextStyle::UiSmall, &seg.label);
                let seg_w = (tw + 12.0).min(150.0);
                let sr = Rect::new(bx, by + 3.0, seg_w, bs - 6.0);
                let hov = sr.contains(self.mouse_x, self.mouse_y);
                if hov {
                    self.push_rect(sr, pal.bg_hover, Color::rgba(0, 0, 0, 0.0), 2.0, 0.0, 0.0, loc_clip);
                }
                let is_last = i + 1 == segs.len();
                let tc = if is_last { pal.text_primary } else { pal.text_secondary };
                self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiSmall, &seg.label, sr.x + 6.0, by + 7.0, seg_w - 10.0, tc, loc_clip);
                if matches!(self.nav.current, Location::Directory(_)) {
                    self.hit_boxes.push(HitBox {
                        rect: sr,
                        action: HitAction::BreadcrumbClick(seg.path.clone()),
                        cursor: OF_CURSOR_POINTER,
                    });
                }
                bx += seg_w + 1.0;
                if !is_last {
                    self.icons.draw(&mut self.draw_cmds, UiIcon::ChevronRight, bx, by + 8.0, 12.0, pal.text_muted, loc_clip);
                    bx += 13.0;
                }
            }
        }
    }

    fn render_sidebar(&mut self, sb: Rect, pal: &ThemePalette) {
        let clip = sb.as_clip();
        self.push_rect(sb, pal.bg_sidebar, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);
        self.push_rect(Rect::new(sb.x + sb.w - 1.0, sb.y, 1.0, sb.h), pal.border_subtle, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);

        let mut y = sb.y + 10.0;
        self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, "Places", sb.x + 12.0, y, pal.text_muted, clip);
        y += 20.0;

        for i in 0..self.places.len() {
            let r = Rect::new(sb.x + 6.0, y, sb.w - 12.0, 26.0);
            let active = matches!(&self.nav.current, Location::Directory(cur) if *cur == self.places[i].path);
            let hov = r.contains(self.mouse_x, self.mouse_y);
            let bg = if active { pal.bg_selection } else if hov { pal.bg_hover } else { Color::rgba(0, 0, 0, 0.0) };
            self.push_rect(r, bg, Color::rgba(0, 0, 0, 0.0), 3.0, 0.0, 0.0, clip);

            let icon = match self.places[i].id {
                "home" => UiIcon::Home,
                "desktop" => UiIcon::Desktop,
                "downloads" => UiIcon::Downloads,
                "documents" => UiIcon::Documents,
                "pictures" => UiIcon::Pictures,
                "music" => UiIcon::Music,
                "videos" => UiIcon::Videos,
                _ => UiIcon::Folder,
            };
            self.icons.draw(&mut self.draw_cmds, icon, r.x + 8.0, r.y + 5.0, 15.0, if active { pal.accent } else { pal.text_secondary }, clip);
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, &self.places[i].label, r.x + 29.0, r.y + 4.0, if active { pal.text_primary } else { pal.text_secondary }, clip);
            self.hit_boxes.push(HitBox { rect: r, action: HitAction::SidebarPlace(self.places[i].path.clone()), cursor: OF_CURSOR_POINTER });
            y += 27.0;
        }

        // Trash under Places (Dolphin places Trash cleanly alongside folders)
        let tr = Rect::new(sb.x + 6.0, y, sb.w - 12.0, 26.0);
        let trash_active = matches!(self.nav.current, Location::Trash);
        let trash_hov = tr.contains(self.mouse_x, self.mouse_y);
        let tbg = if trash_active { pal.bg_selection } else if trash_hov { pal.bg_hover } else { Color::rgba(0, 0, 0, 0.0) };
        self.push_rect(tr, tbg, Color::rgba(0, 0, 0, 0.0), 3.0, 0.0, 0.0, clip);
        self.icons.draw(&mut self.draw_cmds, UiIcon::Trash, tr.x + 8.0, tr.y + 5.0, 15.0, if trash_active { pal.accent } else { pal.text_secondary }, clip);
        self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, "Trash", tr.x + 29.0, tr.y + 4.0, if trash_active { pal.text_primary } else { pal.text_secondary }, clip);
        self.hit_boxes.push(HitBox { rect: tr, action: HitAction::SidebarTrash, cursor: OF_CURSOR_POINTER });
        y += 27.0;

        y += 10.0;
        self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, "Devices", sb.x + 12.0, y, pal.text_muted, clip);
        y += 20.0;

        for i in 0..self.devices.len() {
            if y > sb.y + sb.h - 42.0 {
                break;
            }
            let r = Rect::new(sb.x + 6.0, y, sb.w - 12.0, 32.0);
            let active = matches!(&self.nav.current, Location::Directory(cur) if *cur == self.devices[i].mount_point);
            let hov = r.contains(self.mouse_x, self.mouse_y);
            let bg = if active { pal.bg_selection } else if hov { pal.bg_hover } else { Color::rgba(0, 0, 0, 0.0) };
            self.push_rect(r, bg, Color::rgba(0, 0, 0, 0.0), 3.0, 0.0, 0.0, clip);
            self.icons.draw(&mut self.draw_cmds, UiIcon::Drive, r.x + 8.0, r.y + 6.0, 15.0, if active { pal.accent } else { pal.text_secondary }, clip);
            self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiSmall, &self.devices[i].label, r.x + 29.0, r.y + 4.0, r.w - 36.0, pal.text_primary, clip);

            // Thin 2px Dolphin-style capacity bar under device label
            if self.devices[i].total_bytes > 0 {
                let total = self.devices[i].total_bytes as f32;
                let used = self.devices[i].total_bytes.saturating_sub(self.devices[i].avail_bytes) as f32;
                let frac = (used / total).clamp(0.03, 1.0);
                let bar_w = r.w - 38.0;
                let bar_y = r.y + 22.0;
                self.push_rect(Rect::new(r.x + 29.0, bar_y, bar_w, 2.0), pal.border_strong.with_alpha(0.5), Color::rgba(0, 0, 0, 0.0), 1.0, 0.0, 0.0, clip);
                let fill_col = if frac > 0.90 { pal.warning } else { pal.accent };
                self.push_rect(Rect::new(r.x + 29.0, bar_y, bar_w * frac, 2.0), fill_col, Color::rgba(0, 0, 0, 0.0), 1.0, 0.0, 0.0, clip);
            }
            self.hit_boxes.push(HitBox { rect: r, action: HitAction::SidebarDevice(self.devices[i].mount_point.clone()), cursor: OF_CURSOR_POINTER });
            y += 34.0;
        }
    }

    fn render_main_content(&mut self, area: Rect, pal: &ThemePalette) {
        let clip = area.as_clip();
        self.push_rect(area, pal.bg_window, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);

        if self.entries.is_empty() {
            let msg = if self.loading_dir {
                "Loading directory..."
            } else if self.search_scanning {
                "Searching..."
            } else if self.search_active {
                "No matching files found"
            } else {
                "This folder is empty"
            };
            let mw = self.text.measure(TextStyle::UiBody, msg);
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, msg, area.x + (area.w - mw) * 0.5, area.y + area.h * 0.42, pal.text_muted, clip);
            return;
        }

        match self.config.view_mode {
            ViewMode::Grid => self.render_grid_view(area, pal),
            ViewMode::List => self.render_list_view(area, pal),
            ViewMode::Details => self.render_details_view(area, pal),
        }

        // Marquee selection overlay
        if let Some(mr) = self.marquee_rect {
            self.push_rect(mr, pal.bg_selection, pal.border_accent, 2.0, 1.0, 0.0, clip);
        }

        // Scrollbar
        if self.content_height > area.h {
            let track = Rect::new(area.x + area.w - 7.0, area.y + 2.0, 4.0, area.h - 4.0);
            let ratio = (area.h / self.content_height).clamp(0.08, 1.0);
            let thumb_h = track.h * ratio;
            let max_scroll = (self.content_height - area.h).max(1.0);
            let thumb_y = track.y + (self.scroll_y / max_scroll) * (track.h - thumb_h);
            self.push_rect(Rect::new(track.x, thumb_y, track.w, thumb_h), pal.border_strong.with_alpha(0.7), Color::rgba(0, 0, 0, 0.0), 1.5, 0.0, 0.0, clip);
        }
    }

    fn is_cut_path(&self, path: &std::path::Path) -> bool {
        matches!(self.clipboard_mode, Some(ClipboardMode::Cut))
            && self.clipboard_paths.iter().any(|p| p == path)
    }

    fn render_grid_view(&mut self, area: Rect, pal: &ThemePalette) {
        let clip = area.as_clip();
        let icon_sz = self.config.grid_icon_size as f32;
        let tile_w = (icon_sz + 40.0).max(112.0);
        let tile_h = icon_sz + 44.0;
        let pad = 12.0;
        let gap = 8.0;
        let cols = (((area.w - pad * 2.0 + gap) / (tile_w + gap)).floor() as usize).max(1);

        let rows = (self.entries.len() + cols - 1) / cols;
        self.content_height = pad * 2.0 + rows as f32 * (tile_h + gap);

        let first_row = ((self.scroll_y - pad) / (tile_h + gap)).floor().max(0.0) as usize;
        let last_row = (((self.scroll_y + area.h) / (tile_h + gap)).ceil() as usize + 1).min(rows);

        for row in first_row..last_row {
            for col in 0..cols {
                let idx = row * cols + col;
                if idx >= self.entries.len() {
                    break;
                }
                let x = area.x + pad + col as f32 * (tile_w + gap);
                let y = area.y + pad + row as f32 * (tile_h + gap) - self.scroll_y;
                let r = Rect::new(x, y, tile_w, tile_h);
                let is_sel = self.selected.contains(&idx);
                let hov = r.contains(self.mouse_x, self.mouse_y);

                let bg = if is_sel {
                    pal.bg_selection
                } else if hov {
                    pal.bg_hover
                } else {
                    Color::rgba(0, 0, 0, 0.0)
                };
                let border = if is_sel { pal.border_accent } else { Color::rgba(0, 0, 0, 0.0) };
                self.push_rect(r, bg, border, 3.0, if is_sel { 1.0 } else { 0.0 }, 0.0, clip);

                let is_cut = self.is_cut_path(&self.entries[idx].path);
                let is_hidden = self.entries[idx].is_hidden;
                let alpha = if is_cut { 0.45 } else if is_hidden { 0.65 } else { 1.0 };
                let ix = x + (tile_w - icon_sz) * 0.5;
                let iy = y + 6.0;

                let thumb = if self.entries[idx].category == FileCategory::Image {
                    let e = &self.entries[idx];
                    self.thumbnails.get_or_request(&e.path, e.modified_secs, e.size)
                } else {
                    None
                };

                if let Some((slot, tw, th)) = thumb {
                    let scale = (icon_sz / tw.max(th).max(1) as f32).min(1.0);
                    let dw = tw as f32 * scale;
                    let dh = th as f32 * scale;
                    self.draw_cmds.push(DrawCmd::tex(TexCmd {
                        x: x + (tile_w - dw) * 0.5,
                        y: iy + (icon_sz - dh) * 0.5,
                        w: dw,
                        h: dh,
                        u0: 0.0, v0: 0.0, u1: 1.0, v1: 1.0,
                        r: 1.0, g: 1.0, b: 1.0,
                        a: alpha,
                        mode: 1,
                        tex_slot: slot,
                        corner_radius: 3.0,
                        _pad: 0.0,
                        clip_x: clip[0], clip_y: clip[1], clip_w: clip[2], clip_h: clip[3],
                    }));
                } else {
                    let e = &self.entries[idx];
                    let icon = IconBank::icon_for_category(e.category);
                    let tint = if e.is_dir {
                        pal.folder_color
                    } else if e.is_executable {
                        pal.exe_color
                    } else {
                        pal.file_color
                    };
                    self.icons.draw(&mut self.draw_cmds, icon, ix, iy, icon_sz, tint.with_alpha(alpha), clip);
                }

                let name_ref = &self.entries[idx].name;
                let max_lbl_w = tile_w - 10.0;
                let lw = self.text.measure_truncated(TextStyle::UiSmall, name_ref, max_lbl_w);
                let tc = if is_hidden || is_cut { pal.text_secondary } else { pal.text_primary };
                self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiSmall, name_ref, x + (tile_w - lw) * 0.5, iy + icon_sz + 6.0, max_lbl_w, tc, clip);

                self.hit_boxes.push(HitBox {
                    rect: r,
                    action: HitAction::FileItem(idx),
                    cursor: OF_CURSOR_POINTER,
                });
            }
        }
    }

    fn render_list_view(&mut self, area: Rect, pal: &ThemePalette) {
        let clip = area.as_clip();
        let row_h = 26.0;
        let pad = 8.0;
        self.content_height = pad * 2.0 + self.entries.len() as f32 * row_h;

        let first = ((self.scroll_y - pad) / row_h).floor().max(0.0) as usize;
        let last = (((self.scroll_y + area.h) / row_h).ceil() as usize + 1).min(self.entries.len());

        for idx in first..last {
            let y = area.y + pad + idx as f32 * row_h - self.scroll_y;
            let r = Rect::new(area.x + 6.0, y, area.w - 18.0, row_h - 2.0);
            let is_sel = self.selected.contains(&idx);
            let hov = r.contains(self.mouse_x, self.mouse_y);

            let bg = if is_sel {
                pal.bg_selection
            } else if hov {
                pal.bg_hover
            } else {
                Color::rgba(0, 0, 0, 0.0)
            };
            self.push_rect(r, bg, if is_sel { pal.border_accent } else { Color::rgba(0, 0, 0, 0.0) }, 3.0, if is_sel { 1.0 } else { 0.0 }, 0.0, clip);

            let is_cut = self.is_cut_path(&self.entries[idx].path);
            let e = &self.entries[idx];
            let alpha = if is_cut { 0.45 } else if e.is_hidden { 0.65 } else { 1.0 };
            let icon = IconBank::icon_for_category(e.category);
            let tint = if e.is_dir { pal.folder_color } else if e.is_executable { pal.exe_color } else { pal.file_color };
            self.icons.draw(&mut self.draw_cmds, icon, r.x + 8.0, r.y + 3.0, 18.0, tint.with_alpha(alpha), clip);

            let sz_w = self.text.measure(TextStyle::UiSmall, &e.size_label);
            let tc = if e.is_hidden || is_cut { pal.text_secondary } else { pal.text_primary };
            self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiBody, &e.name, r.x + 32.0, r.y + 4.0, (r.w - sz_w - 56.0).max(80.0), tc, clip);
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, &e.size_label, r.x + r.w - sz_w - 10.0, r.y + 5.0, pal.text_muted, clip);

            self.hit_boxes.push(HitBox {
                rect: r,
                action: HitAction::FileItem(idx),
                cursor: OF_CURSOR_POINTER,
            });
        }
    }

    fn render_details_view(&mut self, area: Rect, pal: &ThemePalette) {
        let clip = area.as_clip();
        let hdr_h = 26.0;
        let row_h = 25.0;

        // Column positions
        let name_x = area.x + 14.0;
        let perm_x = (area.x + area.w - 104.0).max(area.x + 320.0);
        let mod_x = (perm_x - 138.0).max(area.x + 260.0);
        let type_x = (mod_x - 106.0).max(area.x + 220.0);
        let size_x = (type_x - 86.0).max(area.x + 170.0);

        // Header bar
        let hdr_r = Rect::new(area.x, area.y, area.w, hdr_h);
        self.push_rect(hdr_r, pal.bg_statusbar, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);
        self.push_rect(Rect::new(area.x, area.y + hdr_h - 1.0, area.w, 1.0), pal.border_subtle, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);

        let cols = [
            (name_x, (size_x - name_x).max(80.0), "Name", Some(SortKey::Name)),
            (size_x, 82.0, "Size", Some(SortKey::Size)),
            (type_x, 102.0, "Type", Some(SortKey::Type)),
            (mod_x, 134.0, "Modified", Some(SortKey::Modified)),
            (perm_x, 96.0, "Permissions", None),
        ];
        for (cx, cw, lbl, sk) in cols {
            let cr = Rect::new(cx - 4.0, area.y + 1.0, cw, hdr_h - 2.0);
            if sk == Some(self.sort_key) {
                let active_lbl = format!("{} {}", lbl, if self.sort_asc { "▲" } else { "▼" });
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, &active_lbl, cx, area.y + 6.0, pal.text_secondary, clip);
            } else {
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, lbl, cx, area.y + 6.0, pal.text_secondary, clip);
            }
            if let Some(key) = sk {
                self.hit_boxes.push(HitBox {
                    rect: cr,
                    action: HitAction::SortBy(key),
                    cursor: OF_CURSOR_POINTER,
                });
            }
        }

        let body = Rect::new(area.x, area.y + hdr_h, area.w, (area.h - hdr_h).max(40.0));
        let bclip = body.as_clip();
        self.content_height = hdr_h + 8.0 + self.entries.len() as f32 * row_h;

        let first = (self.scroll_y / row_h).floor().max(0.0) as usize;
        let last = (((self.scroll_y + body.h) / row_h).ceil() as usize + 1).min(self.entries.len());

        for idx in first..last {
            let y = body.y + 3.0 + idx as f32 * row_h - self.scroll_y;
            let r = Rect::new(area.x + 4.0, y, area.w - 14.0, row_h - 1.0);
            let is_sel = self.selected.contains(&idx);
            let hov = r.contains(self.mouse_x, self.mouse_y);

            let bg = if is_sel {
                pal.bg_selection
            } else if hov {
                pal.bg_hover
            } else if idx % 2 == 1 {
                pal.bg_card.with_alpha(0.32)
            } else {
                Color::rgba(0, 0, 0, 0.0)
            };
            self.push_rect(r, bg, if is_sel { pal.border_accent } else { Color::rgba(0, 0, 0, 0.0) }, 2.0, if is_sel { 1.0 } else { 0.0 }, 0.0, bclip);

            let is_cut = self.is_cut_path(&self.entries[idx].path);
            let e = &self.entries[idx];
            let alpha = if is_cut { 0.45 } else if e.is_hidden { 0.65 } else { 1.0 };
            let icon = IconBank::icon_for_category(e.category);
            let tint = if e.is_dir { pal.folder_color } else if e.is_executable { pal.exe_color } else { pal.file_color };
            self.icons.draw(&mut self.draw_cmds, icon, name_x, r.y + 4.0, 16.0, tint.with_alpha(alpha), bclip);

            let tc = if e.is_hidden || is_cut { pal.text_secondary } else { pal.text_primary };
            self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiSmall, &e.name, name_x + 22.0, r.y + 5.0, (size_x - name_x - 30.0).max(60.0), tc, bclip);
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, &e.size_label, size_x, r.y + 5.0, pal.text_secondary, bclip);
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, e.category.type_label(), type_x, r.y + 5.0, pal.text_secondary, bclip);
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, &e.modified_label, mod_x, r.y + 5.0, pal.text_secondary, bclip);
            self.text.draw_text(&mut self.draw_cmds, TextStyle::MonoSmall, &e.permissions_rwx, perm_x, r.y + 5.0, pal.text_muted, bclip);

            self.hit_boxes.push(HitBox {
                rect: r,
                action: HitAction::FileItem(idx),
                cursor: OF_CURSOR_POINTER,
            });
        }
    }

    fn render_preview_pane(&mut self, pane: Rect, pal: &ThemePalette) {
        let clip = pane.as_clip();
        self.push_rect(pane, pal.bg_sidebar, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);
        self.push_rect(Rect::new(pane.x, pane.y, 1.0, pane.h), pal.border_subtle, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);

        let mut y = pane.y + 12.0;
        self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, "Information", pane.x + 12.0, y, pal.text_muted, clip);
        y += 24.0;

        let current_preview = self.previews.current.clone();
        match &current_preview {
            PreviewContent::None => {
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, "Select a file to preview", pane.x + 12.0, y, pal.text_muted, clip);
            }
            PreviewContent::Loading(_) => {
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, "Loading preview...", pane.x + 12.0, y, pal.text_secondary, clip);
            }
            PreviewContent::Image { path, .. } => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiBody, &name, pane.x + 12.0, y, pane.w - 24.0, pal.text_primary, clip);
                y += 24.0;
                if self.previews.gpu_tex_slot > 0 {
                    let (iw, ih) = self.previews.gpu_tex_size;
                    let max_w = pane.w - 24.0;
                    let max_h = (pane.h - 96.0).max(120.0);
                    let sc = (max_w / iw.max(1) as f32).min(max_h / ih.max(1) as f32).min(1.0);
                    let dw = iw as f32 * sc;
                    let dh = ih as f32 * sc;
                    self.draw_cmds.push(DrawCmd::tex(TexCmd {
                        x: pane.x + 12.0 + (max_w - dw) * 0.5,
                        y,
                        w: dw,
                        h: dh,
                        u0: 0.0, v0: 0.0, u1: 1.0, v1: 1.0,
                        r: 1.0, g: 1.0, b: 1.0, a: 1.0,
                        mode: 1,
                        tex_slot: self.previews.gpu_tex_slot,
                        corner_radius: 3.0,
                        _pad: 0.0,
                        clip_x: clip[0], clip_y: clip[1], clip_w: clip[2], clip_h: clip[3],
                    }));
                }
            }
            PreviewContent::Text { path, lines, truncated } => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiBody, &name, pane.x + 12.0, y, pane.w - 24.0, pal.text_primary, clip);
                y += 24.0;
                let box_r = Rect::new(pane.x + 10.0, y, pane.w - 20.0, (pane.y + pane.h - y - 12.0).max(80.0));
                self.push_rect(box_r, pal.bg_input, pal.border_subtle, 3.0, 1.0, 0.0, clip);
                let tclip = [box_r.x + 8.0, box_r.y + 8.0, box_r.w - 16.0, box_r.h - 16.0];
                let mut ly = box_r.y + 8.0;
                for line in lines {
                    if ly > box_r.y + box_r.h - 18.0 {
                        break;
                    }
                    self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::MonoSmall, line, tclip[0], ly, tclip[2], pal.text_secondary, tclip);
                    ly += 16.0;
                }
                if *truncated && ly < box_r.y + box_r.h - 14.0 {
                    self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, "... (preview truncated)", tclip[0], ly + 4.0, pal.text_muted, tclip);
                }
            }
            PreviewContent::DocumentSummary { path, header, extracted_lines } => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiBody, &name, pane.x + 12.0, y, pane.w - 24.0, pal.text_primary, clip);
                y += 22.0;
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, header, pane.x + 12.0, y, pal.accent, clip);
                y += 22.0;
                for line in extracted_lines {
                    if y > pane.y + pane.h - 20.0 {
                        break;
                    }
                    self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiSmall, line, pane.x + 12.0, y, pane.w - 24.0, pal.text_secondary, clip);
                    y += 17.0;
                }
            }
            PreviewContent::InfoOnly { path, details } => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiBody, &name, pane.x + 12.0, y, pane.w - 24.0, pal.text_primary, clip);
                y += 24.0;
                for (k, v) in details {
                    self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, k, pane.x + 12.0, y, pal.text_muted, clip);
                    self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiSmall, v, pane.x + 98.0, y, pane.w - 108.0, pal.text_primary, clip);
                    y += 20.0;
                }
            }
        }
    }

    fn render_statusbar(&mut self, bar: Rect, pal: &ThemePalette) {
        let clip = bar.as_clip();
        self.push_rect(bar, pal.bg_statusbar, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);
        self.push_rect(Rect::new(bar.x, bar.y, bar.w, 1.0), pal.border_subtle, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);

        let sel_count = self.selected.len();
        let left_info = if let Some((toast, _)) = &self.status_toast {
            toast.clone()
        } else if self.search_scanning {
            format!("Searching... {} matches ({} scanned)", self.entries.len(), self.search_scanned_count)
        } else if sel_count > 0 {
            let sel_bytes: u64 = self
                .selected
                .iter()
                .filter_map(|&i| self.entries.get(i))
                .filter(|e| !e.is_dir)
                .map(|e| e.size)
                .sum();
            format!(
                "{sel_count} selected ({})",
                filesystem::format_size(sel_bytes)
            )
        } else {
            let mut folders = 0usize;
            let mut files = 0usize;
            let mut total_bytes = 0u64;
            for e in &self.entries {
                if e.is_dir {
                    folders += 1;
                } else {
                    files += 1;
                    total_bytes += e.size;
                }
            }
            format!(
                "{folders} folder{}, {files} file{} ({})",
                if folders == 1 { "" } else { "s" },
                if files == 1 { "" } else { "s" },
                filesystem::format_size(total_bytes)
            )
        };

        let y = bar.y + 5.0;
        self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, &left_info, bar.x + 12.0, y, pal.text_secondary, clip);

        let clip_tag = if !self.clipboard_paths.is_empty() {
            match self.clipboard_mode {
                Some(ClipboardMode::Cut) => format!("  |  {} cut", self.clipboard_paths.len()),
                _ => format!("  |  {} copied", self.clipboard_paths.len()),
            }
        } else {
            String::new()
        };

        let right_info = format!(
            "{}  |  {}  |  {} View{}{}",
            self.nav.current.display_path(),
            pal.kind.label(),
            self.config.view_mode.label(),
            if self.config.show_hidden { "  |  Hidden" } else { "" },
            clip_tag,
        );
        let max_rw = (bar.w - 300.0).max(140.0);
        let final_rw = self.text.measure_truncated(TextStyle::UiSmall, &right_info, max_rw);
        self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiSmall, &right_info, bar.x + bar.w - final_rw - 12.0, y, max_rw, pal.text_muted, clip);
    }

    fn render_main_menu(&mut self, win_w: f32, top_y: f32, pal: &ThemePalette) {
        let mw = 228.0;
        let entries = [
            ("New Window", Some("Ctrl+N"), MenuCmd::NewWindowHere),
            ("New Folder", Some("Ctrl+Shift+N"), MenuCmd::NewFolder),
            ("New File", None, MenuCmd::NewFile),
            (
                if self.config.show_hidden { "Hide Hidden Files" } else { "Show Hidden Files" },
                Some("Ctrl+H"),
                MenuCmd::ToggleHidden,
            ),
            ("Toggle Preview Pane", Some("Tab"), MenuCmd::TogglePreview),
            ("Empty Trash", None, MenuCmd::EmptyTrash),
            ("About & Shortcuts", None, MenuCmd::ShowAbout),
        ];
        let mh = 8.0 + entries.len() as f32 * 27.0;
        let r = Rect::new(win_w - mw - 8.0, top_y + 2.0, mw, mh);
        let clip = [0.0, 0.0, win_w, 2000.0];
        self.push_rect(r, pal.bg_popover, pal.border_strong, 4.0, 1.0, 2.0, clip);

        let mut y = r.y + 4.0;
        for (lbl, sc, cmd) in entries {
            let ir = Rect::new(r.x + 4.0, y, mw - 8.0, 25.0);
            if ir.contains(self.mouse_x, self.mouse_y) {
                self.push_rect(ir, pal.bg_hover, Color::rgba(0, 0, 0, 0.0), 2.0, 0.0, 0.0, clip);
            }
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, lbl, ir.x + 8.0, ir.y + 5.0, pal.text_primary, clip);
            if let Some(shortcut) = sc {
                let sw = self.text.measure(TextStyle::UiSmall, shortcut);
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, shortcut, ir.x + ir.w - sw - 8.0, ir.y + 5.0, pal.text_muted, clip);
            }
            self.hit_boxes.push(HitBox {
                rect: ir,
                action: HitAction::MenuCommand(cmd),
                cursor: OF_CURSOR_POINTER,
            });
            y += 27.0;
        }
    }

    fn render_context_menu(&mut self, win_w: f32, win_h: f32, cm: &ContextMenuState, pal: &ThemePalette) {
        let mw = 216.0;
        let mh = 8.0 + cm.items.len() as f32 * 26.0;
        let x = cm.x.min(win_w - mw - 6.0).max(6.0);
        let y = cm.y.min(win_h - mh - 6.0).max(6.0);
        let r = Rect::new(x, y, mw, mh);
        let clip = [0.0, 0.0, win_w, win_h];

        self.push_rect(r, pal.bg_popover, pal.border_strong, 4.0, 1.0, 2.0, clip);

        let mut iy = r.y + 4.0;
        for (lbl, sc, cmd, danger) in &cm.items {
            let ir = Rect::new(r.x + 4.0, iy, mw - 8.0, 24.0);
            if ir.contains(self.mouse_x, self.mouse_y) {
                self.push_rect(ir, pal.bg_hover, Color::rgba(0, 0, 0, 0.0), 2.0, 0.0, 0.0, clip);
            }
            let tc = if *danger { pal.danger } else { pal.text_primary };
            self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, lbl, ir.x + 8.0, ir.y + 5.0, tc, clip);
            if let Some(shortcut) = sc {
                let sw = self.text.measure(TextStyle::UiSmall, shortcut);
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, shortcut, ir.x + ir.w - sw - 8.0, ir.y + 5.0, pal.text_muted, clip);
            }
            self.hit_boxes.push(HitBox {
                rect: ir,
                action: HitAction::MenuCommand(*cmd),
                cursor: OF_CURSOR_POINTER,
            });
            iy += 26.0;
        }
    }

    fn render_modal(&mut self, win_w: f32, win_h: f32, modal: &ModalState, pal: &ThemePalette) {
        let clip = [0.0, 0.0, win_w, win_h];
        // Dim scrim
        self.push_rect(Rect::new(0.0, 0.0, win_w, win_h), Color::rgba(0, 0, 0, 0.45), Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, clip);

        let (mw, mh) = match modal {
            ModalState::Properties(_) => (440.0, 310.0),
            ModalState::About => (480.0, 345.0),
            ModalState::ConflictPrompt { .. } => (460.0, 200.0),
            _ => (390.0, 168.0),
        };
        let box_r = Rect::new((win_w - mw) * 0.5, (win_h - mh) * 0.45, mw, mh);
        self.push_rect(box_r, pal.bg_popover, pal.border_strong, 4.0, 1.0, 4.0, clip);

        match modal {
            ModalState::NewFolder(inp) | ModalState::NewFile(inp) | ModalState::Rename { input: inp, .. } => {
                let title = match modal {
                    ModalState::NewFolder(_) => "Create New Folder",
                    ModalState::NewFile(_) => "Create Empty File",
                    _ => "Rename Item",
                };
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiTitle, title, box_r.x + 18.0, box_r.y + 16.0, pal.text_primary, clip);

                let ir = Rect::new(box_r.x + 18.0, box_r.y + 54.0, box_r.w - 36.0, 32.0);
                self.push_rect(ir, pal.bg_input, pal.border_accent, 3.0, 1.0, 0.0, clip);
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, &inp.text, ir.x + 8.0, ir.y + 7.0, pal.text_primary, ir.as_clip());
                let pre = &inp.text[..inp.cursor.min(inp.text.len())];
                let cx = ir.x + 8.0 + self.text.measure(TextStyle::UiBody, pre);
                self.push_rect(Rect::new(cx, ir.y + 6.0, 1.5, 19.0), pal.accent, Color::rgba(0, 0, 0, 0.0), 0.0, 0.0, 0.0, ir.as_clip());

                self.render_modal_button(Rect::new(box_r.x + box_r.w - 188.0, box_r.y + box_r.h - 46.0, 80.0, 28.0), "Cancel", false, false, HitAction::ModalCancel, pal, clip);
                self.render_modal_button(Rect::new(box_r.x + box_r.w - 98.0, box_r.y + box_r.h - 46.0, 80.0, 28.0), "Confirm", true, false, HitAction::ModalConfirm, pal, clip);
            }
            ModalState::ConfirmDelete { paths, permanent } => {
                let title = if *permanent { "Delete Permanently?" } else { "Move to Trash?" };
                let msg = format!(
                    "{} {} selected item(s)?{}",
                    if *permanent { "Permanently delete" } else { "Move" },
                    paths.len(),
                    if *permanent { " This cannot be undone." } else { " to Trash?" }
                );
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiTitle, title, box_r.x + 18.0, box_r.y + 18.0, pal.text_primary, clip);
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, &msg, box_r.x + 18.0, box_r.y + 56.0, pal.text_secondary, clip);

                self.render_modal_button(Rect::new(box_r.x + box_r.w - 196.0, box_r.y + box_r.h - 46.0, 80.0, 28.0), "Cancel", false, false, HitAction::ModalCancel, pal, clip);
                self.render_modal_button(
                    Rect::new(box_r.x + box_r.w - 106.0, box_r.y + box_r.h - 46.0, 88.0, 28.0),
                    if *permanent { "Delete" } else { "Trash" },
                    true,
                    true,
                    HitAction::ModalConfirm,
                    pal,
                    clip,
                );
            }
            ModalState::ConfirmEmptyTrash => {
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiTitle, "Empty Trash?", box_r.x + 18.0, box_r.y + 18.0, pal.text_primary, clip);
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiBody, "All items in Trash will be permanently deleted.", box_r.x + 18.0, box_r.y + 56.0, pal.text_secondary, clip);
                self.render_modal_button(Rect::new(box_r.x + box_r.w - 196.0, box_r.y + box_r.h - 46.0, 80.0, 28.0), "Cancel", false, false, HitAction::ModalCancel, pal, clip);
                self.render_modal_button(Rect::new(box_r.x + box_r.w - 106.0, box_r.y + box_r.h - 46.0, 88.0, 28.0), "Empty", true, true, HitAction::ModalConfirm, pal, clip);
            }
            ModalState::ConflictPrompt { conflict_sample, .. } => {
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiTitle, "File Already Exists", box_r.x + 18.0, box_r.y + 18.0, pal.text_primary, clip);
                let name = conflict_sample.1.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let msg = format!("Destination '{}' already exists. Choose an action:", name);
                self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiBody, &msg, box_r.x + 18.0, box_r.y + 56.0, box_r.w - 36.0, pal.text_secondary, clip);

                let by = box_r.y + box_r.h - 46.0;
                self.render_modal_button(Rect::new(box_r.x + 18.0, by, 80.0, 28.0), "Cancel", false, false, HitAction::ModalCancel, pal, clip);
                self.render_modal_button(Rect::new(box_r.x + 150.0, by, 76.0, 28.0), "Skip", false, false, HitAction::ModalConflictChoice(ConflictAction::Skip), pal, clip);
                self.render_modal_button(Rect::new(box_r.x + 236.0, by, 96.0, 28.0), "Keep Both", true, false, HitAction::ModalConflictChoice(ConflictAction::KeepBoth), pal, clip);
                self.render_modal_button(Rect::new(box_r.x + 342.0, by, 96.0, 28.0), "Overwrite", false, true, HitAction::ModalConflictChoice(ConflictAction::Overwrite), pal, clip);
            }
            ModalState::Properties(entry) => {
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiTitle, "Properties & Permissions", box_r.x + 18.0, box_r.y + 16.0, pal.text_primary, clip);
                let rows = [
                    ("Name", entry.name.clone()),
                    ("Type", entry.category.type_label().to_string()),
                    ("Location", entry.path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()),
                    ("Size", if entry.is_dir { "Directory".into() } else { format!("{} ({} bytes)", entry.size_label, entry.size) }),
                    ("Owner", format!("{}:{}", entry.owner, entry.group)),
                    ("Permissions", format!("{}  ({:04o})", entry.permissions_rwx, entry.mode & 0o7777)),
                    ("Modified", entry.modified_label.clone()),
                ];
                let mut py = box_r.y + 54.0;
                for (k, v) in rows {
                    self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, k, box_r.x + 18.0, py, pal.text_muted, clip);
                    self.text.draw_text_truncated(&mut self.draw_cmds, TextStyle::UiSmall, &v, box_r.x + 118.0, py, box_r.w - 140.0, pal.text_primary, clip);
                    py += 25.0;
                }
                if !entry.is_dir {
                    let lbl = if (entry.mode & 0o100) != 0 { "Remove +x" } else { "Make Executable (+x)" };
                    self.render_modal_button(Rect::new(box_r.x + 18.0, box_r.y + box_r.h - 44.0, 162.0, 28.0), lbl, false, false, HitAction::ModalToggleExecBit, pal, clip);
                }
                self.render_modal_button(Rect::new(box_r.x + box_r.w - 98.0, box_r.y + box_r.h - 44.0, 80.0, 28.0), "Close", true, false, HitAction::ModalCancel, pal, clip);
            }
            ModalState::About => {
                if let Some(slot) = self.icons.app_icon_slot {
                    self.draw_cmds.push(DrawCmd::tex(TexCmd {
                        x: box_r.x + 18.0,
                        y: box_r.y + 18.0,
                        w: 42.0,
                        h: 42.0,
                        u0: 0.0, v0: 0.0, u1: 1.0, v1: 1.0,
                        r: 1.0, g: 1.0, b: 1.0, a: 1.0,
                        mode: 1,
                        tex_slot: slot,
                        corner_radius: 4.0,
                        _pad: 0.0,
                        clip_x: clip[0], clip_y: clip[1], clip_w: clip[2], clip_h: clip[3],
                    }));
                }
                let tx = if self.icons.app_icon_slot.is_some() { box_r.x + 72.0 } else { box_r.x + 18.0 };
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiTitle, "OpenFiles 0.1.0", tx, box_r.y + 18.0, pal.text_primary, clip);
                let gpu_line = format!("Vulkan GPU: {}", self.gpu_name);
                self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, &gpu_line, tx, box_r.y + 42.0, pal.text_secondary, clip);

                let shortcuts = [
                    "Ctrl+C / Ctrl+X / Ctrl+V : Copy, Cut, Paste",
                    "Ctrl+A / Ctrl+L / Ctrl+F : Select All, Path Bar, Search",
                    "Ctrl+H : Toggle Hidden Files (Dotfiles)",
                    "Ctrl+N / Ctrl+Shift+N : New Window / New Folder",
                    "Ctrl+1 / Ctrl+2 / Ctrl+3 : Grid / List / Details View",
                    "F2 / Delete / Shift+Del : Rename / Trash / Permanent Delete",
                    "Alt+Left / Alt+Right / Tab : Back / Forward / Preview Pane",
                ];
                let mut sy = box_r.y + 78.0;
                for s in shortcuts {
                    self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, s, box_r.x + 18.0, sy, pal.text_secondary, clip);
                    sy += 23.0;
                }
                self.render_modal_button(Rect::new(box_r.x + box_r.w - 98.0, box_r.y + box_r.h - 44.0, 80.0, 28.0), "Close", true, false, HitAction::ModalCancel, pal, clip);
            }
        }
    }

    fn render_modal_button(
        &mut self,
        r: Rect,
        label: &str,
        primary: bool,
        danger: bool,
        action: HitAction,
        pal: &ThemePalette,
        clip: [f32; 4],
    ) {
        let hov = r.contains(self.mouse_x, self.mouse_y);
        let fill = if danger {
            pal.danger
        } else if primary {
            if hov { pal.accent_hover } else { pal.accent }
        } else if hov {
            pal.bg_hover
        } else {
            pal.bg_card
        };
        let border = if primary || danger { Color::rgba(0, 0, 0, 0.0) } else { pal.border_subtle };
        let tc = if primary || danger { pal.text_on_accent } else { pal.text_primary };
        self.push_rect(r, fill, border, 3.0, 1.0, 0.0, clip);
        let lw = self.text.measure(TextStyle::UiSmall, label);
        self.text.draw_text(&mut self.draw_cmds, TextStyle::UiSmall, label, r.x + (r.w - lw) * 0.5, r.y + 6.0, tc, clip);
        self.hit_boxes.push(HitBox {
            rect: r,
            action,
            cursor: OF_CURSOR_POINTER,
        });
    }
}

/// Extract normalized lowercase ASCII shortcut character from an XKB keyboard event.
/// When Ctrl is held, XKB `utf8` emits ASCII control bytes (`0x03` for Ctrl+C,
/// `0x16` for Ctrl+V, etc.), so we derive shortcuts from `keysym` first and only
/// fall back to mapping control bytes `0x01..=0x1a`.
fn key_shortcut_char(ev: &RawEvent) -> Option<char> {
    let sym = ev.keysym;
    if (0x0061..=0x007a).contains(&sym) {
        return Some((sym as u8) as char);
    }
    if (0x0041..=0x005a).contains(&sym) {
        return Some(((sym as u8) as char).to_ascii_lowercase());
    }
    if (0x0030..=0x0039).contains(&sym) {
        return Some((sym as u8) as char);
    }
    if let Some(ch) = ev.utf8_str().chars().next() {
        let b = ch as u32;
        if (1..=26).contains(&b) {
            return Some((b'a' + (b as u8 - 1)) as char);
        }
        if ch.is_ascii_alphanumeric() {
            return Some(ch.to_ascii_lowercase());
        }
    }
    None
}

fn op_is_cut(mode: &Option<ClipboardMode>) -> bool {
    matches!(mode, Some(ClipboardMode::Cut))
}

fn parse_gnome_copied_files(raw: &str) -> Option<(PendingOpKind, Vec<PathBuf>)> {
    let mut lines = raw.lines().map(str::trim).filter(|l| !l.is_empty());
    let mode = lines.next()?;
    let op = if mode.eq_ignore_ascii_case("cut") {
        PendingOpKind::Move
    } else if mode.eq_ignore_ascii_case("copy") {
        PendingOpKind::Copy
    } else {
        return None;
    };
    let rest: Vec<&str> = lines.collect();
    let paths = parse_uri_list(&rest.join("\n"));
    if paths.is_empty() { None } else { Some((op, paths)) }
}

fn parse_uri_list(raw: &str) -> Vec<PathBuf> {
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            let stripped = line.strip_prefix("file://").unwrap_or(line);
            let decoded = percent_decode_uri(stripped);
            let p = PathBuf::from(decoded);
            if p.exists() { Some(p) } else { None }
        })
        .collect()
}

fn percent_decode_uri(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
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
    fn ctrl_shortcuts_decode_from_keysym_even_when_utf8_is_control_byte() {
        let mut ev = RawEvent::default();
        ev.modifiers = OF_MOD_CTRL;
        ev.keysym = b'c' as u32;
        ev.utf8_len = 1;
        ev.utf8[0] = 0x03; // Ctrl+C
        assert_eq!(key_shortcut_char(&ev), Some('c'));

        ev.keysym = b'V' as u32; // Ctrl+Shift+V or uppercase keysym
        ev.utf8[0] = 0x16;
        assert_eq!(key_shortcut_char(&ev), Some('v'));

        ev.keysym = 0;
        ev.utf8[0] = 0x18; // Ctrl+X fallback
        assert_eq!(key_shortcut_char(&ev), Some('x'));

        ev.keysym = b'1' as u32;
        ev.utf8_len = 0;
        assert_eq!(key_shortcut_char(&ev), Some('1'));
    }

    #[test]
    fn parses_gnome_copied_files_copy_and_cut() {
        let tmp = std::env::temp_dir();
        let raw_copy = format!("copy\nfile://{}\n", tmp.to_string_lossy());
        let (op, paths) = parse_gnome_copied_files(&raw_copy).expect("parse copy");
        assert!(matches!(op, PendingOpKind::Copy));
        assert_eq!(paths, vec![tmp.clone()]);

        let raw_cut = format!("cut\nfile://{}\n", tmp.to_string_lossy());
        let (op2, paths2) = parse_gnome_copied_files(&raw_cut).expect("parse cut");
        assert!(matches!(op2, PendingOpKind::Move));
        assert_eq!(paths2, vec![tmp]);
    }
}
