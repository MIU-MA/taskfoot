use std::{ffi::OsString, path::PathBuf, time::Duration};
use taskfoot::contracts::{Budget, RunSpec};
use uuid::Uuid;

pub enum Action {
    Help,
    Guard(crate::guard::Action),
    Hook(crate::ledger::Source, bool),
    Connect(crate::connect::Mode),
    Version,
    Scan(ScanOptions),
    Space(crate::space::Scope, bool),
    Review(PathBuf, usize),
    Worktrees(Option<PathBuf>),
    Locations(LocationOptions),
    Baseline(PathBuf, usize, bool),
    Baselines(PathBuf, usize),
    Changes(PathBuf, Reference),
    Bill(Uuid),
    Trace(Uuid, bool, Option<usize>),
    Audit(Option<Uuid>, usize),
    Vault,
    Timeline(usize, Option<PathBuf>),
    Manage(Uuid, Manage),
    Run(String, RunSpec, RunOptions),
    History(Uuid, bool),
}

#[derive(Default)]
pub struct RunOptions {
    pub guard: crate::guard::Options,
    pub cargo_target: bool,
    pub brief: bool,
    pub watch: Option<u64>,
}

#[derive(PartialEq)]
pub enum Manage {
    Plan,
    Hold(String),
    Restore(String),
}

use taskfoot::contracts::parse_id;

#[derive(Clone, Copy)]
pub enum Reference {
    Latest,
    Id(Uuid),
}

pub struct LocationOptions {
    pub root: PathBuf,
    pub top: usize,
    pub seconds: u64,
    pub out: Option<PathBuf>,
    pub by_allocated: bool,
    pub since: Option<Reference>,
}

pub struct ScanOptions {
    pub root: PathBuf,
    pub out: Option<PathBuf>,
    pub top: usize,
    pub budget: Budget,
    pub details: bool,
    pub brief: bool,
    pub space: bool,
    pub by_allocated: bool,
}

fn scan(args: Vec<OsString>) -> Option<(Action, bool)> {
    let mut iter = args.into_iter();
    let (mut root, mut top, mut entries, mut seconds) = (None, None, None, None);
    let (mut deep, mut details, mut space, mut json) = (false, false, false, false);
    let mut by_allocated = false;
    let mut brief = false;
    let mut out = None;
    while let Some(flag) = iter.next() {
        match flag.to_str()? {
            "--deep" if !deep => deep = true,
            "--brief" if !brief => brief = true,
            "--details" if !details => details = true,
            "--space" if !space => space = true,
            "--by-allocated" if !by_allocated => by_allocated = true,
            "--json" if !json => json = true,
            "--out" if out.is_none() => {
                let path = iter.next()?;
                if path.is_empty() || path.to_string_lossy().starts_with("--") {
                    return None;
                }
                out = Some(PathBuf::from(path));
            }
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
    let space = space || brief;
    if brief && (json || details || out.is_some() || top.is_some_and(|n| n > 128))
        || by_allocated && !space
        || out.is_some() && (!space || !(1..=128).contains(&top.unwrap_or(10)))
        || !(1..=Budget::DEEP.max_entries).contains(&max_entries)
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
            out,
            top: top.unwrap_or(if brief { 5 } else { 10 }),
            budget,
            details,
            brief,
            space,
            by_allocated,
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
    if command == "hook" && args.len() == 2 && args[0] == "orca" && args[1] == "--bound" {
        return Some((Action::Hook(crate::ledger::Source::Orca, true), false));
    }
    if command == "hook" && args.len() == 1 {
        return Some((
            Action::Hook(
                match args[0].to_str()? {
                    "codex" => crate::ledger::Source::Codex,
                    "orca" => crate::ledger::Source::Orca,
                    _ => return None,
                },
                false,
            ),
            false,
        ));
    }
    if command == "connect" {
        return crate::connect::parse(&args).map(|(mode, json)| (Action::Connect(mode), json));
    }
    if command == "run" {
        let mut iter = args.into_iter();
        let mut label = None;
        let mut options = RunOptions::default();
        loop {
            match iter.next()?.to_str()? {
                "--" => break,
                "--cargo-target" if !options.cargo_target => options.cargo_target = true,
                "--brief" if !options.brief => options.brief = true,
                "--watch" if options.watch.is_none() => {
                    let value = iter.next()?.into_string().ok()?;
                    let seconds = value.parse::<u64>().ok()?;
                    if !value.bytes().all(|c| c.is_ascii_digit())
                        || !(seconds == 0 || (2..=3600).contains(&seconds))
                    {
                        return None;
                    }
                    options.watch = Some(seconds);
                }
                "--label" if label.is_none() => {
                    let text = iter.next()?.into_string().ok()?;
                    if text.trim().is_empty()
                        || text.starts_with("--")
                        || text.len() > 256
                        || text.contains(['\\', '/', ':'])
                        || !taskfoot::contracts::safe_display(&text)
                    {
                        return None;
                    }
                    label = Some(text);
                }
                field => options.guard.parse_field(field, &mut iter)?,
            }
        }
        if options.cargo_target && options.guard.reuse_cargo {
            return None;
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
                options,
            ),
            false,
        ));
    }
    let json = args.iter().any(|a| a == "--json");
    if json {
        args.remove(args.iter().position(|a| a == "--json")?);
    }
    let action = match command.as_str() {
        "guard" => Action::Guard(crate::guard::parse(args)?),
        "space" => {
            if args.as_slice() == [std::ffi::OsStr::new("--today")] {
                return Some((Action::Space(crate::space::Scope::Today, false), json));
            }
            let mut args = args.into_iter();
            let mut scope = None;
            let mut save = true;
            while let Some(flag) = args.next() {
                match flag.to_str()? {
                    "--discover" if scope.is_none() => scope = Some(crate::space::Scope::Discover),
                    "--read-only" if save => save = false,
                    "--root" if scope.is_none() => {
                        let root = args.next()?;
                        if root.is_empty() || root.to_string_lossy().starts_with("--") {
                            return None;
                        }
                        scope = Some(crate::space::Scope::Folder(root.into()));
                    }
                    _ => return None,
                }
            }
            Action::Space(scope.unwrap_or(crate::space::Scope::Drives), save)
        }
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
        "review" | "baseline" | "baselines" | "changes" => {
            let mut it = args.into_iter();
            let (mut root, mut top) = (None, None);
            let mut since = None;
            let mut out = None;
            let mut space = false;
            let mut by_allocated = false;
            let mut seconds = None;
            while let Some(k) = it.next() {
                if k == "--space" && !space && command == "review" {
                    space = true;
                    continue;
                }
                if k == "--by-allocated"
                    && !by_allocated
                    && matches!(command.as_str(), "review" | "baseline")
                {
                    by_allocated = true;
                    continue;
                }
                let value = it.next()?;
                if value.is_empty() || value.to_string_lossy().starts_with("--") {
                    return None;
                }
                match k.to_str()? {
                    "--root" if root.is_none() => root = Some(PathBuf::from(value)),
                    "--since"
                        if since.is_none() && matches!(command.as_str(), "changes" | "review") =>
                    {
                        since = Some(if value == "latest" {
                            Reference::Latest
                        } else {
                            Reference::Id(parse_id(&value)?)
                        })
                    }
                    "--out" if out.is_none() && command == "review" => {
                        out = Some(PathBuf::from(value))
                    }
                    "--probe-seconds" if seconds.is_none() => {
                        seconds = Some(value.to_str()?.parse::<u64>().ok()?)
                    }
                    "--top" if top.is_none() => top = Some(value.to_str()?.parse::<usize>().ok()?),
                    _ => return None,
                }
            }
            let n = top.unwrap_or(10);
            if !(1..=128).contains(&n) {
                return None;
            }
            if (command == "review" && !space && (out.is_some() || by_allocated || since.is_some()))
                || seconds.is_some_and(|s| !space || !(1..=30).contains(&s))
            {
                return None;
            }
            match command.as_str() {
                "baseline" => Action::Baseline(root?, n, by_allocated),
                "baselines" => Action::Baselines(root?, n),
                "changes" if top.is_none() => Action::Changes(root?, since?),
                "changes" => return None,
                _ if space => Action::Locations(LocationOptions {
                    root: root?,
                    top: n,
                    seconds: seconds.unwrap_or(5),
                    out,
                    by_allocated,
                    since,
                }),
                _ => Action::Review(root?, n),
            }
        }
        "worktrees" => {
            let mut it = args.into_iter();
            let mut root = None;
            while let Some(k) = it.next() {
                if k != "--root" || root.is_some() {
                    return None;
                }
                let value = it.next()?;
                if value.is_empty() || value.to_string_lossy().starts_with("--") {
                    return None;
                }
                root = Some(PathBuf::from(value));
            }
            Action::Worktrees(root)
        }
        "vault" if args.is_empty() => Action::Vault,
        "bill" if args.len() == 1 => Action::Bill(parse_id(&args[0])?),
        "trace" => {
            let mut options = args.iter();
            let id = parse_id(options.next()?)?;
            let mut now = false;
            let mut top = None;
            while let Some(flag) = options.next() {
                match flag.to_str()? {
                    "--now" if !now => now = true,
                    "--top" if top.is_none() => {
                        let value = options.next()?.to_str()?;
                        if !value.bytes().all(|v| v.is_ascii_digit()) {
                            return None;
                        }
                        let limit = value.parse::<usize>().ok()?;
                        if !(1..=128).contains(&limit) {
                            return None;
                        }
                        top = Some(limit);
                    }
                    _ => return None,
                }
            }
            if top.is_some() && !now {
                return None;
            }
            Action::Trace(id, now, top)
        }
        "audit" if args.is_empty() => Action::Audit(None, 10),
        "audit" if args.len() == 1 => Action::Audit(Some(parse_id(&args[0])?), 0),
        "audit" if args.len() == 2 && args[0] == "--top" => {
            let top = args[1].to_str()?.parse::<usize>().ok()?;
            if !(1..=128).contains(&top) {
                return None;
            }
            Action::Audit(None, top)
        }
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
        "show" | "verify" | "recheck" if args.len() == 1 => {
            let id = parse_id(&args[0])?;
            Action::History(id, matches!(command.as_str(), "verify" | "recheck"))
        }
        _ => return None,
    };
    Some((action, json))
}
