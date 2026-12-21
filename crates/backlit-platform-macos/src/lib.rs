//! macOS용 `Platform` 구현. 바탕화면 레벨 NSWindow, `AVPlayerLayer` 영상, 가림·잠금·잠자기 신호를 맡는다.
#![cfg(target_os = "macos")]

mod events;
mod occlusion;
mod signals;
mod surface;
mod video;
mod wallpaper;

use wallpaper::Wallpapers;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::rc::Rc;

use backlit_platform::{
    DisplayId, DisplayInfo, Platform, PlatformError, PlatformEvent, PlatformHandler, Result,
};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventModifierFlags, NSEventType,
    NSScreen,
};
use objc2_foundation::{NSNumber, NSPoint, ns_string};

pub use surface::MacSurface;
pub use video::MacVideo;

/// 이 구현이 맡는 플랫폼 이름.
pub const PLATFORM_NAME: &str = "macos";

/// 창 번호 → 디스플레이. 가림 알림이 어느 디스플레이의 것인지 찾을 때 쓴다.
pub(crate) type WindowMap = Rc<RefCell<HashMap<isize, DisplayId>>>;

/// macOS 플랫폼. 메인 스레드에서만 만들 수 있다.
pub struct MacPlatform {
    mtm: MainThreadMarker,
    app: Retained<NSApplication>,
    windows: WindowMap,
    wallpapers: Rc<Wallpapers>,
}

impl MacPlatform {
    /// 메인 스레드에서 앱을 초기화한다. Dock과 메뉴 막대에 나타나지 않는다.
    pub fn new() -> Result<Self> {
        let mtm = MainThreadMarker::new().ok_or(PlatformError::Unsupported(
            "메인 스레드 밖에서 MacPlatform 생성",
        ))?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        Ok(Self {
            mtm,
            app,
            windows: Rc::default(),
            wallpapers: Rc::new(Wallpapers::new()),
        })
    }

    fn screen(&self, id: DisplayId) -> Result<Retained<NSScreen>> {
        NSScreen::screens(self.mtm)
            .iter()
            .find(|s| screen_id(s) == Some(id))
            .ok_or(PlatformError::DisplayNotFound(id))
    }
}

/// `NSScreenNumber`(CGDirectDisplayID). 디스플레이가 연결된 동안 유지된다.
fn screen_id(screen: &NSScreen) -> Option<DisplayId> {
    let number = screen
        .deviceDescription()
        .objectForKey(ns_string!("NSScreenNumber"))?
        .downcast::<NSNumber>()
        .ok()?;
    Some(DisplayId(u64::from(number.unsignedIntValue())))
}

/// 이벤트 루프와 콜백이 함께 쓰는 상태. 콜백 안에서 다시 이벤트가 오면 큐에 쌓았다가 이어서 처리한다.
struct Shared<H> {
    platform: MacPlatform,
    handler: RefCell<H>,
    pending: RefCell<VecDeque<PlatformEvent>>,
}

impl<H: PlatformHandler<MacPlatform>> Shared<H> {
    fn dispatch(&self, event: PlatformEvent) {
        self.pending.borrow_mut().push_back(event);
        let Ok(mut handler) = self.handler.try_borrow_mut() else {
            return;
        };
        loop {
            let next = self.pending.borrow_mut().pop_front();
            match next {
                Some(e) => handler.event(&self.platform, e),
                None => break,
            }
        }
    }
}

impl Platform for MacPlatform {
    type Surface = MacSurface;
    type Video = MacVideo;

    fn displays(&self) -> Vec<DisplayInfo> {
        NSScreen::screens(self.mtm)
            .iter()
            .enumerate()
            .filter_map(|(i, screen)| {
                let scale = screen.backingScaleFactor();
                let size = screen.frame().size;
                Some(DisplayInfo {
                    id: screen_id(&screen)?,
                    name: screen.localizedName().to_string(),
                    size_px: (
                        (size.width * scale).round() as u32,
                        (size.height * scale).round() as u32,
                    ),
                    scale_factor: scale,
                    // NSScreen.screens의 첫 항목이 메뉴 막대가 있는 주 디스플레이다.
                    is_primary: i == 0,
                })
            })
            .collect()
    }

    fn create_surface(&self, display: DisplayId) -> Result<MacSurface> {
        let screen = self.screen(display)?;
        Ok(MacSurface::new(
            self.mtm,
            screen,
            display,
            Rc::clone(&self.windows),
        ))
    }

    fn create_video(&self, surface: &MacSurface, src: &Path) -> Result<MacVideo> {
        MacVideo::new(self.mtm, surface, src, Rc::clone(&self.wallpapers))
    }

    fn run<H: PlatformHandler<Self> + 'static>(self, handler: H) -> Result<()> {
        let app = self.app.clone();
        let shared = Rc::new(Shared {
            platform: self,
            handler: RefCell::new(handler),
            pending: RefCell::default(),
        });
        let observers = events::observe(
            {
                let shared = Rc::clone(&shared);
                move |e| shared.dispatch(e)
            },
            Rc::clone(&shared.platform.windows),
        );
        {
            let mut handler = shared.handler.borrow_mut();
            handler.started(&shared.platform);
        }
        // started 중에 쌓인 신호를 처리한다.
        if let Some(e) = shared.pending.borrow_mut().pop_front() {
            shared.dispatch(e);
        }
        let signals = signals::install({
            let app = app.clone();
            move || stop_app(&app)
        });
        app.run();
        drop(observers);
        let mtm = shared.platform.mtm;
        let wallpapers = Rc::clone(&shared.platform.wallpapers);
        // 창과 영상을 닫는다.
        drop(shared);
        restore_wallpapers(&app, mtm, &wallpapers);
        drop(signals);
        Ok(())
    }

    fn quit(&self) {
        stop_app(&self.app);
    }

    fn cursor_position(&self) -> Option<(f64, f64)> {
        let p = NSEvent::mouseLocation();
        Some((p.x, p.y))
    }
}

/// 바꾼 시스템 배경을 되돌린다. 지금 Space는 바로 되돌리고, 다른 Space는 사용자가 들를 때
/// 되돌린다(다른 Space의 배경을 바꾸는 공개 API가 없다). 모두 되돌리거나 시그널을 한 번 더 받으면 끝난다.
fn restore_wallpapers(app: &NSApplication, mtm: MainThreadMarker, wallpapers: &Rc<Wallpapers>) {
    wallpapers.restore_visible(NSScreen::screens(mtm));
    if wallpapers.pending() == 0 {
        return;
    }
    eprintln!(
        "backlit: 다른 Space {}곳의 배경을 들를 때 되돌린다. 바로 끝내려면 Ctrl+C를 한 번 더 누른다",
        wallpapers.pending()
    );
    let _observer = events::on_space_change({
        let wallpapers = Rc::clone(wallpapers);
        let app = app.retain();
        move || {
            wallpapers.restore_visible(NSScreen::screens(mtm));
            if wallpapers.pending() == 0 {
                eprintln!("backlit: 모든 Space의 배경을 되돌렸다");
                stop_app(&app);
            }
        }
    });
    app.run();
}

/// 이벤트 루프를 끝낸다. `app.run()`이 돌아온다.
fn stop_app(app: &NSApplication) {
    {
        app.stop(None);
        // stop은 다음 이벤트를 처리한 뒤에 루프를 끝내므로 빈 이벤트를 하나 넣는다.
        let wake = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::ApplicationDefined,
            NSPoint::ZERO,
            NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            0,
            0,
            0,
        );
        if let Some(wake) = wake {
            app.postEvent_atStart(&wake, true);
        }
    }
}
