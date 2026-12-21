//! `AVPlayerLayer` 영상 배경. OS 하드웨어 디코더를 쓴다(D-A2).

use std::path::Path;

use backlit_platform::{PlatformError, Result, VideoPlayer};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_av_foundation::{
    AVAssetImageGenerator, AVLayerVideoGravityResizeAspectFill, AVPlayerItem, AVPlayerLayer,
    AVPlayerLooper, AVQueuePlayer, AVURLAsset,
};
use objc2_core_foundation::CGSize;
use objc2_core_graphics::CGImage;
use objc2_core_media::{CMTime, kCMTimeZero};
use objc2_foundation::{NSString, NSURL};
use objc2_quartz_core::CAAutoresizingMask;

use crate::MacSurface;
use crate::wallpaper::SystemWallpaper;

/// 무음으로 반복 재생하는 영상. 화면을 꽉 채우고 넘치는 부분은 자른다.
pub struct MacVideo {
    /// 프레임을 그림으로 뽑는다. 시스템 배경을 영상과 맞출 때 쓴다.
    frames: Retained<AVAssetImageGenerator>,
    wallpaper: SystemWallpaper,
    player: Retained<AVQueuePlayer>,
    layer: Retained<AVPlayerLayer>,
    // 반복 재생을 유지하려면 looper가 살아 있어야 한다.
    _looper: Retained<AVPlayerLooper>,
    playing: bool,
}

impl MacVideo {
    pub(crate) fn new(mtm: MainThreadMarker, surface: &MacSurface, src: &Path) -> Result<Self> {
        let path = src.canonicalize().map_err(|e| PlatformError::Video {
            path: src.to_path_buf(),
            reason: e.to_string(),
        })?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let view = surface.view();
        let host = view.layer().ok_or_else(|| PlatformError::Video {
            path: path.clone(),
            reason: "뷰에 레이어가 없음".into(),
        })?;

        // SAFETY: 메인 스레드에서 AVFoundation 객체를 만들고 설정한다.
        unsafe {
            let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
            let item = AVPlayerItem::playerItemWithAsset(&asset, mtm);
            let player = AVQueuePlayer::new(mtm);
            player.setMuted(true);
            player.setPreventsDisplaySleepDuringVideoPlayback(false);
            let looper = AVPlayerLooper::playerLooperWithPlayer_templateItem(&player, &item);

            let layer = AVPlayerLayer::playerLayerWithPlayer(Some(&player));
            if let Some(gravity) = AVLayerVideoGravityResizeAspectFill {
                layer.setVideoGravity(gravity);
            }
            layer.setFrame(view.bounds());
            layer.setContentsScale(surface_scale(view));
            layer.setAutoresizingMask(
                CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable,
            );
            host.addSublayer(&layer);

            let frames = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
            frames.setAppliesPreferredTrackTransform(true);
            frames.setRequestedTimeToleranceBefore(kCMTimeZero);
            frames.setRequestedTimeToleranceAfter(kCMTimeZero);
            // 4K 영상을 1080p 화면에 띄우는 경우처럼 원본이 크면 화면 크기로 줄인다.
            let bounds = view.bounds();
            let scale = surface_scale(view);
            frames.setMaximumSize(CGSize::new(
                bounds.size.width * scale,
                bounds.size.height * scale,
            ));
            let (screen, display) = surface.screen();
            let mut wallpaper = SystemWallpaper::remember(Retained::clone(screen), display);
            if let Some(first) = frame_at(&frames, kCMTimeZero) {
                wallpaper.show(&first);
            }

            Ok(Self {
                frames,
                wallpaper,
                player,
                layer,
                _looper: looper,
                playing: false,
            })
        }
    }
}

/// `time` 위치의 프레임. 실패하면 이유를 남기고 `None`.
fn frame_at(frames: &AVAssetImageGenerator, time: CMTime) -> Option<Retained<CGImage>> {
    // SAFETY: 메인 스레드에서 부른다. 동기 판은 deprecated지만 1080p 기준 수십 ms라
    // 일시정지 때 한 번 부르는 데는 문제가 없고, 비동기 판은 메인 스레드로 되돌리는 코드가 더 든다.
    #[allow(deprecated)]
    let result = unsafe { frames.copyCGImageAtTime_actualTime_error(time, std::ptr::null_mut()) };
    result
        .map_err(|e| eprintln!("backlit: 프레임 추출 실패: {}", e.localizedDescription()))
        .ok()
}

fn surface_scale(view: &objc2_app_kit::NSView) -> f64 {
    view.window().map(|w| w.backingScaleFactor()).unwrap_or(1.0)
}

impl VideoPlayer for MacVideo {
    fn play(&mut self) -> Result<()> {
        // SAFETY: 메인 스레드에서 부른다(MacVideo는 Send가 아니다).
        unsafe { self.player.play() };
        self.playing = true;
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        // SAFETY: 위와 같다.
        unsafe { self.player.pause() };
        self.playing = false;
        // 멈춘 프레임을 시스템 배경에도 걸어, Space 전환 중에 비쳐도 같은 그림이 보이게 한다.
        // SAFETY: 메인 스레드에서 부른다.
        let now = unsafe { self.player.currentTime() };
        if let Some(frame) = frame_at(&self.frames, now) {
            self.wallpaper.show(&frame);
        }
        Ok(())
    }

    fn is_playing(&self) -> bool {
        self.playing
    }
}

impl Drop for MacVideo {
    fn drop(&mut self) {
        // SAFETY: 위와 같다.
        unsafe {
            self.player.pause();
            self.layer.removeFromSuperlayer();
        }
    }
}
