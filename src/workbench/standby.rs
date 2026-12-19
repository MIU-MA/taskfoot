//! Release only an unchanged, read-only overview after a long minimize.
//! No page content, launch parameters or file selection is serialized.
//! A missing, late, or stale UI answer leaves the existing view in place.
use super::{Notice, startup, wakeup::Wakeup};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    platform::run_return::EventLoopExtRunReturn,
    window::Window,
};
use uuid::Uuid;

const HANDSHAKE: Duration = Duration::from_secs(2);
const DELAY: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) enum Gate {
    #[default]
    Off,
    // A controller that has seen a GPU failure may still work. Keep it
    // suspended on minimize instead of starting another graphics process.
    Retain,
    Asked {
        token: Uuid,
        until: Instant,
    },
    Ready {
        theme: &'static str,
        until: Instant,
    },
}

#[derive(Debug, PartialEq)]
pub(super) enum Decision {
    Wait,
    Suspend,
    Release(&'static str),
}

impl Gate {
    pub fn can_ask(state: &Value) -> bool {
        state["page"] == "live"
            && state["check"] != true
            && state["entry"].is_null()
            && state["path"].is_null()
            && state["run"].is_null()
    }

    pub fn retain_after_fault(&mut self) -> bool {
        if matches!(self, Self::Retain) {
            return false;
        }
        *self = Self::Retain;
        true
    }

    pub fn offer(&mut self, now: Instant) -> Option<Uuid> {
        if matches!(self, Self::Retain) {
            return None;
        }
        let token = Uuid::new_v4();
        *self = Self::Asked {
            token,
            until: now + HANDSHAKE,
        };
        Some(token)
    }

    pub fn schedule(&mut self, timer: &Wakeup) -> bool {
        let until = match self {
            Self::Off | Self::Retain => return true,
            Self::Asked { until, .. } | Self::Ready { until, .. } => *until,
        };
        if timer.schedule(Some(until)) {
            true
        } else {
            *self = Self::Off;
            false
        }
    }

    pub fn clear(&mut self, timer: &Wakeup) {
        if matches!(self, Self::Asked { .. } | Self::Ready { .. }) {
            timer.schedule(None);
            *self = Self::Off;
        }
    }

    pub fn asked(&self) -> bool {
        matches!(self, Self::Asked { .. })
    }

    pub fn answer(&mut self, value: &Value, now: Instant) -> bool {
        let Self::Asked { token, until } = *self else {
            return false;
        };
        if value["token"]
            .as_str()
            .and_then(|v| Uuid::parse_str(v).ok())
            != Some(token)
        {
            return false;
        }
        let theme = match value["theme"].as_str() {
            Some("auto") => Some("auto"),
            Some("light") => Some("light"),
            Some("dark") => Some("dark"),
            _ => None,
        };
        *self = match theme {
            Some(theme) if now < until && value["empty"] == true => Self::Ready {
                theme,
                until: now + DELAY,
            },
            _ => Self::Off,
        };
        true
    }

    pub fn poll(&mut self, now: Instant) -> Decision {
        let outcome = match *self {
            Self::Asked { until, .. } if now >= until => Decision::Suspend,
            Self::Ready { theme, until } if now >= until => Decision::Release(theme),
            _ => return Decision::Wait,
        };
        *self = Self::Off;
        outcome
    }
}

pub(super) fn fresh(theme: &'static str) -> Value {
    let mut state = startup(&["--full".into()]).unwrap();
    state["theme"] = json!(theme);
    state["standby"] = json!(true);
    state
}

// No WebView, sampling thread, timer or saved command in this loop. The
// original window still belongs to the user and can be closed while parked.
pub(super) fn wait_for_restore(events: &mut EventLoop<Notice>, window: &Window) -> bool {
    if !window.is_minimized() {
        return true;
    }
    window.set_title("TaskFoot · 已暂停实时总览");
    let mut restore = false;
    events.run_return(|event, _, flow| {
        *flow = ControlFlow::Wait;
        if matches!(
            event,
            Event::WindowEvent {
                event: WindowEvent::CloseRequested | WindowEvent::Destroyed,
                ..
            }
        ) {
            *flow = ControlFlow::Exit;
        } else if !matches!(event, Event::LoopDestroyed) && !window.is_minimized() {
            restore = true;
            *flow = ControlFlow::Exit;
        }
    });
    restore
}

#[cfg(test)]
mod tests {
    use super::*;
    fn yes(token: Uuid) -> Value {
        json!({"empty":true,"theme":"dark","token":token})
    }

    #[test]
    fn only_the_current_minimize_can_release_an_idle_view() {
        let start = Instant::now();
        let mut gate = Gate::default();
        let old = gate.offer(start).unwrap();
        let now = gate.offer(start).unwrap();
        assert!(!gate.answer(&yes(old), start));
        assert!(gate.answer(&yes(now), start));
        assert_eq!(
            gate.poll(start + DELAY - Duration::from_millis(1)),
            Decision::Wait
        );
        assert_eq!(gate.poll(start + DELAY), Decision::Release("dark"));
        assert_eq!(gate.poll(start + DELAY), Decision::Wait);
        assert!(!gate.answer(&yes(now), start));
    }

    #[test]
    fn refuse_unconfirmed_pages_and_late_replies() {
        let now = Instant::now();
        let mut gate = Gate::default();
        gate.offer(now).unwrap();
        assert_eq!(gate.poll(now + HANDSHAKE), Decision::Suspend);
        let token = gate.offer(now).unwrap();
        assert!(gate.answer(&yes(token), now + HANDSHAKE));
        assert_eq!(gate.poll(now + DELAY * 2), Decision::Wait);
        for (k, v) in [
            ("theme", json!("unrecognised")),
            ("empty", json!(false)),
            ("empty", json!("true")),
        ] {
            let mut answer = yes(gate.offer(now).unwrap());
            answer[k] = v;
            assert!(gate.answer(&answer, now));
            assert_eq!(gate.poll(now + DELAY), Decision::Wait);
        }
    }

    #[test]
    fn graphics_failure_blocks_new_and_pending_reloads_for_this_view() {
        let now = Instant::now();
        let mut before = Gate::default();
        assert!(before.retain_after_fault());
        assert!(before.offer(now).is_none());
        for answered in [false, true] {
            let mut gate = Gate::default();
            let token = gate.offer(now).unwrap();
            if answered {
                assert!(gate.answer(&yes(token), now));
            }
            assert!(gate.retain_after_fault());
            assert!(!gate.retain_after_fault());
            assert!(!gate.answer(&yes(token), now));
            assert_eq!(gate.poll(now + DELAY), Decision::Wait);
            assert!(gate.offer(now + DELAY).is_none());
        }
        // An explicit switch creates a new controller with its own gate.
        assert!(Gate::default().offer(now).is_some());
    }

    #[test]
    fn recreated_view_cannot_replay_an_operation() {
        let boot = fresh("light");
        assert!(Gate::can_ask(&boot));
        assert!(boot["lite"] != true);
        for field in ["run", "entry", "path", "command", "tray", "check"] {
            assert!(boot[field].is_null());
        }
        for original in [
            json!({"page":"disk"}),
            json!({"page":"live","entry":"launch"}),
            json!({"page":"live","check":true}),
            json!({"page":"live","path":"project"}),
        ] {
            assert!(!Gate::can_ask(&original));
        }
    }
}
