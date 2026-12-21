//! OS별 기능을 감추는 `Platform` trait과 공용 타입. OS 코드는 이 trait 뒤의 구현 crate에만 둔다.
//!
//! 이 crate는 `raw-window-handle` 외에 의존하지 않는다. 렌더러는 [`WallpaperSurface`]의 창 핸들로
//! wgpu surface를 만들므로 OS를 몰라도 된다.

use std::fmt;
use std::path::{Path, PathBuf};

pub use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

/// 플랫폼 작업의 결과 타입.
pub type Result<T, E = PlatformError> = std::result::Result<T, E>;

/// 디스플레이 식별자. 값의 의미는 플랫폼 구현이 정하며, 디스플레이가 연결된 동안 유지된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DisplayId(pub u64);

/// 디스플레이 한 개의 정보.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    /// 식별자.
    pub id: DisplayId,
    /// OS가 알려 주는 이름. 모르면 빈 문자열이다.
    pub name: String,
    /// 물리 픽셀 기준 크기 (너비, 높이).
    pub size_px: (u32, u32),
    /// 논리 좌표 1당 물리 픽셀 수.
    pub scale_factor: f64,
    /// 주 디스플레이인지.
    pub is_primary: bool,
}

/// 일시정지 판단에 쓰는 신호. 플랫폼은 신호만 보내고 정책은 runtime이 정한다(D-A5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformEvent {
    /// 디스플레이가 연결·해제되거나 배치·해상도가 바뀌었다.
    DisplaysChanged,
    /// 전체화면·최대화 앱이 디스플레이를 덮었거나 걷혔다.
    Occluded {
        /// 대상 디스플레이.
        display: DisplayId,
        /// 덮였으면 `true`.
        occluded: bool,
    },
    /// 화면이 잠기면 `true`, 풀리면 `false`.
    ScreenLocked(bool),
    /// 디스플레이가 잠자기에 들어가면 `true`, 깨어나면 `false`.
    ScreenAsleep(bool),
    /// 전원 상태가 바뀌었다.
    PowerSource {
        /// 배터리로 동작 중인지.
        on_battery: bool,
        /// 저전력 모드인지.
        low_power: bool,
    },
}

/// 플랫폼 작업의 오류.
#[derive(Debug)]
#[non_exhaustive]
pub enum PlatformError {
    /// 알 수 없거나 이미 해제된 디스플레이.
    DisplayNotFound(DisplayId),
    /// 바탕화면 창을 만들지 못했다.
    SurfaceCreation(String),
    /// 영상을 열거나 재생하지 못했다.
    Video {
        /// 영상 파일 경로.
        path: PathBuf,
        /// OS가 알려 준 이유.
        reason: String,
    },
    /// 이 플랫폼에서 지원하지 않는 기능.
    Unsupported(&'static str),
    /// 파일 등 입출력 오류.
    Io(std::io::Error),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DisplayNotFound(id) => write!(f, "디스플레이를 찾을 수 없음: {}", id.0),
            Self::SurfaceCreation(reason) => write!(f, "바탕화면 창 생성 실패: {reason}"),
            Self::Video { path, reason } => {
                write!(f, "영상 재생 실패 ({}): {reason}", path.display())
            }
            Self::Unsupported(what) => write!(f, "지원하지 않는 기능: {what}"),
            Self::Io(err) => write!(f, "입출력 오류: {err}"),
        }
    }
}

impl std::error::Error for PlatformError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for PlatformError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

/// 바탕화면 아이콘 뒤, 시스템 배경 위에 놓인 창 하나.
///
/// `raw-window-handle`을 구현하므로 렌더러는 이 핸들로 wgpu surface를 만든다.
pub trait WallpaperSurface: HasWindowHandle + HasDisplayHandle {
    /// 물리 픽셀 기준 크기 (너비, 높이).
    fn size_px(&self) -> (u32, u32);
    /// 논리 좌표 1당 물리 픽셀 수.
    fn scale_factor(&self) -> f64;
}

/// OS 플레이어가 surface에 직접 그리는 영상 배경(D-A2). 기본은 반복 재생이다.
pub trait VideoPlayer {
    /// 재생을 시작하거나 이어서 재생한다.
    fn play(&mut self) -> Result<()>;
    /// 일시정지한다. 일시정지 중에는 디코딩을 멈춘다.
    fn pause(&mut self) -> Result<()>;
    /// 재생 중인지.
    fn is_playing(&self) -> bool;
}

/// 플랫폼 이벤트 루프가 부르는 콜백. 런타임이 구현한다.
///
/// 콜백은 모두 플랫폼의 메인 스레드에서 불린다. 창과 영상은 이 안에서 만들고 다룬다.
pub trait PlatformHandler<P: Platform> {
    /// 이벤트 루프가 시작된 직후 한 번 불린다.
    fn started(&mut self, platform: &P);
    /// 일시정지 판단에 쓰는 신호가 왔다.
    fn event(&mut self, platform: &P, event: PlatformEvent);
}

/// OS별 기능의 경계. 구현은 `backlit-platform-macos`·`backlit-platform-windows`에 있다.
///
/// 이벤트 루프는 플랫폼이 소유한다. AppKit과 Win32 모두 메인 스레드의 루프에서 창을 다뤄야 하기 때문이다.
pub trait Platform: Sized {
    /// 이 플랫폼의 바탕화면 창.
    type Surface: WallpaperSurface;
    /// 이 플랫폼의 영상 플레이어.
    type Video: VideoPlayer;

    /// 현재 연결된 디스플레이 목록.
    fn displays(&self) -> Vec<DisplayInfo>;
    /// 바탕화면 아이콘 뒤, 시스템 배경 위에 창을 만든다.
    fn create_surface(&self, display: DisplayId) -> Result<Self::Surface>;
    /// 영상 배경. OS 플레이어가 surface에 직접 그린다 (D-A2).
    fn create_video(&self, surface: &Self::Surface, src: &Path) -> Result<Self::Video>;
    /// 이벤트 루프를 돌린다. [`Platform::quit`]이 불리거나 OS가 앱을 끝낼 때까지 돌아오지 않는다.
    fn run<H: PlatformHandler<Self> + 'static>(self, handler: H) -> Result<()>;
    /// 이벤트 루프를 끝낸다.
    fn quit(&self);
    /// 전역 화면 좌표 기준 커서 위치. 알 수 없으면 `None`.
    fn cursor_position(&self) -> Option<(f64, f64)>;
}
