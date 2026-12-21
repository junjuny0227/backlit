//! backlit 개발용 작업 모음. `cargo xtask <명령>`으로 실행한다.
//!
//! - `deps`: 코어 crate가 OS 바인딩 crate(objc2·windows 계열)에 의존하지 않는지 검사한다.
//! - `bench`: macOS에서 프로세스 트리 + 새로 뜬 영상 디코더의 phys_footprint를 잰다.

mod bench;
mod deps;

use std::process::ExitCode;

const USAGE: &str = "\
사용법: cargo xtask <명령>

명령:
  deps     코어 crate의 전이 의존에 objc2/windows 계열이 없는지 검사
  bench    phys_footprint 측정 (macOS)
             --pid <PID> [--exclude-decoders <pid,...>] [--label <s>] [--out <file.json>]
             --cmd \"<command>\" --wait <secs> [--label <s>] [--out <file.json>]
";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let cmd = args.next();
    let rest: Vec<String> = args.collect();
    match cmd.as_deref() {
        Some("deps") => deps::run(),
        Some("bench") => bench::run(&rest),
        Some("-h" | "--help") => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("알 수 없는 명령: {other}\n\n{USAGE}");
            ExitCode::from(2)
        }
        None => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
