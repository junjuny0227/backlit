//! `AVPlayerLayer` 영상 배경. OS 하드웨어 디코더를 쓴다(D-A2).

use std::path::Path;

use backlit_platform::{PlatformError, Result, VideoPlayer};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_av_foundation::{
    AVLayerVideoGravityResizeAspectFill, AVPlayerItem, AVPlayerLayer, AVPlayerLooper,
    AVQueuePlayer, AVURLAsset,
};
use objc2_foundation::{NSString, NSURL};
use objc2_quartz_core::CAAutoresizingMask;

use crate::MacSurface;

/// 무음으로 반복 재생하는 영상. 화면을 꽉 채우고 넘치는 부분은 자른다.
pub struct MacVideo {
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

            Ok(Self {
                player,
                layer,
                _looper: looper,
                playing: false,
            })
        }
    }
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
