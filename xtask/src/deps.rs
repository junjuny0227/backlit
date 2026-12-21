//! 의존 방향 검사 (architecture.md 2장).
//!
//! `cargo metadata`는 `--filter-platform` 없이 부르면 모든 타깃 플랫폼의 의존을 담는다.
//! 코어 crate에서 resolve 그래프를 따라가며 금지된 crate를 만나면 경로를 출력한다.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::process::{Command, ExitCode};

use serde_json::Value;

/// OS 바인딩에 의존하면 안 되는 코어 crate.
const CORE_CRATES: &[&str] = &[
    "backlit-formats",
    "backlit-render",
    "backlit-audio",
    "backlit-platform",
    "backlit-runtime",
    "backlit-ipc",
];

/// 금지된 crate 이름 접두사. `windows`는 `windows-sys`, `windows-targets`, `windows_*`도 잡는다.
const FORBIDDEN_PREFIXES: &[&str] = &["objc2", "windows", "core-foundation", "cocoa"];

/// 금지 접두사에 걸려도 허용하는 crate 이름(정확히 일치). 예외는 여기 한 곳에서만 관리한다.
const ALLOWED: &[&str] = &[];

fn is_forbidden(name: &str) -> bool {
    !ALLOWED.contains(&name) && FORBIDDEN_PREFIXES.iter().any(|p| name.starts_with(p))
}

pub fn run() -> ExitCode {
    match check() {
        Ok(violations) if violations.is_empty() => {
            println!(
                "deps OK: 코어 crate {}개에 금지된 의존({}) 없음",
                CORE_CRATES.len(),
                FORBIDDEN_PREFIXES.join("*, ") + "*"
            );
            ExitCode::SUCCESS
        }
        Ok(violations) => {
            eprintln!("deps 실패: 코어 crate가 OS 바인딩 crate에 의존한다 (architecture.md 2장)");
            for path in &violations {
                eprintln!("  {}", path.join(" -> "));
            }
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("deps 오류: {e}");
            ExitCode::from(2)
        }
    }
}

/// 위반 경로 목록을 돌려준다. 각 경로는 코어 crate에서 금지 crate까지의 이름 목록.
fn check() -> Result<Vec<Vec<String>>, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("워크스페이스 루트를 찾지 못함")?;
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--manifest-path"])
        .arg(root.join("Cargo.toml"))
        .output()
        .map_err(|e| format!("cargo metadata 실행 실패: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata 실패: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let meta: Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("metadata 파싱 실패: {e}"))?;

    // package id -> 이름
    let names: HashMap<&str, &str> = meta["packages"]
        .as_array()
        .ok_or("packages 없음")?
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?, p["name"].as_str()?)))
        .collect();
    // package id -> 의존 package id 목록 (모든 플랫폼, 모든 kind)
    let graph: HashMap<&str, Vec<&str>> = meta["resolve"]["nodes"]
        .as_array()
        .ok_or("resolve.nodes 없음")?
        .iter()
        .filter_map(|n| {
            let deps = n["deps"]
                .as_array()?
                .iter()
                .filter_map(|d| d["pkg"].as_str())
                .collect();
            Some((n["id"].as_str()?, deps))
        })
        .collect();

    let mut violations = Vec::new();
    for core in CORE_CRATES {
        let start = meta["workspace_members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|id| names.get(id) == Some(core))
            .ok_or_else(|| format!("워크스페이스에 {core} 가 없음"))?;

        // BFS로 최단 경로를 찾는다. 금지 crate 아래로는 더 내려가지 않는다.
        let mut parent: HashMap<&str, &str> = HashMap::new();
        let mut queue = VecDeque::from([start]);
        parent.insert(start, start);
        while let Some(id) = queue.pop_front() {
            for &dep in graph.get(id).map(Vec::as_slice).unwrap_or(&[]) {
                if parent.contains_key(dep) {
                    continue;
                }
                parent.insert(dep, id);
                if is_forbidden(names.get(dep).copied().unwrap_or("")) {
                    let mut path = vec![dep];
                    let mut cur = dep;
                    while cur != start {
                        cur = parent[cur];
                        path.push(cur);
                    }
                    path.reverse();
                    violations.push(path.iter().map(|id| names[id].to_string()).collect());
                } else {
                    queue.push_back(dep);
                }
            }
        }
    }
    Ok(violations)
}

#[cfg(test)]
mod tests {
    use super::is_forbidden;

    #[test]
    fn forbidden_prefixes() {
        for n in [
            "objc2",
            "objc2-app-kit",
            "windows",
            "windows-sys",
            "windows_x86_64_msvc",
            "core-foundation-sys",
            "cocoa",
        ] {
            assert!(is_forbidden(n), "{n}");
        }
        for n in ["raw-window-handle", "serde", "backlit-render"] {
            assert!(!is_forbidden(n), "{n}");
        }
    }
}
