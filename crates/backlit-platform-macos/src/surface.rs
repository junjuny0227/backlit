//! 바탕화면 아이콘 뒤에 놓이는 테두리 없는 창.

use std::ptr::NonNull;

use backlit_platform::{DisplayId, WallpaperSurface};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSScreen, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_graphics::{CGWindowLevelForKey, CGWindowLevelKey};
use raw_window_handle::{
    AppKitWindowHandle, DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle,
    RawWindowHandle, WindowHandle,
};

use crate::WindowMap;

/// 디스플레이 하나를 덮는 바탕화면 레벨 창.
pub struct MacSurface {
    screen: Retained<NSScreen>,
    display: DisplayId,
    window: Retained<NSWindow>,
    view: Retained<NSView>,
    windows: WindowMap,
    number: isize,
}

impl MacSurface {
    pub(crate) fn new(
        mtm: MainThreadMarker,
        screen: Retained<NSScreen>,
        display: DisplayId,
        windows: WindowMap,
    ) -> Self {
        let frame = screen.frame();
        // SAFETY: 메인 스레드에서 표준 초기화자를 부른다.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: 창의 수명은 Retained가 관리하므로 close 시 해제되지 않게 한다.
        unsafe { window.setReleasedWhenClosed(false) };
        // 시스템 배경 바로 위, 바탕화면 아이콘 아래.
        window.setLevel(CGWindowLevelForKey(CGWindowLevelKey::DesktopWindowLevelKey) as isize);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        window.setIgnoresMouseEvents(true);
        window.setFrame_display(frame, false);

        let view = NSView::initWithFrame(NSView::alloc(mtm), frame);
        view.setWantsLayer(true);
        window.setContentView(Some(&view));
        window.orderBack(None);

        let number = window.windowNumber();
        windows.borrow_mut().insert(number, display);
        Self {
            screen,
            display,
            window,
            view,
            windows,
            number,
        }
    }

    /// 이 창이 덮는 디스플레이.
    pub(crate) fn screen(&self) -> (&Retained<NSScreen>, DisplayId) {
        (&self.screen, self.display)
    }

    /// 영상 레이어를 붙일 뷰.
    pub(crate) fn view(&self) -> &NSView {
        &self.view
    }
}

impl Drop for MacSurface {
    fn drop(&mut self) {
        self.windows.borrow_mut().remove(&self.number);
        self.window.close();
    }
}

impl WallpaperSurface for MacSurface {
    fn size_px(&self) -> (u32, u32) {
        let size = self.view.frame().size;
        let scale = self.window.backingScaleFactor();
        (
            (size.width * scale).round() as u32,
            (size.height * scale).round() as u32,
        )
    }

    fn scale_factor(&self) -> f64 {
        self.window.backingScaleFactor()
    }
}

impl HasWindowHandle for MacSurface {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let ptr = NonNull::from(&*self.view).cast();
        let raw = RawWindowHandle::AppKit(AppKitWindowHandle::new(ptr));
        // SAFETY: 뷰는 self가 살아 있는 동안 유효하다.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl HasDisplayHandle for MacSurface {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::appkit())
    }
}
