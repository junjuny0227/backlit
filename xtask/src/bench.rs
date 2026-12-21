//! 메모리 측정 (architecture.md 5장, spikes/s5-wallpapermachine/measure.sh를 옮김).
//!
//! 측정값은 `footprint <pid>`의 `phys_footprint:` 줄이다(RSS가 아님).
//! 범위는 대상 프로세스 트리 + 측정 시작 전에 없던 `VTDecoderXPCService` 프로세스들이다.
//! 영상 디코딩 메모리는 우리 프로세스가 아니라 디코더 XPC 서비스에 잡히기 때문이다.

use std::collections::HashSet;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const DECODER_NAME: &str = "VTDecoderXPCService";

#[derive(Default)]
struct Args {
    pid: Option<u32>,
    cmd: Option<String>,
    wait: Option<f64>,
    exclude: Vec<u32>,
    label: Option<String>,
    out: Option<String>,
}

fn parse_args(raw: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = raw.iter();
    while let Some(flag) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} 에 값이 필요함"))
        };
        match flag.as_str() {
            "--pid" => a.pid = Some(parse_pid(&val()?)?),
            "--cmd" => a.cmd = Some(val()?),
            "--wait" => {
                let v = val()?;
                a.wait = Some(
                    v.parse()
                        .map_err(|_| format!("--wait 값이 숫자가 아님: {v}"))?,
                );
            }
            "--exclude-decoders" => {
                for p in val()?.split(',').filter(|s| !s.trim().is_empty()) {
                    a.exclude.push(parse_pid(p.trim())?);
                }
            }
            "--label" => a.label = Some(val()?),
            "--out" => a.out = Some(val()?),
            other => return Err(format!("알 수 없는 인자: {other}")),
        }
    }
    match (&a.pid, &a.cmd) {
        (Some(_), Some(_)) => Err("--pid 와 --cmd 는 함께 쓸 수 없음".into()),
        (None, None) => Err("--pid <PID> 또는 --cmd \"<command>\" --wait <secs> 가 필요함".into()),
        (None, Some(_)) if a.wait.is_none() => Err("--cmd 에는 --wait <secs> 가 필요함".into()),
        _ => Ok(a),
    }
}

fn parse_pid(s: &str) -> Result<u32, String> {
    s.parse().map_err(|_| format!("PID가 아님: {s}"))
}

pub fn run(raw: &[String]) -> ExitCode {
    if !cfg!(target_os = "macos") {
        eprintln!("bench: unsupported on this OS yet (macOS만 지원)");
        return ExitCode::from(2);
    }
    let args = match parse_args(raw) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("bench: {e}");
            return ExitCode::from(2);
        }
    };
    match measure(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("bench 오류: {e}");
            ExitCode::from(1)
        }
    }
}

fn measure(mut args: Args) -> Result<(), String> {
    let report = if let Some(cmd) = args.cmd.take() {
        // 띄우기 직전에 있던 디코더는 우리 것이 아니므로 뺀다.
        let table = process_table()?;
        args.exclude.extend(pids_named(&table, DECODER_NAME));
        let mut child = Command::new("/bin/sh")
            .args(["-c", &cmd])
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("명령 실행 실패: {e}"))?;
        let pid = child.id();
        std::thread::sleep(Duration::from_secs_f64(args.wait.unwrap_or(0.0)));
        let report = build_report(pid, &args);
        // 자손부터 종료시킨 뒤 직접 띄운 프로세스를 거둔다.
        if let Ok(table) = process_table() {
            for p in descendants(&table, pid).into_iter().rev() {
                let _ = Command::new("kill").arg(p.to_string()).status();
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        report?
    } else {
        build_report(args.pid.expect("parse_args가 보장"), &args)?
    };

    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    match &args.out {
        Some(path) => {
            std::fs::write(path, text + "\n").map_err(|e| format!("{path} 쓰기 실패: {e}"))?;
            eprintln!("bench: {path} 에 저장 (total_mb={})", report["total_mb"]);
        }
        None => println!("{text}"),
    }
    Ok(())
}

fn build_report(root: u32, args: &Args) -> Result<Value, String> {
    let table = process_table()?;
    if !table.iter().any(|p| p.0 == root) {
        return Err(format!("PID {root} 프로세스가 없음"));
    }
    let mut tree = vec![root];
    tree.extend(descendants(&table, root));
    let excluded: HashSet<u32> = args.exclude.iter().copied().collect();
    let decoders: Vec<u32> = pids_named(&table, DECODER_NAME)
        .into_iter()
        .filter(|p| !excluded.contains(p) && !tree.contains(p))
        .collect();

    let mut total = 0.0;
    let mut entries = |pids: &[u32]| -> Vec<Value> {
        pids.iter()
            .map(|&pid| {
                let name = table
                    .iter()
                    .find(|p| p.0 == pid)
                    .map(|p| p.2.clone())
                    .unwrap_or_default();
                let mb = phys_footprint_mb(pid);
                match mb {
                    Some(v) => total += v,
                    None => {
                        eprintln!("bench: PID {pid}({name}) footprint를 읽지 못함 — 합계에서 뺌")
                    }
                }
                json!({ "pid": pid, "name": name, "phys_footprint_mb": mb.map(round2) })
            })
            .collect()
    };
    let processes = entries(&tree);
    let decoder_entries = entries(&decoders);

    Ok(json!({
        "label": args.label.clone().unwrap_or_default(),
        "timestamp": utc_now(),
        "host": {
            "os": cmd_out("sw_vers", &["-productName"]),
            "os_version": cmd_out("sw_vers", &["-productVersion"]),
            "os_build": cmd_out("sw_vers", &["-buildVersion"]),
            "chip": cmd_out("sysctl", &["-n", "machdep.cpu.brand_string"]),
        },
        "processes": processes,
        "decoders": decoder_entries,
        "total_mb": round2(total),
    }))
}

/// (pid, ppid, 실행 파일 이름) 목록. `ps -axo`를 파싱한다.
fn process_table() -> Result<Vec<(u32, u32, String)>, String> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,ppid=,comm="])
        .output()
        .map_err(|e| format!("ps 실행 실패: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let pid = f.next()?.parse().ok()?;
            let ppid = f.next()?.parse().ok()?;
            let comm = f.collect::<Vec<_>>().join(" ");
            let name = comm.rsplit('/').next().unwrap_or(&comm).to_string();
            Some((pid, ppid, name))
        })
        .collect())
}

/// root의 모든 자손 PID (부모가 앞에 오는 순서).
fn descendants(table: &[(u32, u32, String)], root: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut frontier = vec![root];
    while let Some(p) = frontier.pop() {
        for child in table.iter().filter(|t| t.1 == p && t.0 != p).map(|t| t.0) {
            if !out.contains(&child) {
                out.push(child);
                frontier.push(child);
            }
        }
    }
    out
}

fn pids_named(table: &[(u32, u32, String)], name: &str) -> Vec<u32> {
    table.iter().filter(|t| t.2 == name).map(|t| t.0).collect()
}

/// `footprint <pid>` 출력의 `phys_footprint: <값> <단위>` 줄을 MB로 바꾼다.
fn phys_footprint_mb(pid: u32) -> Option<f64> {
    let out = Command::new("footprint")
        .arg(pid.to_string())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    parse_phys_footprint(&String::from_utf8_lossy(&out.stdout))
}

fn parse_phys_footprint(text: &str) -> Option<f64> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("phys_footprint:"))?;
    let mut f = line["phys_footprint:".len()..].split_whitespace();
    let v: f64 = f.next()?.parse().ok()?;
    let mb = match f.next()? {
        "B" => v / 1024.0 / 1024.0,
        "KB" => v / 1024.0,
        "MB" => v,
        "GB" => v * 1024.0,
        _ => return None,
    };
    Some(mb)
}

fn cmd_out(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// RFC 3339 UTC 시각. 날짜 계산은 Howard Hinnant의 civil_from_days.
fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_footprint_units() {
        let text = "Auxiliary data:\n    phys_footprint: 1952 KB\n    phys_footprint_peak: 2 MB\n";
        assert_eq!(parse_phys_footprint(text), Some(1952.0 / 1024.0));
        assert_eq!(
            parse_phys_footprint("    phys_footprint: 1.5 GB\n"),
            Some(1536.0)
        );
        assert_eq!(parse_phys_footprint("nothing"), None);
    }

    #[test]
    fn finds_descendants() {
        let t = vec![
            (1, 0, "a".into()),
            (2, 1, "b".into()),
            (3, 2, "c".into()),
            (4, 9, "d".into()),
        ];
        assert_eq!(descendants(&t, 1), vec![2, 3]);
    }

    #[test]
    fn args_require_wait_with_cmd() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(parse_args(&s(&["--cmd", "sleep 1"])).is_err());
        assert!(parse_args(&s(&["--pid", "1", "--exclude-decoders", "3,4"])).is_ok());
    }
}
