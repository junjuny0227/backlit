//! `AVPlayerLayer` 영상 배경. OS 하드웨어 디코더를 쓴다(D-A2).

use std::path::Path;

use backlit_platform::{PlatformError, Result, VideoPlayer};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetImageGenerator, AVLayerVideoGravityResizeAspectFill, AVPlayerItem, AVPlayerLayer,
    AVPlayerLooper, AVQueuePlayer, AVURLAsset,
};
use objc2_core_foundation::CGSize;
use objc2_core_media::kCMTimeZero;
use objc2_foundation::{NSString, NSTimer, NSURL};
use objc2_quartz_core::{CAAutoresizingMask, CALayer, kCAGravityResizeAspectFill};

use crate::MacSurface;

/// 무음으로 반복 재생하는 영상. 화면을 꽉 채우고 넘치는 부분은 자른다.
pub struct MacVideo {
    asset: Retained<AVURLAsset>,
    player: Retained<AVQueuePlayer>,
    host: Retained<CALayer>,
    layer: Retained<AVPlayerLayer>,
    /// 일시정지한 프레임의 정지 이미지. 영상 레이어 아래에 깐다.
    still: Option<Retained<CALayer>>,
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
                asset,
                player,
                host,
                layer,
                still: None,
                _looper: looper,
                playing: false,
            })
        }
    }
}

fn surface_scale(view: &objc2_app_kit::NSView) -> f64 {
    view.window().map(|w| w.backingScaleFactor()).unwrap_or(1.0)
}

/// 일시정지 후 영상을 다시 재생할 때 정지 이미지를 남겨 두는 시간(초). 첫 프레임이 올라올 때까지 덮는다.
const STILL_LINGER_SECS: f64 = 0.5;

impl MacVideo {
    /// 지금 프레임을 정지 이미지로 떠서 영상 레이어 아래에 깐다.
    ///
    /// 바탕화면 레벨 창에서는 일시정지한 `AVPlayerLayer`가 가려졌다 드러날 때 빈 화면이 되어
    /// 시스템 배경이 비친다. 정지 이미지가 그 자리를 채운다.
    fn place_still(&mut self) {
        // SAFETY: 메인 스레드에서 AVFoundation·Core Animation 객체를 다룬다.
        unsafe {
            let frame = self.layer.frame();
            let scale = self.layer.contentsScale();
            let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&self.asset);
            generator.setAppliesPreferredTrackTransform(true);
            generator.setRequestedTimeToleranceBefore(kCMTimeZero);
            generator.setRequestedTimeToleranceAfter(kCMTimeZero);
            // 화면보다 큰 원본(4K 영상을 1080p에 띄우는 경우)은 화면 크기로 줄여 메모리를 아낀다.
            generator.setMaximumSize(CGSize::new(
                frame.size.width * scale,
                frame.size.height * scale,
            ));
            #[allow(deprecated)]
            // 비동기 판은 완료 콜백이 다른 스레드에서 와서 메인 스레드로 되돌려야 한다.
            let image = generator.copyCGImageAtTime_actualTime_error(
                self.player.currentTime(),
                std::ptr::null_mut(),
            );
            let image = match image {
                Ok(image) => image,
                Err(e) => {
                    eprintln!(
                        "backlit: 정지 이미지 생성 실패: {}",
                        e.localizedDescription()
                    );
                    return;
                }
            };
            let still = CALayer::new();
            still.setFrame(frame);
            still.setContentsScale(scale);
            still.setContentsGravity(kCAGravityResizeAspectFill);
            still.setAutoresizingMask(
                CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable,
            );
            let contents: &AnyObject = &*Retained::as_ptr(&image).cast::<AnyObject>();
            still.setContents(Some(contents));
            self.host.insertSublayer_below(&still, Some(&self.layer));
            if let Some(old) = self.still.replace(still) {
                old.removeFromSuperlayer();
            }
        }
    }

    /// 재생을 다시 시작한 뒤 잠시 기다렸다가 정지 이미지를 걷는다.
    fn remove_still_later(&mut self) {
        let Some(still) = self.still.take() else {
            return;
        };
        let block = block2::RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
            still.removeFromSuperlayer();
        });
        // SAFETY: 메인 스레드의 런 루프에 한 번만 도는 타이머를 건다.
        unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(STILL_LINGER_SECS, false, &block);
        }
    }
}

impl VideoPlayer for MacVideo {
    fn play(&mut self) -> Result<()> {
        // SAFETY: 메인 스레드에서 부른다(MacVideo는 Send가 아니다).
        unsafe { self.player.play() };
        self.playing = true;
        self.remove_still_later();
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        // SAFETY: 위와 같다.
        unsafe { self.player.pause() };
        self.playing = false;
        self.place_still();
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
            if let Some(still) = self.still.take() {
                still.removeFromSuperlayer();
            }
        }
    }
}
