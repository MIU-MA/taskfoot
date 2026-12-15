use std::{ffi::OsString, path::PathBuf, time::Duration};
use taskfoot::contracts::{Budget, RunSpec};
use uuid::Uuid;

pub enum Action {
    Help,
    Hook(crate::ledger::Source),
    Connect(bool),
    Version,
    Scan(ScanOptions),
    Review(PathBuf, usize),
    Bill(Uuid),
    Vault,
    Timeline(usize, Option<PathBuf>),
    Manage(Uuid, Manage),
    Run(String, RunSpec, bool),
    History(Uuid, bool),
}

#[derive(PartialEq)]
pub enum Manage {
    Plan,
    Hold(String),
    Restore(String),
}

fn parse_id(s: &std::ffi::OsStr) -> Option<Uuid> {
    let s = s.to_str()?;
    let id = Uuid::parse_str(s).ok()?;
    id.to_string().eq_ignore_ascii_case(s).then_some(id)
}

pub struct ScanOptions {
    pub root: PathBuf,
    pub top: usize,
    pub budget: Budget,
    pub details: bool,
    pub space: bool,
}

fn scan(args: Vec<OsString>) -> Option<(Action, bool)> {
    let mut iter = args.into_iter();
    let (mut root, mut top, mut entries, mut seconds) = (None, None, None, None);
    let (mut deep, mut details, mut space, mut json) = (false, false, false, false);
    while let Some(flag) = iter.next() {
        match flag.to_str()? {
            "--deep" if !deep => deep = true,
            "--details" if !details => details = true,
            "--space" if !space => space = true,
            "--json" if !json => json = true,
            "--root" if root.is_none() => {
                let path = iter.next()?;
                if path.is_empty() || path.to_string_lossy().starts_with("--") {
                    return None;
                }
                root = Some(PathBuf::from(path));
            }
            "--top" if top.is_none() => top = Some(iter.next()?.to_str()?.parse::<usize>().ok()?),
            "--max-entries" if entries.is_none() => {
                entries = Some(iter.next()?.to_str()?.parse::<usize>().ok()?)
            }
            "--max-seconds" if seconds.is_none() => {
                seconds = Some(iter.next()?.to_str()?.parse::<u64>().ok()?)
            }
            _ => return None,
        }
    }
    let preset = if deep {
        Budget::DEEP
    } else {
        Budget::default()
    };
    let max_entries = entries.unwrap_or(preset.max_entries);
    let seconds = seconds.unwrap_or(preset.max_duration.as_secs());
    if !(1..=Budget::DEEP.max_entries).contains(&max_entries)
        || !(1..=Budget::MAX_SECONDS).contains(&seconds)
    {
        return None;
    }
    let budget = Budget {
        max_entries,
        max_duration: Duration::from_secs(seconds),
    };
    Some((
        Action::Scan(ScanOptions {
            root: root?,
            top: top.unwrap_or(10),
            budget,
            details,
            space,
        }),
        json,
    ))
}
pub fn parse(mut args: Vec<OsString>) -> Option<(Action, bool)> {
    let command = args.first()?.to_str()?.to_owned();
    args.remove(0);
    if command == "--help"
        || command == "-h"
        || args.first().is_some_and(|v| v == "--help" || v == "-h")
    {
        return Some((Action::Help, false));
    }
    if matches!(command.as_str(), "--version" | "-V") && args.is_empty() {
        return Some((Action::Version, false));
    }
    if command == "scan" {
        return scan(args);
    }
    if command == "hook" && args.len() == 1 {
        return Some((
            Action::Hook(match args[0].to_str()? {
                "codex" => crate::ledger::Source::Codex,
                "orca" => crate::ledger::Source::Orca,
                _ => return None,
            }),
            false,
        ));
    }
    if command == "connect"
        && args.first().is_some_and(|v| v == "codex")
        && (args.len() == 1 || args.len() == 2 && args[1] == "--install")
    {
        return Some((Action::Connect(args.len() == 2), false));
    }
    if command == "run" {
        let mut iter = args.into_iter();
        let mut label = None;
        let mut cargo_target = false;
        loop {
            match iter.next()?.to_str()? {
                "--" => break,
                "--cargo-target" if !cargo_target => cargo_target = true,
                "--label" if label.is_none() => {
                    let text = iter.next()?.into_string().ok()?;
                    if text.trim().is_empty()
                        || text.starts_with("--")
                        || text.len() > 256
                        || text.contains(['\\', '/', ':'])
                        || text.chars().any(char::is_control)
                    {
                        return None;
                    }
                    label = Some(text);
                }
                _ => return None,
            }
        }
        let exe = iter.next()?;
        if exe.is_empty() {
            return None;
        }
        return Some((
            Action::Run(
                label.unwrap_or_else(|| "未命名".into()),
                RunSpec {
                    run_id: Uuid::new_v4(),
                    exe,
                    args: iter.collect(),
                },
                cargo_target,
            ),
            false,
        ));
    }
    let json = args.iter().any(|a| a == "--json");
    if json {
        args.remove(args.iter().position(|a| a == "--json")?);
    }
    let action = match command.as_str() {
        "history" | "dashboard" => {
            let mut it = args.into_iter();
            let (mut out, mut limit) = (None, None);
            while let Some(key) = it.next() {
                let value = it.next()?;
                if value.is_empty() || value.to_string_lossy().starts_with("--") {
                    return None;
                }
                match key.to_str()? {
                    "--limit" if limit.is_none() => {
                        limit = Some(value.to_str()?.parse::<usize>().ok()?)
                    }
                    "--out" if command == "dashboard" && out.is_none() => {
                        out = Some(PathBuf::from(value))
                    }
                    _ => return None,
                }
            }
            let count = limit.unwrap_or(if out.is_some() { 100 } else { 30 });
            if !(1..=500).contains(&count) || command == "dashboard" && out.is_none() {
                return None;
            }
            Action::Timeline(count, out)
        }
        "review" if args.len() == 2 || args.len() == 4 => {
            let mut it = args.into_iter();
            let (mut root, mut top) = (None, None);
            while let Some(k) = it.next() {
                let value = it.next()?;
                if value.is_empty() || value.to_string_lossy().starts_with("--") {
                    return None;
                }
                match k.to_str()? {
                    "--root" if root.is_none() => root = Some(PathBuf::from(value)),
                    "--top" if top.is_none() => top = Some(value.to_str()?.parse::<usize>().ok()?),
                    _ => return None,
                }
            }
            let n = top.unwrap_or(10);
            if !(1..=128).contains(&n) {
                return None;
            }
            Action::Review(root?, n)
        }
        "vault" if args.is_empty() => Action::Vault,
        "bill" if args.len() == 1 => Action::Bill(parse_id(&args[0])?),
        "plan" if args.len() == 1 => Action::Manage(parse_id(&args[0])?, Manage::Plan),
        "quarantine" | "restore" if args.len() == 3 && args[1] == "--confirm" => {
            let id = parse_id(&args[0])?;
            let token = args[2].to_str()?.to_owned();
            if token.len() != 24 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            Action::Manage(
                id,
                if command == "quarantine" {
                    Manage::Hold(token)
                } else {
                    Manage::Restore(token)
                },
            )
        }
        "show" | "verify" if args.len() == 1 => {
            let id = parse_id(&args[0])?;
            Action::History(id, command == "verify")
        }
        _ => return None,
    };
    Some((action, json))
}
