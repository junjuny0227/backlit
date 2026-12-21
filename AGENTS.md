# AGENTS.md

이 레포에서 일하는 에이전트가 지킬 규칙이다.

## 작업 방식

- 작업은 `main`에 작은 커밋으로 올린다. 한 커밋에는 한 가지 변경만 담는다.
- 마일스톤을 시작하기 전에 `plans/Mn.md`(목표, 만드는 것, 완료 조건, 결정 사항)를 먼저 쓴다. 끝나면 같은 파일의 결과 절을 채운다.
- 커밋 전에 아래를 모두 통과시킨다.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo xtask deps
```

## 의존 방향

- `formats` ← `render` ← `runtime` → `platform` ← `platform-macos`/`platform-windows`. `audio`와 `ipc`는 독립이다.
- 코어 crate(`backlit-formats`·`backlit-render`·`backlit-audio`·`backlit-runtime`·`backlit-platform`·`backlit-ipc`)는 `objc2`·`windows`에 의존하지 않는다. `cargo xtask deps`가 이를 검사한다.
- 플랫폼 구현을 고르는 곳은 `apps/backlitd/src/main.rs`의 cfg 한 곳뿐이다. 다른 곳에서 `cfg(target_os)`로 플랫폼 구현을 고르지 않는다.

## 코드와 콘텐츠 출처

- GPL 프로젝트(WallpaperMachine, linux-wallpaperengine, Open Wallpaper Engine)의 코드는 복사하지 않는다. 문서와 동작만 참고한다.
- frame-rust도 문서와 동작 참고용이다. 코드를 가져오지 않는다.
- Wallpaper Engine 에셋과 창작마당 파일은 레포와 테스트 픽스처에 넣지 않는다. 테스트에는 직접 만든 데이터를 쓴다.

## 메모리

- 메모리 수치는 `cargo xtask bench`로 잰 결과로만 말한다. 추정이나 RSS로 주장하지 않는다.
- 측정 범위는 프로세스 트리와 디코더 XPC 서비스 합계(`phys_footprint`)다. 디스플레이 수와 해상도를 함께 적는다.
- 매 프레임 바뀌는 작은 값은 wgpu immediates로 넘긴다. 매 프레임 복사 패스(`queue.write_buffer`, `StagingBelt` 등)를 넣지 않는다. 측정에서 복사 패스 하나가 약 28MB를 더했다.

## 문서

- 문서는 한국어 평서체(`~다`)로 쓴다.
- "레포"로 쓴다. 다른 표기는 쓰지 않는다.
- 측정하지 않은 수치나 없는 기능을 적지 않는다.
