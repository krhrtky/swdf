use super::{
    replay::{Freshness, Reader},
    storage::Scope,
    wire::*,
};
use std::{
    fs::{self, File},
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    time::{Duration, Instant},
};
use tempfile::TempDir;

const ID: &str = "34fae210000000000000000000000001";
fn example() -> &'static str {
    r#"{"v":1,"run":"34fae210000000000000000000000001","seq":1,"ms":0,"type":"start","atMs":1798680600000,"pid":4210,"mode":"local","apply":false}
{"v":1,"run":"34fae210000000000000000000000001","seq":2,"ms":1,"type":"step","id":1,"stage":"VERIFY"}
{"v":1,"run":"34fae210000000000000000000000001","seq":3,"ms":2,"type":"child","id":1,"step":1,"program":"target","role":"CONTROL","limitMs":10000,"pid":4211}
{"v":1,"run":"34fae210000000000000000000000001","seq":4,"ms":23,"type":"exit","id":1,"code":1,"durationMs":21}
"#
}

fn home() -> TempDir {
    let dir = tempfile::tempdir_in(std::env::current_exe().unwrap().parent().unwrap()).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}
fn scope(home: &TempDir) -> Scope {
    Scope::at(home.path(), &home.path().join("work"), true).unwrap()
}

fn fixture() -> (TempDir, Scope, File, Reader, Instant) {
    let dir = home();
    let scope = scope(&dir);
    let mut file = scope.create(ID).unwrap();
    file.write_all(example().as_bytes()).unwrap();
    let now = Instant::now();
    let mut reader = Reader::new(ID.into(), now);
    reader.refresh(Some(&scope), now);
    assert_eq!(reader.freshness(now), Freshness::Unknown);
    assert_eq!(reader.trace.children.len(), 1);
    assert!(!reader.trace.children[0].running());
    (dir, scope, file, reader, now)
}
fn append(file: &mut File, seq: u64, ms: u64, fields: &str) {
    writeln!(
        file,
        r#"{{"v":1,"run":"{ID}","seq":{seq},"ms":{ms},{fields}}}"#
    )
    .unwrap();
}

#[test]
fn incomplete_tail_waits_and_beats_do_not_rewind_elapsed_time() {
    let (_home, s, mut f, mut r, now) = fixture();
    write!(
        f,
        r#"{{"v":1,"run":"{ID}","seq":5,"ms":250,"type":"beat"}}"#
    )
    .unwrap();
    r.refresh(Some(&s), now);
    assert_eq!(
        r.freshness(now + Duration::from_millis(2999)),
        Freshness::Unknown
    );
    let later = now + Duration::from_secs(3);
    assert_eq!(r.freshness(later), Freshness::Stale);
    writeln!(f).unwrap();
    r.refresh(Some(&s), later);
    assert_eq!(r.freshness(later), Freshness::Live);
    assert_eq!(
        r.freshness(later + Duration::from_millis(2999)),
        Freshness::Live
    );
    assert_eq!(
        r.freshness(later + Duration::from_millis(3000)),
        Freshness::Stale
    );
    append(&mut f, 6, 24, r#""type":"end","result":"SUCCESS""#);
    r.refresh(Some(&s), later);
    assert_eq!(r.trace.ms, 250);
    assert_eq!(r.freshness(later + Duration::from_secs(5)), Freshness::End);
    append(&mut f, 7, 255, r#""type":"beat""#);
    r.refresh(Some(&s), later);
    assert_eq!(r.freshness(later), Freshness::Broken);
}

#[test]
fn invalid_rows_preserve_the_valid_prefix_and_never_recover_from_a_later_end() {
    for fields in [
        r#""type":"beat","extra":"unexpected""#,
        r#""type":"beat","seq":5"#,
        r#""type":"mark","state":"NEW""#,
        r#""type":"mark","state":"FIX""#,
        r#""type":"mark","state":"HELD","reason":"not a reason""#,
        r#""type":"step","id":2,"stage":"VERIFY","profile":null"#,
        r#""type":"step","id":3,"stage":"VERIFY""#,
        r#""type":"exit","id":1,"code":0,"durationMs":20"#,
        r#""type":"child","id":2,"step":9,"program":"git","role":"GIT_READ","limitMs":0,"pid":31"#,
        r#""type":"gap","reason":"SIZE_LIMIT""#,
    ] {
        let (_home, s, mut f, mut r, now) = fixture();
        append(&mut f, 5, 24, fields);
        append(&mut f, 6, 26, r#""type":"end","result":"SUCCESS""#);
        r.refresh(Some(&s), now);
        assert_eq!(r.freshness(now), Freshness::Broken, "{fields}");
        assert_eq!(r.trace.end, None);
        assert_eq!(r.trace.children.len(), 1);
    }
}

#[test]
fn pid_reuse_and_termination_errors_are_separate_from_worker_result() {
    let (_home, s, mut f, mut r, now) = fixture();
    append(
        &mut f,
        5,
        24,
        r#""type":"child","id":2,"step":1,"program":"target","role":"INPUT","limitMs":200,"pid":4211"#,
    );
    append(
        &mut f,
        6,
        25,
        r#""type":"exit","id":2,"error":"STOP_UNKNOWN""#,
    );
    append(
        &mut f,
        7,
        26,
        r#""type":"spawn_error","id":3,"step":1,"program":"target","role":"CONTROL","limitMs":5"#,
    );
    append(&mut f, 8, 27, r#""type":"end","result":"FAILURE""#);
    r.refresh(Some(&s), now);
    assert_eq!(r.freshness(now), Freshness::End);
    assert_eq!(r.trace.children.len(), 3);
    assert_eq!(r.trace.children[0].pid, r.trace.children[1].pid);
    assert_eq!(r.trace.children[2].pid, None);
    assert_eq!(r.trace.end, Some(End::Failure));
}

#[test]
fn rejects_missing_exit_and_truncation_or_replacement() {
    let (_home, scope, mut file, mut reader, now) = fixture();
    append(&mut file, 5, 24, r#""type":"end","result":"SUCCESS""#);
    reader.refresh(Some(&scope), now);
    assert_eq!(reader.freshness(now), Freshness::End);
    file.write_all(b"{").unwrap();
    reader.refresh(Some(&scope), now);
    assert_eq!(reader.freshness(now), Freshness::Broken);

    for fault in 0..3 {
        let (_home, s, mut f, mut r, now) = fixture();
        match fault {
            0 => {
                append(
                    &mut f,
                    5,
                    24,
                    r#""type":"child","id":2,"step":1,"program":"git","role":"GIT_READ","limitMs":0,"pid":31"#,
                );
                append(&mut f, 6, 25, r#""type":"end","result":"SUCCESS""#);
            }
            1 => f.set_len(1).unwrap(),
            _ => {
                let path = log_path(&_home);
                fs::remove_file(path).unwrap();
                s.create(ID)
                    .unwrap()
                    .write_all(example().as_bytes())
                    .unwrap();
            }
        }
        r.refresh(Some(&s), now);
        assert_eq!(r.freshness(now), Freshness::Broken);
        assert_eq!(r.trace.end, None);
    }
}

fn log_path(home: &TempDir) -> std::path::PathBuf {
    home.path()
        .join(".local/state/swdf/watch")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join(format!("{ID}.jsonl"))
}

#[test]
fn zero_file_limit_does_not_terminate_the_worker() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    use std::{
        os::unix::process::CommandExt,
        process::{Command, ExitCode},
    };

    if getrlimit(Resource::Fsize).current == Some(0) {
        let result = super::record(Mode::Local, false, || Ok(ExitCode::SUCCESS));
        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
        return;
    }

    let dir = home();
    let cwd = dir.path().join("work");
    fs::create_dir(&cwd).unwrap();
    let mut test = Command::new(std::env::current_exe().unwrap());
    test.args([
        "--exact",
        "watch::tests::zero_file_limit_does_not_terminate_the_worker",
    ])
    .env("HOME", dir.path())
    .current_dir(cwd);
    let limit = Rlimit {
        current: Some(0),
        maximum: Some(0),
    };
    // 他のテストと共有するプロセスの上限を変更しない。
    unsafe {
        test.pre_exec(move || setrlimit(Resource::Fsize, limit).map_err(Into::into));
    }
    let output = test.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(dir.path().join(".local/state/swdf/watch").is_dir());
}

#[test]
fn overlapping_workdirs_are_rejected_before_creating_any_parent() {
    let root = home();
    let cwd = root.path().join("launch");
    let home = root.path().join("h");
    fs::create_dir(&cwd).unwrap();
    fs::create_dir(&home).unwrap();
    symlink(&home, cwd.join("alias")).unwrap();
    for dir in [
        home.clone(),
        "../h".into(),
        home.join(".local"),
        home.join(".local/state/swdf/watch"),
        "alias/.local/state".into(),
    ] {
        assert!(Scope::open_at(&home, &cwd, true, &[cwd.clone(), dir]).is_err());
        assert!(home.read_dir().unwrap().next().is_none());
    }
    let separate = home.join("new-work");
    let scope = Scope::open_at(&home, &cwd, true, &[separate.clone(), cwd.clone()]).unwrap();
    scope.create(ID).unwrap();
    assert!(!separate.exists());
}

#[test]
fn workdir_spelling_cannot_alias_a_storage_parent() {
    let dir = home();
    let work = dir.path().join(".LOCAL");
    fs::create_dir(&work).unwrap();
    let aliases_parent = dir.path().join(".local").exists();
    let result = Scope::open_at(
        dir.path(),
        &dir.path().join("launch"),
        true,
        std::slice::from_ref(&work),
    );
    assert_eq!(result.is_err(), aliases_parent);
    assert!(work.read_dir().unwrap().next().is_none());
}

#[test]
fn only_private_single_link_regular_files_can_be_read() {
    let dir = home();
    assert!(Scope::at(dir.path(), dir.path(), true).is_err());
    assert!(Scope::at(dir.path(), &dir.path().join("work"), false).is_err());
    assert!(!dir.path().join(".local").exists());
    let s = scope(&dir);
    let f = s.create(ID).unwrap();
    assert!(s.create(ID).is_err());
    let path = log_path(&dir);
    let other = dir.path().join("other");
    fs::hard_link(&path, &other).unwrap();
    assert!(s.read(ID).is_err());
    fs::remove_file(&path).unwrap();
    symlink(&other, &path).unwrap();
    assert!(s.read(ID).is_err());
    fs::remove_file(&path).unwrap();
    fs::rename(&other, &path).unwrap();
    f.set_permissions(fs::Permissions::from_mode(0o644))
        .unwrap();
    assert!(s.read(ID).is_err());
    fs::set_permissions(
        dir.path().join(".local/state/swdf/watch"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert!(Scope::at(dir.path(), &dir.path().join("work"), true).is_err());
}

#[test]
fn linked_home_or_watch_directory_is_never_a_destination() {
    let root = home();
    let real = root.path().join("real");
    fs::create_dir(&real).unwrap();
    let link = root.path().join("link");
    symlink(&real, &link).unwrap();
    let cwd = root.path().join("work");
    assert!(Scope::at(&link.join(""), &cwd, true).is_err());
    assert!(!real.join(".local").exists());
    let parent = root.path().join(".local/state/swdf");
    fs::create_dir_all(&parent).unwrap();
    symlink(&real, parent.join("watch")).unwrap();
    assert!(Scope::at(root.path(), &cwd, true).is_err());
    assert!(Scope::at(root.path(), &cwd, false).is_err());
    assert!(real.read_dir().unwrap().next().is_none());
}

#[test]
fn wrong_sequence_time_version_or_run_and_long_lines_break_replay() {
    for bad in [
        format!(r#"{{"v":1,"run":"{ID}","seq":6,"ms":24,"type":"beat"}}"#),
        format!(r#"{{"v":1,"run":"{ID}","seq":5,"ms":22,"type":"end","result":"SUCCESS"}}"#),
        format!(r#"{{"v":2,"run":"{ID}","seq":5,"ms":24,"type":"beat"}}"#),
        format!(
            r#"{{"v":1,"run":"{}","seq":5,"ms":24,"type":"beat"}}"#,
            "a".repeat(32)
        ),
        " ".repeat(LINE),
    ] {
        let (_home, s, mut f, mut r, now) = fixture();
        writeln!(f, "{bad}").unwrap();
        r.refresh(Some(&s), now);
        assert_eq!(r.freshness(now), Freshness::Broken);
        assert_eq!(r.trace.ms, 23);
        assert!(r.trace.end.is_none());
    }
}
