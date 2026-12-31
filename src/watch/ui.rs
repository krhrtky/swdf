use super::{replay::*, storage::Scope, wire::*};
use anyhow::Result;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    termios::{self, OptionalActions, Termios},
};
use std::{
    io::{self, IsTerminal, Write},
    time::{Duration, Instant},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

struct Terminal(Termios);
impl Terminal {
    fn enter() -> Result<Self> {
        let input = io::stdin();
        let saved = termios::tcgetattr(&input)?;
        let mut raw = saved.clone();
        raw.make_raw();
        let guard = Self(saved);
        termios::tcsetattr(&input, OptionalActions::Now, &raw)?;
        draw("\x1b[?1049h\x1b[?25l\x1b[2J")?;
        Ok(guard)
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(io::stdin(), OptionalActions::Flush, &self.0);
        let _ = draw("\x1b[0m\x1b[?25h\x1b[?1049l");
    }
}
fn draw(s: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(s.as_bytes())?;
    out.flush()
}

pub fn run(id: Option<&str>) -> Result<()> {
    let input = io::stdin();
    if !input.is_terminal() || !io::stdout().is_terminal() {
        println!("swdf tui は標準入力と標準出力が TTY の端末で使用してください。");
        return Ok(());
    }
    let _guard = Terminal::enter()?;
    let mut app = App::new(id);
    let mut next = Instant::now();
    let mut scan = next;
    let mut size = (0, 0);
    let mut changed = true;
    let mut escape = 0;
    loop {
        let now = Instant::now();
        if now >= next {
            app.refresh(now, now >= scan);
            if now >= scan {
                scan = now + Duration::from_secs(1)
            }
            next = now + Duration::from_millis(250);
            changed = true;
        }
        let win = termios::tcgetwinsize(io::stdout())?;
        let dims = (
            usize::from(win.ws_col).clamp(1, 400),
            usize::from(win.ws_row).clamp(1, 150),
        );
        if changed || size != dims {
            let mut screen = if size != dims {
                "\x1b[2J".to_owned()
            } else {
                String::new()
            };
            size = dims;
            let lines = app.lines(size.0, size.1, now);
            for i in 0..size.1 {
                screen.push_str(&format!("\x1b[{};1H", i + 1));
                if let Some(line) = lines.get(i) {
                    if line.highlight {
                        screen.push_str("\x1b[7m")
                    }
                    let visible = clip(&line.text, size.0);
                    screen.push_str(visible);
                    let free = size.0.saturating_sub(visible.width());
                    if line.highlight {
                        screen.push_str(&" ".repeat(free));
                        screen.push_str("\x1b[0m");
                    } else if free > 0 {
                        screen.push_str("\x1b[K");
                    }
                }
            }
            draw(&screen)?;
            changed = false;
        }
        let mut fds = [PollFd::new(&input, PollFlags::IN)];
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: next
                .saturating_duration_since(Instant::now())
                .as_nanos()
                .min(100_000_000) as _,
        };
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) | Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        if !fds[0].revents().contains(PollFlags::IN) {
            break;
        }
        let mut bytes = [0; 64];
        let n = rustix::io::read(&input, &mut bytes)?;
        if n == 0 {
            break;
        }
        for &b in &bytes[..n] {
            if matches!(b, b'q' | 3) {
                return Ok(());
            }
            match (escape, b) {
                (_, 27) => {
                    escape = 1;
                    continue;
                }
                (1, b'[' | b'O') => {
                    escape = 2;
                    continue;
                }
                (2, b'A' | b'D') => app.move_by(-1),
                (2, b'B' | b'C') => app.move_by(1),
                (_, b'\t') => {
                    app.focus = (app.focus + 1) % 3;
                    app.detail = false
                }
                (_, b'\r' | b'\n') => app.enter(),
                (_, b'f') => {
                    app.child = None;
                    app.history = None;
                    app.detail = false
                }
                _ => {}
            }
            escape = 0;
            changed = true;
        }
    }
    Ok(())
}

fn clip(text: &str, width: usize) -> &str {
    let mut used = 0;
    for (i, c) in text.char_indices() {
        used += c.width().unwrap_or(0);
        if used > width {
            return &text[..i];
        }
    }
    text
}
fn timestamp(ms: u64) -> String {
    let seconds = (ms / 1000) as libc::time_t;
    let mut time = std::mem::MaybeUninit::uninit();
    // localtime_r が失敗した場合は出力先を初期化済みとして扱えない。
    let t = unsafe {
        if libc::localtime_r(&seconds, time.as_mut_ptr()).is_null() {
            return "不明".into();
        }
        time.assume_init()
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        i64::from(t.tm_year) + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    )
}
fn elapsed(ms: u64) -> String {
    format!("{:02}:{:02}.{}", ms / 60000, ms / 1000 % 60, ms / 100 % 10)
}
fn duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        format!("{}.{:01}s", ms / 1000, ms / 100 % 10)
    }
}
fn context(cycle: Option<u64>, profile: Option<u64>, attempt: Option<u64>) -> String {
    let mut s = String::new();
    if let Some(n) = cycle {
        s.push_str(&format!("{n}巡目 "))
    }
    if let Some(n) = profile {
        s.push_str(&format!("対象 #{n} "))
    }
    if let Some(n) = attempt {
        s.push_str(&format!("試行 {n} "))
    }
    s
}
fn reason(r: Option<Reason>) -> String {
    r.map_or_else(String::new, |v| format!("  理由 {}", v.label()))
}
fn exit_text(event: Event) -> String {
    let Event::Exit {
        code,
        signal,
        error,
        ..
    } = event
    else {
        return String::new();
    };
    let mut s = match (code, signal) {
        (Some(c), _) => format!("終了 {c}"),
        (_, Some(sig)) => format!("シグナル {sig}"),
        _ => String::new(),
    };
    if let Some(e) = error {
        s.push_str(&format!(" {}", e.label()))
    }
    s
}
fn describe(event: Event) -> String {
    match event {
        Event::Start { pid, mode, .. } => format!("{} 開始  worker PID {pid}", mode.label()),
        Event::Step {
            stage,
            cycle,
            profile,
            attempt,
            ..
        } => format!("{}{} 開始", context(cycle, profile, attempt), stage.label()),
        Event::Child {
            id,
            program,
            role,
            pid,
            ..
        } => format!(
            "子 #{id}  {}  {}  起動 PID {pid}",
            program.label(),
            role.label()
        ),
        Event::SpawnError {
            id, program, role, ..
        } => format!("子 #{id}  {}  {}  起動失敗", program.label(), role.label()),
        Event::Exit {
            id, duration_ms, ..
        } => format!(
            "子 #{id}  {}  {}",
            exit_text(event),
            duration_ms.map(duration).unwrap_or_default()
        ),
        Event::Wait {
            target,
            next_ms,
            deadline_ms,
        } => format!(
            "{}  次回 +{}  期限 +{}",
            target.label(),
            elapsed(next_ms),
            elapsed(deadline_ms)
        ),
        Event::Mark {
            state,
            pr,
            reason: r,
        } => format!(
            "{}{}{}",
            state.label(),
            pr.map(|v| format!(" PR #{v}")).unwrap_or_default(),
            reason(r)
        ),
        Event::Measurement {
            choice,
            arguments,
            input,
            controls,
            candidates,
        } => {
            let mut s = format!("選定 {}", choice.label());
            for (key, count) in [
                ("引数失敗", arguments),
                ("入力失敗", input),
                ("対照成功", controls),
                ("適格", candidates),
            ] {
                if let Some(n) = count {
                    s.push_str(&format!(" {key} {n}"))
                }
            }
            s
        }
        Event::Job {
            cycle,
            profile,
            attempt,
            phase,
            pending,
        } => format!(
            "{}案件 {} {}",
            context(Some(cycle), Some(profile), Some(attempt)),
            phase.label(),
            pending.map(Pending::label).unwrap_or("")
        ),
        Event::Cycle {
            cycle,
            result,
            profile,
            attempt,
            reason: r,
        } => format!(
            "{}巡回 {}{}",
            context(Some(cycle), profile, attempt),
            result.label(),
            reason(r)
        ),
        Event::Outcome { cycle, result } => format!("{cycle}巡目  利用結果 {}", result.label()),
        Event::End { result, reason: r } => format!("worker 終了 {}{}", result.label(), reason(r)),
        Event::Gap { reason } => format!("記録不完全  {}", reason.label()),
        Event::Beat {} => String::new(),
    }
}

struct Line {
    text: String,
    highlight: bool,
}
impl Line {
    fn plain(s: impl Into<String>) -> Self {
        Self {
            text: s.into(),
            highlight: false,
        }
    }
    fn title(s: impl Into<String>) -> Self {
        Self {
            text: s.into(),
            highlight: true,
        }
    }
    fn heading(active: bool, text: String) -> Self {
        Self {
            text: format!("{} {text}", if active { "▶" } else { "─" }),
            highlight: active,
        }
    }
}

struct App {
    runs: Vec<Entry>,
    selected: Option<String>,
    cursor: Option<String>,
    reader: Option<Reader>,
    focus: u8,
    child: Option<u64>,
    history: Option<usize>,
    detail: bool,
}

fn window(pos: usize, len: usize, count: usize) -> usize {
    pos.saturating_sub(count / 2).min(len.saturating_sub(count))
}
fn ordered(trace: &Trace) -> Vec<&Child> {
    let (mut live, ended): (Vec<_>, Vec<_>) =
        trace.children.iter().rev().partition(|c| c.running());
    live.extend(ended);
    live
}

impl App {
    fn new(id: Option<&str>) -> Self {
        Self {
            runs: vec![],
            selected: id.map(String::from),
            cursor: id.map(String::from),
            reader: None,
            focus: 0,
            child: None,
            history: None,
            detail: false,
        }
    }
    fn refresh(&mut self, now: Instant, scan: bool) {
        let scope = Scope::open(false, &[]).ok();
        if scan {
            self.runs = scope
                .as_ref()
                .and_then(|s| list(s).ok())
                .unwrap_or_default();
            if self.selected.is_none() {
                self.selected = self.runs.first().map(|r| r.id.clone());
                self.cursor = self.selected.clone();
            }
        }
        if self.reader.is_none() {
            if let Some(id) = self
                .selected
                .as_ref()
                .filter(|id| self.runs.iter().any(|r| r.id == **id))
            {
                self.reader = Some(Reader::new(id.clone(), now));
            }
        }
        if let Some(r) = &mut self.reader {
            r.refresh(scope.as_ref(), now)
        }
    }
    fn cursor_pos(&self) -> usize {
        self.runs
            .iter()
            .position(|r| Some(&r.id) == self.cursor.as_ref())
            .unwrap_or(0)
    }
    fn enter(&mut self) {
        if self.focus != 0 {
            self.detail = !self.detail;
            if self.detail {
                if let Some(reader) = &self.reader {
                    if self.focus == 1 && self.child.is_none() {
                        self.child = ordered(&reader.trace).first().map(|c| c.id);
                    } else if self.focus == 2 && self.history.is_none() {
                        self.history = reader.trace.history.len().checked_sub(1);
                    }
                }
            }
            return;
        }
        if let Some(run) = self.runs.get(self.cursor_pos()) {
            if self.selected.as_ref() != Some(&run.id) {
                self.selected = Some(run.id.clone());
                self.cursor = self.selected.clone();
                self.reader = None;
                self.child = None;
                self.history = None;
                self.refresh(Instant::now(), false);
            }
        }
    }
    fn move_by(&mut self, delta: isize) {
        let shift =
            |pos: usize, len: usize| pos.saturating_add_signed(delta).min(len.saturating_sub(1));
        if self.focus == 0 {
            let pos = shift(self.cursor_pos(), self.runs.len());
            self.cursor = self.runs.get(pos).map(|e| e.id.clone());
            return;
        }
        let Some(reader) = &self.reader else { return };
        let t = &reader.trace;
        if self.focus == 1 {
            let kids = ordered(t);
            let pos = kids
                .iter()
                .position(|c| Some(c.id) == self.child)
                .unwrap_or(0);
            self.child = kids.get(shift(pos, kids.len())).map(|c| c.id);
        } else if !t.history.is_empty() {
            self.history = Some(shift(
                self.history.unwrap_or(t.history.len() - 1),
                t.history.len(),
            ));
        }
    }
    fn short<'a>(&self, id: &'a str) -> &'a str {
        let len = (8..32)
            .find(|&n| {
                !self
                    .runs
                    .iter()
                    .any(|e| e.id != id && e.id.starts_with(&id[..n]))
            })
            .unwrap_or(32);
        &id[..len]
    }
    fn run_list(&self, lines: &mut Vec<Line>, n: usize) {
        let pos = self.cursor_pos();
        lines.push(Line::heading(
            self.focus == 0,
            format!(
                "実行一覧   {} 件   開始が新しい順    Enter で表示",
                self.runs.len()
            ),
        ));
        let start = window(pos, self.runs.len(), n);
        for (i, e) in self.runs.iter().enumerate().skip(start).take(n) {
            let pointer = if pos == i { ">" } else { " " };
            let selected = if Some(&e.id) == self.selected.as_ref() {
                "表示中"
            } else {
                ""
            };
            lines.push(Line::plain(format!(
                "{pointer} {}   {}   {selected}",
                self.short(&e.id),
                e.at.map(timestamp).unwrap_or_else(|| "不明".into())
            )));
        }
    }
    fn lines(&self, w: usize, h: usize, now: Instant) -> Vec<Line> {
        let mut lines = Vec::new();
        let keys = if w < 65 {
            "Tab 領域 ↑↓ 選択 Enter 決定 f 追従 q 終了"
        } else {
            "Tab 領域   ↑↓ 選択   Enter 切替・詳細   f 末尾追従   q / Ctrl+C 閉じる"
        };
        if let Some(reader) = &self.reader {
            self.show(&mut lines, reader, w, h, now);
        } else {
            lines.push(Line::title(" SWDF   worker 監視   記録なし "));
            if let Some(id) = &self.selected {
                lines.push(Line::plain(format!("待機中  {id}")))
            }
            lines.push(Line::plain("同じ起動ディレクトリで --record を先頭に指定"));
            lines.push(Line::plain("$HOME/.local/state/swdf/watch/"));
            lines.push(Line::plain("<scope>/<実行ID>.jsonl を確認"));
            lines.push(Line::plain("本人所有  watch 以下 0700 / ファイル 0600"));
            lines.push(Line::plain("リンク不可  起動ディレクトリ内は記録対象外"));
            if !self.runs.is_empty() {
                self.run_list(&mut lines, 3)
            }
        }
        lines.truncate(h.saturating_sub(1));
        lines.resize_with(h.saturating_sub(1), || Line::plain(""));
        lines.push(Line::title(keys));
        lines
    }

    fn show(&self, lines: &mut Vec<Line>, r: &Reader, w: usize, h: usize, now: Instant) {
        let t = &r.trace;
        let fresh = r.freshness(now);
        let age = now.duration_since(r.last).as_millis() as u64;
        let ms = if fresh == Freshness::Live {
            t.ms.saturating_add(age)
        } else {
            t.ms
        };
        let id = self.short(&r.id);
        let end = t.end.map(End::label).unwrap_or("");
        let mode = t.start.map_or("不明", |s| s.mode.label());
        let apply = match t.start.map(|s| s.apply) {
            Some(true) => "指定あり",
            Some(false) => "なし",
            None => "不明",
        };
        let date = t.start.map_or_else(|| "不明".into(), |s| timestamp(s.at));
        let pid = t.start.map_or_else(|| "不明".into(), |s| s.pid.to_string());
        let stage = t.step.map_or("不明", |s| s.stage.label());
        let ctx = t
            .step
            .map_or_else(String::new, |s| context(s.cycle, s.profile, s.attempt));
        let kids = ordered(t);
        let current = kids
            .iter()
            .position(|c| Some(c.id) == self.child)
            .unwrap_or(0);
        let selected = kids.get(current);
        let running = kids.iter().take_while(|c| c.running()).count();
        let wait = if let Some((target, next, deadline)) = t.wait {
            if matches!(fresh, Freshness::Live | Freshness::Unknown) {
                format!(
                    "{}  次回まで {}  期限まで {}",
                    target.label(),
                    elapsed(next.saturating_sub(ms)),
                    elapsed(deadline.saturating_sub(ms))
                )
            } else {
                format!(
                    "{}  次回 +{}  期限 +{}",
                    target.label(),
                    elapsed(next),
                    elapsed(deadline)
                )
            }
        } else if running > 0 {
            if matches!(fresh, Freshness::Stale | Freshness::Broken) {
                "最終確認時に実行中".into()
            } else {
                format!("直接の子 {running} 件")
            }
        } else if t.end.is_some() {
            "処理終了".into()
        } else if matches!(t.step.map(|s| s.stage), Some(Stage::Ci | Stage::Confirm)) {
            "worker 内  次回・期限 不明".into()
        } else {
            "worker 内".into()
        };
        let compact = w < 70 || h < 20;
        let state = if end.is_empty() {
            fresh.label().to_owned()
        } else {
            format!("{}  {end}", fresh.label())
        };
        let header = if compact {
            format!(" SWDF  │  {state}  │  {mode}")
        } else {
            format!(
                " SWDF  │  {mode}  │  {state}    最終受信 {}.{} 秒前",
                age / 1000,
                age / 100 % 10
            )
        };
        lines.push(Line::title(header));
        if compact {
            lines.push(Line::plain(format!("実行 {id}  PID {pid}")));
            lines.push(Line::plain(format!("工程 {stage}  {ctx}")));
            lines.push(Line::plain(&wait));
        } else {
            lines.push(Line::plain(format!(
                "実行 {id}   worker PID {pid}   {date}   適用 {apply}"
            )));
            lines.push(Line::plain(format!(
                "工程 {stage}   {ctx} 経過 {}  {}",
                elapsed(ms),
                t.step
                    .map(|s| format!("工程内 {}", elapsed(ms.saturating_sub(s.ms))))
                    .unwrap_or_default()
            )));
            let pr = t.pr.map(|p| format!("PR #{p}")).unwrap_or_default();
            let fact = match t.mark {
                Some(Mark::Sending) => "送信準備・適用未確認",
                Some(Mark::Sent) => "送信記録済み・適用未確認",
                Some(Mark::MergeReply) => "マージ応答・反映未確認",
                Some(m) => m.label(),
                None => "",
            };
            lines.push(Line::plain(format!("{wait}  {pr}  {fact}")));
        }
        if let Some(reason) = t.reason {
            lines.push(Line::plain(format!(
                "理由 {}   確認先  worker の出力・監査記録",
                reason.label()
            )));
        } else if let Some(gap) = t.gap {
            lines.push(Line::plain(format!("記録打切り  {}", gap.label())));
        } else if matches!(t.end, Some(End::Failure | End::Error))
            || matches!(t.mark, Some(Mark::Held | Mark::Incident))
        {
            lines.push(Line::plain("理由 不明   確認先  worker の出力・監査記録"));
        }
        let hist = self.history.unwrap_or(t.history.len().saturating_sub(1));
        if self.detail {
            lines.push(Line::title(if self.focus == 1 {
                " 直接の子  詳細 "
            } else {
                " 履歴  詳細 "
            }));
            lines.push(Line::plain(format!("実行 ID  {}", r.id)));
            lines.push(Line::plain(format!("開始 {date}  親 PID {pid}")));
            if self.focus == 1 {
                if let Some(c) = selected {
                    lines.push(Line::plain(format!(
                        "子 #{}  PID {}  {}  {}",
                        c.id,
                        child_pid(c),
                        c.program.label(),
                        c.role.label()
                    )));
                    lines.push(Line::plain(format!(
                        "工程 #{} {}  {}",
                        c.step.id,
                        c.step.stage.label(),
                        context(c.step.cycle, c.step.profile, c.step.attempt)
                    )));
                    lines.push(Line::plain(format!(
                        "開始 +{}  所要 {}  制限 {}",
                        elapsed(c.start),
                        child_time(c, ms),
                        limit(c)
                    )));
                    lines.push(Line::plain(format!("結果  {}", child_result(c, fresh))));
                    if let Some(n) = c.workload {
                        lines.push(Line::plain(format!("処理番号 {n}")))
                    }
                } else {
                    lines.push(Line::plain("子の記録なし"))
                }
            } else if let Some((at, event, step)) = t.history.get(hist) {
                lines.push(Line::plain(format!(
                    "+{}  工程 {}",
                    elapsed(*at),
                    step.map_or("不明", |s| s.stage.label())
                )));
                lines.push(Line::plain(describe(*event)));
            }
            lines.push(Line::plain("Enter で一覧に戻る"));
            return;
        }
        if !compact {
            for (&cycle, c) in t.cycles.iter().skip(t.cycles.len().saturating_sub(3)) {
                let job = c
                    .phase
                    .map_or_else(String::new, |v| format!("案件 {}  ", v.label()));
                let result = c
                    .result
                    .map_or_else(String::new, |v| format!("巡回 {}  ", v.label()));
                let outcome = c
                    .outcome
                    .map_or_else(String::new, |v| format!("利用 {}", v.label()));
                lines.push(Line::plain(format!(
                    "{}{}{}{}",
                    context(Some(cycle), c.profile, c.attempt),
                    job,
                    result,
                    outcome
                )));
            }
        }
        if self.focus == 0 || !compact {
            self.run_list(lines, if compact { 2 } else { 3 });
        }
        if self.focus == 1 || !compact {
            let failed = kids.iter().filter(|c| c.pid.is_none()).count();
            let unknown = kids
                .iter()
                .filter(|c| {
                    matches!(
                        c.exit,
                        Some(Event::Exit {
                            error: Some(Fault::StopUnknown),
                            ..
                        })
                    )
                })
                .count();
            let ended = kids.len() - running - failed - unknown;
            let active = if running > 0 && matches!(fresh, Freshness::Broken | Freshness::Stale) {
                "最終確認時に実行中"
            } else {
                "実行中"
            };
            let failures = if failed + unknown > 0 {
                format!(" 起動失敗 {failed} 停止未確認 {unknown}")
            } else {
                String::new()
            };
            lines.push(Line::heading(
                self.focus == 1,
                format!(
                    "直接の子   {active} {running} 件 / 終了 {ended} 件{failures}   {}",
                    if self.child.is_none() {
                        "末尾追従"
                    } else {
                        "選択固定"
                    }
                ),
            ));
            if !compact {
                lines.push(Line::plain(
                    "   番号      PID  種別     役割             所要時間   OS の結果",
                ))
            }
            let room = h
                .saturating_sub(lines.len() + if compact { 1 } else { 6 })
                .clamp(1, 6);
            let first = window(current, kids.len(), room);
            for (i, c) in kids.iter().enumerate().skip(first).take(room) {
                let pointer = if i == current { ">" } else { " " };
                let role = c.role.label();
                let pad = " ".repeat(15usize.saturating_sub(role.width()));
                let status = child_result(c, fresh);
                if compact {
                    lines.push(Line::plain(format!(
                        "{pointer} #{} {} {} {role} {status}",
                        c.id,
                        child_pid(c),
                        c.program.label()
                    )));
                } else {
                    lines.push(Line::plain(format!(
                        "{pointer} {:>5} {:>8}  {:<8} {role}{pad} {:>8}   {status}",
                        c.id,
                        child_pid(c),
                        c.program.label(),
                        child_time(c, ms)
                    )));
                }
            }
            if let Some(c) = selected {
                if !compact {
                    lines.push(Line::plain(format!(
                        "選択 #{}  親 {pid}  {}  開始 +{}  制限 {}",
                        c.id,
                        c.step.stage.label(),
                        elapsed(c.start),
                        limit(c)
                    )))
                }
            } else {
                lines.push(Line::plain("子の記録なし"))
            }
        }
        if self.focus == 2 || !compact {
            lines.push(Line::heading(
                self.focus == 2,
                format!(
                    "履歴  {}/{}   {}",
                    (hist + 1).min(t.history.len()),
                    t.history.len(),
                    if self.history.is_none() {
                        "末尾追従"
                    } else {
                        "選択固定"
                    }
                ),
            ));
            let n = h.saturating_sub(lines.len() + 1);
            let first = window(hist, t.history.len(), n);
            for (i, (at, e, _)) in t.history.iter().enumerate().skip(first).take(n) {
                let pointer = if i == hist { ">" } else { " " };
                lines.push(Line::plain(format!(
                    "{pointer} +{}  {}",
                    elapsed(*at),
                    describe(*e)
                )));
            }
        }
    }
}

fn child_pid(c: &Child) -> String {
    c.pid.map_or_else(|| "─".into(), |n| n.to_string())
}
fn limit(c: &Child) -> String {
    if c.limit == 0 {
        "なし".into()
    } else {
        duration(c.limit)
    }
}
fn child_time(c: &Child, ms: u64) -> String {
    match c.exit {
        Some(Event::Exit {
            duration_ms: Some(d),
            ..
        }) => duration(d),
        None if c.running() => duration(ms.saturating_sub(c.start)),
        _ => "─".into(),
    }
}
fn child_result(c: &Child, fresh: Freshness) -> String {
    if let Some(event) = c.exit {
        return exit_text(event);
    }
    if c.pid.is_none() {
        return "起動失敗".into();
    }
    if matches!(fresh, Freshness::Stale | Freshness::Broken) {
        return "最終確認時に実行中".into();
    }
    "実行中".into()
}
