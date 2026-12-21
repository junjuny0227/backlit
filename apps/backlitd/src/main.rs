//! backlit 워커 바이너리. 플랫폼 구현을 고르는 곳은 이 파일 한 곳뿐이다.
//!
//! 사용법:
//!   backlitd play <영상>                         모든 디스플레이에 같은 영상
//!   backlitd play --display <n> <영상> ...       디스플레이별 영상(0부터, 나머지는 <영상>이 있으면 그것)
//!   --keep-playing                               다른 창에 가려져도 멈추지 않는다

use std::path::PathBuf;
use std::process::ExitCode;

use backlit_runtime::{Assignment, Target};

#[cfg(target_os = "macos")]
use backlit_platform_macos as platform_impl;
#[cfg(target_os = "windows")]
use backlit_platform_windows as platform_impl;

#[cfg(any(target_os = "macos", target_os = "windows"))]
const PLATFORM_NAME: &str = platform_impl::PLATFORM_NAME;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const PLATFORM_NAME: &str = "unsupported";

const USAGE: &str = "\
사용법:
  backlitd play <영상>
  backlitd play --display <n> <영상> [--display <n> <영상> ...] [<영상>]
  옵션: --keep-playing  다른 창에 가려져도 멈추지 않는다(잠금·잠자기에는 멈춘다)
  backlitd --version";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("play") => match parse_play(&args[1..]) {
            Ok(opts) => play(opts),
            Err(msg) => {
                eprintln!("backlitd: {msg}\n{USAGE}");
                ExitCode::from(2)
            }
        },
        Some("--version") => {
            println!("backlitd {} ({PLATFORM_NAME})", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// `play` 명령의 인자.
#[derive(Debug)]
struct PlayOptions {
    assignments: Vec<Assignment>,
    keep_playing: bool,
}

fn parse_play(args: &[String]) -> Result<PlayOptions, String> {
    let mut out: Vec<Assignment> = Vec::new();
    let mut keep_playing = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--keep-playing" {
            keep_playing = true;
        } else if arg == "--display" {
            let index = it
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or("--display 뒤에 디스플레이 번호가 필요하다")?;
            let video = it.next().ok_or("--display <n> 뒤에 영상 경로가 필요하다")?;
            out.push(Assignment {
                target: Target::Index(index),
                video: PathBuf::from(video),
            });
        } else if arg.starts_with("--") {
            return Err(format!("알 수 없는 옵션: {arg}"));
        } else if out.iter().any(|a| a.target == Target::All) {
            return Err("모든 디스플레이용 영상은 하나만 줄 수 있다".into());
        } else {
            out.push(Assignment {
                target: Target::All,
                video: PathBuf::from(arg),
            });
        }
    }
    if out.is_empty() {
        return Err("영상 경로가 필요하다".into());
    }
    if let Some(missing) = out.iter().find(|a| !a.video.is_file()) {
        return Err(format!("영상 파일이 없다: {}", missing.video.display()));
    }
    Ok(PlayOptions {
        assignments: out,
        keep_playing,
    })
}

#[cfg(target_os = "macos")]
fn play(opts: PlayOptions) -> ExitCode {
    use backlit_platform::Platform;

    let runtime =
        backlit_runtime::Runtime::new(opts.assignments).pause_when_occluded(!opts.keep_playing);
    let result = platform_impl::MacPlatform::new().and_then(|p| p.run(runtime));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("backlitd: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn play(_opts: PlayOptions) -> ExitCode {
    eprintln!("backlitd: {PLATFORM_NAME}에서는 아직 play를 지원하지 않는다");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn rejects_empty_and_unknown() {
        assert!(parse_play(&args(&[])).is_err());
        assert!(parse_play(&args(&["--loop"])).is_err());
        assert!(parse_play(&args(&["--display", "x", "a.mp4"])).is_err());
    }

    #[test]
    fn rejects_missing_file() {
        let err = parse_play(&args(&["/nonexistent/a.mp4"])).unwrap_err();
        assert!(err.contains("영상 파일이 없다"));
    }

    #[test]
    fn parses_per_display_and_default() {
        let file = env!("CARGO_MANIFEST_DIR").to_string() + "/Cargo.toml";
        let got = parse_play(&args(&["--display", "1", &file, &file])).unwrap();
        assert_eq!(got.assignments[0].target, Target::Index(1));
        assert_eq!(got.assignments[1].target, Target::All);
        assert!(!got.keep_playing);
        let got = parse_play(&args(&["--keep-playing", &file])).unwrap();
        assert!(got.keep_playing);
        assert!(parse_play(&args(&[&file, &file])).is_err());
    }
}
