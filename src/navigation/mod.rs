use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    Directory(PathBuf),
    Trash,
}

impl Location {
    pub fn display_path(&self) -> String {
        match self {
            Location::Directory(p) => p.to_string_lossy().to_string(),
            Location::Trash => "trash:///".to_string(),
        }
    }

    pub fn title(&self) -> String {
        match self {
            Location::Directory(p) => {
                if let Some(name) = p.file_name() {
                    format!("{} — OpenFiles", name.to_string_lossy())
                } else {
                    "/ — OpenFiles".to_string()
                }
            }
            Location::Trash => "Trash — OpenFiles".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BreadcrumbSegment {
    pub label: String,
    pub path: PathBuf,
}

pub struct NavigationState {
    pub current: Location,
    pub back_stack: Vec<Location>,
    pub forward_stack: Vec<Location>,
}

impl NavigationState {
    pub fn new(initial: PathBuf) -> Self {
        let dir = if initial.is_dir() {
            initial
        } else {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/"))
        };
        Self {
            current: Location::Directory(dir),
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
        }
    }

    pub fn navigate_to(&mut self, next: Location) -> bool {
        if self.current == next {
            return false;
        }
        let prev = std::mem::replace(&mut self.current, next);
        self.back_stack.push(prev);
        self.forward_stack.clear();
        true
    }

    pub fn can_go_back(&self) -> bool {
        !self.back_stack.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward_stack.is_empty()
    }

    pub fn go_back(&mut self) -> bool {
        if let Some(prev) = self.back_stack.pop() {
            let cur = std::mem::replace(&mut self.current, prev);
            self.forward_stack.push(cur);
            true
        } else {
            false
        }
    }

    pub fn go_forward(&mut self) -> bool {
        if let Some(next) = self.forward_stack.pop() {
            let cur = std::mem::replace(&mut self.current, next);
            self.back_stack.push(cur);
            true
        } else {
            false
        }
    }

    pub fn go_up(&mut self) -> bool {
        if let Location::Directory(ref p) = self.current {
            if let Some(parent) = p.parent() {
                return self.navigate_to(Location::Directory(parent.to_path_buf()));
            }
        }
        false
    }

    pub fn breadcrumbs(&self) -> Vec<BreadcrumbSegment> {
        match &self.current {
            Location::Trash => vec![BreadcrumbSegment {
                label: "Trash".to_string(),
                path: PathBuf::from("trash:///"),
            }],
            Location::Directory(path) => {
                let mut segs = Vec::new();
                let mut acc = PathBuf::new();
                for comp in path.components() {
                    use std::path::Component;
                    match comp {
                        Component::RootDir => {
                            acc.push("/");
                            segs.push(BreadcrumbSegment {
                                label: "/".to_string(),
                                path: acc.clone(),
                            });
                        }
                        Component::Normal(part) => {
                            acc.push(part);
                            segs.push(BreadcrumbSegment {
                                label: part.to_string_lossy().to_string(),
                                path: acc.clone(),
                            });
                        }
                        _ => {}
                    }
                }
                segs
            }
        }
    }
}

pub fn resolve_user_path(input: &str, current_dir: Option<&Path>) -> PathBuf {
    let trimmed = input.trim();
    if trimmed == "~" || trimmed.starts_with("~/") {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        if trimmed == "~" {
            return home;
        }
        return home.join(trimmed.trim_start_matches("~/"));
    }
    let p = PathBuf::from(trimmed);
    if p.is_absolute() {
        p
    } else if let Some(base) = current_dir {
        base.join(p)
    } else {
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_history_back_forward_and_breadcrumbs() {
        let mut nav = NavigationState::new(PathBuf::from("/usr/share"));
        assert!(!nav.can_go_back());
        assert!(nav.navigate_to(Location::Directory(PathBuf::from("/etc"))));
        assert!(nav.can_go_back());
        assert!(!nav.can_go_forward());

        assert!(nav.go_back());
        assert_eq!(nav.current, Location::Directory(PathBuf::from("/usr/share")));
        assert!(nav.can_go_forward());

        let crumbs = nav.breadcrumbs();
        assert_eq!(crumbs.len(), 3);
        assert_eq!(crumbs[0].label, "/");
        assert_eq!(crumbs[1].label, "usr");
        assert_eq!(crumbs[2].label, "share");

        assert!(nav.go_forward());
        assert_eq!(nav.current, Location::Directory(PathBuf::from("/etc")));
    }
}
