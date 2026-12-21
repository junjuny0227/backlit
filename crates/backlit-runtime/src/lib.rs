//! 코어를 조립한다: 디스플레이별 인스턴스 관리와 일시정지 정책.
//!
//! 플랫폼은 신호만 보내고 정책은 여기서 정한다(D-A5). M1에서는 영상 배경만 다룬다.

use std::path::PathBuf;

use backlit_platform::{
    DisplayId, DisplayInfo, Platform, PlatformEvent, PlatformHandler, VideoPlayer,
};

/// 배경화면을 걸 디스플레이.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// 따로 지정하지 않은 모든 디스플레이.
    All,
    /// [`Platform::displays`] 목록의 n번째 디스플레이(0부터).
    Index(usize),
}

/// 디스플레이 하나에 걸 배경화면.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    /// 대상 디스플레이.
    pub target: Target,
    /// 반복 재생할 영상 파일.
    pub video: PathBuf,
}

/// 재생 여부를 정하는 상태. 하나라도 걸리면 멈춘다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PauseState {
    /// 화면이 잠겼다.
    pub locked: bool,
    /// 디스플레이가 잠자기 중이다.
    pub asleep: bool,
    /// 이 디스플레이가 다른 창에 가려졌다.
    pub occluded: bool,
}

impl PauseState {
    /// 재생해야 하는지.
    pub fn should_play(self) -> bool {
        !(self.locked || self.asleep || self.occluded)
    }
}

/// 디스플레이마다 어떤 영상을 걸지 정한다. 개별 지정이 `All`보다 우선한다.
pub fn resolve(assignments: &[Assignment], displays: &[DisplayInfo]) -> Vec<(DisplayId, PathBuf)> {
    let all = assignments.iter().find(|a| a.target == Target::All);
    displays
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            let specific = assignments.iter().find(|a| a.target == Target::Index(i));
            specific.or(all).map(|a| (d.id, a.video.clone()))
        })
        .collect()
}

struct Instance<P: Platform> {
    display: DisplayId,
    // 필드는 선언 순서대로 해제된다. 영상이 창보다 먼저 정리되도록 video를 앞에 둔다.
    video: P::Video,
    _surface: P::Surface,
    occluded: bool,
}

/// 디스플레이별 배경화면을 띄우고, 플랫폼 신호에 따라 재생·일시정지한다.
pub struct Runtime<P: Platform> {
    assignments: Vec<Assignment>,
    pause_when_occluded: bool,
    instances: Vec<Instance<P>>,
    locked: bool,
    asleep: bool,
}

impl<P: Platform> Runtime<P> {
    /// 배경화면 지정 목록으로 런타임을 만든다. 창은 [`PlatformHandler::started`]에서 만든다.
    pub fn new(assignments: Vec<Assignment>) -> Self {
        Self {
            assignments,
            pause_when_occluded: true,
            instances: Vec::new(),
            locked: false,
            asleep: false,
        }
    }

    /// 가려졌을 때 멈출지 정한다. 기본은 멈춘다. 잠금·잠자기에는 항상 멈춘다.
    pub fn pause_when_occluded(mut self, pause: bool) -> Self {
        self.pause_when_occluded = pause;
        self
    }

    /// 지금 떠 있는 인스턴스 수.
    pub fn instance_count(&self) -> usize {
        self.instances.len()
    }

    fn rebuild(&mut self, platform: &P) {
        // 기존 창을 먼저 닫아야 같은 디스플레이에 창이 겹치지 않는다.
        self.instances.clear();
        let displays = platform.displays();
        eprintln!("backlit: 디스플레이 {}개", displays.len());
        for (display, path) in resolve(&self.assignments, &displays) {
            let surface = match platform.create_surface(display) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("backlit: 디스플레이 {} 창 생성 실패: {e}", display.0);
                    continue;
                }
            };
            let video = match platform.create_video(&surface, &path) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("backlit: 디스플레이 {} 영상 실패: {e}", display.0);
                    continue;
                }
            };
            self.instances.push(Instance {
                display,
                video,
                _surface: surface,
                occluded: false,
            });
        }
        self.apply();
    }

    fn apply(&mut self) {
        for inst in &mut self.instances {
            let state = PauseState {
                locked: self.locked,
                asleep: self.asleep,
                occluded: inst.occluded && self.pause_when_occluded,
            };
            let play = state.should_play();
            if play == inst.video.is_playing() {
                continue;
            }
            let result = if play {
                inst.video.play()
            } else {
                inst.video.pause()
            };
            match result {
                Ok(()) => eprintln!(
                    "backlit: 디스플레이 {} {} ({state:?})",
                    inst.display.0,
                    if play { "재생" } else { "일시정지" }
                ),
                Err(e) => {
                    eprintln!(
                        "backlit: 디스플레이 {} 재생 상태 변경 실패: {e}",
                        inst.display.0
                    )
                }
            }
        }
    }
}

impl<P: Platform> PlatformHandler<P> for Runtime<P> {
    fn started(&mut self, platform: &P) {
        self.rebuild(platform);
    }

    fn event(&mut self, platform: &P, event: PlatformEvent) {
        match event {
            PlatformEvent::DisplaysChanged => return self.rebuild(platform),
            PlatformEvent::Occluded { display, occluded } => {
                for inst in self.instances.iter_mut().filter(|i| i.display == display) {
                    inst.occluded = occluded;
                }
            }
            PlatformEvent::ScreenLocked(v) => self.locked = v,
            PlatformEvent::ScreenAsleep(v) => self.asleep = v,
            // 배터리 정책은 M1에서 "계속 재생"으로 고정한다.
            PlatformEvent::PowerSource { .. } => {}
        }
        self.apply();
    }
}

#[cfg(test)]
mod tests;
