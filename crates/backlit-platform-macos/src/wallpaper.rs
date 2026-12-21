//! 시스템 배경을 영상 프레임과 맞추고, 끝나면 원래 배경으로 되돌린다.
//!
//! 전체화면 앱 Space에서 바탕화면 Space로 넘어가면 macOS는 전환 애니메이션이 끝난 뒤에야
//! 바탕화면 레벨 창을 새 Space에 붙인다. 그동안(약 0.7초) 시스템 배경이 비치므로, 시스템 배경을
//! 영상 프레임으로 바꿔 두어 비쳐도 같은 그림이 보이게 한다.
//!
//! `setDesktopImageURL`은 지금 Space의 배경만 바꾸고, 다른 Space를 가리키는 공개 API는 없다.
//! 그래서 Space마다 그림 파일 이름을 따로 두어, 지금 배경 경로만 보고도 "우리가 바꾼 Space인지,
//! 원래 배경이 무엇이었는지"를 알 수 있게 한다.
//!
//! ```text
//! ~/Library/Caches/backlit/wallpaper/<디스플레이>/<원래 경로 해시>/
//!     original.txt        원래 배경 파일 경로
//!     <pid>-<n>-a.png     Space 하나가 쓰는 그림. 같은 경로를 덮어쓰면 Dock이 캐시를 보여 주므로 a·b를 번갈아 쓴다.
//! ```
//!
//! 그림 파일은 지우지 않는다. 배경 변경은 비동기라, 되돌린 직후 지우면 macOS가 지워진 파일을 보고
//! 직전 그림으로 돌아가는 경우가 있었다.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use backlit_platform::DisplayId;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSScreen, NSWorkspace,
    NSWorkspaceDesktopImageOptionKey,
};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSDictionary, NSString, NSURL};

/// 모든 디스플레이·Space의 시스템 배경을 관리한다.
pub(crate) struct Wallpapers {
    root: PathBuf,
    run: u32,
    next: Cell<u32>,
    /// 아직 원래 배경으로 되돌리지 않은 Space의 그림 이름(`<pid>-<n>`).
    pending: RefCell<HashSet<String>>,
}

/// 우리가 쓴 그림 파일 하나.
struct Ours {
    slot: PathBuf,
    name: String,
    was_a: bool,
}

impl Wallpapers {
    pub(crate) fn new() -> Self {
        let home = std::env::var_os("HOME").unwrap_or_default();
        Self::at(Path::new(&home).join("Library/Caches/backlit/wallpaper"))
    }

    fn at(root: PathBuf) -> Self {
        Self {
            root,
            run: std::process::id(),
            next: Cell::new(0),
            pending: RefCell::default(),
        }
    }

    /// 지금 Space의 시스템 배경을 `frame`으로 바꾼다.
    ///
    /// 원래 배경 파일이 디스크에 없으면(macOS는 지운 파일도 캐시로 계속 보여 준다) 되돌릴 수 없으므로
    /// 그 Space는 건드리지 않는다.
    pub(crate) fn show(&self, screen: &NSScreen, display: DisplayId, frame: &CGImage) {
        let Some(current) = current_path(screen) else {
            return;
        };
        let (slot, name, side) = match self.ours(&current) {
            // 이미 바꾼 Space(지난 실행이 남긴 것 포함): 같은 이름으로 다른 쪽 파일에 쓴다.
            Some(o) => (o.slot, o.name, if o.was_a { "b" } else { "a" }),
            None => {
                if !current.exists() {
                    eprintln!(
                        "backlit: 디스플레이 {}의 원래 배경 파일이 없어 시스템 배경을 바꾸지 않는다",
                        display.0
                    );
                    return;
                }
                let slot = self.root.join(display.0.to_string()).join(hash(&current));
                let recorded = fs::create_dir_all(&slot).and_then(|()| {
                    fs::write(
                        slot.join("original.txt"),
                        current.to_string_lossy().as_bytes(),
                    )
                });
                if let Err(e) = recorded {
                    eprintln!("backlit: 원래 배경 기록 실패: {e}");
                    return;
                }
                let n = self.next.get();
                self.next.set(n + 1);
                (slot, format!("{}-{n}", self.run), "a")
            }
        };
        let path = slot.join(format!("{name}-{side}.png"));
        if let Err(e) = write_png(frame, &path) {
            eprintln!("backlit: 배경 그림 저장 실패: {e}");
            return;
        }
        set(screen, &path);
        self.pending.borrow_mut().insert(name);
    }

    /// 지금 보이는 Space들 가운데 우리가 바꾼 배경을 원래대로 되돌린다.
    pub(crate) fn restore_visible(&self, screens: impl IntoIterator<Item = Retained<NSScreen>>) {
        for screen in screens {
            let Some(o) = current_path(&screen).and_then(|p| self.ours(&p)) else {
                continue;
            };
            match fs::read_to_string(o.slot.join("original.txt")) {
                Ok(original) => {
                    set(&screen, Path::new(original.trim()));
                    self.pending.borrow_mut().remove(&o.name);
                }
                Err(e) => eprintln!("backlit: 원래 배경 기록을 읽지 못함: {e}"),
            }
        }
    }

    /// 아직 되돌리지 않은 Space 수. 디스플레이마다 따로 센다.
    pub(crate) fn pending(&self) -> usize {
        self.pending.borrow().len()
    }

    fn ours(&self, path: &Path) -> Option<Ours> {
        path.strip_prefix(&self.root).ok()?;
        let file = path.file_name()?.to_str()?;
        let (name, was_a) = match (file.strip_suffix("-a.png"), file.strip_suffix("-b.png")) {
            (Some(n), _) => (n, true),
            (None, Some(n)) => (n, false),
            (None, None) => return None,
        };
        Some(Ours {
            slot: path.parent()?.to_path_buf(),
            name: name.to_owned(),
            was_a,
        })
    }
}

fn current_path(screen: &NSScreen) -> Option<PathBuf> {
    let url = NSWorkspace::sharedWorkspace().desktopImageURLForScreen(screen)?;
    Some(PathBuf::from(url.path()?.to_string()))
}

fn set(screen: &NSScreen, path: &Path) {
    let workspace = NSWorkspace::sharedWorkspace();
    let options: Retained<NSDictionary<NSWorkspaceDesktopImageOptionKey, AnyObject>> = workspace
        .desktopImageOptionsForScreen(screen)
        .unwrap_or_default();
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    // SAFETY: 메인 스레드에서 NSWorkspace를 부른다. options는 desktopImageOptionsForScreen이 준 형식이다.
    let result =
        unsafe { workspace.setDesktopImageURL_forScreen_options_error(&url, screen, &options) };
    if let Err(e) = result {
        eprintln!(
            "backlit: 시스템 배경 변경 실패: {}",
            e.localizedDescription()
        );
    }
}

fn hash(path: &Path) -> String {
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn write_png(frame: &CGImage, path: &Path) -> Result<(), String> {
    let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), frame);
    // SAFETY: 빈 속성 사전으로 PNG 표현을 만든다.
    let data = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .ok_or("PNG 인코딩 실패")?;
    if data.writeToFile_atomically(&NSString::from_str(&path.to_string_lossy()), true) {
        Ok(())
    } else {
        Err(format!("쓰기 실패: {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_only_our_files() {
        let w = Wallpapers::at(PathBuf::from("/c/wallpaper"));
        let o = w.ours(Path::new("/c/wallpaper/2/abc/123-4-b.png")).unwrap();
        assert_eq!(o.slot, PathBuf::from("/c/wallpaper/2/abc"));
        assert_eq!(o.name, "123-4");
        assert!(!o.was_a);
        assert!(
            w.ours(Path::new("/c/wallpaper/2/abc/original.txt"))
                .is_none()
        );
        assert!(
            w.ours(Path::new("/Users/x/Pictures/rabbit-a.png"))
                .is_none()
        );
    }

    #[test]
    fn same_original_same_slot() {
        let a = hash(Path::new("/a/rabbit.jpg"));
        assert_eq!(a, hash(Path::new("/a/rabbit.jpg")));
        assert_ne!(a, hash(Path::new("/a/cat.jpg")));
    }
}
