use super::{storage::Scope, wire::*};
use anyhow::{Result, ensure};
use ring::rand::{SecureRandom, SystemRandom};
use rustix::process::{Resource, getrlimit};
use std::{
    cell::RefCell,
    io::{self, Write},
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    process::{Child, Command, ExitCode, ExitStatus},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SECOND: Duration = Duration::from_secs(1);
type Message = (u64, Event);

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

fn writer(
    start: Instant,
    rx: Receiver<Message>,
    overflow: Arc<AtomicBool>,
    workdirs: &[PathBuf],
) -> Result<()> {
    // 保留中の SIGXFSZ を再送出しないよう、専用スレッドの終了までマスクを保つ。
    let mut mask = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    unsafe {
        ensure!(libc::sigemptyset(mask.as_mut_ptr()) == 0);
        ensure!(libc::sigaddset(mask.as_mut_ptr(), libc::SIGXFSZ) == 0);
        ensure!(libc::pthread_sigmask(libc::SIG_BLOCK, mask.as_ptr(), std::ptr::null_mut()) == 0);
    }
    let mut random = [0; 16];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| anyhow::anyhow!("RNG"))?;
    let id = format!("{:032x}", u128::from_be_bytes(random));
    let file = Scope::open(true, workdirs)?.create(&id)?;
    write_stream(file, id, start, rx, &overflow)
}

fn write_stream(
    mut file: impl Write,
    id: String,
    start: Instant,
    rx: Receiver<Message>,
    overflow: &AtomicBool,
) -> Result<()> {
    let mut row = Row {
        v: 1,
        run: id,
        seq: 0,
        ms: 0,
        event: Event::Beat {},
    };
    let mut bytes = 0;
    let mut beat = start + SECOND;
    loop {
        let msg = if row.seq == 0 {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else if Instant::now() >= beat {
            Err(RecvTimeoutError::Timeout)
        } else {
            rx.recv_timeout(beat.saturating_duration_since(Instant::now()))
        };
        (row.ms, row.event) = match msg {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => {
                beat = Instant::now() + SECOND;
                (elapsed(start), Event::Beat {})
            }
            Err(_) if overflow.load(Ordering::Acquire) => {
                (elapsed(start), Event::Gap { reason: Gap::Queue })
            }
            Err(_) => return Ok(()),
        };
        row.seq += 1;
        let mut line = serde_json::to_vec(&row)?;
        if line.len() >= LINE || bytes + line.len() + 1 > LIMIT - LINE {
            row.event = Event::Gap { reason: Gap::Size };
            line = serde_json::to_vec(&row)?;
        }
        line.push(b'\n');
        // macOS では上限超過のシグナルが別スレッドに届くため、書き込む前に止める。
        let size = bytes + line.len();
        ensure!(
            getrlimit(Resource::Fsize)
                .current
                .is_none_or(|limit| size as u64 <= limit)
        );
        file.write_all(&line)?;
        bytes = size;
        if matches!(row.event, Event::End { .. } | Event::Gap { .. }) {
            return Ok(());
        }
    }
}

struct Recorder {
    start: Instant,
    tx: Option<SyncSender<Message>>,
    overflow: Arc<AtomicBool>,
    step: u64,
    child: u64,
    cycle: Option<u64>,
    profile: Option<u64>,
    attempt: Option<u64>,
    job: Option<(Phase, u64, Option<Pending>)>,
    summary_reason: Option<Reason>,
}
thread_local! {static ACTIVE: RefCell<Option<Recorder>> = const { RefCell::new(None) };}

fn with(f: impl FnOnce(&mut Recorder)) {
    ACTIVE.with_borrow_mut(|r| {
        if let Some(r) = r {
            f(r)
        }
    });
}
impl Recorder {
    fn new(start: Instant, tx: SyncSender<Message>, overflow: Arc<AtomicBool>) -> Self {
        Self {
            start,
            tx: Some(tx),
            overflow,
            step: 0,
            child: 0,
            cycle: None,
            profile: None,
            attempt: None,
            job: None,
            summary_reason: None,
        }
    }
    fn job(&mut self, phase: Phase, attempt: u64, pending: Option<Pending>) {
        let (Some(cycle), Some(profile)) = (self.cycle, self.profile) else {
            return;
        };
        let next = (phase, attempt, pending);
        if self.job == Some(next) {
            return;
        }
        self.job = Some(next);
        self.push(Event::Job {
            cycle,
            profile,
            attempt,
            phase,
            pending,
        });
    }
    fn push(&mut self, event: Event) {
        let ms = if matches!(event, Event::Start { .. }) {
            0
        } else {
            elapsed(self.start)
        };
        self.push_at(ms, event);
    }
    fn push_at(&mut self, ms: u64, event: Event) {
        let Some(tx) = &self.tx else { return };
        if let Err(error) = tx.try_send((ms, event)) {
            if matches!(error, TrySendError::Full(_)) {
                self.overflow.store(true, Ordering::Release)
            }
            self.tx = None;
        }
    }
    fn advance(&mut self, stage: Stage) {
        self.step += 1;
        self.push(Event::Step {
            id: self.step,
            stage,
            cycle: self.cycle,
            profile: self.profile,
            attempt: self.attempt,
        });
    }
}

pub fn record(mode: Mode, apply: bool, run: impl FnOnce() -> Result<ExitCode>) -> Result<ExitCode> {
    let start = Instant::now();
    let Ok(at) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return run();
    };
    let (tx, rx) = mpsc::sync_channel(1024);
    let (done, finished) = mpsc::channel();
    let overflow = Arc::new(AtomicBool::new(false));
    let lost = Arc::clone(&overflow);
    if std::thread::Builder::new()
        .spawn(move || {
            let _ = writer(start, rx, lost, &[]);
            let _ = done.send(());
        })
        .is_err()
    {
        return run();
    }
    let mut r = Recorder::new(start, tx, overflow);
    r.push(Event::Start {
        at_ms: at.as_millis() as u64,
        pid: std::process::id(),
        mode,
        apply,
    });
    ACTIVE.set(Some(r));
    begin_cycle(1);
    let result = run();
    let (end, reason) = match &result {
        Ok(code) if *code == ExitCode::SUCCESS => (End::Success, None),
        Ok(code) if *code == ExitCode::from(2) => (End::Pending, None),
        Ok(code) if *code == ExitCode::from(3) => (End::Unknown, None),
        Ok(_) => (End::Failure, None),
        Err(error) => (End::Error, known(&error.to_string())),
    };
    with(|r| {
        r.push(Event::End {
            result: end,
            reason: reason.or(r.summary_reason),
        })
    });
    ACTIVE.set(None);
    let _ = finished.recv_timeout(Duration::from_millis(100));
    result
}

fn known<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    T::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(s)).ok()
}
pub fn stage(stage: Stage) {
    with(|r| r.advance(stage))
}
pub fn mark(state: Mark, pr: Option<u64>) {
    with(|r| {
        r.push(Event::Mark {
            state,
            pr,
            reason: None,
        })
    })
}
pub(crate) fn stop(state: Mark, reason: Option<&str>) {
    with(|r| {
        let reason = reason.and_then(known);
        r.summary_reason = reason.or(r.summary_reason);
        r.push(Event::Mark {
            state,
            pr: None,
            reason,
        })
    })
}
pub(crate) fn begin_cycle(cycle: u64) {
    with(|r| {
        r.cycle = Some(cycle);
        r.job = None;
        r.summary_reason = None;
        r.profile = None;
        r.attempt = None;
        r.advance(Stage::Prepare);
    })
}
pub(crate) fn profile(profile: Option<u64>, stage: Stage) {
    with(|r| {
        r.profile = profile;
        r.attempt = None;
        r.advance(stage);
    })
}
pub(crate) fn attempt(n: usize, stage: Stage) {
    with(|r| {
        r.attempt = (n > 0).then_some(n as u64);
        r.advance(stage)
    })
}
pub(crate) fn committed(phase: Phase, n: usize, pending: Option<&str>) {
    with(|r| r.job(phase, n as u64, pending.and_then(known)));
}
pub(crate) fn measurement(choice: Choice, candidates: Option<u64>) {
    with(|r| {
        r.push(Event::Measurement {
            choice,
            candidates,
            arguments: None,
            input: None,
            controls: None,
        })
    })
}
pub(crate) fn self_measurement(choice: Choice, before: &serde_json::Value) {
    with(|r| {
        r.push(Event::Measurement {
            choice,
            candidates: None,
            arguments: before["arguments"].as_u64(),
            input: before["input"].as_u64(),
            controls: before["controls"].as_u64(),
        })
    });
}

pub(crate) fn finish_cycle(decision: &str) {
    with(|r| {
        let Some(cycle) = r.cycle.take() else { return };
        let phase = r.job.map(|job| job.0);
        let result = if let Some(other) = known(decision) {
            CycleResult::Other(other)
        } else if let Some(phase) = phase.or_else(|| known(decision)) {
            CycleResult::Job(phase)
        } else {
            return;
        };
        r.push(Event::Cycle {
            cycle,
            result,
            profile: r.profile,
            attempt: r.job.map(|job| job.1).or(r.attempt),
            reason: r.summary_reason,
        });
        if phase == Some(Phase::Merged) {
            if let Some(result) = known(decision) {
                r.push(Event::Outcome { cycle, result });
            }
        }
    });
}

#[cfg(feature = "typescript")]
pub(crate) fn local_observed(cycle: u64) {
    with(|r| {
        r.push(Event::Outcome {
            cycle,
            result: Outcome::Observed,
        })
    });
}

pub(crate) fn wait(target: WaitFor, next: Instant, deadline: Instant) {
    with(|r| {
        let offset = |t: Instant| t.saturating_duration_since(r.start).as_millis() as u64;
        r.push(Event::Wait {
            target,
            next_ms: offset(next.min(deadline)),
            deadline_ms: offset(deadline),
        });
    });
}

pub struct Ticket {
    id: Option<u64>,
    start: Instant,
}

pub fn spawn(
    cmd: &mut Command,
    program: Program,
    role: Role,
    limit_ms: u64,
) -> io::Result<(Child, Ticket)> {
    let child = cmd.spawn();
    let start = Instant::now();
    let mut id = None;
    with(|r| {
        r.child += 1;
        let step = r.step;
        let number = r.child;
        match &child {
            Ok(c) => {
                id = Some(number);
                r.push_at(
                    start.duration_since(r.start).as_millis() as u64,
                    Event::Child {
                        id: number,
                        step,
                        program,
                        role,
                        workload: None,
                        limit_ms,
                        pid: c.id(),
                    },
                );
            }
            Err(_) => r.push(Event::SpawnError {
                id: number,
                step,
                program,
                role,
                workload: None,
                limit_ms,
            }),
        }
    });
    Ok((child?, Ticket { id, start }))
}
impl Ticket {
    pub(crate) fn finish(mut self, status: ExitStatus, error: Option<Fault>) {
        let Some(id) = self.id.take() else { return };
        with(|r| {
            r.push(Event::Exit {
                id,
                code: status.code().map(|v| v as u32),
                signal: status.signal().map(|v| v as u32),
                error,
                duration_ms: Some(elapsed(self.start)),
            })
        });
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            with(|r| {
                r.push(Event::Exit {
                    id,
                    code: None,
                    signal: None,
                    error: Some(Fault::StopUnknown),
                    duration_ms: None,
                })
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::replay::Trace;

    fn capture(capacity: usize, submit: impl FnOnce()) -> String {
        let (tx, rx) = mpsc::sync_channel(capacity);
        let overflow = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let mut recorder = Recorder::new(start, tx, overflow.clone());
        recorder.push(Event::Start {
            at_ms: 1,
            pid: 41,
            mode: Mode::Qualification,
            apply: false,
        });
        ACTIVE.set(Some(recorder));
        submit();
        with(|r| {
            r.push(Event::End {
                result: End::Success,
                reason: None,
            })
        });
        ACTIVE.set(None);
        let mut bytes = vec![];
        write_stream(&mut bytes, "a".repeat(32), start, rx, &overflow).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn direct_spawn_wait_and_failure_never_include_arguments_or_environment() {
        use std::process::Stdio;
        let mut pid = 0;
        let text = capture(16, || {
            stage(Stage::Verify);
            let exe = std::env::current_exe().unwrap();
            let mut command = Command::new(&exe);
            command
                .arg("--help")
                .env("WATCH_PRIVATE", "never-export")
                .stdout(Stdio::piped());
            let (child, ticket) = spawn(&mut command, Program::Target, Role::Control, 0).unwrap();
            pid = child.id();
            let status = child.wait_with_output().unwrap().status;
            assert!(status.success());
            ticket.finish(status, None);
            let mut missing = Command::new(exe.join("never-export"));
            assert!(spawn(&mut missing, Program::Target, Role::Control, 0).is_err());
        });
        assert!(!text.contains("never-export") && !text.contains("--help"));
        let mut trace = Trace::default();
        for line in text.lines() {
            trace.accept(&"a".repeat(32), line.as_bytes()).unwrap();
        }
        assert_eq!(trace.children[0].pid, Some(pid));
        assert!(matches!(
            trace.children[0].exit,
            Some(Event::Exit {
                code: Some(0),
                duration_ms: Some(_),
                ..
            })
        ));
        assert_eq!(trace.children[1].pid, None);
        assert!(trace.children[1].exit.is_none());
    }

    #[test]
    fn overflow_drains_the_accepted_prefix_before_the_gap() {
        let text = capture(2, || {
            stage(Stage::Prepare);
            stage(Stage::Checkout);
            stage(Stage::Verify);
        });
        let rows: Vec<Row> = text
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(rows.len(), 3);
        assert!(matches!(rows[1].event, Event::Step { .. }));
        assert!(matches!(rows[2].event, Event::Gap { reason: Gap::Queue }));
        assert_eq!(rows[2].seq, 3);
    }

    #[test]
    fn confirmed_stop_preserves_the_cycle_and_the_observation() {
        for (reason, expected) in [
            ("QUALIFICATION_FAILED", Some(Reason::QualificationFailed)),
            ("CONFIRMED_MISS", Some(Reason::ConfirmedMiss)),
            ("private text", None),
        ] {
            let text = capture(16, || {
                begin_cycle(1);
                profile(Some(1), Stage::Admit);
                committed(Phase::Merged, 1, None);
                stage(Stage::Observe);
                stop(Mark::Held, Some(reason));
                finish_cycle("OBSERVED");
            });
            assert!(!text.contains("private text"));
            let mut trace = Trace::default();
            for line in text.lines() {
                trace.accept(&"a".repeat(32), line.as_bytes()).unwrap();
            }
            assert_eq!(trace.reason, expected);
            assert_eq!(trace.cycles[&1].phase, Some(Phase::Merged));
            assert_eq!(
                trace.cycles[&1].result,
                Some(CycleResult::Job(Phase::Merged))
            );
            assert_eq!(trace.cycles[&1].outcome, Some(Outcome::Observed));
        }
    }

    #[test]
    fn failed_qualification_before_selection_has_no_job_or_outcome() {
        let text = capture(8, || {
            begin_cycle(1);
            stop(Mark::Held, Some("QUALIFICATION_FAILED"));
            finish_cycle("HELD");
        });
        let mut trace = Trace::default();
        for line in text.lines() {
            trace.accept(&"a".repeat(32), line.as_bytes()).unwrap();
        }
        assert_eq!(trace.reason, Some(Reason::QualificationFailed));
        assert_eq!(trace.cycles[&1].result, Some(CycleResult::Job(Phase::Held)));
        assert_eq!(trace.cycles[&1].phase, None);
        assert_eq!(trace.cycles[&1].outcome, None);
    }

    #[test]
    fn merge_outcome_and_idle_remain_distinct_when_replayed() {
        let text = capture(64, || {
            for n in 1..=2 {
                begin_cycle(n);
                profile(Some(n), Stage::Admit);
                attempt(2, Stage::Verify);
                committed(Phase::Publishing, 2, Some("createPR"));
                mark(Mark::Pr, Some(n + 10));
                wait(
                    WaitFor::Ci,
                    Instant::now() + Duration::from_secs(5),
                    Instant::now() + Duration::from_secs(60),
                );
                stage(Stage::Confirm);
                committed(Phase::Merged, 2, None);
                stage(Stage::Observe);
                finish_cycle("OBSERVED");
            }
            begin_cycle(3);
            measurement(Choice::Idle, Some(0));
            finish_cycle("IDLE");
        });
        assert!(text.contains(r#""pending":"createPR""#));
        assert!(text.contains(r#""for":"CI""#));
        let mut trace = Trace::default();
        for line in text.lines() {
            trace.accept(&"a".repeat(32), line.as_bytes()).unwrap();
        }
        for cycle in 1..=2 {
            let c = &trace.cycles[&cycle];
            assert_eq!(c.phase, Some(Phase::Merged));
            assert_eq!(c.result, Some(CycleResult::Job(Phase::Merged)));
            assert_eq!(c.outcome, Some(Outcome::Observed));
            assert_eq!(c.attempt, Some(2));
            assert_eq!(c.profile, Some(cycle));
        }
        assert_eq!(
            trace.cycles[&3].result,
            Some(CycleResult::Other(Decision::Idle))
        );
        assert_eq!(trace.cycles[&3].outcome, None);
        let invalid = capture(8, || {
            begin_cycle(1);
            finish_cycle("IDLE");
            with(|r| {
                r.push(Event::Outcome {
                    cycle: 1,
                    result: Outcome::Observed,
                })
            });
        });
        let mut rejected = Trace::default();
        let mut lines = invalid.lines();
        for line in lines.by_ref().take(3) {
            rejected.accept(&"a".repeat(32), line.as_bytes()).unwrap();
        }
        assert!(
            rejected
                .accept(&"a".repeat(32), lines.next().unwrap().as_bytes())
                .is_err()
        );
        assert_eq!(rejected.cycles[&1].outcome, None);
        assert_eq!(trace.pr, None);
        assert_eq!(trace.wait, None);
        assert_eq!(trace.end, Some(End::Success));
    }
}
