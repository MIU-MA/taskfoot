//! No command lines, environment, disk paths or process handles are sent to the UI.
use serde::Serialize;
use serde_json::Value;
#[cfg(not(windows))]
use std::collections::HashMap;
#[cfg(not(windows))]
use std::time::{Duration, Instant};
#[cfg(windows)]
mod native;
#[cfg(not(windows))]
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Debug, Serialize)]
pub(super) struct Reading {
    pub name: String,
    pub group: &'static str,
    pub pid: u32,
    pub parent: Option<u32>,
    pub started: u64,
    pub bytes: u64,
    pub cpu: Option<f32>,
    pub delta: Option<i128>,
}

#[derive(Debug, Serialize)]
pub(super) struct Snapshot {
    pub rows: Vec<Reading>,
    pub count: usize,
    pub sum: u128,
    pub skipped: usize,
    pub total: u64,
    pub used: u64,
    pub cpu: Option<f32>,
    pub cores: usize,
}

fn category(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    Some(match stem {
        "codex" | "codex-cli" | "claude" | "claude code" | "orca" | "gemini" | "opencode"
        | "aider" | "ollama" | "ollama app" | "copilot" | "antigravity" | "windsurf" => "ai",
        "node" | "nodejs" | "npm" | "pnpm" | "deno" | "bun" | "yarn" | "esbuild" | "vite" => "node",
        "cargo" | "rustc" | "rust-analyzer" | "rustdoc" | "rustup" | "clippy-driver"
        | "rust-lld" => "rust",
        "python" | "pythonw" | "py" | "uv" | "pip" | "jupyter" | "conda" => "python",
        v if v.strip_prefix("python").is_some_and(|s| {
            !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        }) =>
        {
            "python"
        }
        "code" | "code - insiders" | "cursor" | "devenv" | "idea64" | "webstorm64"
        | "pycharm64" | "rider64" | "zed" | "neovim" | "nvim" | "sublime_text" => "editor",
        "chrome" | "google chrome" | "chromium" | "firefox" | "msedge" | "safari" | "arc"
        | "brave" | "msedgewebview2" => "web",
        "java" | "javaw" | "gradle" | "gradlew" | "go" | "gopls" | "dotnet" | "msbuild" | "git"
        | "cmake" | "ninja" | "cl" | "gcc" | "g++" | "clang" | "clang++" | "link" | "swift"
        | "ruby" | "php" | "bash" | "powershell" | "pwsh" | "zsh" | "windowsterminal"
        | "taskfoot" | "taskfoot-gui" => "tools",
        v if v.starts_with("codex-")
            || v.starts_with("claude-")
            || v.starts_with("orca helper") =>
        {
            "ai"
        }
        v if v.starts_with("google chrome helper") || v.starts_with("microsoft edge helper") => {
            "web"
        }
        v if v.starts_with("code helper") || v.starts_with("cursor helper") => "editor",
        _ => return None,
    })
}

#[derive(Default)]
pub struct Monitor {
    #[cfg(windows)]
    native: native::Sampler,
    #[cfg(not(windows))]
    system: Option<System>,
    #[cfg(not(windows))]
    previous: HashMap<(u32, u64, String), u64>,
    #[cfg(not(windows))]
    at: Option<Instant>,
}

impl Monitor {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn read(&mut self, limit: usize) -> Result<Value, String> {
        serde_json::to_value(self.sample(limit)?).map_err(|_| "无法整理本次采样".into())
    }
    #[cfg(windows)]
    pub(super) fn sample(&mut self, limit: usize) -> Result<Snapshot, String> {
        self.native.read(limit)
    }
    #[cfg(not(windows))]
    pub(super) fn sample(&mut self, limit: usize) -> Result<Snapshot, String> {
        if self.system.is_none() {
            self.system = Some(System::new().map_err(|_| "暂时读不到系统使用量")?);
        }
        let sys = self.system.as_mut().unwrap();
        let warm = self
            .at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(8));
        sys.refresh_memory();
        sys.refresh_cpu_usage();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_memory()
                .with_cpu()
                .without_tasks(),
        );
        let cores = sys.cpus().len().max(1) as f32;
        let mut rows = Vec::new();
        let mut fresh = HashMap::new();
        for p in sys.processes().values() {
            let Some(name) = p.name().to_str() else {
                continue;
            };
            if name.len() > 150 {
                continue;
            }
            let Some(group) = category(name) else {
                continue;
            };
            let pid = p.pid().as_u32();
            let started = p.start_time();
            let key = (pid, started, name.to_owned());
            let bytes = p.memory();
            let stable = warm && started != 0 && self.previous.contains_key(&key);
            let delta = if stable {
                self.previous
                    .get(&key)
                    .map(|a| i128::from(bytes) - i128::from(*a))
            } else {
                None
            };
            fresh.insert(key, bytes);
            rows.push(Reading {
                pid,
                parent: p.parent().map(|id| id.as_u32()),
                started,
                name: name.to_string(),
                group,
                bytes,
                delta,
                cpu: stable.then(|| (p.cpu_usage() / cores).clamp(0.0, 100.0)),
            });
        }
        self.at = Some(Instant::now());
        self.previous = fresh;
        rows.sort_unstable_by_key(|p| (std::cmp::Reverse(p.bytes), p.pid));
        let count = rows.len();
        let sum: u128 = rows.iter().map(|p| u128::from(p.bytes)).sum();
        rows.truncate(limit.min(2048));
        Ok(Snapshot {
            rows,
            count,
            sum,
            skipped: 0,
            total: sys.total_memory(),
            used: sys.used_memory(),
            cpu: warm.then(|| sys.global_cpu_usage().clamp(0., 100.)),
            cores: sys.cpus().len(),
        })
    }
}

#[test]
fn classification_does_not_collect_unrelated_names() {
    for (name, want) in [
        ("Codex.exe", "ai"),
        ("Orca Helper (Renderer)", "ai"),
        ("python3.12", "python"),
        ("RUSTC.EXE", "rust"),
        ("node", "node"),
        ("msedgewebview2.exe", "web"),
    ] {
        assert_eq!(category(name), Some(want));
    }
    for name in [
        "notnode.exe",
        "secret.exe",
        "python-project",
        "my-claude-file",
    ] {
        assert_eq!(category(name), None);
    }
}
