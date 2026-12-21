//! 시스템 배경을 영상 프레임과 맞춘다.
//!
//! 전체화면 앱 Space에서 바탕화면 Space로 넘어가면 macOS는 전환 애니메이션이 끝난 뒤에야
//! 바탕화면 레벨 창을 새 Space에 붙인다. 그동안(약 0.7초) 시스템 배경이 비치므로, 시스템 배경을
//! 영상 프레임으로 바꿔 두어 비쳐도 같은 그림이 보이게 한다. 끝나면 원래 배경으로 되돌린다.

use std::fs;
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

type Options = Retained<NSDictionary<NSWorkspaceDesktopImageOptionKey, AnyObject>>;

/// 한 디스플레이의 시스템 배경. 떨어뜨리면 원래 배경으로 되돌린다.
///
/// 원래 배경 파일이 디스크에 없으면(macOS는 지운 파일도 캐시로 계속 보여 준다) 되돌릴 수 없으므로
/// 그 디스플레이의 시스템 배경은 건드리지 않는다.
pub(crate) struct SystemWallpaper {
    screen: Retained<NSScreen>,
    dir: PathBuf,
    display: DisplayId,
    original: Option<(Retained<NSURL>, Options)>,
    /// 같은 경로에 덮어쓰면 Dock이 캐시한 그림을 계속 보여 주므로 두 파일을 번갈아 쓴다.
    flip: bool,
}

impl SystemWallpaper {
    /// 지금 시스템 배경을 기억한다.
    pub(crate) fn remember(screen: Retained<NSScreen>, display: DisplayId) -> Self {
        let dir = cache_dir();
        let workspace = NSWorkspace::sharedWorkspace();
        let current = workspace.desktopImageURLForScreen(&screen);
        let options = workspace
            .desktopImageOptionsForScreen(&screen)
            .unwrap_or_default();
        let saved = dir.join(format!("{}-original.txt", display.0));
        let original = match current {
            // 지난 실행이 비정상 종료해 우리 그림이 남아 있으면, 그때 적어 둔 원래 경로를 쓴다.
            Some(url) if is_ours(&url, &dir) => fs::read_to_string(&saved)
                .ok()
                .map(|p| p.trim().to_owned())
                .filter(|p| Path::new(p).exists())
                .map(|p| (NSURL::fileURLWithPath(&NSString::from_str(&p)), options)),
            Some(url) => match url.path().map(|p| p.to_string()) {
                Some(path) if Path::new(&path).exists() => {
                    let _ = fs::create_dir_all(&dir);
                    let _ = fs::write(&saved, &path);
                    Some((url, options))
                }
                _ => {
                    eprintln!(
                        "backlit: 디스플레이 {}의 원래 배경 파일이 없어 시스템 배경을 바꾸지 않는다",
                        display.0
                    );
                    None
                }
            },
            None => None,
        };
        Self {
            screen,
            dir,
            display,
            original,
            flip: false,
        }
    }

    /// 프레임을 PNG로 저장하고 시스템 배경으로 건다.
    pub(crate) fn show(&mut self, frame: &CGImage) {
        if self.original.is_none() {
            return;
        }
        self.flip = !self.flip;
        let path = self.dir.join(format!(
            "{}-{}.png",
            self.display.0,
            if self.flip { "a" } else { "b" }
        ));
        if let Err(e) = write_png(frame, &path) {
            eprintln!("backlit: 배경 그림 저장 실패: {e}");
            return;
        }
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        if let Some((_, options)) = &self.original {
            self.set(&url, options);
        }
    }

    fn set(
        &self,
        url: &NSURL,
        options: &NSDictionary<NSWorkspaceDesktopImageOptionKey, AnyObject>,
    ) {
        // SAFETY: 메인 스레드에서 NSWorkspace를 부른다. options는 desktopImageOptionsForScreen이 준 형식이다.
        let result = unsafe {
            NSWorkspace::sharedWorkspace().setDesktopImageURL_forScreen_options_error(
                url,
                &self.screen,
                options,
            )
        };
        if let Err(e) = result {
            eprintln!(
                "backlit: 시스템 배경 변경 실패: {}",
                e.localizedDescription()
            );
        }
    }
}

impl Drop for SystemWallpaper {
    fn drop(&mut self) {
        if let Some((url, options)) = &self.original {
            self.set(url, options);
            let _ = fs::remove_file(self.dir.join(format!("{}-original.txt", self.display.0)));
        }
        for name in ["a", "b"] {
            let _ = fs::remove_file(self.dir.join(format!("{}-{name}.png", self.display.0)));
        }
    }
}

fn cache_dir() -> PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    Path::new(&home).join("Library/Caches/backlit/wallpaper")
}

fn is_ours(url: &NSURL, dir: &Path) -> bool {
    url.path()
        .is_some_and(|p| Path::new(&p.to_string()).starts_with(dir))
}

fn write_png(frame: &CGImage, path: &Path) -> Result<(), String> {
    fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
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
