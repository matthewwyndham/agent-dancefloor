//! Finds live sessions. `~/.claude/sessions/<pid>.json` is the registry every
//! running Claude Code process maintains; a file outlives its process, so each
//! entry is confirmed against `ps` before it is reported.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::model::{ClientKind, ProcStat, Session, Status, SESSIONS_MAX};

#[derive(Debug, Deserialize)]
struct SessionFile {
    pid: u32,
    #[serde(rename = "sessionId")]
    session_id: String,
    cwd: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    entrypoint: Option<String>,
    #[serde(default, rename = "startedAt")]
    started_at: Option<i64>,
    #[serde(default, rename = "statusUpdatedAt")]
    status_updated_at: Option<i64>,
}

pub fn claude_home() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("HOME is not set")?;
    Ok(PathBuf::from(home).join(".claude"))
}

/// Read the registry and return only sessions whose process is still alive.
pub fn scan(claude_home: &Path) -> Result<Vec<Session>> {
    let dir = claude_home.join("sessions");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        // No sessions directory at all is a normal state, not a failure: it just
        // means Claude Code has never run as this user.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err).context(format!("read {}", dir.display())),
    };

    let mut files: Vec<SessionFile> = Vec::new();
    for entry in entries.take(SESSIONS_MAX * 4) {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        // A session mid-write yields a partial file. Skip it; the next refresh
        // picks it up.
        if let Ok(parsed) = serde_json::from_str::<SessionFile>(&text) {
            files.push(parsed);
        }
        if files.len() >= SESSIONS_MAX {
            break;
        }
    }

    let pids: Vec<u32> = files.iter().map(|f| f.pid).collect();
    let alive = probe_processes(&pids);

    let mut sessions = Vec::new();
    for file in files {
        let Some(stat) = alive.get(&file.pid) else {
            continue;
        };
        sessions.push(Session {
            client: ClientKind::Claude,
            pid: file.pid,
            session_id: file.session_id,
            cwd: PathBuf::from(file.cwd),
            name: file.name.unwrap_or_default(),
            status: Status::parse(file.status.as_deref().unwrap_or("")),
            version: file.version.unwrap_or_default(),
            kind: file.kind.unwrap_or_default(),
            entrypoint: file.entrypoint.unwrap_or_default(),
            started_at_ms: file.started_at.unwrap_or(0),
            status_updated_at_ms: file.status_updated_at.unwrap_or(0),
            proc: Some(stat.clone()),
            // Both are filled in by the refresh, which knows the settings path
            // and the transcript.
            configured_model: None,
            detail: Default::default(),
        });
    }
    Ok(sessions)
}

/// One `ps` call for every candidate pid. Returns an entry only for pids that
/// are alive AND still running `claude`, which is what rules out a registry file
/// left behind by a crash whose pid the OS has since handed to something else.
fn probe_processes(pids: &[u32]) -> HashMap<u32, ProcStat> {
    if pids.is_empty() {
        return HashMap::new();
    }

    let list = pids
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");

    // `ps` exits non-zero when no pid matches, which is an ordinary outcome here.
    let Ok(result) = Command::new("ps")
        .args(["-o", "pid=,rss=,pcpu=,comm=", "-p", &list])
        .output()
    else {
        return HashMap::new();
    };

    let text = String::from_utf8_lossy(&result.stdout);
    text.lines().filter_map(parse_claude_ps_line).collect()
}

/// Reads one `pid rss pcpu comm` line from `ps`. Returns the pid and its stats
/// only when the program is `claude`.
fn parse_claude_ps_line(line: &str) -> Option<(u32, ProcStat)> {
    let (pid, rest) = next_field(line)?;
    let (rss, rest) = next_field(rest)?;
    let (cpu, rest) = next_field(rest)?;
    // The program path can hold spaces, as the desktop app's install under
    // "Application Support" does, so it runs to the end of the line.
    let comm = rest.trim();
    let basename = comm.rsplit('/').next().unwrap_or(comm);
    if basename != "claude" {
        return None;
    }
    Some((
        pid.parse().ok()?,
        ProcStat {
            rss_kib: rss.parse().ok()?,
            cpu_percent: cpu.parse().ok()?,
        },
    ))
}

/// Splits the first whitespace-separated field off `text`.
fn next_field(text: &str) -> Option<(&str, &str)> {
    text.trim_start().split_once(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pid_of(line: &str) -> Option<u32> {
        parse_claude_ps_line(line).map(|(pid, _)| pid)
    }

    #[test]
    fn a_terminal_claude_is_found() {
        let (pid, stat) =
            parse_claude_ps_line("  4242 123456   3.5 /Users/me/.local/bin/claude").unwrap();
        assert_eq!(pid, 4242);
        assert_eq!(stat.rss_kib, 123_456);
        assert!((stat.cpu_percent - 3.5).abs() < 1e-9);
    }

    /// The desktop app installs `claude` under "Application Support", so the
    /// program path holds spaces.
    #[test]
    fn a_desktop_app_claude_is_found() {
        let line = "  9001  2048   0.0 /Users/me/Library/Application Support/Claude/claude-code/2.1.0/claude.app/Contents/MacOS/claude";
        assert_eq!(pid_of(line), Some(9001));
    }

    #[test]
    fn other_programs_are_not_claude() {
        assert_eq!(pid_of("  77  512   0.1 /usr/local/bin/node"), None);
        assert_eq!(
            pid_of("  78  512   0.1 /Applications/Claude.app/Contents/Frameworks/Claude Helper.app/Contents/MacOS/Claude Helper"),
            None
        );
    }
}
