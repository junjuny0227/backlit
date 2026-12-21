//! Windows용 `Platform` 구현. Progman/WorkerW 임베딩, Media Foundation 영상, 가림·잠금·전원 신호를 맡는다.
//!
//! windows 의존과 구현은 M2에서 추가한다. 지금은 Windows에서만 컴파일되는 빈 껍데기다.
#![cfg(target_os = "windows")]

/// 이 구현이 맡는 플랫폼 이름.
pub const PLATFORM_NAME: &str = "windows";
