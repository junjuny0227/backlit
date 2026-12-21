//! macOS용 `Platform` 구현. 바탕화면 레벨 NSWindow, `AVPlayerLayer` 영상, 가림·잠금·전원 신호를 맡는다.
//!
//! objc2 의존과 구현은 M1에서 추가한다. 지금은 macOS에서만 컴파일되는 빈 껍데기다.
#![cfg(target_os = "macos")]

/// 이 구현이 맡는 플랫폼 이름.
pub const PLATFORM_NAME: &str = "macos";
