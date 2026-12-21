//! backlit 워커 바이너리. 항상 실행되며, 플랫폼 구현을 고르는 곳은 이 파일 한 곳뿐이다.
//!
//! M0에서는 버전과 플랫폼 이름만 출력하고 끝난다.

#[cfg(target_os = "macos")]
use backlit_platform_macos as platform_impl;
#[cfg(target_os = "windows")]
use backlit_platform_windows as platform_impl;

#[cfg(any(target_os = "macos", target_os = "windows"))]
const PLATFORM_NAME: &str = platform_impl::PLATFORM_NAME;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const PLATFORM_NAME: &str = "unsupported";

fn main() {
    println!("backlitd {} ({PLATFORM_NAME})", env!("CARGO_PKG_VERSION"));
}
