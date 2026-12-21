//! 가짜 플랫폼으로 일시정지 정책과 디스플레이 배정을 검사한다.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use backlit_platform::{
    DisplayId, DisplayInfo, HasDisplayHandle, HasWindowHandle, Platform, PlatformEvent,
    PlatformHandler, Result, VideoPlayer, WallpaperSurface,
};
use raw_window_handle::{DisplayHandle, HandleError, WindowHandle};

use super::*;

fn display(id: u64) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId(id),
        name: String::new(),
        size_px: (1920, 1080),
        scale_factor: 1.0,
        is_primary: id == 1,
    }
}

#[derive(Default)]
struct Log {
    /// (디스플레이, 영상 경로)
    created: Vec<(u64, PathBuf)>,
    /// 디스플레이별 현재 재생 상태.
    playing: Vec<(u64, bool)>,
    dropped: usize,
}

impl Log {
    fn playing(&self, id: u64) -> Option<bool> {
        self.playing
            .iter()
            .rev()
            .find(|(d, _)| *d == id)
            .map(|(_, p)| *p)
    }
}

struct FakeSurface(u64);

impl HasWindowHandle for FakeSurface {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

impl HasDisplayHandle for FakeSurface {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

impl WallpaperSurface for FakeSurface {
    fn size_px(&self) -> (u32, u32) {
        (1920, 1080)
    }
    fn scale_factor(&self) -> f64 {
        1.0
    }
}

struct FakeVideo {
    display: u64,
    playing: bool,
    log: Rc<RefCell<Log>>,
}

impl VideoPlayer for FakeVideo {
    fn play(&mut self) -> Result<()> {
        self.playing = true;
        self.log.borrow_mut().playing.push((self.display, true));
        Ok(())
    }
    fn pause(&mut self) -> Result<()> {
        self.playing = false;
        self.log.borrow_mut().playing.push((self.display, false));
        Ok(())
    }
    fn is_playing(&self) -> bool {
        self.playing
    }
}

impl Drop for FakeVideo {
    fn drop(&mut self) {
        self.log.borrow_mut().dropped += 1;
    }
}

struct FakePlatform {
    displays: RefCell<Vec<DisplayInfo>>,
    log: Rc<RefCell<Log>>,
}

impl FakePlatform {
    fn new(ids: &[u64]) -> Self {
        Self {
            displays: RefCell::new(ids.iter().map(|&i| display(i)).collect()),
            log: Rc::default(),
        }
    }
}

impl Platform for FakePlatform {
    type Surface = FakeSurface;
    type Video = FakeVideo;

    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.borrow().clone()
    }
    fn create_surface(&self, display: DisplayId) -> Result<FakeSurface> {
        Ok(FakeSurface(display.0))
    }
    fn create_video(&self, surface: &FakeSurface, src: &Path) -> Result<FakeVideo> {
        self.log
            .borrow_mut()
            .created
            .push((surface.0, src.to_path_buf()));
        Ok(FakeVideo {
            display: surface.0,
            playing: false,
            log: Rc::clone(&self.log),
        })
    }
    fn run<H: PlatformHandler<Self> + 'static>(self, _handler: H) -> Result<()> {
        Ok(())
    }
    fn quit(&self) {}
    fn cursor_position(&self) -> Option<(f64, f64)> {
        None
    }
}

fn all(path: &str) -> Assignment {
    Assignment {
        target: Target::All,
        video: path.into(),
    }
}

fn at(i: usize, path: &str) -> Assignment {
    Assignment {
        target: Target::Index(i),
        video: path.into(),
    }
}

#[test]
fn specific_assignment_wins_over_all() {
    let displays = [display(1), display(2), display(3)];
    let got = resolve(&[all("a.mp4"), at(1, "b.mp4")], &displays);
    assert_eq!(
        got,
        vec![
            (DisplayId(1), "a.mp4".into()),
            (DisplayId(2), "b.mp4".into()),
            (DisplayId(3), "a.mp4".into()),
        ]
    );
}

#[test]
fn displays_without_assignment_are_skipped() {
    let displays = [display(1), display(2)];
    let got = resolve(&[at(1, "b.mp4"), at(5, "x.mp4")], &displays);
    assert_eq!(got, vec![(DisplayId(2), "b.mp4".into())]);
}

#[test]
fn start_plays_every_display() {
    let p = FakePlatform::new(&[1, 2]);
    let mut rt = Runtime::new(vec![all("a.mp4")]);
    rt.started(&p);
    assert_eq!(rt.instance_count(), 2);
    let log = p.log.borrow();
    assert_eq!(log.playing(1), Some(true));
    assert_eq!(log.playing(2), Some(true));
}

#[test]
fn occlusion_pauses_only_that_display() {
    let p = FakePlatform::new(&[1, 2]);
    let mut rt = Runtime::new(vec![all("a.mp4")]);
    rt.started(&p);
    rt.event(
        &p,
        PlatformEvent::Occluded {
            display: DisplayId(2),
            occluded: true,
        },
    );
    assert_eq!(p.log.borrow().playing(1), Some(true));
    assert_eq!(p.log.borrow().playing(2), Some(false));
    rt.event(
        &p,
        PlatformEvent::Occluded {
            display: DisplayId(2),
            occluded: false,
        },
    );
    assert_eq!(p.log.borrow().playing(2), Some(true));
}

#[test]
fn lock_pauses_all_and_unlock_respects_occlusion() {
    let p = FakePlatform::new(&[1, 2]);
    let mut rt = Runtime::new(vec![all("a.mp4")]);
    rt.started(&p);
    rt.event(
        &p,
        PlatformEvent::Occluded {
            display: DisplayId(1),
            occluded: true,
        },
    );
    rt.event(&p, PlatformEvent::ScreenLocked(true));
    assert_eq!(p.log.borrow().playing(1), Some(false));
    assert_eq!(p.log.borrow().playing(2), Some(false));
    rt.event(&p, PlatformEvent::ScreenLocked(false));
    // 잠금이 풀려도 가려진 디스플레이는 계속 멈춘다.
    assert_eq!(p.log.borrow().playing(1), Some(false));
    assert_eq!(p.log.borrow().playing(2), Some(true));
}

#[test]
fn sleep_pauses_and_wake_resumes() {
    let p = FakePlatform::new(&[1]);
    let mut rt = Runtime::new(vec![all("a.mp4")]);
    rt.started(&p);
    rt.event(&p, PlatformEvent::ScreenAsleep(true));
    assert_eq!(p.log.borrow().playing(1), Some(false));
    rt.event(&p, PlatformEvent::ScreenAsleep(false));
    assert_eq!(p.log.borrow().playing(1), Some(true));
}

#[test]
fn unchanged_state_does_not_call_player() {
    let p = FakePlatform::new(&[1]);
    let mut rt = Runtime::new(vec![all("a.mp4")]);
    rt.started(&p);
    let before = p.log.borrow().playing.len();
    rt.event(
        &p,
        PlatformEvent::PowerSource {
            on_battery: true,
            low_power: false,
        },
    );
    rt.event(&p, PlatformEvent::ScreenLocked(false));
    assert_eq!(p.log.borrow().playing.len(), before);
}

#[test]
fn display_change_rebuilds_instances() {
    let p = FakePlatform::new(&[1, 2]);
    let mut rt = Runtime::new(vec![all("a.mp4"), at(1, "b.mp4")]);
    rt.started(&p);
    p.displays.borrow_mut().pop();
    rt.event(&p, PlatformEvent::DisplaysChanged);
    assert_eq!(rt.instance_count(), 1);
    let log = p.log.borrow();
    assert_eq!(log.dropped, 2, "기존 영상은 모두 정리된다");
    assert_eq!(log.created.last(), Some(&(1, "a.mp4".into())));
}

#[test]
fn new_display_starts_with_primary_video() {
    let p = FakePlatform::new(&[1]);
    let mut rt = Runtime::new(vec![all("a.mp4")]);
    rt.started(&p);
    p.displays.borrow_mut().push(display(7));
    rt.event(&p, PlatformEvent::DisplaysChanged);
    assert_eq!(rt.instance_count(), 2);
    assert!(p.log.borrow().created.contains(&(7, "a.mp4".into())));
}

#[test]
fn reconnected_display_gets_its_own_video_back() {
    let p = FakePlatform::new(&[1, 2]);
    let mut rt = Runtime::new(vec![at(0, "a.mp4"), at(1, "b.mp4")]);
    rt.started(&p);
    let second = p.displays.borrow_mut().pop().unwrap();
    rt.event(&p, PlatformEvent::DisplaysChanged);
    p.displays.borrow_mut().push(second);
    rt.event(&p, PlatformEvent::DisplaysChanged);
    assert_eq!(p.log.borrow().created.last(), Some(&(2, "b.mp4".into())));
}

#[test]
fn display_left_empty_at_start_stays_empty() {
    let p = FakePlatform::new(&[1, 2]);
    let mut rt = Runtime::new(vec![at(0, "a.mp4")]);
    rt.started(&p);
    assert_eq!(rt.instance_count(), 1);
    rt.event(&p, PlatformEvent::DisplaysChanged);
    assert_eq!(rt.instance_count(), 1);
}

#[test]
fn rebuild_keeps_lock_state() {
    let p = FakePlatform::new(&[1]);
    let mut rt = Runtime::new(vec![all("a.mp4")]);
    rt.started(&p);
    rt.event(&p, PlatformEvent::ScreenLocked(true));
    rt.event(&p, PlatformEvent::DisplaysChanged);
    // 새로 만든 영상은 잠금 중이라 재생을 시작하지 않는다.
    assert_eq!(p.log.borrow().playing(1), Some(false));
}

#[test]
fn keep_playing_ignores_occlusion_but_not_lock() {
    let p = FakePlatform::new(&[1]);
    let mut rt = Runtime::new(vec![all("a.mp4")]).pause_when_occluded(false);
    rt.started(&p);
    rt.event(
        &p,
        PlatformEvent::Occluded {
            display: DisplayId(1),
            occluded: true,
        },
    );
    assert_eq!(p.log.borrow().playing(1), Some(true));
    rt.event(&p, PlatformEvent::ScreenLocked(true));
    assert_eq!(p.log.borrow().playing(1), Some(false));
}
