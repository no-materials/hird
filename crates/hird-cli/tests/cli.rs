// Copyright 2026 the Hird Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! End-to-end coverage of the `hird` binary: every subcommand, plus the
//! entry-point and Erlang-detection error paths. BEAM-dependent tests are
//! skipped (with a note) when `erlc` is not on the `PATH`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// A self-contained program with a tool, a mock handler, and `fn main`.
const PING: &str = "tool Ping : { msg: String } -> String\n\
     fn fake_ping(args: { msg: String }) -> String ! {} = \"pong\"\n\
     fn main() ! {} =\n\
       handle { Tool<Ping> -> fake_ping } in\n\
         match ping({ msg: \"hi\" }) { _ -> () }";

/// A tool returning a list, taken apart by list patterns and rebuilt with a
/// `..tail`; each `Report` call records a value computed from it.
const LISTS: &str = "tool Tasks : { n: Int } -> List<Int>\n\
     tool Report : { total: Int } -> ()\n\
     fn sum(l: List<Int>) -> Int = match l { [] -> 0, [x, ..rest] -> x + sum(rest) }\n\
     fn second(l: List<Int>) -> Int = match l { [_, y, .._] -> y, _ -> 0 }\n\
     fn doubled(l: List<Int>) -> List<Int> = match l { [] -> [], [x, ..rest] -> [x * 2, ..doubled(rest)] }\n\
     fn fake_tasks(args: { n: Int }) -> List<Int> = [args.n, 20, 300]\n\
     fn fake_report(args: { total: Int }) -> () = ()\n\
     fn main() ! {} =\n\
       handle { Tool<Tasks> -> fake_tasks, Tool<Report> -> fake_report } in\n\
         let l = tasks({ n: 1 }) in\n\
         report({ total: sum(l) });\n\
         report({ total: second(l) });\n\
         report({ total: sum(doubled([5, ..l])) })";

/// Strings joined with `++` from literals, a parameter, record fields, and
/// a tool result; each `Say` call records the joined line.
const CONCAT: &str = "tool Say : { line: String } -> String\n\
     fn fake_say(args: { line: String }) -> String = args.line ++ \"!\"\n\
     fn greet(name: String) -> String = \"hello, \" ++ name\n\
     fn main() ! {} =\n\
       handle { Tool<Say> -> fake_say } in\n\
         let who = { first: \"hir\", last: \"ð\" } in\n\
         let echoed = say({ line: greet(who.first ++ who.last) }) in\n\
         match say({ line: echoed ++ \" \" ++ say({ line: \"again\" }) }) { _ -> () }";

/// An actor and supervisor module with a tool, for the effect graph.
const PLANNER: &str = "type Path = Path(String)\n\
     type RepoState = RepoState(String)\n\
     type St = St(Int)\n\
     tool ReadRepo : { path: Path } -> RepoState\n\
     fn read(p: Path, st: St) -> St ! {Tool<ReadRepo>} =\n\
       match read_repo({ path: p }) { _ -> st }\n\
     fn default_config() -> St = St(0)\n\
     actor Planner {\n\
       state: St,\n\
       message: PlannerMsg = | PlanRepo(Path),\n\
       init: fn(c: St) ! {} = c,\n\
       handle PlanRepo(p), st ! {Tool<ReadRepo>} = Continue(read(p, st)),\n\
     } ! {Tool<ReadRepo>}\n\
     supervisor PlannerSup {\n\
       strategy: one_for_one,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: planner, actor: Planner, start_args: default_config(), restart: permanent },\n\
       ]\n\
     }";

/// A standing program: a supervised actor that logs each note it is sent,
/// and a `main` that supervises it, sends one note, then stands.
const STANDING: &str = "type St = St(Int)\n\
     tool Log : { message: String } -> ()\n\
     fn fake_log(args: { message: String }) -> () = ()\n\
     fn config() -> St = St(0)\n\
     actor Keeper {\n\
       state: St,\n\
       message: KeeperMsg = | Note(String),\n\
       init: fn(c: St) ! {} = c,\n\
       handle Note(m), st ! {Tool<Log>} = match log({ message: m }) { _ -> Continue(st) },\n\
     } ! {Tool<Log>}\n\
     supervisor KeeperSup {\n\
       strategy: one_for_one,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: keeper, actor: Keeper, start_args: config(), restart: permanent },\n\
       ]\n\
     }\n\
     fn main() ! {Install, Supervise, Send<KeeperMsg>, Stand} =\n\
       install { Tool<Log> -> fake_log } in\n\
       let u = supervise(KeeperSup) in\n\
       let s = send(child(KeeperSup, keeper), Note(\"standing\")) in\n\
       stand()";

/// A standing program whose two actors stop themselves deliberately: the
/// permanent one is restarted (its init logs again), the transient one
/// stays stopped (its init logs exactly once).
const STOPPING: &str = "type St = St(Int)\n\
     tool Log : { message: String } -> ()\n\
     fn fake_log(args: { message: String }) -> () = ()\n\
     fn config() -> St = St(0)\n\
     actor Keeper {\n\
       state: St,\n\
       message: KeeperMsg = | Rest,\n\
       init: fn(c: St) ! {Tool<Log>} =\n\
         match log({ message: \"keeper up\" }) { _ -> c },\n\
       handle Rest, _ ! {} = Stop,\n\
     } ! {Tool<Log>}\n\
     actor Drifter {\n\
       state: St,\n\
       message: DrifterMsg = | Leave,\n\
       init: fn(c: St) ! {Tool<Log>} =\n\
         match log({ message: \"drifter up\" }) { _ -> c },\n\
       handle Leave, _ ! {} = Stop,\n\
     } ! {Tool<Log>}\n\
     supervisor MixedSup {\n\
       strategy: one_for_one,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: keeper, actor: Keeper, start_args: config(), restart: permanent },\n\
         { id: drifter, actor: Drifter, start_args: config(), restart: transient },\n\
       ]\n\
     }\n\
     fn main() ! {Install, Supervise, Send<KeeperMsg>, Send<DrifterMsg>, Stand} =\n\
       install { Tool<Log> -> fake_log } in\n\
       let u = supervise(MixedSup) in\n\
       let s1 = send(child(MixedSup, keeper), Rest) in\n\
       let s2 = send(child(MixedSup, drifter), Leave) in\n\
       stand()";

/// A standing program with two permanent actors under a `one_for_all`
/// supervisor: stopping the last child restarts the whole group, so both
/// inits log a second time.
const ALL: &str = "type St = St(Int)\n\
     tool Log : { message: String } -> ()\n\
     fn fake_log(args: { message: String }) -> () = ()\n\
     fn config() -> St = St(0)\n\
     actor First {\n\
       state: St,\n\
       message: FirstMsg = | Rest,\n\
       init: fn(c: St) ! {Tool<Log>} =\n\
         match log({ message: \"first up\" }) { _ -> c },\n\
       handle Rest, _ ! {} = Stop,\n\
     } ! {Tool<Log>}\n\
     actor Last {\n\
       state: St,\n\
       message: LastMsg = | Leave,\n\
       init: fn(c: St) ! {Tool<Log>} =\n\
         match log({ message: \"last up\" }) { _ -> c },\n\
       handle Leave, _ ! {} = Stop,\n\
     } ! {Tool<Log>}\n\
     supervisor AllSup {\n\
       strategy: one_for_all,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: first, actor: First, start_args: config(), restart: permanent },\n\
         { id: last, actor: Last, start_args: config(), restart: permanent },\n\
       ]\n\
     }\n\
     fn main() ! {Install, Supervise, Send<LastMsg>, Stand} =\n\
       install { Tool<Log> -> fake_log } in\n\
       let u = supervise(AllSup) in\n\
       let s = send(child(AllSup, last), Leave) in\n\
       stand()";

/// A standing program with three permanent actors under a `rest_for_one`
/// supervisor: stopping the middle child restarts it and the later sibling,
/// while the earlier one keeps standing (its init logs exactly once).
const REST: &str = "type St = St(Int)\n\
     tool Log : { message: String } -> ()\n\
     fn fake_log(args: { message: String }) -> () = ()\n\
     fn config() -> St = St(0)\n\
     actor First {\n\
       state: St,\n\
       message: FirstMsg = | Rest,\n\
       init: fn(c: St) ! {Tool<Log>} =\n\
         match log({ message: \"first up\" }) { _ -> c },\n\
       handle Rest, _ ! {} = Stop,\n\
     } ! {Tool<Log>}\n\
     actor Middle {\n\
       state: St,\n\
       message: MiddleMsg = | Leave,\n\
       init: fn(c: St) ! {Tool<Log>} =\n\
         match log({ message: \"middle up\" }) { _ -> c },\n\
       handle Leave, _ ! {} = Stop,\n\
     } ! {Tool<Log>}\n\
     actor Last {\n\
       state: St,\n\
       message: LastMsg = | Nap,\n\
       init: fn(c: St) ! {Tool<Log>} =\n\
         match log({ message: \"last up\" }) { _ -> c },\n\
       handle Nap, _ ! {} = Stop,\n\
     } ! {Tool<Log>}\n\
     supervisor RestSup {\n\
       strategy: rest_for_one,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: first, actor: First, start_args: config(), restart: permanent },\n\
         { id: middle, actor: Middle, start_args: config(), restart: permanent },\n\
         { id: last, actor: Last, start_args: config(), restart: permanent },\n\
       ]\n\
     }\n\
     fn main() ! {Install, Supervise, Send<MiddleMsg>, Stand} =\n\
       install { Tool<Log> -> fake_log } in\n\
       let u = supervise(RestSup) in\n\
       let s = send(child(RestSup, middle), Leave) in\n\
       stand()";

/// A program whose `main` leaks a tool effect (no `handle` block).
const LEAKY: &str = "tool Ping : { msg: String } -> String\n\
     fn main() ! {Tool<Ping>} = match ping({ msg: \"hi\" }) { _ -> () }";

/// A module with no `fn main`.
const LIB: &str = "fn helper(x: Int) -> Int = x + 1";

/// A file with a type error.
const BAD: &str = "fn add(x: Int) -> Int = x + \"no\"";

/// The `hird` binary, on the build cache every test binary shares.
fn hird_command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hird"));
    command.env(
        "HIRD_CACHE_DIR",
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("hird-cache"),
    );
    command
}

/// Runs the `hird` binary with `args`, panicking if it cannot be spawned.
fn hird(args: &[&str]) -> Output {
    hird_command()
        .args(args)
        .output()
        .expect("spawn the hird binary")
}

/// A fresh scratch directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("clear scratch dir");
    }
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// Writes `source` as `<dir>/<name>`, returning the path as a `String`.
fn write(dir: &Path, name: &str, source: &str) -> String {
    let path = dir.join(name);
    fs::write(&path, source).expect("write test source");
    path.display().to_string()
}

/// Whether `erlc` is on `PATH` (BEAM-dependent tests skip otherwise),
/// looked up rather than spawned: any `erlc` run boots an emulator.
/// Setting `HIRD_REQUIRE_BEAM` refuses the skip: where Erlang is meant to
/// be installed, a missing toolchain is a failure, not a quiet pass.
fn erlang_available() -> bool {
    let erlc = format!("erlc{}", std::env::consts::EXE_SUFFIX);
    let on_path = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(&erlc).is_file()));
    if on_path {
        return true;
    }
    assert!(
        std::env::var_os("HIRD_REQUIRE_BEAM").is_none(),
        "HIRD_REQUIRE_BEAM is set but erlc is not on PATH"
    );
    false
}

/// The captured stderr as UTF-8.
fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The captured stdout as UTF-8.
fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Blanks every `"timestamp":"…"` value, which differs across runs.
fn strip_timestamps(log: &str) -> String {
    let key = "\"timestamp\":\"";
    let mut out = String::new();
    let mut rest = log;
    while let Some(i) = rest.find(key) {
        let start = i + key.len();
        out.push_str(&rest[..start]);
        let end = start + rest[start..].find('"').expect("unterminated timestamp");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn check_passes_a_valid_program() {
    let dir = scratch("check_ok");
    let file = write(&dir, "main.hird", PING);
    let output = hird(&["check", &file]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("checked 1 module(s)"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn check_reports_type_errors_with_spans() {
    let dir = scratch("check_bad");
    let file = write(&dir, "bad.hird", BAD);
    let output = hird(&["check", &file]);
    assert!(!output.status.success(), "type errors must fail the check");
    let err = stderr(&output);
    assert!(err.contains("type mismatch"), "stderr: {err}");
    assert!(err.contains("bad.hird"), "report names the file: {err}");
}

#[test]
fn check_walks_a_directory_of_modules() {
    let dir = scratch("check_dir");
    write(&dir, "main.hird", PING);
    write(&dir, "util.hird", LIB);
    let output = hird(&["check", &dir.display().to_string()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("checked 2 module(s)"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn build_produces_erl_runtime_boot_and_beam() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("build_ok");
    let file = write(&dir, "main.hird", PING);
    let out_dir = dir.join("out");
    let output = hird(&["build", &file, "-o", &out_dir.display().to_string()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    for name in [
        "hird_main.erl",
        "hird_main.beam",
        "hird_boot.erl",
        "hird_boot.beam",
        "hird_audit.erl",
        "hird_tool_dispatch.beam",
    ] {
        assert!(out_dir.join(name).exists(), "missing {name}");
    }
}

#[test]
fn build_rejects_main_with_unhandled_tool_effects() {
    let dir = scratch("build_leaky");
    let file = write(&dir, "main.hird", LEAKY);
    let out_dir = dir.join("out");
    let output = hird(&["build", &file, "-o", &out_dir.display().to_string()]);
    assert!(!output.status.success(), "a leaky main must fail the build");
    assert!(
        stderr(&output).contains("unhandled tool effects"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn run_executes_on_beam_and_audits_tool_calls() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_ok");
    let file = write(&dir, "main.hird", PING);
    let out_dir = dir.join("out");
    let output = hird(&["run", &file, "-o", &out_dir.display().to_string()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("\"tool\":\"Ping\""), "stdout: {out}");
    assert!(
        out.contains("\"result\":{\"ok\":\"pong\"}"),
        "stdout: {out}"
    );
    assert!(
        out.contains("\"caller\":\"Main.main@main\""),
        "stdout: {out}"
    );
}

#[test]
fn run_takes_a_tool_result_list_apart() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_lists");
    let file = write(&dir, "main.hird", LISTS);
    let out_dir = dir.join("out");
    let output = hird(&["run", &file, "-o", &out_dir.display().to_string()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(
        out.contains("\"result\":{\"ok\":[1,20,300]}"),
        "stdout: {out}"
    );
    assert!(out.contains("\"args\":{\"total\":321}"), "stdout: {out}");
    assert!(out.contains("\"args\":{\"total\":20}"), "stdout: {out}");
    assert!(out.contains("\"args\":{\"total\":652}"), "stdout: {out}");
}

#[test]
fn run_joins_strings() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_concat");
    let file = write(&dir, "main.hird", CONCAT);
    let out_dir = dir.join("out");
    let output = hird(&["run", &file, "-o", &out_dir.display().to_string()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(
        out.contains("\"args\":{\"line\":\"hello, hirð\"},\"result\":{\"ok\":\"hello, hirð!\"}"),
        "stdout: {out}"
    );
    assert!(
        out.contains("\"args\":{\"line\":\"hello, hirð! again!\"}"),
        "stdout: {out}"
    );
}

#[test]
fn run_audit_file_redirects_the_audit_stream() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_audit_file");
    let file = write(&dir, "main.hird", PING);

    let plain_out = dir.join("out_plain");
    let plain = hird(&["run", &file, "-o", &plain_out.display().to_string()]);
    assert!(plain.status.success(), "stderr: {}", stderr(&plain));

    let audit = dir.join("audit.jsonl");
    let flagged_out = dir.join("out_flagged");
    let flagged = hird(&[
        "run",
        &file,
        "-o",
        &flagged_out.display().to_string(),
        "--audit-file",
        &audit.display().to_string(),
    ]);
    assert!(flagged.status.success(), "stderr: {}", stderr(&flagged));
    assert_eq!(
        stdout(&flagged),
        "",
        "no audit lines may reach stdout with --audit-file"
    );
    let logged = fs::read_to_string(&audit).expect("read the audit file");
    assert_eq!(
        strip_timestamps(&logged),
        strip_timestamps(&stdout(&plain)),
        "the audit file must carry the stream an unflagged run prints"
    );
}

/// Tool calls in a burst, then a crash in `main`.
const CRASH_AFTER_BURST: &str = "tool Ping : { msg: String } -> String\n\
     fn fake_ping(args: { msg: String }) -> String ! {} = \"pong\"\n\
     fn pings(n: Int) -> () ! {Tool<Ping>} =\n\
       if n == 0 then () else match ping({ msg: \"hi\" }) { _ -> pings(n - 1) }\n\
     fn main() -> () ! {} =\n\
       handle { Tool<Ping> -> fake_ping } in\n\
         let u = pings(20000) in crash!(\"after the burst\")";

/// A crashing `main` still flushes every record it logged, to either sink.
#[test]
fn run_crash_flushes_the_audit_sink() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_crash_flush");
    let file = write(&dir, "main.hird", CRASH_AFTER_BURST);

    let audit = dir.join("audit.jsonl");
    let to_file = hird(&[
        "run",
        &file,
        "-o",
        &dir.join("out_file").display().to_string(),
        "--audit-file",
        &audit.display().to_string(),
    ]);
    assert!(!to_file.status.success(), "the crash must fail the run");
    assert!(
        stderr(&to_file).contains("after the burst"),
        "stderr: {}",
        stderr(&to_file)
    );
    let logged = fs::read_to_string(&audit).expect("read the audit file");
    assert_eq!(logged.lines().count(), 20000, "file sink lost records");

    let to_stdout = hird(&[
        "run",
        &file,
        "-o",
        &dir.join("out_stdout").display().to_string(),
    ]);
    assert!(!to_stdout.status.success(), "the crash must fail the run");
    let printed = stdout(&to_stdout);
    assert_eq!(
        printed
            .lines()
            .filter(|l| l.contains("\"tool\":\"Ping\""))
            .count(),
        20000,
        "stdout sink lost records"
    );
}

/// Both handlers capture the same counter. Reading it from Erlang after
/// replay distinguishes a served result from a second live computation.
#[test]
fn metered_actor_replays_without_running_handlers() {
    if !erlang_available() {
        return;
    }
    let dir = scratch("metered_actor");
    let file = write(
        &dir,
        "meter.hird",
        r#"
tool Llm : { tokens: Int } -> Int
tool Usage : { id: Int } -> Int

fn meter(c: Counter, a: { tokens: Int }) -> Int ! {Tally} = tally(c, a.tokens)

actor Worker {
  state: Int,
  message: Msg = | Run(ReplyTo<Int>),
  init: fn(n: Int) ! {} = n,
  handle Run(to), s ! {Tool<Llm>, Tool<Usage>, Send<Int>} =
    let first = llm({ tokens: 3 }) in
    let second = llm({ tokens: first + 1 }) in
    reply(to, usage({ id: second })); Continue(s),
} ! {Tool<Llm>, Tool<Usage>, Send<Int>}

pub fn run(c: Counter) -> () ! {Install, Spawn<Msg>, Send<Msg>, Await<Int>} =
  install {
    Tool<Llm> -> \a -> meter(c, a),
    Tool<Usage> -> \a -> tally(c, 0)
  } in
  let worker = spawn(Worker, 0) in
  if request(worker, Run) == 7 then () else crash!("bad total")

fn main() -> () ! {Counter, Install, Spawn<Msg>, Send<Msg>, Await<Int>} =
  run(counter())
"#,
    );
    let out = dir.join("out");
    let log = dir.join("live.jsonl");
    let live = hird(&[
        "run",
        &file,
        "-o",
        out.to_str().unwrap(),
        "--audit-file",
        log.to_str().unwrap(),
    ]);
    assert!(live.status.success(), "{}", stderr(&live));
    let records = fs::read_to_string(&log).unwrap();
    assert_eq!(records.lines().count(), 3, "{records}");
    assert_eq!(records.matches("\"tool\":\"Llm\"").count(), 2);
    assert!(
        records.contains("\"tool\":\"Usage\",\"args\":{\"id\":7},\"result\":{\"ok\":7}"),
        "{records}"
    );

    let replay = Command::new("erl")
        .current_dir(&dir)
        .args([
            "-noshell",
            "-pa",
            "out",
            "-eval",
            r#"
            Table = hird_meter:hird_tools@(),
            {ok, _} = hird_audit:start_link([{sink, stdout}, {tools, Table}]),
            {ok, _} = hird_replay:start_link("live.jsonl", [Table]),
            ok = hird_process:name(<<"main">>),
            C = hird_counter_rt:new(),
            ok = hird_meter:run(C, #{}),
            ok = hird_replay:finish(),
            ok = hird_audit:sync(),
            0 = hird_counter_rt:tally(C, 0),
            halt(0)."#,
        ])
        .output()
        .unwrap();
    assert!(
        replay.status.success(),
        "{} {}",
        stdout(&replay),
        stderr(&replay)
    );
    assert_eq!(
        strip_timestamps(&stdout(&replay)),
        strip_timestamps(&records)
    );
}

/// An effectful handler expression is evaluated once when the arm binds.
#[test]
fn computed_handler_keeps_one_counter() {
    if !erlang_available() {
        return;
    }
    let dir = scratch("computed_handler");
    let file = write(
        &dir,
        "computed.hird",
        r#"
tool NextCount : { id: Int } -> Int
fn make(c: Counter) -> ({ id: Int }) -> Int ! {Tally} = \a -> tally(c, 1)
fn main() -> () ! {Counter} =
  handle { Tool<NextCount> -> make(counter()) } in
  let _ = next_count({ id: 1 }) in
  if next_count({ id: 2 }) == 2 then () else crash!("counter was recreated")
"#,
    );
    let run = hird(&["run", &file, "-o", dir.join("out").to_str().unwrap()]);
    assert!(run.status.success(), "{}", stderr(&run));
}

/// A handler can hide a tool call behind its own lexical handle. Neither
/// invocation can be recorded because replay would skip the inner one.
#[test]
fn nested_dispatch_from_installed_handler_writes_no_record() {
    if !erlang_available() {
        return;
    }
    let dir = scratch("nested_dispatch");
    let file = write(
        &dir,
        "nested.hird",
        r#"
tool Outer : { n: Int } -> ()
tool Log : { n: Int } -> ()
fn nested(a: { n: Int }) -> () = handle { Tool<Log> -> \x -> () } in log(a)
actor Worker {
  state: Int,
  message: Msg = | Tick,
  init: fn(n: Int) ! {Tool<Outer>} = outer({ n: n }); n,
  handle Tick, s ! {} = Continue(s),
} ! {Tool<Outer>}
fn main() -> () ! {Install, Spawn<Msg>} =
  install { Tool<Outer> -> nested } in let _ = spawn(Worker, 0) in ()
"#,
    );
    let log = dir.join("log.jsonl");
    let run = hird(&[
        "run",
        &file,
        "-o",
        dir.join("out").to_str().unwrap(),
        "--audit-file",
        log.to_str().unwrap(),
    ]);
    assert!(!run.status.success());
    assert!(
        stderr(&run).contains("{nested_dispatch,outer,log}"),
        "{}",
        stderr(&run)
    );
    assert!(fs::read(log).unwrap().is_empty());
}

#[test]
fn raised_handler_error_records_and_replays() {
    if !erlang_available() {
        return;
    }
    let dir = scratch("raised_error");
    let file = write(
        &dir,
        "failure.hird",
        r#"
type Failure = Denied(Int)
tool Claim : { id: Int } -> Int ! {Exn<Failure>}
fn handler(c: Counter, clock: Clock, a: { id: Int }) -> Int ! {Now, Tally, Exn<Failure>} =
  if compare_and_set(c, 0, now(clock)) then raise(Denied(a.id)) else 0
fn main() -> () ! {Counter, Clock, Exn<Failure>} =
  let c = counter() in let time = clock() in
  handle { Tool<Claim> -> \a -> handler(c, time, a) } in
    let _ = claim({ id: 8 }) in ()
"#,
    );
    let log = dir.join("err.jsonl");
    let out = dir.join("out");
    let run = |mode| {
        hird(&[
            "run",
            &file,
            "-o",
            out.to_str().unwrap(),
            mode,
            log.to_str().unwrap(),
        ])
    };
    let live = run("--audit-file");
    let records = fs::read_to_string(&log).expect("recorded error");
    assert_eq!(records.lines().count(), 1);
    assert!(
        records.contains(r#""err":{"ctor":"Denied","args":[8]}"#),
        "{records}"
    );
    let replay = run("--replay");
    for output in [&live, &replay] {
        assert!(!output.status.success());
        assert!(
            stderr(output).contains("{hird_exn,{denied,8}}"),
            "{}",
            stderr(output)
        );
    }
    assert_eq!(
        strip_timestamps(&stdout(&replay)),
        strip_timestamps(&records)
    );
}

#[test]
fn run_replay_reproduces_a_recorded_run() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_replay");
    let file = write(&dir, "main.hird", PING);

    let recorded = dir.join("recorded.jsonl");
    let record = hird(&[
        "run",
        &file,
        "-o",
        &dir.join("out_record").display().to_string(),
        "--audit-file",
        &recorded.display().to_string(),
    ]);
    assert!(record.status.success(), "stderr: {}", stderr(&record));

    let replayed = dir.join("replayed.jsonl");
    let replay = hird(&[
        "run",
        &file,
        "-o",
        &dir.join("out_replay").display().to_string(),
        "--replay",
        &recorded.display().to_string(),
        "--audit-file",
        &replayed.display().to_string(),
    ]);
    assert!(replay.status.success(), "stderr: {}", stderr(&replay));
    let recorded_log = fs::read_to_string(&recorded).expect("read the recorded log");
    let replayed_log = fs::read_to_string(&replayed).expect("read the replayed log");
    assert_eq!(
        strip_timestamps(&replayed_log),
        strip_timestamps(&recorded_log),
        "a replayed run must audit the recorded tool/args/result sequence"
    );
}

#[test]
fn run_replay_rejects_a_tampered_log() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_replay_tampered");
    let file = write(&dir, "main.hird", PING);

    let recorded = dir.join("recorded.jsonl");
    let record = hird(&[
        "run",
        &file,
        "-o",
        &dir.join("out_record").display().to_string(),
        "--audit-file",
        &recorded.display().to_string(),
    ]);
    assert!(record.status.success(), "stderr: {}", stderr(&record));

    let log = fs::read_to_string(&recorded).expect("read the recorded log");
    let tampered = log.replace("\"msg\":\"hi\"", "\"msg\":\"ho\"");
    assert_ne!(tampered, log, "the tamper must change the recorded args");
    fs::write(&recorded, tampered).expect("write the tampered log");

    let replay = hird(&[
        "run",
        &file,
        "-o",
        &dir.join("out_replay").display().to_string(),
        "--replay",
        &recorded.display().to_string(),
    ]);
    assert!(!replay.status.success(), "a tampered log must fail the run");
    let err = stderr(&replay);
    assert!(err.contains("replay_divergence"), "stderr: {err}");
    assert!(err.contains("args_mismatch"), "stderr: {err}");
    assert!(err.contains("position => 0"), "stderr: {err}");
}

/// The worker starts both calls again after a crash. Waiting on a sibling
/// lets main finish normally if the restarted worker consumes the log.
#[test]
fn run_replay_fails_even_if_a_restarted_worker_catches_up() {
    if !erlang_available() {
        return;
    }
    let dir = scratch("run_replay_restart");
    let file = write(
        &dir,
        "main.hird",
        r#"
tool Fetch : { n: Int } -> Int
type alias State = { done: Bool, waiting: Option<ReplyTo<Int>> }

actor Collector {
  state: State,
  message: Msg = | Wait(ReplyTo<Int>) | Done,
  init: fn(n: Int) = { done: False, waiting: None },
  handle Wait(to), st ! {Send<Int>} =
    if st.done then reply(to, 1); Stop else Continue({ done: False, waiting: Some(to) }),
  handle Done, st ! {Send<Int>} =
    match st.waiting {
      Some(to) -> reply(to, 1); Stop,
      None -> Continue({ done: True, waiting: None }),
    },
} ! {Send<Int>}

actor Worker {
  state: Int,
  message: Work = | Go,
  init: fn(n: Int) ! {Send<Work>} = send(self(), Go); n,
  handle Go, st ! {Tool<Fetch>, Send<Msg>} =
    let _ = fetch({ n: 1 }) in
    let _ = fetch({ n: 2 }) in
    send(child(WorkSup, collector), Done); Stop,
} ! {Send<Work>, Tool<Fetch>, Send<Msg>}

supervisor WorkSup {
  strategy: one_for_one,
  intensity: 2,
  period: 60,
  children: [
    { id: collector, actor: Collector, start_args: 0, restart: transient },
    { id: worker, actor: Worker, start_args: 0, restart: transient },
  ]
}

fn main() -> () ! {Install, Supervise, Send<Msg>, Await<Int>} =
  install { Tool<Fetch> -> \a -> 0 } in
  supervise(WorkSup);
  let _ = request(child(WorkSup, collector), Wait) in ()
"#,
    );
    let out = dir.join("out").display().to_string();
    let record = hird(&["run", &file, "-o", &out]);
    assert!(record.status.success(), "{}", stderr(&record));
    let log = stdout(&record);
    assert_eq!(log.lines().count(), 2, "{log}");
    let first = log.lines().next().unwrap();
    // Duplicating the first call lets the restart consume both remaining
    // records. Changing the second leaves every restart stuck there.
    for (tampered, consumed) in [
        (format!("{first}\n{log}"), 3),
        (log.replace("\"n\":2", "\"n\":7"), 1),
    ] {
        let path = write(&dir, "tampered.jsonl", &tampered);
        let replay = hird(&["run", &file, "-o", &out, "--replay", &path]);
        let reports = format!("{}{}", stderr(&replay), stdout(&replay));
        assert_eq!(replay.status.code(), Some(1), "{reports}");
        assert_eq!(
            stdout(&replay).matches("\"tool\":\"Fetch\"").count(),
            consumed,
            "{reports}"
        );
        assert!(reports.contains("replay_divergence"), "{reports}");
        assert!(reports.contains("WorkSup/worker"), "{reports}");
        assert!(reports.contains("args_mismatch"), "{reports}");
    }
}

/// Two supervised instances of one actor whose calls finish out of start
/// order: `main` sets the slow child working first, but the fast child's
/// call is logged first. Both inits call the tool too, so dispatch is
/// warm before the race and does not hold either worker back.
const RACE: &str = "type St = St(Int)\n\
     tool Work : { n: Int } -> Int\n\
     fn spin(n: Int, acc: Int) -> Int = if n == 0 then acc else spin(n - 1, acc + 1)\n\
     fn do_work(args: { n: Int }) -> Int = spin(args.n, 0)\n\
     actor Worker {\n\
       state: St,\n\
       message: WorkerMsg = | Go | Done(ReplyTo<Int>),\n\
       init: fn(c: St) ! {Tool<Work>} = match work({ n: 0 }) { _ -> c },\n\
       handle Go, St(n) ! {Tool<Work>} = Continue(St(work({ n: n }))),\n\
       handle Done(r), St(n) ! {Send<Int>} = let sent = reply(r, n) in Continue(St(n)),\n\
     } ! {Tool<Work>, Send<Int>}\n\
     supervisor WorkSup {\n\
       strategy: one_for_one,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: slow, actor: Worker, start_args: St(20000000), restart: permanent },\n\
         { id: fast, actor: Worker, start_args: St(1), restart: permanent },\n\
       ]\n\
     }\n\
     fn main() -> () ! {Install, Supervise, Send<WorkerMsg>, Await<Int>} =\n\
       install { Tool<Work> -> do_work } in\n\
       let u = supervise(WorkSup) in\n\
       let a = send(child(WorkSup, slow), Go) in\n\
       let b = send(child(WorkSup, fast), Go) in\n\
       match request(child(WorkSup, slow), Done) {\n\
         s -> match request(child(WorkSup, fast), Done) { f -> () },\n\
       }";

/// A log's lines, timestamps blanked, grouped by the process their caller
/// names (the part after `@`), each group in log order.
fn by_process(log: &str) -> BTreeMap<String, Vec<String>> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in strip_timestamps(log).lines() {
        let caller = line
            .split("\"caller\":\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("a caller field");
        let process = caller.split_once('@').map_or("", |(_, process)| process);
        groups
            .entry(String::from(process))
            .or_default()
            .push(String::from(line));
    }
    groups
}

/// [`RACE`] with spawned workers in place of supervised ones.
const SPAWNED_RACE: &str = "type St = St(Int)\n\
     tool Work : { n: Int } -> Int\n\
     fn spin(n: Int, acc: Int) -> Int = if n == 0 then acc else spin(n - 1, acc + 1)\n\
     fn do_work(args: { n: Int }) -> Int = spin(args.n, 0)\n\
     actor Worker {\n\
       state: St,\n\
       message: WorkerMsg = | Go | Done(ReplyTo<Int>),\n\
       init: fn(c: St) ! {Tool<Work>} = match work({ n: 0 }) { _ -> c },\n\
       handle Go, St(n) ! {Tool<Work>} = Continue(St(work({ n: n }))),\n\
       handle Done(r), St(n) ! {Send<Int>} = let sent = reply(r, n) in Continue(St(n)),\n\
     } ! {Tool<Work>, Send<Int>}\n\
     fn main() -> () ! {Install, Spawn<WorkerMsg>, Send<WorkerMsg>, Await<Int>} =\n\
       install { Tool<Work> -> do_work } in\n\
       let slow = spawn(Worker, St(20000000)) in\n\
       let fast = spawn(Worker, St(1)) in\n\
       let a = send(slow, Go) in\n\
       let b = send(fast, Go) in\n\
       match request(slow, Done) {\n\
         s -> match request(fast, Done) { f -> () },\n\
       }";

/// Records `program` with `--audit-file`, then replays that recording
/// with `--audit-file` again, both runs required to succeed: the recorded
/// and the replayed log, in that order.
fn record_and_replay(name: &str, program: &str) -> (String, String) {
    let dir = scratch(name);
    let file = write(&dir, "main.hird", program);

    let recorded = dir.join("recorded.jsonl");
    let record = hird(&[
        "run",
        &file,
        "-o",
        &dir.join("out_record").display().to_string(),
        "--audit-file",
        &recorded.display().to_string(),
    ]);
    assert!(record.status.success(), "stderr: {}", stderr(&record));
    let recorded_log = fs::read_to_string(&recorded).expect("read the recorded log");

    let replayed = dir.join("replayed.jsonl");
    let replay = hird(&[
        "run",
        &file,
        "-o",
        &dir.join("out_replay").display().to_string(),
        "--replay",
        &recorded.display().to_string(),
        "--audit-file",
        &replayed.display().to_string(),
    ]);
    assert!(replay.status.success(), "stderr: {}", stderr(&replay));
    let replayed_log = fs::read_to_string(&replayed).expect("read the replayed log");
    (recorded_log, replayed_log)
}

/// A recording of concurrent actors replays green whatever order their
/// calls finished in: each process matches its own calls in order, and
/// the replayed run audits the same calls per process.
#[test]
fn run_replay_matches_concurrent_actors_per_process() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let (recorded, replayed) = record_and_replay("run_replay_race", RACE);
    let streams = by_process(&recorded);
    assert_eq!(
        streams.keys().collect::<Vec<_>>(),
        ["WorkSup/fast", "WorkSup/slow"],
        "each child's calls must name its process: {recorded}"
    );
    assert_eq!(by_process(&replayed), streams);
}

/// Spawned actors are named by their spawner and spawn order, so the same
/// race between spawned workers replays green too.
#[test]
fn run_replay_matches_spawned_actors_per_process() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let (recorded, replayed) = record_and_replay("run_replay_spawned_race", SPAWNED_RACE);
    let streams = by_process(&recorded);
    assert_eq!(
        streams.keys().collect::<Vec<_>>(),
        ["main/Worker#1", "main/Worker#2"],
        "each spawned worker's calls must name its process: {recorded}"
    );
    assert!(
        streams["main/Worker#1"]
            .iter()
            .any(|l| l.contains("20000000")),
        "the first spawn is the slow worker: {recorded}"
    );
    assert_eq!(by_process(&replayed), streams);
}

#[test]
fn run_requires_a_main_function() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_no_main");
    let file = write(&dir, "lib.hird", LIB);
    let out_dir = dir.join("out");
    let output = hird(&["run", &file, "-o", &out_dir.display().to_string()]);
    assert!(!output.status.success(), "run without main must fail");
    assert!(
        stderr(&output).contains("no `fn main` found"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn run_reserves_main_arguments() {
    let dir = scratch("run_args");
    let file = write(&dir, "main.hird", PING);
    let output = hird(&["run", &file, "--", "foo"]);
    assert!(!output.status.success(), "trailing args must be rejected");
    assert!(
        stderr(&output).contains("reserved"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn emit_ast_prints_canonical_source_and_json() {
    let dir = scratch("emit_ast");
    let file = write(&dir, "main.hird", PING);

    let text = hird(&["emit-ast", &file]);
    assert!(text.status.success(), "stderr: {}", stderr(&text));
    assert!(
        stdout(&text).contains("fn fake_ping"),
        "stdout: {}",
        stdout(&text)
    );

    let json = hird(&["emit-ast", &file, "--json"]);
    assert!(json.status.success(), "stderr: {}", stderr(&json));
    let out = stdout(&json);
    assert!(out.trim_start().starts_with('{'), "stdout: {out}");
    assert!(out.contains("\"kind\": \"Tool\""), "stdout: {out}");
}

#[test]
fn emit_effect_graph_prints_text_and_json() {
    let dir = scratch("emit_graph");
    let file = write(&dir, "planner.hird", PLANNER);

    let text = hird(&["emit-effect-graph", &file]);
    assert!(text.status.success(), "stderr: {}", stderr(&text));
    let out = stdout(&text);
    assert!(out.contains("actor Planner"), "stdout: {out}");
    assert!(out.contains("supervisor PlannerSup"), "stdout: {out}");
    assert!(out.contains("tool ReadRepo"), "stdout: {out}");
    assert!(
        out.contains("fn read(p: Path, st: St) \u{2192} St ! {Tool<ReadRepo>}"),
        "stdout: {out}"
    );

    let json = hird(&["emit-effect-graph", &file, "--json"]);
    assert!(json.status.success(), "stderr: {}", stderr(&json));
    let out = stdout(&json);
    assert!(out.contains("\"modules\""), "stdout: {out}");
    assert!(out.contains("\"schema_version\": 1"), "stdout: {out}");
    assert!(out.contains("\"one_for_one\""), "stdout: {out}");
    assert!(out.contains("\"Tool\""), "stdout: {out}");
}

#[test]
fn missing_erlang_produces_install_advice() {
    let dir = scratch("no_erlang");
    let file = write(&dir, "main.hird", PING);
    let out_dir = dir.join("out");
    let output = hird_command()
        .args(["build", &file, "-o", &out_dir.display().to_string()])
        .env("PATH", "")
        .output()
        .expect("spawn the hird binary");
    assert!(!output.status.success(), "missing erlc must fail the build");
    assert!(
        stderr(&output).contains("Erlang/OTP not found"),
        "stderr: {}",
        stderr(&output)
    );
}

// ── standing programs ───────────────────────────────────────────

/// Polls `path` until it contains `needle`; panics after `timeout`, or as
/// soon as `child` (the program writing the file) exits.
fn wait_for_content(child: &mut Child, path: &Path, needle: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        if fs::read_to_string(path)
            .unwrap_or_default()
            .contains(needle)
        {
            return;
        }
        if let Some(status) = child.try_wait().expect("poll the hird binary") {
            let mut err = String::new();
            if let Some(stderr) = child.stderr.as_mut() {
                let _ = stderr.read_to_string(&mut err);
            }
            panic!("the program exited early with {status}; stderr: {err}");
        }
        assert!(
            Instant::now() < deadline,
            "`{}` never contained `{needle}`",
            path.display()
        );
        thread::sleep(Duration::from_millis(50));
    }
}

/// A `main` that stands keeps its supervised actor serving after its own
/// setup is done, and Ctrl-C to `hird run` shuts the tree down cleanly:
/// exit status 0 with the audit stream synced. Unix only: a test has no
/// portable way to press Ctrl-C, so it sends SIGINT; the stop path it
/// reaches (the launcher closing the emulator's stdin) is the same on every
/// platform and is covered on all of them by the runtime suite.
#[test]
fn run_stands_until_interrupted_then_exits_cleanly() {
    if !cfg!(unix) {
        eprintln!("skipping: the test sends SIGINT, which is Unix-only");
        return;
    }
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_stands");
    let file = write(&dir, "standing.hird", STANDING);
    let audit = dir.join("audit.jsonl");
    let mut child = hird_command()
        .args([
            "run",
            &file,
            "-o",
            dir.join("out").to_str().expect("utf-8 path"),
            "--audit-file",
            audit.to_str().expect("utf-8 path"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the hird binary");

    // The actor served the note (main has moved on to standing by the time
    // an unrelated process observes the write), and the program is still up.
    wait_for_content(
        &mut child,
        &audit,
        "\"tool\":\"Log\"",
        Duration::from_secs(60),
    );
    thread::sleep(Duration::from_millis(200));
    assert!(
        child.try_wait().expect("poll the hird binary").is_none(),
        "the program halted instead of standing"
    );

    let interrupt = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT");
    assert!(interrupt.success());
    let output = child.wait_with_output().expect("wait for the hird binary");
    assert!(
        output.status.success(),
        "status: {:?}, stderr: {}",
        output.status,
        stderr(&output)
    );

    // The audit stream was synced before the halt: one complete record.
    let log = fs::read_to_string(&audit).expect("read the audit log");
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 1, "audit log: {log}");
    assert!(
        lines[0].contains("\"args\":{\"message\":\"standing\"}"),
        "audit log: {log}"
    );
    assert!(lines[0].ends_with('}'), "audit log: {log}");
}

/// A deliberate stop (`Stop` from a handler) is not a crash: the supervisor
/// restarts a permanent child that stopped itself — its init logs a second
/// time — and leaves a transient one stopped — its init logs exactly once.
/// Unix only, like every standing test: it sends SIGINT.
#[test]
fn run_deliberate_stop_respects_restart_dispositions() {
    if !cfg!(unix) {
        eprintln!("skipping: the test sends SIGINT, which is Unix-only");
        return;
    }
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_deliberate_stop");
    let file = write(&dir, "stopping.hird", STOPPING);
    let audit = dir.join("audit.jsonl");
    let mut child = hird_command()
        .args([
            "run",
            &file,
            "-o",
            dir.join("out").to_str().expect("utf-8 path"),
            "--audit-file",
            audit.to_str().expect("utf-8 path"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the hird binary");

    // The permanent keeper stopped itself and was restarted: two init logs.
    let count = |log: &str, needle: &str| log.matches(needle).count();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let log = fs::read_to_string(&audit).unwrap_or_default();
        if count(&log, "keeper up") >= 2 {
            break;
        }
        if let Some(status) = child.try_wait().expect("poll the hird binary") {
            let mut err = String::new();
            if let Some(stderr) = child.stderr.as_mut() {
                let _ = stderr.read_to_string(&mut err);
            }
            panic!("the program exited early with {status}; stderr: {err}");
        }
        assert!(
            Instant::now() < deadline,
            "the permanent child was never restarted; audit log: {log}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    // The transient drifter's stop happened alongside the keeper's; give the
    // supervisor time to (wrongly) restart it before counting.
    thread::sleep(Duration::from_millis(300));
    assert!(
        child.try_wait().expect("poll the hird binary").is_none(),
        "the program halted instead of standing"
    );

    let interrupt = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT");
    assert!(interrupt.success());
    let output = child.wait_with_output().expect("wait for the hird binary");
    assert!(
        output.status.success(),
        "status: {:?}, stderr: {}",
        output.status,
        stderr(&output)
    );

    let log = fs::read_to_string(&audit).expect("read the audit log");
    assert_eq!(count(&log, "keeper up"), 2, "audit log: {log}");
    assert_eq!(count(&log, "drifter up"), 1, "audit log: {log}");
}

/// Counts occurrences of `needle` in the file at `path`.
fn count_in(path: &Path, needle: &str) -> usize {
    fs::read_to_string(path)
        .unwrap_or_default()
        .matches(needle)
        .count()
}

/// Polls `path` until it contains `needle` at least `n` times; panics after
/// `timeout`, or as soon as `child` (the program writing the file) exits.
fn wait_for_count(child: &mut Child, path: &Path, needle: &str, n: usize, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        if count_in(path, needle) >= n {
            return;
        }
        if let Some(status) = child.try_wait().expect("poll the hird binary") {
            let mut err = String::new();
            if let Some(stderr) = child.stderr.as_mut() {
                let _ = stderr.read_to_string(&mut err);
            }
            panic!("the program exited early with {status}; stderr: {err}");
        }
        assert!(
            Instant::now() < deadline,
            "`{}` never contained `{needle}` {n} times; log: {}",
            path.display(),
            fs::read_to_string(path).unwrap_or_default()
        );
        thread::sleep(Duration::from_millis(50));
    }
}

/// Spawns `hird run` on a standing group-restart program, waits until
/// `restarted` (the init line of a child the strategy must restart alongside
/// the stopped one) appears twice, settles, then interrupts and returns the
/// audit log for exact counting.
fn run_group_restart(name: &str, program: &str, restarted: &str) -> String {
    let dir = scratch(name);
    let file = write(&dir, "group.hird", program);
    let audit = dir.join("audit.jsonl");
    let mut child = hird_command()
        .args([
            "run",
            &file,
            "-o",
            dir.join("out").to_str().expect("utf-8 path"),
            "--audit-file",
            audit.to_str().expect("utf-8 path"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the hird binary");

    wait_for_count(&mut child, &audit, restarted, 2, Duration::from_secs(60));
    // Any wrongful extra restart happens alongside the observed one; give the
    // supervisor time to (wrongly) produce it before counting.
    thread::sleep(Duration::from_millis(300));
    assert!(
        child.try_wait().expect("poll the hird binary").is_none(),
        "the program halted instead of standing"
    );

    let interrupt = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT");
    assert!(interrupt.success(), "SIGINT was not delivered");
    let output = child.wait_with_output().expect("wait for the hird binary");
    assert!(
        output.status.success(),
        "status: {:?}, stderr: {}",
        output.status,
        stderr(&output)
    );
    fs::read_to_string(&audit).expect("read the audit log")
}

/// Under `one_for_all`, a deliberate stop of the last child takes the whole
/// group down and back up: the first child's init logs a second time even
/// though it never stopped itself. Unix only, like every standing test: it
/// sends SIGINT.
#[test]
fn run_one_for_all_restarts_the_group() {
    if !cfg!(unix) {
        eprintln!("skipping: the test sends SIGINT, which is Unix-only");
        return;
    }
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let log = run_group_restart("run_one_for_all", ALL, "first up");
    let count = |needle: &str| log.matches(needle).count();
    assert_eq!(count("first up"), 2, "audit log: {log}");
    assert_eq!(count("last up"), 2, "audit log: {log}");
}

/// Under `rest_for_one`, a deliberate stop of the middle child restarts it
/// and the later sibling, while the earlier one keeps standing: its init logs
/// exactly once. Unix only, like every standing test: it sends SIGINT.
#[test]
fn run_rest_for_one_restarts_later_siblings() {
    if !cfg!(unix) {
        eprintln!("skipping: the test sends SIGINT, which is Unix-only");
        return;
    }
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let log = run_group_restart("run_rest_for_one", REST, "last up");
    let count = |needle: &str| log.matches(needle).count();
    assert_eq!(count("first up"), 1, "audit log: {log}");
    assert_eq!(count("middle up"), 2, "audit log: {log}");
    assert_eq!(count("last up"), 2, "audit log: {log}");
}

/// A standing program whose one actor crashes on every beat: under
/// intensity 2 the supervisor gives up after the third start.
const EXHAUSTED: &str = "type Cfg = Cfg(Clock)\n\
     tool Log : { message: String } -> ()\n\
     fn fake_log(args: { message: String }) -> () = ()\n\
     actor Beater {\n\
       state: Cfg,\n\
       message: BeaterMsg = | Beat,\n\
       init: fn(c: Cfg) ! {Tool<Log>, Schedule<BeaterMsg>} =\n\
         match c {\n\
           Cfg(clock) -> match log({ message: \"beater up\" }) {\n\
             _ -> let next = schedule(clock, self(), Beat, 10) in c\n\
           }\n\
         },\n\
       handle Beat, _ ! {} = crash!(\"beat\"),\n\
     } ! {Tool<Log>, Schedule<BeaterMsg>}\n\
     supervisor BeaterSup {\n\
       strategy: one_for_one,\n\
       intensity: 2,\n\
       period: 60,\n\
       children: [\n\
         { id: beater, actor: Beater, start_args: Cfg(clock()), restart: permanent },\n\
       ]\n\
     }\n\
     fn main() ! {Install, Supervise, Stand} =\n\
       install { Tool<Log> -> fake_log } in\n\
       let u = supervise(BeaterSup) in\n\
       stand()";

/// A tree that exhausts its restart budget ends a standing program: it
/// exits nonzero on its own, naming the supervisor, with every start's
/// record flushed.
#[test]
fn run_exits_when_the_tree_exhausts_its_restart_budget() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_exhausted_tree");
    let file = write(&dir, "exhausted.hird", EXHAUSTED);
    let audit = dir.join("audit.jsonl");
    let err_path = dir.join("stderr.txt");
    let mut child = hird_command()
        .args([
            "run",
            &file,
            "-o",
            dir.join("out").to_str().expect("utf-8 path"),
            "--audit-file",
            audit.to_str().expect("utf-8 path"),
        ])
        .stdout(Stdio::null())
        .stderr(fs::File::create(&err_path).expect("create the stderr file"))
        .spawn()
        .expect("spawn the hird binary");

    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll the hird binary") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("the program kept standing after its tree gave up");
        }
        thread::sleep(Duration::from_millis(50));
    };
    let err = fs::read_to_string(&err_path).expect("read the stderr file");
    assert!(!status.success(), "status: {status}, stderr: {err}");
    assert!(err.contains("supervisor_down"), "stderr: {err}");

    let log = fs::read_to_string(&audit).expect("read the audit log");
    assert_eq!(log.matches("beater up").count(), 3, "audit log: {log}");
}

// ── time: scheduled sends and request timeouts ─────────────────

/// An actor that swallows its requests: the handler never replies.
const MUTE: &str = "type St = St(Int)\n\
     actor Mute {\n\
       state: St,\n\
       message: MuteMsg = | Get(ReplyTo<Int>),\n\
       init: fn(c: St) ! {} = c,\n\
       handle Get(r), st ! {} = Continue(st),\n\
     }\n\
     fn main() ! {Spawn<MuteMsg>, Send<MuteMsg>, Await<Int>} =\n\
       let p = spawn(Mute, St(0)) in\n\
       match request(p, Get, 200) { _ -> () }";

/// The heartbeat demo beats on its own: handed a clock at init, the
/// supervised actor schedules its own next tick, so the audit stream keeps
/// recording `Log` calls after `main` has stood, and Ctrl-C still ends the
/// run cleanly. Unix only, like every standing test: it sends SIGINT.
#[test]
fn run_heartbeat_ticks_itself_until_interrupted() {
    if !cfg!(unix) {
        eprintln!("skipping: the test sends SIGINT, which is Unix-only");
        return;
    }
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_heartbeat");
    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../demo/heartbeat.hird");
    let audit = dir.join("audit.jsonl");
    let mut child = hird_command()
        .args([
            "run",
            demo.to_str().expect("utf-8 path"),
            "-o",
            dir.join("out").to_str().expect("utf-8 path"),
            "--audit-file",
            audit.to_str().expect("utf-8 path"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the hird binary");

    // The first beat lands about a second in; a second one follows without
    // anything but the clock driving the actor.
    wait_for_content(
        &mut child,
        &audit,
        "\"message\":\"beat\"",
        Duration::from_secs(60),
    );
    thread::sleep(Duration::from_millis(1500));
    assert!(
        child.try_wait().expect("poll the hird binary").is_none(),
        "the program halted instead of standing"
    );
    let interrupt = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT");
    assert!(interrupt.success());
    let output = child.wait_with_output().expect("wait for the hird binary");
    assert!(
        output.status.success(),
        "status: {:?}, stderr: {}",
        output.status,
        stderr(&output)
    );

    let log = fs::read_to_string(&audit).expect("read the audit log");
    let beats: Vec<&str> = log.lines().collect();
    assert!(
        beats.len() >= 2,
        "expected repeated beats, audit log: {log}"
    );
    for beat in &beats {
        assert!(
            beat.contains("\"tool\":\"Log\"") && beat.contains("\"args\":{\"message\":\"beat\"}"),
            "audit log: {log}"
        );
    }
}

/// A `request` timeout override is what the runtime waits for: against an
/// actor that never replies, `request(p, Get, 200)` exits the caller well
/// inside the 5000 ms default, and the crash names the timeout.
#[test]
fn run_request_timeout_override_is_honoured() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_request_timeout");
    let file = write(&dir, "swallow.hird", MUTE);
    let out_dir = dir.join("out");
    // Build first so the timing below measures the run alone.
    let build = hird(["build", &file, "-o", out_dir.to_str().expect("utf-8 path")].as_slice());
    assert!(build.status.success(), "stderr: {}", stderr(&build));
    let started = Instant::now();
    let output = hird(["run", &file, "-o", out_dir.to_str().expect("utf-8 path")].as_slice());
    let elapsed = started.elapsed();
    assert!(
        !output.status.success(),
        "a swallowed request must crash the caller"
    );
    assert!(
        stderr(&output).contains("timeout"),
        "stderr: {}",
        stderr(&output)
    );
    assert!(
        elapsed < Duration::from_secs(4),
        "the run took {elapsed:?}; the 200 ms timeout was not applied"
    );
}

// ── cross-module programs ───────────────────────────────────────

/// The pure half of a two-module program: types and functions the main
/// module imports unqualified.
const BACKLOG: &str = "module Backlog\n\
     tool Note : { message: String } -> ()\n\
     pub type Task = Task(Int, String)\n\
     pub type Tasks = Cons(Task, Tasks) | Nil\n\
     pub fn actionable(tasks: Tasks) -> Tasks =\n\
       match tasks {\n\
         Nil -> Nil,\n\
         Cons(Task(priority, title), rest) ->\n\
           if priority > 0\n\
             then Cons(Task(priority, title), actionable(rest))\n\
             else actionable(rest),\n\
       }\n\
     pub fn announce(tasks: Tasks) -> Int ! {Tool<Note>} =\n\
       match tasks {\n\
         Nil -> 0,\n\
         Cons(Task(_, title), rest) ->\n\
           let noted = note({ message: title }) in\n\
           1 + announce(rest),\n\
       }";

/// The main module: unqualified imported functions used in call position
/// (inside a supervised actor's handler), in value position, and under a
/// local shadow, plus an imported constructor in value position. The final
/// count discriminates every wrong resolution at runtime: `main` crashes
/// unless every use behaved.
const IMPORTER: &str = "module App\n\
     use Backlog.{Task, Tasks, Cons, Nil, actionable, announce}\n\
     tool Note : { message: String } -> ()\n\
     fn demo_note(args: { message: String }) -> () = ()\n\
     type St = St(Int)\n\
     actor Counter {\n\
       state: St,\n\
       message: CounterMsg = | Count(Tasks) | Get(ReplyTo<Int>),\n\
       init: fn(c: St) ! {} = c,\n\
       handle Count(tasks), St(n) ! {Tool<Note>} =\n\
         Continue(St(n + announce(tasks))),\n\
       handle Get(r), St(n) ! {Send<Int>} =\n\
         let sent = reply(r, n) in\n\
         Continue(St(n)),\n\
     } ! {Tool<Note>, Send<Int>}\n\
     supervisor CounterSup {\n\
       strategy: one_for_one,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: counter, actor: Counter, start_args: St(0), restart: permanent },\n\
       ]\n\
     }\n\
     fn both() -> Tasks =\n\
       let task = Task in\n\
       Cons(task(1, \"urgent\"), Cons(Task(0, \"skip\"), Nil))\n\
     fn pick(tasks: Tasks) -> Tasks =\n\
       let filter = actionable in\n\
       filter(tasks)\n\
     fn keep_all(tasks: Tasks) -> Tasks =\n\
       let actionable = \\t -> t in\n\
       actionable(tasks)\n\
     fn main() -> () ! {Install, Supervise, Send<CounterMsg>, Await<Int>} =\n\
       install { Tool<Note> -> demo_note } in\n\
       let started = supervise(CounterSup) in\n\
       let filtered = send(child(CounterSup, counter), Count(pick(both()))) in\n\
       let unfiltered = send(child(CounterSup, counter), Count(keep_all(both()))) in\n\
       match request(child(CounterSup, counter), Get) {\n\
         n -> if n == 3 then () else crash!(\"an imported function resolved wrongly\"),\n\
       }";

/// Unqualified imported functions call the defining module: the program
/// runs to its count (one filtered task plus two unfiltered), and the
/// emitted actor and base modules name `hird_backlog` at every use.
#[test]
fn run_resolves_unqualified_imports_to_the_defining_module() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_unqualified_imports");
    write(&dir, "backlog.hird", BACKLOG);
    write(&dir, "app.hird", IMPORTER);
    let out_dir = dir.join("out");
    let output = hird(&[
        "run",
        dir.to_str().expect("utf-8 path"),
        "-o",
        out_dir.to_str().expect("utf-8 path"),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    // Three audited notes: `pick` filtered the skip-priority task, the
    // shadowed `keep_all` kept both.
    let out = stdout(&output);
    assert_eq!(out.matches("\"tool\":\"Note\"").count(), 3, "stdout: {out}");
    assert_eq!(
        out.matches("\"message\":\"urgent\"").count(),
        2,
        "stdout: {out}"
    );
    assert_eq!(
        out.matches("\"message\":\"skip\"").count(),
        1,
        "stdout: {out}"
    );

    // The emitted Erlang resolves every import to the defining module: the
    // call inside the actor, and the value-position fun reference.
    let counter =
        fs::read_to_string(out_dir.join("hird_counter.erl")).expect("read the actor module");
    assert!(
        counter.contains("hird_backlog:announce("),
        "actor module: {counter}"
    );
    let app = fs::read_to_string(out_dir.join("hird_app.erl")).expect("read the base module");
    assert!(
        app.contains("fun hird_backlog:actionable/1"),
        "base module: {app}"
    );
}

/// A second module for directory emission: an actor with its own tool.
const KEEPER: &str = "type St = St(Int)\n\
     tool Log : { message: String } -> ()\n\
     actor Keeper {\n\
       state: St,\n\
       message: KeeperMsg = | Note(String),\n\
       init: fn(c: St) ! {} = c,\n\
       handle Note(m), st ! {Tool<Log>} = match log({ message: m }) { _ -> Continue(st) },\n\
     } ! {Tool<Log>}";

/// Directory emission keys the JSON by module name and locates text nodes
/// by file name alone, so committed output carries no checkout path.
#[test]
fn emit_effect_graph_keys_directory_output_by_module() {
    let dir = scratch("emit_graph_dir");
    write(&dir, "repo_planner.hird", PLANNER);
    write(&dir, "keeper.hird", KEEPER);
    let dir_arg = dir.to_str().expect("utf-8 path");

    let json = hird(&["emit-effect-graph", dir_arg, "--json"]);
    assert!(json.status.success(), "stderr: {}", stderr(&json));
    let doc: serde_json::Value = serde_json::from_str(&stdout(&json)).expect("valid JSON");
    assert_eq!(doc["schema_version"], 1);
    let modules = doc["modules"].as_object().expect("modules object");
    assert_eq!(
        modules.keys().collect::<Vec<_>>(),
        ["Keeper", "RepoPlanner"]
    );
    assert_eq!(modules["RepoPlanner"]["module"], "RepoPlanner");
    assert_eq!(modules["RepoPlanner"]["actors"][0]["name"], "Planner");
    assert_eq!(modules["Keeper"]["tools"][0]["name"], "Log");

    let text = hird(&["emit-effect-graph", dir_arg]);
    assert!(text.status.success(), "stderr: {}", stderr(&text));
    let out = stdout(&text);
    assert!(out.contains("module Keeper\n"), "stdout: {out}");
    assert!(
        out.contains("actor Keeper  (keeper.hird:3)"),
        "stdout: {out}"
    );
    assert!(!out.contains(dir_arg), "text embeds the input path: {out}");
}

// ── effect-diff ─────────────────────────────────────────────────

/// `PLANNER` with `Tool<Log>` added to the handler row and summary.
fn widened_planner() -> String {
    PLANNER
        .replace(
            "tool ReadRepo : { path: Path } -> RepoState\n",
            "tool ReadRepo : { path: Path } -> RepoState\ntool Log : { message: String } -> ()\n",
        )
        .replace(
            "handle PlanRepo(p), st ! {Tool<ReadRepo>} = Continue(read(p, st)),",
            "handle PlanRepo(p), st ! {Tool<ReadRepo>, Tool<Log>} = match log({ message: \"plan\" }) { _ -> Continue(read(p, st)) },",
        )
        .replace("} ! {Tool<ReadRepo>}", "} ! {Tool<ReadRepo>, Tool<Log>}")
}

/// Writes `PLANNER`'s baseline into `dir`, returning its path.
fn planner_baseline(dir: &Path) -> String {
    let file = write(dir, "planner.hird", PLANNER);
    let json = hird(&["emit-effect-graph", &file, "--json"]);
    assert!(json.status.success(), "stderr: {}", stderr(&json));
    let baseline = dir.join("baseline.json");
    fs::write(&baseline, stdout(&json)).expect("write baseline");
    baseline.display().to_string()
}

#[test]
fn effect_diff_passes_an_unchanged_program() {
    let dir = scratch("effect_diff_same");
    let baseline = planner_baseline(&dir);
    let file = dir.join("planner.hird").display().to_string();
    let output = hird(&["effect-diff", &baseline, &file]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("no changes"), "stdout: {out}");
    assert!(out.contains("effect reach not widened"), "stdout: {out}");
}

#[test]
fn effect_diff_fails_when_reach_widens() {
    let dir = scratch("effect_diff_widen");
    let baseline = planner_baseline(&dir);
    let file = write(&dir, "planner.hird", &widened_planner());

    let output = hird(&["effect-diff", &baseline, &file]);
    assert!(!output.status.success(), "widening must exit nonzero");
    let out = stdout(&output);
    assert!(
        out.contains("widened  Planner actor Planner: handle PlanRepo gains Tool<Log>"),
        "stdout: {out}"
    );
    assert!(
        out.contains("widened  Planner tool Log: added"),
        "stdout: {out}"
    );
    assert!(out.contains("effect reach widened"), "stdout: {out}");

    let json = hird(&["effect-diff", &baseline, &file, "--json"]);
    assert!(
        !json.status.success(),
        "widening must exit nonzero in JSON mode too"
    );
    let doc: serde_json::Value = serde_json::from_str(&stdout(&json)).expect("valid JSON");
    assert_eq!(doc["schema_version"], 1);
    assert_eq!(doc["widens"], true);
    let changes = doc["changes"].as_array().expect("changes array");
    assert!(
        changes.iter().any(|c| c["kind"] == "actor"
            && c["name"] == "Planner"
            && c["severity"] == "widened"
            && c["detail"]["change"] == "row"
            && c["detail"]["added"][0] == "Tool<Log>"),
        "{doc}"
    );
}

#[test]
fn effect_diff_reports_narrowing_and_passes() {
    let dir = scratch("effect_diff_narrow");
    let baseline = planner_baseline(&dir);
    let narrowed = PLANNER
        .replace(
            "handle PlanRepo(p), st ! {Tool<ReadRepo>} = Continue(read(p, st)),",
            "handle PlanRepo(p), st ! {} = Continue(st),",
        )
        .replace("} ! {Tool<ReadRepo>}", "} ! {}");
    let file = write(&dir, "planner.hird", &narrowed);
    let output = hird(&["effect-diff", &baseline, &file]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(
        out.contains("narrowed Planner actor Planner: handle PlanRepo loses Tool<ReadRepo>"),
        "stdout: {out}"
    );
    assert!(out.contains("effect reach not widened"), "stdout: {out}");
}

#[test]
fn effect_diff_rejects_a_foreign_baseline() {
    let dir = scratch("effect_diff_bad");
    let file = write(&dir, "planner.hird", PLANNER);
    let bogus = write(
        &dir,
        "bogus.json",
        "{\"schema_version\": 99, \"modules\": {}}",
    );
    let output = hird(&["effect-diff", &bogus, &file]);
    assert!(!output.status.success(), "a foreign schema must fail");
    assert!(
        stderr(&output).contains("schema version 99"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn effect_diff_exact_fails_on_any_drift() {
    let dir = scratch("effect_diff_exact");
    let baseline = planner_baseline(&dir);
    let file = dir.join("planner.hird").display().to_string();
    let same = hird(&["effect-diff", "--exact", &baseline, &file]);
    assert!(same.status.success(), "stderr: {}", stderr(&same));

    let narrowed = PLANNER
        .replace(
            "handle PlanRepo(p), st ! {Tool<ReadRepo>} = Continue(read(p, st)),",
            "handle PlanRepo(p), st ! {} = Continue(st),",
        )
        .replace("} ! {Tool<ReadRepo>}", "} ! {}");
    let file = write(&dir, "planner.hird", &narrowed);
    let lenient = hird(&["effect-diff", &baseline, &file]);
    assert!(lenient.status.success(), "narrowing alone passes");
    let exact = hird(&["effect-diff", "--exact", &baseline, &file]);
    assert!(!exact.status.success(), "--exact fails on narrowing");
    assert!(
        stdout(&exact).contains("narrowed Planner actor Planner"),
        "stdout: {}",
        stdout(&exact)
    );
}

/// Types a tool module imports: a public one carrying a private one.
const SHAPES: &str = "module Shapes\n\
     type Item = Item(String)\n\
     pub type Order = Order(Item, Int)\n\
     pub fn mk(s: String, n: Int) -> Order = Order(Item(s), n)";

/// A generic tool called at three types, one of them imported; a tool
/// over the imported type; and one returning the predeclared `Option`.
const SHOP: &str = "module Shop\n\
     use Shapes.{Order, mk}\n\
     tool Echo<t> : { v: t } -> t\n\
     tool Place : { order: Order } -> Int\n\
     tool Look : { k: String } -> Option<Int>\n\
     fn echo_impl(args: { v: a }) -> a = args.v\n\
     fn place_impl(args: { order: Order }) -> Int = match args.order { Order(_, n) -> n }\n\
     fn look_impl(args: { k: String }) -> Option<Int> = Some(7)\n\
     fn main() -> () ! {} =\n\
       handle { Tool<Echo> -> echo_impl, Tool<Place> -> place_impl, Tool<Look> -> look_impl, } in\n\
       let a = echo({ v: 1 }) in\n\
       let b = echo({ v: \"two\" }) in\n\
       let c = echo({ v: mk(\"x\", 3) }) in\n\
       let d = place({ order: mk(\"y\", 4) }) in\n\
       match look({ k: \"k\" }) {\n\
         Some(n) -> if a + d + n == 12 then () else crash!(\"bad sum\"),\n\
         None -> crash!(\"no answer\"),\n\
       }";

/// Every call of a generic tool, of a tool over an imported type, and of
/// one returning `Option` reaches the audit file at its concrete types; the
/// log replays to the same stream, and a generic record replayed at a type
/// the program does not call it at diverges.
#[test]
fn run_records_and_replays_generic_and_imported_tool_shapes() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = scratch("run_generic_shapes");
    let src = dir.join("src");
    fs::create_dir_all(&src).expect("create the source dir");
    write(&src, "shapes.hird", SHAPES);
    write(&src, "shop.hird", SHOP);
    let src = src.display().to_string();

    let recorded = dir.join("recorded.jsonl");
    let record = hird(&[
        "run",
        &src,
        "-o",
        &dir.join("out_record").display().to_string(),
        "--audit-file",
        &recorded.display().to_string(),
    ]);
    assert!(record.status.success(), "stderr: {}", stderr(&record));
    let log = fs::read_to_string(&recorded).expect("read the recorded log");
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 5, "every call must be recorded:\n{log}");
    for (line, fragment) in lines.iter().zip([
        "\"tool\":\"Echo\",\"args\":{\"v\":1},\"result\":{\"ok\":1}",
        "\"tool\":\"Echo\",\"args\":{\"v\":\"two\"},\"result\":{\"ok\":\"two\"}",
        "\"tool\":\"Echo\",\"args\":{\"v\":{\"ctor\":\"Order\",\"args\":[{\"ctor\":\"Item\",\"args\":[\"x\"]},3]}}",
        "\"tool\":\"Place\",\"args\":{\"order\":{\"ctor\":\"Order\",\"args\":[{\"ctor\":\"Item\",\"args\":[\"y\"]},4]}},\"result\":{\"ok\":4}",
        "\"tool\":\"Look\",\"args\":{\"k\":\"k\"},\"result\":{\"ok\":{\"ctor\":\"Some\",\"args\":[7]}}",
    ]) {
        assert!(line.contains(fragment), "`{fragment}` missing from {line}");
    }

    let replayed = dir.join("replayed.jsonl");
    let replay = hird(&[
        "run",
        &src,
        "-o",
        &dir.join("out_replay").display().to_string(),
        "--replay",
        &recorded.display().to_string(),
        "--audit-file",
        &replayed.display().to_string(),
    ]);
    assert!(replay.status.success(), "stderr: {}", stderr(&replay));
    let replayed_log = fs::read_to_string(&replayed).expect("read the replayed log");
    assert_eq!(strip_timestamps(&replayed_log), strip_timestamps(&log));

    // The second record rewritten as a call at `Int`: the program calls
    // `echo` at `String` there, so the record does not decode under it.
    let retyped = log.replacen(
        "\"v\":\"two\"},\"result\":{\"ok\":\"two\"}",
        "\"v\":2},\"result\":{\"ok\":2}",
        1,
    );
    assert_ne!(retyped, log, "the rewrite must change the second record");
    fs::write(&recorded, retyped).expect("write the retyped log");
    let diverged = hird(&[
        "run",
        &src,
        "-o",
        &dir.join("out_diverged").display().to_string(),
        "--replay",
        &recorded.display().to_string(),
    ]);
    assert!(
        !diverged.status.success(),
        "a retyped log must fail the run"
    );
    let err = stderr(&diverged);
    assert!(err.contains("replay_divergence"), "stderr: {err}");
    assert!(err.contains("args_mismatch"), "stderr: {err}");
    assert!(err.contains("position => 1"), "stderr: {err}");
}

/// Inspect the shared counters from BEAM, including after a failed call
/// and a replay where no handler should run.
#[test]
fn wrapped_tools_check_foreign_results_before_use_and_replay_once() {
    if !erlang_available() {
        return;
    }
    let dir = scratch("wrapped_tools");
    write(
        &dir,
        "service.erl",
        r#"
-module(service).
-export([llm/1, echo/1]).
llm(#{n := N}) ->
    false = hird_replay:active(),
    case N of
        0 -> throw({hird_exn, denied});
        -1 -> #{tokens => <<"wrong">>};
        _ -> #{tokens => N + 1}
    end.
echo(_) -> <<"always a string">>.
"#,
    );
    let file = write(
        &dir,
        "wrapped.hird",
        r#"
extern module "service.erl"
type Failure = Denied
type alias Args = { n: Int }
type alias Reply = { tokens: Int }
tool Llm : Args -> Reply ! {Exn<Failure>}
extern fn erl_llm(a: Args) -> Reply ! {Exn<Failure>} = "service":"llm"
fn mock(a: Args) -> Reply = { tokens: a.n }

fn metered(c: Counter, next: Args -> Reply ! {r}, a: Args) -> Reply ! {Tally, r} =
  let out = next(a) in
  let _ = tally(c, out.tokens) in out

actor Worker {
  state: Int,
  message: Msg = | Run(ReplyTo<Int>),
  init: fn(n: Int) ! {} = n,
  handle Run(to), s ! {Tool<Llm>, Exn<Failure>, Send<Int>} =
    let first = llm({ n: 3 }) in
    let second = llm({ n: first.tokens }) in
    reply(to, second.tokens); Continue(s),
} ! {Tool<Llm>, Exn<Failure>, Send<Int>}

fn work() -> Int ! {Spawn<Msg>, Send<Msg>, Await<Int>} =
  request(spawn(Worker, 0), Run)

pub fn run(c: Counter) -> Int ! {Install, Spawn<Msg>, Send<Msg>, Await<Int>} =
  install { Tool<Llm> -> wrap(erl_llm, \next a -> metered(c, next, a)) } in work()

pub fn staging(c: Counter) -> Int ! {Install, Spawn<Msg>, Send<Msg>, Await<Int>} =
  install { Tool<Llm> -> wrap(mock, \next a -> metered(c, next, a)) } in work()

fn twice(next: Args -> Reply ! {r}, a: Args) -> Reply ! {r} =
  let first = next(a) in next({ n: first.tokens + 1 })

pub fn repeated() -> Reply ! {Exn<Failure>} =
  handle { Tool<Llm> -> wrap(mock, twice) } in llm({ n: 1 })

pub fn single(c: Counter, n: Int) -> Reply ! {Exn<Failure>} =
  handle { Tool<Llm> -> wrap(erl_llm, \next a -> metered(c, next, a)) } in llm({ n: n })

tool Echo<t> : { v: t } -> t
extern fn erl_echo(a: { v: t }) -> t = "service":"echo"
pub fn generic(c: Counter) -> Int =
  handle { Tool<Echo> -> wrap(erl_echo, \next a ->
    let out = next(a) in let _ = tally(c, 1) in out) } in
  let _ = echo({ v: "text" }) in echo({ v: 42 })

fn main() -> () = ()
"#,
    );
    let build = hird(&["build", &file, "-o", dir.join("out").to_str().unwrap()]);
    assert!(build.status.success(), "{}", stderr(&build));
    let beam = |script: &str| {
        let run = Command::new("erl")
            .current_dir(&dir)
            .args(["-noshell", "-pa", "out", "-eval", script])
            .output()
            .unwrap();
        assert!(run.status.success(), "{} {}", stdout(&run), stderr(&run));
        stdout(&run)
    };
    let calls = r#"
        ok = hird_process:name(<<"main">>),
        C = hird_counter_rt:new(),
        5 = hird_wrapped:run(C, #{}),
        {hird_exn, denied} = (catch hird_wrapped:single(C, 0, #{})),
        ok = hird_audit:sync(),
    "#;
    beam(&format!(
        r#"
        Table = hird_wrapped:hird_tools@(),
        {{ok, _}} = hird_audit:start_link([{{sink, {{file, "live.jsonl"}}}}, {{tools, Table}}]),
        {calls}
        9 = hird_counter_rt:tally(C, 0),
        halt(0)."#
    ));
    let live = fs::read_to_string(dir.join("live.jsonl")).unwrap();
    assert_eq!(live.lines().count(), 3, "{live}");
    assert_eq!(live.matches("@main/Worker#1").count(), 2, "{live}");
    assert!(
        live.contains(r#""err":{"ctor":"Denied","args":[]}"#),
        "{live}"
    );
    let replay = beam(&format!(
        r#"
        Table = hird_wrapped:hird_tools@(),
        {{ok, _}} = hird_audit:start_link([{{tools, Table}}]),
        {{ok, _}} = hird_replay:start_link("live.jsonl", [Table]),
        {calls}
        ok = hird_replay:finish(),
        0 = hird_counter_rt:tally(C, 0),
        halt(0)."#
    ));
    assert_eq!(strip_timestamps(&live), strip_timestamps(&replay));

    let records = beam(
        r#"
        C = hird_counter_rt:new(),
        {ok, _} = hird_audit:start_link([{tools, hird_wrapped:hird_tools@()}]),
        {'EXIT', {{handler_result, llm, {unencodable, int, <<"wrong">>}}, _}} =
            (catch hird_wrapped:single(C, -1, #{})),
        0 = hird_counter_rt:tally(C, 0),
        3 = hird_wrapped:staging(C, #{}),
        6 = hird_counter_rt:tally(C, 0),
        #{tokens := 2} = hird_wrapped:repeated(#{}),
        {'EXIT', {{handler_result, echo, {unencodable, int, <<"always a string">>}}, _}} =
            (catch hird_wrapped:generic(C)),
        7 = hird_counter_rt:tally(C, 0),
        ok = hird_audit:sync(),
        halt(0)."#,
    );
    assert_eq!(records.lines().count(), 4, "{records}");
    assert_eq!(records.matches("\"tool\":\"Echo\"").count(), 1);
}
