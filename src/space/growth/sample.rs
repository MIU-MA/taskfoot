use super::*;

pub(super) fn local_root() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn profile(local: &Path) -> Option<PathBuf> {
    // A test/portable profile must not fall through to the real user's home.
    let root = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    (root.is_absolute() && root.join(r"AppData\Local") == local).then_some(root)
}

// Inside a wrapped terminal TEMP is already a run directory. In that case
// the event ledger still measures the user's normal Windows temp location.
pub(in crate::space) fn discovery_temp(local: &Path) -> PathBuf {
    let current = std::env::temp_dir();
    if current.starts_with(local.join("TaskFoot")) {
        local.join("Temp")
    } else {
        current
    }
}

pub(super) fn temporary_root() -> Option<PathBuf> {
    let local = local_root()?;
    let path = discovery_temp(&local);
    Some(if path.starts_with(&local) || profile(&local).is_some() {
        path
    } else {
        local.join("Temp")
    })
}

// Sources for sampling and for explicit "locate" share this allowlist.
// No text from the journal is ever appended to a filesystem path.
pub(super) fn known_path(area: Area, local: &Path, temp: Option<&Path>) -> Option<PathBuf> {
    Some(match area {
        Area::Docker => local.join(r"Docker\wsl"),
        Area::Claude => local.join("Claude-3p"),
        Area::DockerUpdate => temp?.join("DockerDesktopUpdates"),
        Area::CodeUpdate => temp?.join("vscode-stable-user-x64"),
        Area::Node => temp?.join("node-compile-cache"),
        Area::Codex => profile(local)?.join(r".codex\sessions"),
        Area::OrcaLogs => profile(local)?.join(r"AppData\Roaming\orca\logs"),
        Area::Pip => local.join(r"pip\Cache"),
        Area::Npm => local.join("npm-cache"),
        Area::Review | Area::Build | Area::Dependencies => return None,
    })
}

struct Walk<'a> {
    local: PathBuf,
    progress: &'a Progress,
    until: Instant,
    entries: usize,
    quick: bool,
    sample: Sample,
}
impl Walk<'_> {
    fn remaining(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }
    fn measure(&mut self, area: Area, path: &Path, expected: Option<DirectoryId>) {
        if self
            .sample
            .rows
            .iter()
            .any(|r| r.area == area && !area.temporary())
        {
            return;
        }
        if self.remaining().is_zero() || self.entries == 0 || self.progress.cancelled() {
            self.sample.limited = true;
            return;
        }
        let Some(drive) = folders::drive(path) else {
            return;
        };
        let id = match disk::outside_state(path, &self.local) {
            Ok(id) => id,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            Err(_) => {
                self.sample.limited = true;
                return;
            }
        };
        if expected.is_some_and(|wanted| wanted != id) {
            self.sample.limited = true;
            return;
        }
        if self.sample.rows.iter().any(|r| r.id == id) {
            return;
        }
        let budget = Budget {
            max_entries: self.entries.min(if self.quick { 6000 } else { 40_000 }),
            max_duration: self.remaining().min(if self.quick {
                Duration::from_millis(95)
            } else {
                Duration::from_millis(900)
            }),
        };
        let Ok(s) = discovery::measure(path, budget, self.progress) else {
            self.sample.limited = true;
            return;
        };
        self.entries = self.entries.saturating_sub(s.entries_seen);
        if s.root_id != id || disk::outside_state(path, &self.local).ok() != Some(id) {
            self.sample.limited = true;
            return;
        }
        let complete = s.complete && s.allocated_bytes.is_some();
        self.sample.limited |= !complete;
        self.sample.rows.push(Reading {
            area,
            id,
            drive,
            name: if area.temporary() {
                path.file_name().and_then(|n| n.to_str()).map(fingerprint)
            } else {
                None
            },
            complete,
            bytes: s.known_bytes,
            logical: s.logical_bytes,
            shared: s.shared,
            protected: s.protected_bytes > 0,
        })
    }
    fn copies(&mut self, temp: &Path) {
        let limit = self.remaining().min(Duration::from_millis(60));
        let Ok(mut listing) =
            discovery::list_bounded(temp, self.progress, HashSet::new(), true, limit)
        else {
            self.sample.limited = true;
            return;
        };
        if Some(listing.parent) != self.sample.temp {
            self.sample.limited = true;
            return;
        }
        self.sample.limited |= listing.truncated;
        listing.children.retain(|c| development_copy(&c.name));
        listing
            .children
            .sort_unstable_by_key(|c| std::cmp::Reverse(c.created.max(c.modified)));
        for c in listing.children.into_iter().take(3) {
            if let Some(area) = family(&c.name) {
                self.measure(area, &temp.join(c.name), Some(c.id))
            }
        }
    }
    fn finish(mut self, temp: PathBuf) -> Sample {
        let tmp = self.sample.temp.map(|_| temp.as_path());
        for area in [
            Area::Docker,
            Area::DockerUpdate,
            Area::CodeUpdate,
            Area::Codex,
            Area::OrcaLogs,
            Area::Node,
            Area::Claude,
            Area::Pip,
            Area::Npm,
        ] {
            if area == Area::Node
                && tmp.is_some()
                && self.quick
                && !self.remaining().is_zero()
                && self.entries > 0
            {
                self.copies(&temp)
            }
            if let Some(path) = known_path(area, &self.local, tmp) {
                self.measure(area, &path, None);
            }
        }
        if self.sample.temp.is_some()
            && self.sample.temp != disk::outside_state(&temp, &self.local).ok()
        {
            self.sample.temp = None;
            self.sample.rows.retain(|r| {
                !r.area.temporary()
                    && !matches!(r.area, Area::Node | Area::CodeUpdate | Area::DockerUpdate)
            });
            self.sample.limited = true;
        }
        self.sample
    }
}

pub(super) fn quick(run_id: Uuid, source: Source, phase: Phase) -> Option<Sample> {
    let until = Instant::now() + Duration::from_millis(220);
    let local = local_root()?;
    let temp = temporary_root()?;
    let (drive, serial, free) = volume::system_free()?;
    let time = now_ms();
    let sample = Sample {
        time,
        day: local_day(time),
        drive,
        serial,
        free,
        phase,
        source: Some(source),
        run_id: Some(run_id),
        temp: disk::outside_state(&temp, &local).ok(),
        limited: false,
        rows: vec![],
    };
    Some(
        Walk {
            local,
            progress: &Progress::default(),
            until,
            entries: 14_000,
            quick: true,
            sample,
        }
        .finish(temp),
    )
}

// A full discovery already measured the expensive package trees. Reuse
// those exact results, then fill only the missing well-known locations.
pub(in crate::space) fn refresh(report: &Report, point: &Point, p: &Progress) -> Option<Sample> {
    let local = local_root()?;
    let temp = discovery_temp(&local);
    let d = point
        .drives
        .iter()
        .find(|d| d.letter as u8 == volume::system_drive())?;
    let mut sample = Sample {
        day: local_day(point.time),
        time: point.time,
        drive: d.letter,
        serial: d.serial,
        free: d.free,
        phase: Phase::Refresh,
        source: None,
        run_id: None,
        temp: disk::outside_state(&temp, &local).ok(),
        rows: vec![],
        limited: !report.complete,
    };
    for m in point.folders.iter().filter(|r| !r.gone) {
        let area = match m.kind {
            Kind::Pip => Area::Pip,
            Kind::Npm => Area::Npm,
            Kind::Docker => Area::Docker,
            Kind::Claude => Area::Claude,
            Kind::Temp if m.parent == sample.temp => match m.name.as_str() {
                "DockerDesktopUpdates" => Area::DockerUpdate,
                "vscode-stable-user-x64" => Area::CodeUpdate,
                "node-compile-cache" => Area::Node,
                name => match family(name) {
                    Some(area) => area,
                    None => continue,
                },
            },
            _ => continue,
        };
        let Some(location) = report
            .locations
            .iter()
            .find(|r| r.kind == m.kind && r.name == m.name)
        else {
            continue;
        };
        let Some(drive) = location.drive else {
            continue;
        };
        sample.rows.push(Reading {
            area,
            id: m.id,
            drive,
            bytes: m.bytes,
            logical: m.logical,
            complete: m.exact,
            shared: m.shared,
            protected: location.protected_bytes > 0,
            name: area.temporary().then(|| fingerprint(&m.name)),
        })
    }
    Some(
        Walk {
            local,
            progress: p,
            until: Instant::now() + Duration::from_millis(1700),
            entries: 60_000,
            quick: false,
            sample,
        }
        .finish(temp),
    )
}
