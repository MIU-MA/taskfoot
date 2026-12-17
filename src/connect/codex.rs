use super::{Mode, Project};
use crate::{failure, ledger};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};
use std::{fmt, io, path::Path};
use uuid::Uuid;

const EVENTS: [(&str, u64); 3] = [("UserPromptSubmit", 8), ("Stop", 45), ("Interrupt", 3)];

/// On the Windows PowerShell host a quoted executable on its own is a string.
/// Use PowerShell's call operator and a literal. Exclude ambiguous characters
/// including smart quotes. A plain ASCII path also works on older cmd hosts.
fn commands(path: &Path) -> io::Result<(String, String)> {
    let path = path
        .to_str()
        .filter(|s| {
            crate::contracts::safe_display(s)
                && !s.contains([
                    '%', '!', '"', '$', '\x60', '^', ';', '|', '<', '>', '‘', '’', '“', '”',
                ])
        })
        .ok_or_else(ledger::invalid)?;
    let bare = path
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b":\\/_-.".contains(&c));
    let current = if bare {
        format!("{path} hook codex")
    } else {
        format!("& '{}' hook codex", path.replace('\'', "''"))
    };
    let old = if path
        .chars()
        .any(|c| c.is_whitespace() || "&()'".contains(c))
    {
        format!("\"{path}\" hook codex")
    } else {
        format!("{path} hook codex")
    };
    Ok((current, old))
}

fn group(command: &str, timeout: u64) -> Value {
    json!({"hooks":[{"type":"command","command":command,"timeout":timeout}]})
}
fn template(command: &str) -> Value {
    let mut hooks = json!({});
    for (event, timeout) in EVENTS {
        hooks[event] = json!([group(command, timeout)]);
    }
    json!({"hooks":hooks})
}

// Reject duplicate keys, even in a nested third-party handler. A normal Value
// deserialization silently discards one of them. Avoid rounding another
// plugin's large or fractional numbers during serialization, too.
struct Checked(Value);
impl<'de> Deserialize<'de> for Checked {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Strict;
        impl<'de> Visitor<'de> for Strict {
            type Value = Checked;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("lossless hook configuration")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Checked, E> {
                Ok(Checked(v.into()))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Checked, E> {
                Ok(Checked(v.into()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Checked, E> {
                Ok(Checked(v.into()))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Checked, E> {
                Ok(Checked(v.into()))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Checked, E> {
                Ok(Checked(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Checked, A::Error> {
                let mut values = Vec::new();
                while let Some(Checked(v)) = seq.next_element()? {
                    values.push(v);
                }
                Ok(Checked(Value::Array(values)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Checked, A::Error> {
                let mut values = serde_json::Map::new();
                while let Some((k, Checked(v))) = map.next_entry::<String, Checked>()? {
                    if values.insert(k, v).is_some() {
                        return Err(de::Error::custom("duplicate key"));
                    }
                }
                Ok(Checked(Value::Object(values)))
            }
        }
        deserializer.deserialize_any(Strict)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    Missing,
    Other,
    Partial,
    Ready,
    Previous,
    Conflict,
    Unsafe,
}

struct Plan {
    state: State,
    data: Value,
}
fn plan(original: Option<&[u8]>, current: &str, old: &str, remove: bool) -> io::Result<Plan> {
    let Some(bytes) = original else {
        return Ok(Plan {
            state: State::Missing,
            data: template(current),
        });
    };
    let Checked(mut config) =
        serde_json::from_slice::<Checked>(bytes).map_err(|_| ledger::invalid())?;
    let obj = config.as_object_mut().ok_or_else(ledger::invalid)?;
    let hooks = obj
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(ledger::invalid)?;
    let (mut found, mut previous, mut conflict) = (0, false, false);
    for (event, timeout) in EVENTS {
        let entries = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(ledger::invalid)?;
        let mut own = None;
        let current_group = group(current, timeout);
        for (i, entry) in entries.iter().enumerate() {
            let list = entry
                .get("hooks")
                .and_then(Value::as_array)
                .ok_or_else(ledger::invalid)?;
            if entry == &current_group || entry == &group(old, timeout) {
                if own.replace(i).is_some() {
                    conflict = true;
                }
                previous |= entry != &current_group;
            } else {
                for handler in list {
                    if !handler.is_object() {
                        return Err(ledger::invalid());
                    }
                    for key in ["command", "commandWindows", "command_windows"] {
                        if let Some(cmd) = handler.get(key).and_then(Value::as_str) {
                            let lower = cmd.to_ascii_lowercase();
                            if lower.contains("taskfoot") || lower.contains("hook codex") {
                                conflict = true;
                            }
                        }
                    }
                }
            }
        }
        match own {
            Some(i) => {
                found += 1;
                if remove {
                    entries.remove(i);
                } else {
                    entries[i] = current_group;
                }
            }
            None if !remove => entries.push(current_group),
            _ => {}
        }
        if entries.is_empty() {
            hooks.remove(event);
        }
    }
    let state = if conflict {
        State::Conflict
    } else if previous {
        State::Previous
    } else {
        match found {
            0 => State::Other,
            3 => State::Ready,
            _ => State::Partial,
        }
    };
    Ok(Plan {
        state,
        data: config,
    })
}

pub(super) fn state(project: &Project) -> State {
    (|| -> io::Result<State> {
        let (current, old) = commands(&std::env::current_exe()?)?;
        Ok(plan(project.read()?.as_deref(), &current, &old, false)?.state)
    })()
    .unwrap_or(State::Unsafe)
}

pub(super) fn configure(project: &Project, mode: Mode) -> i32 {
    let Ok((current, old)) = std::env::current_exe().and_then(|e| commands(&e)) else {
        return failure(
            false,
            2,
            "unsupported_path",
            "请将程序放在不含 shell 特殊字符的固定路径。",
        );
    };
    if mode == Mode::Preview {
        println!(
            "{}",
            serde_json::to_string_pretty(&template(&current)).unwrap()
        );
        return 0;
    }
    let remove = mode == Mode::Disable;
    let Ok((original, plan)) = project.read().and_then(|original| {
        let plan = plan(original.as_deref(), &current, &old, remove)?;
        Ok((original, plan))
    }) else {
        return failure(
            false,
            3,
            "config_preserved",
            "配置不可安全读取或解析。已保留原件，请检查 .codex/hooks.json。",
        );
    };
    match plan.state {
        State::Conflict | State::Unsafe => {
            return failure(
                false,
                3,
                "config_conflict",
                "检测到重复、自定义或指向其他程序的 TaskFoot 钩子。请先用 /hooks 复核，未修改配置。",
            );
        }
        State::Ready if !remove => {
            println!("当前项目已有三项匹配的定义，未改动文件。请用 /hooks 查看信任状态。");
            return 0;
        }
        State::Other | State::Missing if remove => {
            println!("当前项目没有可停用的 TaskFoot 定义，未改动文件。");
            return 0;
        }
        state if mode == Mode::Install && state != State::Missing => {
            return failure(
                false,
                3,
                "config_preserved",
                "已有配置，未覆盖。检查配置后可用 taskfoot connect codex --merge 保留原件并合并。",
            );
        }
        _ => (),
    }
    let backup = format!("hooks.taskfoot-{}.bak", Uuid::new_v4());
    let mut data = serde_json::to_vec_pretty(&plan.data).unwrap();
    data.push(b'\n');
    if project
        .publish(original.as_deref(), &data, &backup)
        .is_err()
    {
        if original.is_some() {
            eprintln!("若发布期间发生冲突，请核对 .codex/{backup} 和 hooks.json。");
        }
        return failure(
            false,
            3,
            "publish_failed",
            "配置发布失败，请检查文件权限、占用和已有内容。未强制覆盖。",
        );
    }
    if remove {
        println!(
            "已移除当前项目的 TaskFoot 钩子定义。请重新打开 Codex，其他来源可在 /hooks 核对。"
        );
    } else {
        println!(
            "已写入当前项目的 .codex/hooks.json。请在可信项目重新打开 Codex，用 /hooks 核对并信任三项定义。"
        );
    }
    if original.is_some() {
        println!("原件保留在 .codex/{backup}，请勿提交含本机路径的配置或备份。");
    }
    0
}
