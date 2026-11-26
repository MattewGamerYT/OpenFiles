use crate::configuration::AppDatabase;
use image::ImageReader;
use image::imageops::FilterType;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

pub const THUMB_MAX_DIM: u32 = 160;
const MAX_GPU_THUMB_SLOTS: usize = 256;

#[derive(Clone, Debug)]
pub struct DecodedThumbnail {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct ThumbJob {
    path: PathBuf,
    mtime_secs: i64,
    size_bytes: u64,
}

pub struct ThumbnailManager {
    tx: Sender<ThumbJob>,
    rx: Receiver<DecodedThumbnail>,
    in_flight: HashSet<PathBuf>,
    failed: HashSet<PathBuf>,
    gpu_slots: HashMap<PathBuf, (u32, u32, u32)>, // path -> (slot, w, h)
    lru: VecDeque<PathBuf>,
}

impl ThumbnailManager {
    pub fn new(cache_dir: PathBuf, db_path: PathBuf) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<ThumbJob>();
        let (res_tx, res_rx) = mpsc::channel::<DecodedThumbnail>();

        thread::spawn(move || {
            let db = AppDatabase::open(&db_path).ok();
            while let Ok(job) = job_rx.recv() {
                if let Some(thumb) = load_or_generate_thumb(&job, &cache_dir, db.as_ref()) {
                    if res_tx.send(thumb).is_err() {
                        break;
                    }
                }
            }
        });

        Self {
            tx: job_tx,
            rx: res_rx,
            in_flight: HashSet::new(),
            failed: HashSet::new(),
            gpu_slots: HashMap::new(),
            lru: VecDeque::new(),
        }
    }

    pub fn is_supported_image(path: &Path) -> bool {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        ext.eq_ignore_ascii_case("png")
            || ext.eq_ignore_ascii_case("jpg")
            || ext.eq_ignore_ascii_case("jpeg")
            || ext.eq_ignore_ascii_case("webp")
            || ext.eq_ignore_ascii_case("gif")
            || ext.eq_ignore_ascii_case("bmp")
            || ext.eq_ignore_ascii_case("svg")
    }

    pub fn has_pending(&self) -> bool {
        !self.in_flight.is_empty()
    }

    pub fn get_or_request(&mut self, path: &Path, mtime_secs: i64, size_bytes: u64) -> Option<(u32, u32, u32)> {
        if let Some(&info) = self.gpu_slots.get(path) {
            return Some(info);
        }
        if !Self::is_supported_image(path) || self.in_flight.contains(path) || self.failed.contains(path) {
            return None;
        }
        // Skip huge (>40MB) images for thumbnail worker safety
        if size_bytes > 40 * 1024 * 1024 {
            self.failed.insert(path.to_path_buf());
            return None;
        }
        self.in_flight.insert(path.to_path_buf());
        let _ = self.tx.send(ThumbJob {
            path: path.to_path_buf(),
            mtime_secs,
            size_bytes,
        });
        None
    }

    pub fn poll_uploads(&mut self, gfx: &crate::gfx_ffi::GfxBackend) -> bool {
        let mut updated = false;
        while let Ok(thumb) = self.rx.try_recv() {
            self.in_flight.remove(&thumb.path);
            if thumb.rgba.is_empty() || thumb.width == 0 || thumb.height == 0 {
                self.failed.insert(thumb.path);
                continue;
            }

            if self.gpu_slots.len() >= MAX_GPU_THUMB_SLOTS {
                if let Some(evict) = self.lru.pop_front() {
                    if let Some((slot, _, _)) = self.gpu_slots.remove(&evict) {
                        gfx.free_texture(slot);
                    }
                }
            }

            let slot = gfx.upload_texture(0, thumb.width, thumb.height, &thumb.rgba, false);
            if slot > 0 {
                self.gpu_slots.insert(thumb.path.clone(), (slot, thumb.width, thumb.height));
                self.lru.push_back(thumb.path);
                updated = true;
            }
        }
        updated
    }

    pub fn clear_gpu_slots(&mut self, gfx: &crate::gfx_ffi::GfxBackend) {
        for (_, (slot, _, _)) in self.gpu_slots.drain() {
            gfx.free_texture(slot);
        }
        self.lru.clear();
    }
}

fn cache_key_for(path: &Path, mtime: i64, size: u64) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    mtime.hash(&mut h);
    size.hash(&mut h);
    format!("{:016x}.png", h.finish())
}

fn load_or_generate_thumb(
    job: &ThumbJob,
    cache_dir: &Path,
    db: Option<&AppDatabase>,
) -> Option<DecodedThumbnail> {
    let key = db
        .and_then(|d| d.lookup_thumbnail(&job.path.to_string_lossy(), job.mtime_secs, job.size_bytes as i64))
        .unwrap_or_else(|| cache_key_for(&job.path, job.mtime_secs, job.size_bytes));
    let cached_path = cache_dir.join(&key);

    if cached_path.exists() {
        if let Ok(reader) = ImageReader::open(&cached_path) {
            if let Ok(img) = reader.decode() {
                let rgba = img.to_rgba8();
                return Some(DecodedThumbnail {
                    path: job.path.clone(),
                    width: rgba.width(),
                    height: rgba.height(),
                    rgba: rgba.into_raw(),
                });
            }
        }
    }

    let ext = job
        .path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let rgba_img = if ext == "svg" {
        rasterize_svg(&job.path, THUMB_MAX_DIM)?
    } else {
        let reader = ImageReader::open(&job.path).ok()?.with_guessed_format().ok()?;
        let img = reader.decode().ok()?;
        let resized = img.resize(THUMB_MAX_DIM, THUMB_MAX_DIM, FilterType::Triangle);
        resized.to_rgba8()
    };

    let (w, h) = (rgba_img.width(), rgba_img.height());
    let _ = fs::create_dir_all(cache_dir);
    let _ = rgba_img.save(&cached_path);

    if let Some(d) = db {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|t| t.as_secs() as i64)
            .unwrap_or(0);
        d.store_thumbnail(
            &job.path.to_string_lossy(),
            job.mtime_secs,
            job.size_bytes as i64,
            &key,
            now,
        );
    }

    Some(DecodedThumbnail {
        path: job.path.clone(),
        width: w,
        height: h,
        rgba: rgba_img.into_raw(),
    })
}

pub fn rasterize_svg_bytes(svg_data: &[u8], max_dim: u32) -> Option<(u32, u32, Vec<u8>)> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(svg_data, &opt).ok()?;
    let size = tree.size();
    let scale = (max_dim as f32 / size.width().max(size.height()).max(1.0)).min(16.0);
    let w = ((size.width() * scale).round() as u32).max(1);
    let h = ((size.height() * scale).round() as u32).max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h)?;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some((w, h, pixmap.take()))
}

fn rasterize_svg(path: &Path, max_dim: u32) -> Option<image::RgbaImage> {
    let data = fs::read(path).ok()?;
    let (w, h, rgba) = rasterize_svg_bytes(&data, max_dim)?;
    image::RgbaImage::from_raw(w, h, rgba)
}
