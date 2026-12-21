//! OS 알림을 [`PlatformEvent`]로 바꾼다.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;

use backlit_platform::PlatformEvent;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSWorkspace,
    NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidActivateApplicationNotification,
    NSWorkspaceDidHideApplicationNotification, NSWorkspaceDidUnhideApplicationNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSNotificationName,
    NSObjectProtocol, NSTimer, ns_string,
};

use crate::WindowMap;
use crate::occlusion::{self, Tracker};

/// 가림 확인 주기(초).
const POLL_SECS: f64 = 0.5;

type Token = Retained<ProtocolObject<dyn NSObjectProtocol>>;

/// 등록한 관찰자. 떨어뜨리면 관찰을 끝낸다.
pub(crate) struct Observers {
    entries: Vec<(Retained<NSNotificationCenter>, Token)>,
    timer: Option<Retained<NSTimer>>,
}

impl Drop for Observers {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.invalidate();
        }
        for (center, token) in self.entries.drain(..) {
            // SAFETY: addObserverForName이 돌려준 토큰을 같은 센터에서 해제한다.
            unsafe { center.removeObserver(token.as_ref()) };
        }
    }
}

pub(crate) fn observe(emit: impl Fn(PlatformEvent) + 'static, windows: WindowMap) -> Observers {
    let emit: Rc<dyn Fn(PlatformEvent)> = Rc::new(emit);
    let mut obs = Observers {
        entries: Vec::new(),
        timer: None,
    };

    let local = NSNotificationCenter::defaultCenter();
    let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
    // 잠금 알림은 분산 알림 센터로만 온다. 공개 API에 이름 상수가 없다.
    let distributed: Retained<NSNotificationCenter> =
        Retained::into_super(NSDistributedNotificationCenter::defaultCenter());

    // SAFETY: AppKit이 정의한 알림 이름 상수를 읽는다.
    let (screens, sleep, wake) = unsafe {
        (
            NSApplicationDidChangeScreenParametersNotification,
            NSWorkspaceScreensDidSleepNotification,
            NSWorkspaceScreensDidWakeNotification,
        )
    };

    add(
        &mut obs,
        &local,
        screens,
        fixed(&emit, PlatformEvent::DisplaysChanged),
    );
    add(
        &mut obs,
        &workspace,
        sleep,
        fixed(&emit, PlatformEvent::ScreenAsleep(true)),
    );
    add(
        &mut obs,
        &workspace,
        wake,
        fixed(&emit, PlatformEvent::ScreenAsleep(false)),
    );
    add(
        &mut obs,
        &distributed,
        ns_string!("com.apple.screenIsLocked"),
        fixed(&emit, PlatformEvent::ScreenLocked(true)),
    );
    add(
        &mut obs,
        &distributed,
        ns_string!("com.apple.screenIsUnlocked"),
        fixed(&emit, PlatformEvent::ScreenLocked(false)),
    );

    // 가림은 알림이 없어 창 목록을 직접 읽는다(occlusion.rs). 앱 전환·숨김·Space 전환 때는 바로,
    // 그 밖의 변화(창 최소화, 크기 조절 등)는 0.5초 주기로 잡는다.
    let emit_occ = Rc::clone(&emit);
    let tracker = RefCell::new(Tracker::default());
    let check: Rc<dyn Fn()> = Rc::new(move || {
        let displays: Vec<_> = windows
            .borrow()
            .values()
            .map(|&id| (id, occlusion::display_rect(id)))
            .collect();
        let changed = tracker
            .borrow_mut()
            .update(displays, &occlusion::foreign_windows());
        for (display, occluded) in changed {
            emit_occ(PlatformEvent::Occluded { display, occluded });
        }
    });
    // SAFETY: NSWorkspace가 정의한 알림 이름 상수를 읽는다.
    let app_changes = unsafe {
        [
            NSWorkspaceDidActivateApplicationNotification,
            NSWorkspaceDidHideApplicationNotification,
            NSWorkspaceDidUnhideApplicationNotification,
            NSWorkspaceActiveSpaceDidChangeNotification,
        ]
    };
    for name in app_changes {
        let check = Rc::clone(&check);
        add(&mut obs, &workspace, name, move |_| check());
    }
    let tick = RcBlock::new(move |_: NonNull<NSTimer>| check());
    // SAFETY: 메인 스레드의 런 루프에 타이머를 건다.
    obs.timer = Some(unsafe {
        NSTimer::scheduledTimerWithTimeInterval_repeats_block(POLL_SECS, true, &tick)
    });

    obs
}

fn fixed(
    emit: &Rc<dyn Fn(PlatformEvent)>,
    event: PlatformEvent,
) -> impl Fn(&NSNotification) + 'static + use<> {
    let emit = Rc::clone(emit);
    move |_| emit(event)
}

fn add(
    obs: &mut Observers,
    center: &Retained<NSNotificationCenter>,
    name: &NSNotificationName,
    f: impl Fn(&NSNotification) + 'static,
) {
    let block = RcBlock::new(move |n: NonNull<NSNotification>| {
        // SAFETY: 알림 센터는 유효한 알림을 넘긴다.
        f(unsafe { n.as_ref() });
    });
    // SAFETY: 큐를 주지 않으면 알림을 보낸 스레드에서 부른다. 이 알림들은 메인 스레드에서 온다.
    // 분산 알림도 메인 런 루프에서 전달된다.
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
    };
    obs.entries.push((Retained::clone(center), token));
}

/// Space가 바뀔 때마다 `f`를 부른다. 돌려준 값을 떨어뜨리면 멈춘다.
pub(crate) fn on_space_change(f: impl Fn() + 'static) -> Observers {
    let mut obs = Observers {
        entries: Vec::new(),
        timer: None,
    };
    let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: NSWorkspace가 정의한 알림 이름 상수를 읽는다.
    let name = unsafe { NSWorkspaceActiveSpaceDidChangeNotification };
    add(&mut obs, &workspace, name, move |_| f());
    obs
}
