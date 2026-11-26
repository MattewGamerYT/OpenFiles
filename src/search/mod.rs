use crate::filesystem::{FileEntry, build_file_entry, is_dot_hidden_name};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;

#[derive(Clone, Debug)]
pub enum SearchUpdate {
    Batch {
        generation: u64,
        entries: Vec<FileEntry>,
    },
    Finished {
        generation: u64,
        total_scanned: usize,
    },
}

pub struct SearchHandle {
    cancel: Arc<AtomicBool>,
    pub rx: Receiver<SearchUpdate>,
    #[allow(dead_code)]
    pub generation: u64,
}

impl SearchHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn start_search(
    root: PathBuf,
    query: String,
    recursive: bool,
    show_hidden: bool,
    generation: u64,
) -> SearchHandle {
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);
    let (tx, rx) = mpsc::channel();

    thread::spawn(move || {
        let tokens: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(ToString::to_string)
            .collect();

        let mut queue = VecDeque::new();
        queue.push_back(root);

        let mut batch = Vec::with_capacity(64);
        let mut total_scanned = 0usize;
        let max_results = 2000usize;
        let mut matched = 0usize;

        while let Some(dir) = queue.pop_front() {
            if cancel_worker.load(Ordering::Relaxed) || matched >= max_results {
                break;
            }

            let rd = match fs::read_dir(&dir) {
                Ok(r) => r,
                Err(_) => continue,
            };

            for item in rd {
                if cancel_worker.load(Ordering::Relaxed) || matched >= max_results {
                    break;
                }
                let entry = match item {
                    Ok(e) => e,
                    Err(_) => continue,
                };
                total_scanned += 1;
                let fname = entry.file_name().to_string_lossy().to_string();
                if !show_hidden && is_dot_hidden_name(&fname) {
                    continue;
                }

                let path = entry.path();
                let lower = fname.to_lowercase();
                let matches = tokens.is_empty() || tokens.iter().all(|t| lower.contains(t));

                if matches {
                    if let Ok(fe) = build_file_entry(&path) {
                        batch.push(fe);
                        matched += 1;
                        if batch.len() >= 32 {
                            let send_batch = std::mem::take(&mut batch);
                            if tx
                                .send(SearchUpdate::Batch {
                                    generation,
                                    entries: send_batch,
                                })
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                }

                if recursive {
                    if let Ok(ft) = entry.file_type() {
                        if ft.is_dir() && !ft.is_symlink() && is_searchable_dir(&path) {
                            queue.push_back(path);
                        }
                    }
                }
            }
        }

        if !batch.is_empty() && !cancel_worker.load(Ordering::Relaxed) {
            let _ = tx.send(SearchUpdate::Batch {
                generation,
                entries: batch,
            });
        }
        let _ = tx.send(SearchUpdate::Finished {
            generation,
            total_scanned,
        });
    });

    SearchHandle {
        cancel,
        rx,
        generation,
    }
}

fn is_searchable_dir(path: &Path) -> bool {
    let s = path.to_string_lossy();
    !(s == "/proc" || s == "/sys" || s == "/dev" || s == "/run")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn async_search_finds_matching_files_recursively_and_respects_hidden() {
        let base = std::env::temp_dir().join(format!("openfiles_search_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("sub")).unwrap();
        fs::write(base.join("report_2026.txt"), "a").unwrap();
        fs::write(base.join("sub/report_final.md"), "b").unwrap();
        fs::write(base.join(".hidden_report.txt"), "c").unwrap();

        let h = start_search(base.clone(), "report".to_string(), true, false, 1);
        let mut found = Vec::new();
        while let Ok(msg) = h.rx.recv() {
            match msg {
                SearchUpdate::Batch { mut entries, .. } => found.append(&mut entries),
                SearchUpdate::Finished { .. } => break,
            }
        }
        assert_eq!(found.len(), 2);
        assert!(found.iter().any(|e| e.name == "report_2026.txt"));
        assert!(found.iter().any(|e| e.name == "report_final.md"));

        let h2 = start_search(base.clone(), "report".to_string(), true, true, 2);
        let mut found_hidden = Vec::new();
        while let Ok(msg) = h2.rx.recv() {
            match msg {
                SearchUpdate::Batch { mut entries, .. } => found_hidden.append(&mut entries),
                SearchUpdate::Finished { .. } => break,
            }
        }
        assert_eq!(found_hidden.len(), 3);

        let _ = fs::remove_dir_all(&base);
    }
}
