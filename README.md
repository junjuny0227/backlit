# backlit

Rust로 만드는 가벼운 라이브 배경화면 엔진이다.

## 상태

개발 초기(M0, 레포 골격)다. 아직 동작하는 기능은 없다. 진행 계획은 `plans/`에 있다.

## 목표

- 하나의 Rust 코어로 macOS·Windows·Linux에서 같은 배경화면을 돌린다. OS에 의존하는 부분은 `Platform` trait 뒤에 둔다. macOS를 먼저 만들고 Windows를 일찍 붙인다. Linux는 그 뒤다.
- 메모리를 측정해서 낮게 유지한다. macOS에서는 같은 배경화면·같은 조건으로 WallpaperMachine보다 30% 이상 낮은 것이 목표다. 아직 달성한 수치는 없다.

## 구조

| 경로 | 역할 |
|---|---|
| `crates/backlit-formats` | WE 포맷 파싱. 순수 Rust, GPU·OS 의존 없음 |
| `crates/backlit-render` | wgpu 렌더러 |
| `crates/backlit-audio` | 시스템 소리 캡처와 스펙트럼 |
| `crates/backlit-platform` | `Platform` trait과 공용 타입 |
| `crates/backlit-platform-macos` | macOS 구현 |
| `crates/backlit-platform-windows` | Windows 구현 |
| `crates/backlit-runtime` | 위를 조립한다: 프레임 루프, 일시정지, 디스플레이 관리 |
| `crates/backlit-ipc` | UI ↔ 워커 메시지 타입 |
| `apps/backlitd` | 워커 바이너리. 플랫폼 구현은 여기서만 고른다 |
| `xtask` | 의존 방향 검사, 메모리 측정 |

지금은 모든 crate가 빈 껍데기다. 코어 crate(`backlit-formats`·`backlit-render`·`backlit-audio`·`backlit-runtime`·`backlit-platform`·`backlit-ipc`)는 `objc2`·`windows`에 의존하지 않는다.

## 개발 명령

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo xtask deps    # 코어 crate가 OS crate를 끌어오면 실패한다
cargo xtask bench --pid <PID> [--exclude-decoders <pid,...>] [--label <s>] [--out <file.json>]
                    # 실행 중인 프로세스 트리와 디코더의 phys_footprint를 JSON으로 남긴다 (macOS)
cargo xtask bench --cmd "<command>" --wait <secs> [--label <s>] [--out <file.json>]
                    # 명령을 띄우고 wait초 뒤 트리와 새로 뜬 디코더를 잰 다음 종료한다 (macOS)
```

CI(GitHub Actions)는 macOS·Windows·Linux에서 앞의 네 명령을 돌린다. Linux 플랫폼 구현은 아직 없고(0.1 이후), Linux CI는 코어 crate가 Linux에서도 빌드되는지만 확인한다.

## 측정 원칙

- 지표는 macOS `phys_footprint`다. RSS나 Working Set만으로 숫자를 내지 않는다.
- 영상 디코딩 메모리는 `VTDecoderXPCService`에 잡힌다. 그래서 대상 프로세스 트리와 새로 뜬 디코더 XPC 서비스의 합계를 잰다. 비교 대상도 같은 방법으로 잰다.
- 결과에는 기기, 디스플레이 수와 해상도, fps, 배경화면을 적는다. 측정 조건이 없는 숫자는 쓰지 않는다.

## 라이선스

MIT. `LICENSE`를 본다.

Wallpaper Engine은 Wallpaper Engine 팀의 상표다. backlit은 Wallpaper Engine과 관련 없는 프로젝트이며 Wallpaper Engine 에셋을 포함하지 않는다.
