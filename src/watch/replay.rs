use super::{storage::Scope, wire::*};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    time::{Duration, Instant},
};

pub struct Entry {
    pub id: String,
    pub at: Option<u64>,
}

pub fn list(scope: &Scope) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for id in scope.ids()? {
        let Ok(file) = scope.read(&id) else { continue };
        let mut head = Vec::new();
        file.take(LINE as u64).read_to_end(&mut head)?;
        let at = head
            .iter()
            .position(|b| *b == b'\n')
            .and_then(|end| serde_json::from_slice::<Row>(&head[..end]).ok())
            .and_then(|r| match r.event {
                Event::Start { at_ms, .. } if r.run == id && r.v == 1 && r.seq == 1 => Some(at_ms),
                _ => None,
            });
        entries.push(Entry { id, at });
    }
    entries.sort_by(|a, b| b.at.cmp(&a.at).then(a.id.cmp(&b.id)));
    Ok(entries)
}

#[derive(Clone, Copy)]
pub struct Start {
    pub at: u64,
    pub pid: u32,
    pub mode: Mode,
    pub apply: bool,
}

#[derive(Clone, Copy)]
pub struct Step {
    pub id: u64,
    pub stage: Stage,
    pub cycle: Option<u64>,
    pub profile: Option<u64>,
    pub attempt: Option<u64>,
    pub ms: u64,
}

pub struct Child {
    pub step: Step,
    pub id: u64,
    pub pid: Option<u32>,
    pub role: Role,
    pub program: Program,
    pub workload: Option<u64>,
    pub limit: u64,
    pub start: u64,
    pub exit: Option<Event>,
}
impl Child {
    pub fn running(&self) -> bool {
        self.pid.is_some() && self.exit.is_none()
    }
}

#[derive(Default)]
pub struct Cycle {
    pub profile: Option<u64>,
    pub attempt: Option<u64>,
    pub phase: Option<Phase>,
    pub result: Option<CycleResult>,
    pub outcome: Option<Outcome>,
}

#[derive(Default)]
pub struct Trace {
    seq: u64,
    last_ms: u64,
    pids: BTreeSet<u32>,
    prs: BTreeMap<u64, u64>,
    pub ms: u64,
    pub start: Option<Start>,
    pub step: Option<Step>,
    pub children: Vec<Child>,
    pub history: Vec<(u64, Event, Option<Step>)>,
    pub cycles: BTreeMap<u64, Cycle>,
    pub wait: Option<(WaitFor, u64, u64)>,
    pub pr: Option<u64>,
    pub mark: Option<Mark>,
    pub reason: Option<Reason>,
    pub end: Option<End>,
    pub gap: Option<Gap>,
}
impl Trace {
    pub(super) fn accept(&mut self, id: &str, line: &[u8]) -> Result<()> {
        let Row {
            v,
            run,
            seq,
            ms,
            event,
        } = serde_json::from_slice(line)?;
        ensure!(
            v == 1 && run == id && seq == self.seq + 1 && self.end.is_none() && self.gap.is_none()
        );
        ensure!((seq == 1) == matches!(event, Event::Start { .. }));
        let beat = matches!(event, Event::Beat {});
        ensure!(beat || ms >= self.last_ms);
        match event {
            Event::Start {
                at_ms,
                pid,
                mode,
                apply,
            } => {
                ensure!(pid > 0 && (!apply || !matches!(mode, Mode::Qualification | Mode::Local)));
                self.start = Some(Start {
                    at: at_ms,
                    pid,
                    mode,
                    apply,
                });
            }
            Event::Step {
                id,
                stage,
                cycle,
                profile,
                attempt,
            } => {
                ensure!(
                    id == self.step.map_or(1, |s| s.id + 1)
                        && ![cycle, profile, attempt].contains(&Some(0))
                );
                if self
                    .step
                    .is_some_and(|s| s.cycle != cycle || s.profile != profile)
                {
                    self.pr = None;
                    self.mark = None;
                    self.reason = None;
                }
                self.step = Some(Step {
                    id,
                    stage,
                    cycle,
                    profile,
                    attempt,
                    ms,
                });
                self.wait = None;
            }
            Event::Child {
                id,
                step,
                program,
                role,
                workload,
                limit_ms,
                ..
            }
            | Event::SpawnError {
                id,
                step,
                program,
                role,
                workload,
                limit_ms,
            } => {
                let active = self.step.context("step")?;
                ensure!(id == self.children.len() as u64 + 1 && step == active.id);
                let pid = if let Event::Child { pid, .. } = event {
                    ensure!(
                        pid > 0 && Some(pid) != self.start.map(|r| r.pid) && self.pids.insert(pid)
                    );
                    Some(pid)
                } else {
                    None
                };
                self.children.push(Child {
                    step: active,
                    id,
                    pid,
                    program,
                    role,
                    workload,
                    limit: limit_ms,
                    start: ms,
                    exit: None,
                });
            }
            Event::Exit {
                id,
                code,
                signal,
                error,
                duration_ms,
            } => {
                let index = usize::try_from(id)?.checked_sub(1).context("id")?;
                let child = self.children.get_mut(index).context("child")?;
                ensure!(child.running());
                if error == Some(Fault::StopUnknown) {
                    ensure!(code.is_none() && signal.is_none() && duration_ms.is_none());
                } else {
                    ensure!(
                        code.is_some() != signal.is_some()
                            && signal != Some(0)
                            && duration_ms
                                .is_some_and(|d| d <= (ms - child.start).saturating_add(1))
                    );
                }
                self.pids.remove(&child.pid.context("pid")?);
                child.exit = Some(event);
            }
            Event::Wait {
                target,
                next_ms,
                deadline_ms,
            } => {
                ensure!(next_ms <= deadline_ms);
                self.wait = Some((target, next_ms, deadline_ms));
            }
            Event::Mark { state, pr, reason } => {
                ensure!(pr != Some(0) && (pr.is_none() || self.pr.is_none() || self.pr == pr));
                if let (Some(profile), Some(number)) = (self.step.and_then(|s| s.profile), pr) {
                    self.prs.insert(profile, number);
                }
                self.pr = pr.or(self.pr);
                self.mark = Some(state);
                self.reason = reason.or(self.reason);
            }
            Event::Job {
                cycle,
                profile,
                attempt,
                phase,
                ..
            } => {
                ensure!(cycle > 0 && profile > 0);
                let c = self.cycles.entry(cycle).or_default();
                ensure!(
                    c.result.is_none()
                        && c.profile.is_none_or(|p| p == profile)
                        && c.attempt.is_none_or(|a| a <= attempt)
                );
                self.pr = self.prs.get(&profile).copied();
                c.profile = Some(profile);
                c.attempt = Some(attempt);
                c.phase = Some(phase);
            }
            Event::Cycle {
                cycle,
                result,
                profile,
                attempt,
                reason,
            } => {
                ensure!(cycle > 0 && profile != Some(0));
                let c = self.cycles.entry(cycle).or_default();
                ensure!(
                    c.result.is_none()
                        && (c.profile.is_none() || profile.is_none() || c.profile == profile)
                );
                ensure!(c.attempt.is_none() || attempt.is_none() || c.attempt == attempt);
                c.result = Some(result);
                c.profile = profile.or(c.profile);
                c.attempt = attempt.or(c.attempt);
                self.reason = reason.or(self.reason);
            }
            Event::Outcome { cycle, result } => {
                ensure!(cycle > 0);
                let c = self.cycles.get_mut(&cycle).context("cycle")?;
                ensure!(c.outcome.is_none() && c.result == Some(CycleResult::Job(Phase::Merged)));
                c.outcome = Some(result);
            }
            Event::End { result, reason } => {
                ensure!(self.pids.is_empty());
                self.end = Some(result);
                self.reason = reason.or(self.reason);
            }
            Event::Gap { reason } => self.gap = Some(reason),
            Event::Measurement { .. } | Event::Beat {} => {}
        }
        self.seq = seq;
        self.ms = self.ms.max(ms);
        if !beat {
            self.last_ms = ms;
            self.history.push((ms, event, self.step));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Freshness {
    Unknown,
    Live,
    Stale,
    End,
    Broken,
}
impl Freshness {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "生存未確認",
            Self::Live => "追従中",
            Self::Stale => "更新途絶",
            Self::End => "終了",
            Self::Broken => "記録不完全",
        }
    }
}

pub struct Reader {
    pub id: String,
    pub trace: Trace,
    pub last: Instant,
    file: Option<File>,
    offset: u64,
    partial: Vec<u8>,
    live: bool,
    broken: bool,
}

impl Reader {
    pub fn new(id: String, now: Instant) -> Self {
        Self {
            id,
            trace: Trace::default(),
            last: now,
            file: None,
            offset: 0,
            partial: Vec::new(),
            live: false,
            broken: false,
        }
    }
    pub fn freshness(&self, now: Instant) -> Freshness {
        if self.broken || self.trace.gap.is_some() {
            Freshness::Broken
        } else if self.trace.end.is_some() {
            Freshness::End
        } else if now.duration_since(self.last) >= Duration::from_secs(3) {
            Freshness::Stale
        } else if self.live {
            Freshness::Live
        } else {
            Freshness::Unknown
        }
    }
    pub fn refresh(&mut self, scope: Option<&Scope>, now: Instant) {
        if self.broken {
            return;
        }
        let initial = self.file.is_none();
        let seq = self.trace.seq;
        self.broken = self.read(scope).is_err() || self.trace.gap.is_some();
        if self.trace.seq > seq {
            self.last = now;
            self.live = !initial;
        }
    }
    fn read(&mut self, scope: Option<&Scope>) -> Result<()> {
        let mut file = scope.context("scope")?.read(&self.id)?;
        let meta = file.metadata()?;
        if let Some(open) = &self.file {
            let old = open.metadata()?;
            ensure!(
                old.ino() == meta.ino() && old.dev() == meta.dev() && meta.len() >= self.offset
            );
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buf = [0; 8192];
        while self.offset < meta.len() {
            let size = buf.len().min((meta.len() - self.offset) as usize);
            let n = file.read(&mut buf[..size])?;
            ensure!(n > 0);
            for chunk in buf[..n].split_inclusive(|b| *b == b'\n') {
                ensure!(self.trace.end.is_none());
                self.offset += chunk.len() as u64;
                ensure!(self.offset <= LIMIT as u64 && self.partial.len() + chunk.len() <= LINE);
                self.partial.extend_from_slice(chunk);
                if self.partial.ends_with(b"\n") {
                    if self.offset > (LIMIT - LINE) as u64 {
                        ensure!(matches!(
                            serde_json::from_slice::<Row>(&self.partial)?.event,
                            Event::Gap { .. }
                        ));
                    }
                    self.trace.accept(&self.id, &self.partial)?;
                    self.partial.clear();
                } else {
                    ensure!(self.partial.len() < LINE);
                }
            }
        }
        self.file = Some(file);
        Ok(())
    }
}
