//! SIGINT·SIGTERM을 받으면 이벤트 루프를 정상 종료한다.
//!
//! 기본 동작(즉시 종료)으로 두면 `Drop`이 돌지 않아 시스템 배경을 되돌리지 못한다.
//! 시그널은 GCD 시그널 소스로 받아 메인 큐에서 처리한다(시그널 핸들러 안에서는 ObjC를 부를 수 없다).

use block2::RcBlock;
use dispatch2::{DispatchObject, DispatchQueue, DispatchRetained, DispatchSource};

/// 설치한 시그널 소스. 떨어뜨리면 받기를 멈춘다.
pub(crate) struct Signals {
    sources: Vec<DispatchRetained<DispatchSource>>,
}

impl Drop for Signals {
    fn drop(&mut self) {
        for source in &self.sources {
            source.cancel();
        }
    }
}

/// SIGINT·SIGTERM을 받으면 메인 스레드에서 `on_signal`을 부른다.
pub(crate) fn install(on_signal: impl Fn() + 'static) -> Signals {
    let handler = RcBlock::new(on_signal);
    let mut sources = Vec::new();
    for sig in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: 기본 동작을 끄고 GCD 소스로만 받는다. 소스 타입은 libdispatch가 정의한 정적 값이다.
        unsafe {
            libc::signal(sig, libc::SIG_IGN);
            let source = DispatchSource::new(
                (&raw const dispatch2::_dispatch_source_type_signal).cast_mut(),
                sig as usize,
                0,
                Some(DispatchQueue::main()),
            );
            source.set_event_handler_with_block(RcBlock::as_ptr(&handler));
            source.resume();
            sources.push(source);
        }
    }
    Signals { sources }
}
