// Copyright 2026 the Hird Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Erlang-bound externs end to end: a tool implemented by a hand-written
//! Erlang module next to the `.hird` source runs under `hird run`, every
//! call is on the audit stream, and a replay serves the results without
//! calling the Erlang code. The Erlang side appends each call it receives
//! to `calls.log`, so a test sees exactly which runs reached it. A replay
//! whose cursor is killed mid-run fails without ever reaching the Erlang
//! code. BEAM-dependent tests are skipped (with a note) when `erlc` is not
//! on the `PATH`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// A program reading one note through an Erlang-implemented tool and
/// logging it through a Hirð mock.
const NOTES: &str = "module Notes\n\
     \n\
     extern module \"ffi/notes.erl\"\n\
     \n\
     type NoteError = Missing(String)\n\
     tool ReadNote : { name: String } → String ! {Exn<NoteError>}\n\
     tool Log : { message: String } → ()\n\
     \n\
     extern fn erl_read_note(args: { name: String }) → String ! {Exn<NoteError>}\n\
       = \"notes\":\"read\"\n\
     fn quiet_log(args: { message: String }) → () = ()\n\
     \n\
     fn main() → () ! {Exn<NoteError>} =\n\
       handle { Tool<ReadNote> → erl_read_note, Tool<Log> → quiet_log } in\n\
         log({ message: read_note({ name: \"todo\" }) })\n";

/// The Erlang tool: reads `<name>.txt` from `NOTES_DIR`, logging the call
/// first, and raises `Missing(name)` when there is no such note.
const NOTES_ERL: &str = "-module(notes).\n\
     -export([read/1]).\n\
     \n\
     read(#{name := Name}) ->\n\
     \x20   Dir = os:getenv(\"NOTES_DIR\"),\n\
     \x20   ok = file:write_file(filename:join(Dir, \"calls.log\"), [Name, $\\n], [append]),\n\
     \x20   case file:read_file(filename:join(Dir, <<Name/binary, \".txt\">>)) of\n\
     \x20       {ok, Text} -> Text;\n\
     \x20       {error, enoent} -> throw({hird_exn, {missing, Name}})\n\
     \x20   end.\n";

/// A fresh scratch directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("clear scratch dir");
    }
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// Writes the notes program and its Erlang tool (`erl`) under `dir`,
/// returning the program's path.
fn write_program(dir: &Path, erl: &str) -> PathBuf {
    fs::create_dir_all(dir.join("ffi")).expect("create ffi dir");
    fs::write(dir.join("ffi/notes.erl"), erl).expect("write the Erlang tool");
    let source = dir.join("notes.hird");
    fs::write(&source, NOTES).expect("write the program");
    source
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

/// Runs `hird <args>` with the notes directory and build cache under `dir`.
fn hird(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hird"))
        .env("HIRD_CACHE_DIR", dir.join("cache"))
        .env("NOTES_DIR", dir)
        .current_dir(dir)
        .args(args)
        .output()
        .expect("spawn the hird binary")
}

/// The calls the Erlang tool received, one name per line.
fn calls(dir: &Path) -> String {
    fs::read_to_string(dir.join("calls.log")).unwrap_or_default()
}

/// The lines of `output`'s stdout naming `tool`, envelope fields after the
/// timestamp dropped, so a live and a replayed line compare equal.
fn records(output: &Output, tool: &str) -> Vec<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.contains(&format!("\"tool\":\"{tool}\"")))
        .map(|line| {
            line.split(",\"timestamp\"")
                .next()
                .unwrap_or(line)
                .to_owned()
        })
        .collect()
}

#[test]
fn a_real_tool_is_recorded_and_replays_without_running() {
    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_record_replay");
    write_program(&dir, NOTES_ERL);
    fs::write(dir.join("todo.txt"), "buy milk").expect("write the note");

    let live = hird(&dir, &["run", "notes.hird", "-o", "out"]);
    assert!(
        live.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&live.stderr)
    );
    assert_eq!(calls(&dir), "todo\n");
    let read = records(&live, "ReadNote");
    assert_eq!(
        read,
        [
            "{\"schema_version\":1,\"tool\":\"ReadNote\",\"args\":{\"name\":\"todo\"},\
          \"result\":{\"ok\":\"buy milk\"}"
        ]
    );
    assert_eq!(records(&live, "Log").len(), 1);

    // Record, then take the note away: the replay must not need it.
    let recorded = hird(
        &dir,
        &[
            "run",
            "notes.hird",
            "-o",
            "out",
            "--audit-file",
            "rec.jsonl",
        ],
    );
    assert!(recorded.status.success());
    assert_eq!(calls(&dir), "todo\ntodo\n");
    fs::remove_file(dir.join("todo.txt")).expect("remove the note");
    fs::remove_file(dir.join("calls.log")).expect("reset the call log");

    let replayed = hird(
        &dir,
        &["run", "notes.hird", "-o", "out", "--replay", "rec.jsonl"],
    );
    assert!(
        replayed.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(calls(&dir), "", "the replay reached the Erlang tool");
    assert_eq!(records(&replayed, "ReadNote"), read);
}

/// An error the Erlang side raises is recorded as the tool's `err` result
/// and replayed as the same error, without the Erlang side running.
#[test]
fn a_raised_error_is_recorded_and_replayed() {
    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_raised_error");
    write_program(&dir, NOTES_ERL);

    let recorded = hird(
        &dir,
        &[
            "run",
            "notes.hird",
            "-o",
            "out",
            "--audit-file",
            "rec.jsonl",
        ],
    );
    assert!(!recorded.status.success());
    let log = fs::read_to_string(dir.join("rec.jsonl")).expect("the recording");
    assert!(
        log.contains("\"result\":{\"err\":{\"ctor\":\"Missing\",\"args\":[\"todo\"]}}"),
        "recording: {log}"
    );
    assert_eq!(calls(&dir), "todo\n");
    fs::remove_file(dir.join("calls.log")).expect("reset the call log");

    let replayed = hird(
        &dir,
        &["run", "notes.hird", "-o", "out", "--replay", "rec.jsonl"],
    );
    let stderr = String::from_utf8_lossy(&replayed.stderr);
    assert!(!replayed.status.success());
    assert!(
        stderr.contains("{hird_exn,{missing,<<\"todo\">>}}"),
        "stderr: {stderr}"
    );
    assert_eq!(calls(&dir), "");
}

/// A result outside the tool's declared type crashes the caller with an
/// error naming the tool, and is not recorded.
#[test]
fn an_ill_typed_result_crashes_naming_the_tool() {
    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_ill_typed");
    write_program(
        &dir,
        "-module(notes).\n-export([read/1]).\nread(_) -> {ok, <<\"text\">>}.\n",
    );
    let output = hird(
        &dir,
        &[
            "run",
            "notes.hird",
            "-o",
            "out",
            "--audit-file",
            "rec.jsonl",
        ],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("{handler_result,read_note,")
            && stderr.contains("{unencodable,string,{ok,<<\"text\">>}}}"),
        "stderr: {stderr}"
    );
    let log = fs::read_to_string(dir.join("rec.jsonl")).unwrap_or_default();
    assert!(!log.contains("ReadNote"), "recording: {log}");
}

/// A declared Erlang source that is not there fails the build, naming the
/// file and its declaring program; one that does not compile fails it with
/// the compiler's report.
#[test]
fn a_missing_or_broken_erlang_source_fails_the_build() {
    let dir = scratch("ffi_missing_source");
    fs::write(dir.join("notes.hird"), NOTES).expect("write the program");
    let output = hird(&dir, &["build", "notes.hird", "-o", "out"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("cannot read `ffi/notes.erl`, declared by `notes.hird`"),
        "stderr: {stderr}"
    );

    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    write_program(&dir, "-module(notes).\n-export([read/1]).\nread(X) -> X\n");
    let output = hird(&dir, &["build", "notes.hird", "-o", "out"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("notes.erl"), "stderr: {stderr}");
}

/// Two modules declaring one Erlang module at two paths fail the build.
#[test]
fn one_erlang_module_has_one_path() {
    let dir = scratch("ffi_two_paths");
    write_program(&dir, NOTES_ERL);
    fs::create_dir_all(dir.join("vendor")).expect("create vendor dir");
    fs::write(dir.join("vendor/notes.erl"), NOTES_ERL).expect("write a second copy");
    fs::write(
        dir.join("helper.hird"),
        "module Helper\n\
         extern module \"vendor/notes.erl\"\n\
         tool Peek : { name: String } → String\n\
         extern fn erl_peek(args: { name: String }) → String = \"notes\":\"read\"\n\
         pub fn glance(name: String) → String =\n\
           handle { Tool<Peek> → erl_peek } in peek({ name: name })\n",
    )
    .expect("write the helper");
    let output = hird(&dir, &["build", ".", "-o", "out"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("Erlang module `notes` is declared at two paths"),
        "stderr: {stderr}"
    );
}

/// An audit sink killed mid-run fails the run with status 1 and the
/// sink's exit reason, rather than letting it finish with records lost.
/// The Erlang tool kills the sink, then holds the call open long enough
/// that only the sink's exit can end the run.
#[test]
fn a_killed_audit_sink_fails_the_run() {
    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_killed_sink");
    write_program(
        &dir,
        "-module(notes).\n-export([read/1]).\n\
         read(_) ->\n\
         \x20   exit(whereis(hird_audit), kill),\n\
         \x20   timer:sleep(5000),\n\
         \x20   <<\"text\">>.\n",
    );
    let output = hird(
        &dir,
        &[
            "run",
            "notes.hird",
            "-o",
            "out",
            "--audit-file",
            "rec.jsonl",
        ],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains("hird: audit sink exited: killed"),
        "stderr: {stderr}"
    );
}

/// A program making 20000 calls through an Erlang tool that appends each
/// call it receives to `$LIVE_LOG`, when that is set.
const PINGS: &str = "module Pings\n\
     \n\
     extern module \"ffi/pinger.erl\"\n\
     \n\
     tool Ping : { n: Int } → Int\n\
     extern fn erl_ping(args: { n: Int }) → Int = \"pinger\":\"ping\"\n\
     \n\
     fn pings(n: Int) → () ! {Tool<Ping>} =\n\
       if n == 0 then () else match ping({ n: n }) { _ → pings(n - 1) }\n\
     \n\
     fn main() → () =\n\
       handle { Tool<Ping> → erl_ping } in pings(20000)\n";

/// The Erlang side of [`PINGS`].
const PINGER_ERL: &str = "-module(pinger).\n\
     -export([ping/1]).\n\
     \n\
     ping(#{n := N}) ->\n\
     \x20   case os:getenv(\"LIVE_LOG\") of\n\
     \x20       false -> ok;\n\
     \x20       Path -> ok = file:write_file(Path, [integer_to_list(N), $\\n], [append])\n\
     \x20   end,\n\
     \x20   N.\n";

/// Test scaffolding that kills the replay cursor from inside the node,
/// started through `ERL_AFLAGS` as `-s cursor_killer <fun>`: no handler
/// runs under replay, so no tool can. Each function returns at once, so
/// the node boots on.
const CURSOR_KILLER_ERL: &str = "-module(cursor_killer).\n\
     -export([after_reply/0, at_rest/0]).\n\
     \n\
     %% Kills the cursor right after it answers a call, so the program's\n\
     %% next call finds it gone.\n\
     after_reply() ->\n\
     \x20   _ = spawn(fun() ->\n\
     \x20       sys:install(cursor(), {fun kill_after_reply/3, armed})\n\
     \x20   end),\n\
     \x20   ok.\n\
     \n\
     kill_after_reply(armed, Event, _State) when element(1, Event) =:= out ->\n\
     \x20   exit(self(), kill);\n\
     kill_after_reply(armed, _Event, _State) ->\n\
     \x20   armed.\n\
     \n\
     %% Kills the cursor 300 ms after it starts.\n\
     at_rest() ->\n\
     \x20   _ = spawn(fun() ->\n\
     \x20       Cursor = cursor(),\n\
     \x20       timer:sleep(300),\n\
     \x20       exit(Cursor, kill)\n\
     \x20   end),\n\
     \x20   ok.\n\
     \n\
     %% The replay cursor, once it is registered.\n\
     cursor() ->\n\
     \x20   case whereis(hird_replay) of\n\
     \x20       undefined -> timer:sleep(1), cursor();\n\
     \x20       Pid -> Pid\n\
     \x20   end.\n";

/// Compiles [`CURSOR_KILLER_ERL`] into `dir/killer`, returning the
/// `ERL_AFLAGS` that start `function` in a node run from `dir`.
fn cursor_killer(dir: &Path, function: &str) -> String {
    let killer = dir.join("killer");
    fs::create_dir_all(&killer).expect("create killer dir");
    let source = killer.join("cursor_killer.erl");
    fs::write(&source, CURSOR_KILLER_ERL).expect("write the killer");
    let status = Command::new("erlc")
        .arg("-o")
        .arg(&killer)
        .arg(&source)
        .status()
        .expect("spawn erlc");
    assert!(status.success(), "the killer compiles");
    format!("-pa killer -s cursor_killer {function}")
}

/// A replay whose cursor is killed between two calls never runs the
/// program's next call live: the run fails with status 1 naming the
/// cursor, and the Erlang tool is never reached.
#[test]
fn a_killed_replay_cursor_never_runs_a_call_live() {
    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_killed_cursor");
    fs::create_dir_all(dir.join("ffi")).expect("create ffi dir");
    fs::write(dir.join("ffi/pinger.erl"), PINGER_ERL).expect("write the Erlang tool");
    fs::write(dir.join("pings.hird"), PINGS).expect("write the program");
    let recorded = hird(
        &dir,
        &[
            "run",
            "pings.hird",
            "-o",
            "out",
            "--audit-file",
            "rec.jsonl",
        ],
    );
    assert!(
        recorded.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&recorded.stderr)
    );

    let replayed = Command::new(env!("CARGO_BIN_EXE_hird"))
        .env("HIRD_CACHE_DIR", dir.join("cache"))
        .env("LIVE_LOG", dir.join("live.log"))
        .env("ERL_AFLAGS", cursor_killer(&dir, "after_reply"))
        .current_dir(&dir)
        .args(["run", "pings.hird", "-o", "out", "--replay", "rec.jsonl"])
        .output()
        .expect("spawn the hird binary");
    let stderr = String::from_utf8_lossy(&replayed.stderr);
    assert_eq!(replayed.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        !dir.join("live.log").exists(),
        "a replayed call ran live: {}",
        fs::read_to_string(dir.join("live.log")).unwrap_or_default()
    );
    // The cursor's watcher and the crash of the call that found the cursor
    // gone race to report; either names it.
    assert!(
        stderr.contains("hird: replay cursor exited: killed") || stderr.contains("hird_replay"),
        "stderr: {stderr}"
    );
}

/// A standing program whose replay cursor is killed halts with status 1
/// and the cursor's exit reason, instead of standing on with no cursor.
#[test]
fn a_killed_replay_cursor_halts_a_standing_program() {
    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_killed_cursor_standing");
    fs::write(
        dir.join("standing.hird"),
        "module Standing\n\nfn main() → () ! {Stand} = stand()\n",
    )
    .expect("write the program");
    fs::write(dir.join("empty.jsonl"), "").expect("write the empty log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hird"))
        .env("HIRD_CACHE_DIR", dir.join("cache"))
        .env("ERL_AFLAGS", cursor_killer(&dir, "at_rest"))
        .current_dir(&dir)
        .args([
            "run",
            "standing.hird",
            "-o",
            "out",
            "--replay",
            "empty.jsonl",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the hird binary");
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait().expect("poll the hird binary").is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the program stood on with its cursor gone");
        }
        thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().expect("collect the output");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains("hird: replay cursor exited: killed"),
        "stderr: {stderr}"
    );
}

/// The real-tool demo, run from the repository root as its header says:
/// the recording holds the poem it read, and replaying it succeeds.
#[test]
fn the_real_tool_demo_records_and_replays() {
    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_demo");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let recording = dir.join("rec.jsonl");
    let run = |mode: &str| {
        Command::new(env!("CARGO_BIN_EXE_hird"))
            .env("HIRD_CACHE_DIR", dir.join("cache"))
            .current_dir(&root)
            .args(["run", "demo/real_tool/real_tool.hird", "-o"])
            .arg(dir.join("out"))
            .arg(mode)
            .arg(&recording)
            .output()
            .expect("spawn the hird binary")
    };
    let recorded = run("--audit-file");
    assert!(
        recorded.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&recorded.stderr)
    );
    let log = fs::read_to_string(&recording).expect("the recording");
    assert!(
        log.contains("\"tool\":\"ReadFile\"") && log.contains("the hird kept watch"),
        "recording: {log}"
    );
    let replayed = run("--replay");
    assert!(
        replayed.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&replayed.stderr)
    );
}

/// Copy the source pair a consumer imports into its module directory.
fn copy_integration(dir: &Path, name: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = root.join("integrations").join(name);
    for ext in ["hird", "erl"] {
        let file = format!("{name}.{ext}");
        fs::copy(source.join(&file), dir.join(&file)).unwrap();
    }
}

fn stage_integration_demo(dir: &Path, name: &str) {
    copy_integration(dir, name);
    let demos = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../demo");
    fs::copy(demos.join(name).join("main.hird"), dir.join("main.hird")).unwrap();
}

#[test]
fn one_program_can_use_both_integration_results() {
    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_integrations");
    copy_integration(&dir, "github");
    copy_integration(&dir, "beads");
    fs::write(
        dir.join("main.hird"),
        r#"module Main
use Github
use Github.{GithubError, CheckRun, Checks, Failed, Incomplete, Passed}
use Beads
use Beads.{BeadsError, Issue}

fn inspect() → (String, List<Issue>, List<CheckRun>) ! {Exn<GithubError>, Exn<BeadsError>} =
  let target = { repository: { owner: "example", name: "project" }, number: 1 } in
  let result = Github.inspect(Some(target)) in
  let work = Beads.inspect() in
  let runs = match result.checks {
    Failed(failed) → failed,
    Incomplete(pending) → pending,
    Passed(passed) → passed,
  } in
  (result.pr.url, work.ready, runs)

fn main() → () ! {Exn<GithubError>, Exn<BeadsError>} = let _ = inspect() in ()
"#,
    )
    .unwrap();
    let build = hird(&dir, &["build", ".", "-o", "out"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
}

/// Serve one scripted GitHub response to the real OTP client for each GET.
/// Keep listening during replay so even an attempted request fails the test.
fn github_run(
    dir: &Path,
    server: &std::net::TcpListener,
    repository: Option<&str>,
    replies: &[(u16, serde_json::Value)],
) -> Output {
    use std::io::{BufRead, BufReader, Write};

    let mut command = Command::new(env!("CARGO_BIN_EXE_hird"));
    command
        .current_dir(dir)
        .env("HIRD_CACHE_DIR", dir.join("cache"))
        .args(["run", ".", "-o", "out"]);
    if let Some(repo) = repository {
        command
            .env("HIRD_GITHUB_REPOSITORY", repo)
            .env("HIRD_PR_NUMBER", "42")
            .env("HIRD_GITHUB_TOKEN", "test-token");
    } else {
        command
            .env_remove("HIRD_GITHUB_REPOSITORY")
            .env_remove("HIRD_PR_NUMBER")
            .env_remove("HIRD_GITHUB_TOKEN")
            .args(["--replay", "rec.jsonl"]);
    }
    let mut script = replies.iter().enumerate();
    thread::scope(|scope| {
        let cli = scope.spawn(|| command.output().expect("run GitHub demo"));
        while !cli.is_finished() {
            let mut stream = match server.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(e) => panic!("accept: {e}"),
            };
            let (index, (status, body)) = script.next().expect("unexpected HTTP request");
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines().map(Result::unwrap);
            let path = if index == 0 {
                "pulls/42".to_owned()
            } else {
                let sha = replies[0].1["head"]["sha"].as_str().unwrap();
                format!("commits/{sha}/check-runs?filter=latest&per_page=100")
            };
            assert_eq!(
                lines.next().unwrap(),
                format!("GET /repos/{}/{path} HTTP/1.1", repository.unwrap()),
                "expected a read of the selected PR or its exact head"
            );
            let mut headers = lines.take_while(|line| !line.is_empty());
            assert!(
                headers.any(|h| h.eq_ignore_ascii_case("authorization: Bearer test-token")),
                "missing read token"
            );
            let body = body.to_string();
            write!(
                stream,
                "HTTP/1.1 {status} Fixture\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ).unwrap();
        }
        let output = cli.join().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(script.next().is_none(), "missing request: {stderr}");
        assert!(
            !String::from_utf8_lossy(&output.stdout).contains("test-token")
                && !stderr.contains("test-token"),
            "credential leaked into the audit log or diagnostics"
        );
        output
    })
}

#[test]
fn github_checks_are_bound_to_the_pr_head_and_replay_offline() {
    use serde_json::{Value, json};

    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_github");
    stage_integration_demo(&dir, "github");
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    // Only the scratch copy accepts a different origin.
    let origin = format!("http://{}", server.local_addr().unwrap());
    let handler = fs::read_to_string(dir.join("github.erl")).unwrap();
    assert!(handler.contains("https://api.github.com"));
    fs::write(
        dir.join("github.erl"),
        handler.replace("https://api.github.com", &origin),
    )
    .unwrap();

    let sha = "0123456789abcdef0123456789abcdef01234567";
    // The API can return the canonical case of the requested repository.
    let repo = Some("example-org/build_kit.rs");
    let pr_url = "https://github.com/Example-Org/Build_Kit.rs/pull/42";
    let pr = json!({"number":42, "html_url":pr_url, "head":{"sha":sha}});
    let linux = json!({"head_sha":sha, "name":"cargo test (ubuntu-latest)",
        "html_url":"https://github.com/Example-Org/Build_Kit.rs/runs/10",
        "status":"completed", "conclusion":"success"});
    let windows = json!({"head_sha":sha, "name":"cargo test (windows-latest)",
        "html_url":"https://github.com/Example-Org/Build_Kit.rs/runs/11",
        "status":"completed", "conclusion":"failure"});

    let run = |status, body, success| {
        let out = github_run(&dir, &server, repo, &[(200, pr.clone()), (status, body)]);
        assert_eq!(
            out.status.success(),
            success,
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let log = String::from_utf8_lossy(&out.stdout);
        let rows: Vec<Value> = log
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["tool"], "ReadPullRequest");
        assert_eq!(rows[1]["tool"], "ReadCheckRuns");
        assert_eq!(rows[0]["result"]["ok"], rows[1]["args"]);
        assert_eq!(
            rows[1]["args"],
            json!({
                "repository": {"owner":"example-org","name":"build_kit.rs"},
                "number":42, "url":pr_url, "sha":sha
            })
        );
        (out, rows[1]["result"].clone())
    };
    let (live, result) = run(
        200,
        json!({"total_count":2,"check_runs":[linux, windows]}),
        true,
    );
    assert_eq!(
        result["ok"],
        json!({"ctor":"Failed", "args":[[{
            "name":windows["name"], "url":windows["html_url"], "conclusion":"failure"
        }]]})
    );
    fs::write(dir.join("rec.jsonl"), &live.stdout).unwrap();
    let replay = github_run(&dir, &server, None, &[]);
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    for tool in ["ReadPullRequest", "ReadCheckRuns"] {
        assert_eq!(records(&replay, tool), records(&live, tool));
    }

    let mut pending = linux.clone();
    pending["status"] = json!("in_progress");
    pending["conclusion"] = Value::Null;
    for (check, verdict) in [(&linux, "Passed"), (&pending, "Incomplete")] {
        let (_, result) = run(200, json!({"total_count":1,"check_runs":[check]}), true);
        assert_eq!(result["ok"]["ctor"], verdict);
    }

    let mut stale = linux.clone();
    stale["head_sha"] = json!("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let mut missing_url = linux.clone();
    missing_url["html_url"] = Value::Null;
    let mut wrong_repo = linux.clone();
    wrong_repo["html_url"] = json!("https://github.com/other-owner/build_kit.rs/runs/10");
    for body in [
        json!({"total_count":0,"check_runs":[]}),
        json!({"total_count":2,"check_runs":[linux]}),
        json!({"total_count":1,"check_runs":[stale]}),
        json!({"total_count":1,"check_runs":[missing_url]}),
        json!({"total_count":1,"check_runs":[wrong_repo]}),
    ] {
        let (_, result) = run(200, body, false);
        assert_eq!(result["err"]["ctor"], "InvalidResponse");
    }
    let (_, result) = run(403, json!({"message":"test-token"}), false);
    assert_eq!(result["err"], json!({"ctor":"HttpStatus","args":[403]}));

    // A missing commit or a PR in another repo must stop before the checks request.
    for body in [
        json!({"number":42, "html_url":pr_url}),
        json!({"number":42, "html_url":"https://github.com/Example-Org/other/pull/42", "head":{"sha":sha}}),
    ] {
        let out = github_run(&dir, &server, repo, &[(200, body)]);
        assert!(!out.status.success());
        let row: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(row["result"]["err"]["ctor"], "InvalidResponse");
    }

    // Reject malformed path components before sending even the first GET.
    for invalid in [
        "",
        "org/..",
        "org/a/b",
        "org/repo?x",
        "https://example.com/repo",
    ] {
        let out = github_run(&dir, &server, Some(invalid), &[]);
        assert!(!out.status.success());
        let row: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(row["result"]["err"]["ctor"], "InvalidRepository");
    }
}

#[test]
fn beads_reads_ready_work_and_blockers_and_replays_offline() {
    use serde_json::{Value, json};
    use std::env;

    if !erlang_available() {
        eprintln!("skipping: erlc not on PATH");
        return;
    }
    let dir = scratch("ffi_beads");
    stage_integration_demo(&dir, "beads");

    // A native stub works with spawn_executable on Windows as well as Unix.
    fs::write(
        dir.join("bd.rs"),
        r#"
        use std::{env, fs, io::Write};
        fn main() {
            let mut calls = fs::OpenOptions::new().create(true).append(true).open("calls.log").unwrap();
            writeln!(calls, "{}", env::args().skip(1).collect::<Vec<_>>().join(" ")).unwrap();
            print!("{}", fs::read_to_string("response").unwrap());
            if fs::metadata("fail").is_ok() { std::process::exit(1); }
        }
        "#,
    )
    .unwrap();
    assert!(
        Command::new("rustc")
            .current_dir(&dir)
            .arg("bd.rs")
            .status()
            .unwrap()
            .success()
    );
    let path = env::join_paths(
        std::iter::once(dir.clone()).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_hird"))
            .current_dir(&dir)
            .env("HIRD_CACHE_DIR", dir.join("cache"))
            .env("PATH", &path)
            .args(["run", ".", "-o", "out"])
            .args(args)
            .output()
            .unwrap()
    };
    let check = |body: &str, expected: Value| {
        fs::write(dir.join("response"), body).unwrap();
        fs::write(dir.join("calls.log"), "").unwrap();
        let live = run(&[]);
        assert_eq!(
            live.status.success(),
            expected.get("ok").is_some(),
            "{}",
            String::from_utf8_lossy(&live.stderr)
        );
        let row: Value = serde_json::from_slice(&live.stdout).unwrap();
        assert_eq!(row["tool"], "ReadBeadsWork");
        assert_eq!(row["args"], json!({}));
        assert_eq!(row["result"], expected);
        assert!(!row.to_string().contains("private"));
        assert_eq!(calls(&dir), "--readonly --sandbox ready --explain --json\n");
        live
    };
    let replay = |live: Output| {
        fs::write(dir.join("rec.jsonl"), &live.stdout).unwrap();
        fs::remove_file(dir.join("response")).unwrap();
        let offline = run(&["--replay", "rec.jsonl"]);
        assert_eq!(offline.status.success(), live.status.success());
        assert_eq!(
            records(&offline, "ReadBeadsWork"),
            records(&live, "ReadBeadsWork")
        );
        assert_eq!(calls(&dir), "--readonly --sandbox ready --explain --json\n");
    };

    let ready = json!([{"id":"z", "title":"Parse"}, {"id":"a", "title":"Check"}]);
    let blockers = json!([
        {"id":"z", "title":"Parse", "status":"open"},
        {"id":"b", "title":"Build", "status":"in_progress"}
    ]);
    let mut snapshot = json!({
        "schema_version":1,
        "summary":{"total_ready":2, "total_blocked":1},
        "ready":ready,
        "blocked":[{"id":"c", "title":"Deploy", "blocked_by":blockers, "blocked_by_count":2}]
    });
    snapshot["ready"][0]["description"] = json!("private");
    replay(check(
        &snapshot.to_string(),
        json!({"ok":{
            "ready":ready,
            "blocked":[{"issue":{"id":"c", "title":"Deploy"}, "blocked_by":blockers}]
        }}),
    ));

    let empty = json!({
        "schema_version":1, "summary":{"total_ready":0, "total_blocked":0},
        "ready":[], "blocked":[]
    });
    check(&empty.to_string(), json!({"ok":{"ready":[], "blocked":[]}}));
    let invalid = json!({"err":{"ctor":"InvalidResponse", "args":[]}});
    check("private", invalid.clone());
    check("{}", invalid.clone());
    snapshot["summary"]["total_ready"] = json!(3);
    check(&snapshot.to_string(), invalid.clone());
    snapshot["summary"]["total_ready"] = json!(2);
    snapshot["blocked"][0]["blocked_by"][1]["status"] = Value::Null;
    check(&snapshot.to_string(), invalid);
    fs::write(dir.join("fail"), "").unwrap();
    replay(check(
        &empty.to_string(),
        json!({"err":{"ctor":"Unavailable", "args":[]}}),
    ));
}

/// The consumer fixes each result type. Only the provider binds the extern.
#[test]
fn schemas_survive_generic_dispatch_and_offline_replay() {
    if !erlang_available() {
        return;
    }
    let dir = scratch("ffi_schema");
    fs::write(
        dir.join("service.hird"),
        r#"module Service
extern module "service.erl"
pub type Outcome<t> = Completed(t) | Timeout
pub tool Generate<t> : { prompt: String, schema: Schema<t> } → Outcome<t>
extern fn erl_generate(a: { prompt: String, schema: Schema<t> }) → Outcome<t> = "service":"generate"
pub fn run(action: a → b ! {Tool<Generate>}, input: a) → b =
  handle { Tool<Generate> → erl_generate } in action(input)
"#,
    )
    .unwrap();
    fs::write(
        dir.join("service.erl"),
        r#"-module(service).
-export([generate/1]).
generate(#{prompt := Prompt, schema := S}) ->
    ok = file:write_file("calls.log", [Prompt, <<"\n">>], [append]),
    case S of
        {record, [{count, int}]} -> {completed, #{count => 7}};
        {record, [{names, {list, string}}, {valid, bool}]} ->
            {completed, #{names => [Prompt], valid => true}};
        {record, [{pending, int}]} -> timeout
    end.
"#,
    )
    .unwrap();
    let main = r#"module Main
use Service
use Service.{Generate, Outcome, Completed, Timeout}
type alias Count = { count: Int }
type alias Names = { valid: Bool, names: List<String> }
type alias Pending = { pending: Int }

fn count(p: String) → Outcome<Count> ! {Tool<Generate>} =
  Service.generate({ prompt: p, schema: schema(Count) })
fn names(p: String) → Outcome<Names> ! {Tool<Generate>} =
  Service.generate({ prompt: p, schema: schema(Names) })
fn pending(p: String) → Outcome<Pending> ! {Tool<Generate>} =
  Service.generate({ prompt: p, schema: schema(Pending) })

fn main() → () =
  let one = Service.run(count, "first") in
  let two = Service.run(names, "second") in
  let three = Service.run(pending, "third") in
  match (one, two, three) {
    (Completed(c), Completed(n), Timeout) →
      if c.count == 7 && n.names == ["second"] && n.valid then () else crash!("bad fields"),
    _ → crash!("bad outcome"),
  }
"#;
    fs::write(dir.join("main.hird"), main).unwrap();
    let live = hird(&dir, &["run", ".", "-o", "out"]);
    assert!(
        live.status.success(),
        "{}",
        String::from_utf8_lossy(&live.stderr)
    );
    let log = records(&live, "Generate");
    assert_eq!(log.len(), 3);
    assert!(log[2].contains(r#""pending",{"ctor":"Int""#));
    fs::write(dir.join("live.jsonl"), live.stdout).unwrap();
    let replay = || hird(&dir, &["run", ".", "-o", "out", "--replay", "live.jsonl"]);
    let same = replay();
    assert!(
        same.status.success(),
        "{}",
        String::from_utf8_lossy(&same.stderr)
    );
    assert_eq!(records(&same, "Generate"), log);
    // A foreign caller can supply a forged descriptor. Exercise the generated
    // binding directly in a fresh VM with no audit sink to catch it later.
    let forged = Command::new("erl")
        .current_dir(&dir)
        .args(["-noshell", "-pa", "out", "-eval"])
        .arg(
            r#"
            Bad = fun(_, H) ->
                hird_tool_dispatch:call(generate, [int], <<"Other.run">>, H,
                                        #{schema => string, prompt => <<"forged">>})
            end,
            try hird_service:run(Bad, ok) of
                _ -> halt(1)
            catch error:{schema_mismatch, generate, schema} -> halt(0) end."#,
        )
        .output()
        .unwrap();
    assert!(forged.status.success(), "{forged:?}");

    // The timeout contains no payload to reveal the changed contract.
    fs::write(
        dir.join("main.hird"),
        main.replace("pending: Int", "pending: String"),
    )
    .unwrap();
    let changed = replay();
    assert!(!changed.status.success());
    assert!(String::from_utf8_lossy(&changed.stderr).contains("replay_divergence"));
    assert_eq!(calls(&dir), "first\nsecond\nthird\n");
}

#[test]
fn a_wrapper_cannot_substitute_a_different_schema_before_io() {
    if !erlang_available() {
        return;
    }
    let dir = scratch("ffi_schema_wrapper");
    fs::write(
        dir.join("probe.erl"),
        r#"-module(probe).
-export([inspect/1]).
inspect(_) -> file:write_file("calls.log", <<"unexpected">>).
"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.hird"),
        r#"module Main
extern module "probe.erl"
tool Inspect<t> : { schema: Schema<t> } → ()
extern fn erl_inspect(a: { schema: Schema<t> }) → () = "probe":"inspect"
fn main() → () =
  handle { Tool<Inspect> → wrap(erl_inspect, λnext a → next({ schema: schema(Int) })) } in
  inspect({ schema: schema(String) })
"#,
    )
    .unwrap();
    let out = hird(&dir, &["run", ".", "-o", "out"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("schema_mismatch"));
    assert!(calls(&dir).is_empty());
}

/// Check the request sent by OTP and return the input that selects the fixture.
fn openai_request(stream: &std::net::TcpStream) -> String {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Read};

    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut headers = (&mut reader).lines().map(Result::unwrap);
    assert_eq!(
        headers.next().unwrap(),
        "POST /v1/responses HTTP/1.1",
        "expected a Responses API call"
    );
    let headers: Vec<_> = headers
        .take_while(|line| !line.is_empty())
        .map(|line| line.to_ascii_lowercase())
        .collect();
    assert!(
        headers
            .iter()
            .any(|h| h == "authorization: bearer fixture-key"),
        "missing test credential"
    );
    let len = headers
        .iter()
        .find_map(|h| h.strip_prefix("content-length: "))
        .unwrap();
    let mut body = vec![0; len.parse().unwrap()];
    reader.read_exact(&mut body).unwrap();
    let request: Value = serde_json::from_slice(&body).unwrap();
    let input = request["input"].as_str().unwrap();
    let schema = if input == "names" {
        json!({
            "type":"object", "additionalProperties":false, "required":["value"],
            "properties":{"value":{"type":"array", "items":{"type":"string"}}}
        })
    } else {
        json!({
            "type":"object", "additionalProperties":false, "required":["items","title"],
            "properties":{
                "title":{"type":"string"},
                "items":{"type":"array", "items":{
                    "type":"object", "additionalProperties":false, "required":["id","valid"],
                    "properties":{"id":{"type":"integer"}, "valid":{"type":"boolean"}}
                }}
            }
        })
    };
    assert_eq!(
        request,
        json!({
            "model":"fixture", "input":input, "store":false, "max_output_tokens":256,
            "text":{"format":{"name":"result", "type":"json_schema", "strict":true, "schema":schema}}
        }),
        "expected the caller's model, limit and closed schema"
    );
    input.to_owned()
}

/// A Responses API envelope for each call in the consumer.
fn openai_reply(prompt: &str) -> serde_json::Value {
    use serde_json::{Value, json};

    let usage = json!({
        "input_tokens": 15, "input_tokens_details": {"cached_tokens": 4, "cache_write_tokens": 3},
        "output_tokens": 10, "output_tokens_details": {"reasoning_tokens": 6}, "total_tokens": 25
    });
    let completed = |part: Value| {
        json!({
            "status": "completed", "usage": usage,
            "output": [
                {"type":"reasoning"},
                {"type":"message","phase":"commentary","content":[]},
                {"type":"message","role":"assistant","status":"completed","content":[part]}
            ]
        })
    };
    let text = |s: &str| completed(json!({"type":"output_text", "text":s}));
    let mut valid = text(r#"{"title":"Test","items":[{"id":7,"valid":true}]}"#);
    match prompt {
        "items" => valid,
        "names" => {
            let mut answer = text(r#"{"value":["Ada"]}"#);
            answer["usage"]["input_tokens_details"] = json!({"cached_tokens": 4});
            answer
        }
        "wrong type" => text(r#"{"title":"Test","items":[{"id":"7","valid":true}]}"#),
        "extra field" => text(r#"{"title":"Test","items":[],"secret":"sensitive"}"#),
        "duplicate" => text(r#"{"title":"Test","items":[],"items":[]}"#),
        "invalid json" => text("sensitive"),
        "missing usage" => {
            valid.as_object_mut().unwrap().remove("usage");
            valid
        }
        "inconsistent usage" => {
            valid["usage"]["input_tokens_details"]["cached_tokens"] = json!(16);
            valid
        }
        "refusal" => completed(json!({"type":"refusal","refusal":"sensitive"})),
        "incomplete" => json!({"status":"incomplete","usage":usage}),
        "unavailable" => json!({"error":{"message":"sensitive"}}),
        _ => panic!("unexpected prompt {prompt}"),
    }
}

/// Only the staged handler points at loopback. Run a real consumer against the
/// OTP HTTP client and replay the complete sequence without credentials.
#[test]
fn openai_checks_structured_answers_and_preserves_usage_on_failure() {
    use serde_json::{Value, json};
    use std::io::Write;
    use std::net::TcpListener;

    if !erlang_available() {
        return;
    }
    let dir = scratch("ffi_openai");
    copy_integration(&dir, "openai");
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let handler = fs::read_to_string(dir.join("openai.erl")).unwrap();
    let origin = format!("http://{}", server.local_addr().unwrap());
    assert!(handler.contains("https://api.openai.com/v1/responses"));
    fs::write(
        dir.join("openai.erl"),
        handler
            .replace("https://api.openai.com", &origin)
            .replace("TIMEOUT, 60000", "TIMEOUT, 1500"),
    )
    .unwrap();
    fs::write(
        dir.join("main.hird"),
        r#"module Main
use Openai
use Openai.{Generate, Generation, Generated, GenerationFailed, GenerationError,
            MalformedResponse, InvalidUsage, Refused, IncompleteResponse, HttpError, Timeout}

type alias Item = { id: Int, valid: Bool }
type alias Batch = { title: String, items: List<Item> }

fn batch(p: String) → Generation<Batch> ! {Tool<Generate>} =
  Openai.generate({ model: "fixture", prompt: p, max_output_tokens: 256, schema: schema(Batch) })

fn names(p: String) → Generation<List<String>> ! {Tool<Generate>} =
  Openai.generate({ model: "fixture", prompt: p, max_output_tokens: 256, schema: schema(List<String>) })

fn expect(p: String, reason: GenerationError, metered: Bool) → () =
  match Openai.run(batch, p) {
    GenerationFailed(e, Some(u)) →
      if e == reason && metered && u.total_tokens == 25 then () else crash!("bad meter"),
    GenerationFailed(e, None) →
      if e == reason && metered == False then () else crash!("bad failure"),
    Generated(_, _) → crash!("unexpected success"),
  }

fn main() → () =
  let first = Openai.run(batch, "items") in
  let second = Openai.run(names, "names") in
  match (first, second) {
    (Generated(b, u), Generated(ns, details)) →
      if b.items == [{ id: 7, valid: True }] && ns == ["Ada"]
         && u.total_tokens == 25 && details.cache_write_tokens == None
      then () else crash!("bad answer"),
    _ → crash!("missing answer"),
  };
  expect("wrong type", MalformedResponse, True);
  expect("extra field", MalformedResponse, True);
  expect("duplicate", MalformedResponse, True);
  expect("invalid json", MalformedResponse, True);
  expect("missing usage", InvalidUsage, False);
  expect("inconsistent usage", InvalidUsage, False);
  expect("refusal", Refused, True);
  expect("incomplete", IncompleteResponse, True);
  expect("unavailable", HttpError(503), False);
  expect("timeout", Timeout, False)
"#,
    )
    .unwrap();

    let run = |replay: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hird"));
        command
            .current_dir(&dir)
            .env("HIRD_CACHE_DIR", dir.join("cache"))
            .args(["run", ".", "-o", "out"]);
        if replay {
            command
                .env_remove("OPENAI_API_KEY")
                .args(["--replay", "live.jsonl"]);
        } else {
            command.env("OPENAI_API_KEY", "fixture-key");
        }
        command.output().unwrap()
    };
    let live = thread::scope(|scope| {
        let cli = scope.spawn(|| run(false));
        let mut requests = std::collections::BTreeSet::new();
        let mut stalled = None;
        while !cli.is_finished() {
            let mut stream = match server.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(e) => panic!("accept: {e}"),
            };
            let prompt = openai_request(&stream);
            assert!(
                requests.insert(prompt.clone()),
                "unexpected retry of {prompt}"
            );
            if prompt == "timeout" {
                // Hold the connection until the actual client timeout fires.
                assert!(stalled.is_none());
                stalled = Some(stream);
                continue;
            }
            let status = if prompt == "unavailable" { 503 } else { 200 };
            let body = openai_reply(&prompt).to_string();
            write!(
                stream,
                "HTTP/1.1 {status} Fixture\r\nConnection: close\r\nRetry-After: 0\r\n\
                 Content-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        let output = cli.join().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(requests.len(), records(&output, "Generate").len());
        output
    });
    let log = String::from_utf8_lossy(&live.stdout);
    for secret in ["fixture-key", "sensitive"] {
        assert!(!log.contains(secret) && !String::from_utf8_lossy(&live.stderr).contains(secret));
    }
    let first: Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(
        first["result"]["ok"]["args"][1],
        json!({
            "input_tokens":15,"cached_tokens":4,"cache_write_tokens":{"ctor":"Some","args":[3]},
            "output_tokens":10,"reasoning_tokens":6,"total_tokens":25
        })
    );
    fs::write(dir.join("live.jsonl"), &live.stdout).unwrap();
    let replay = run(true);
    assert!(replay.status.success(), "{replay:?}");
    assert_eq!(records(&live, "Generate"), records(&replay, "Generate"));
    assert_eq!(
        server.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

/// Stage both sides of the run evidence example in separate source directories.
fn run_example(name: &str) -> PathBuf {
    let dir = scratch(name);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for demo in ["runs", "assess"] {
        let src = dir.join(demo);
        fs::create_dir(&src).unwrap();
        copy_integration(&src, "openai");
        for file in ["pricing.erl", "pricing.hird"] {
            fs::copy(root.join("integrations/openai").join(file), src.join(file)).unwrap();
        }
        let example = root.join("demo").join(demo);
        fs::copy(example.join("main.hird"), src.join("main.hird")).unwrap();
        if demo == "runs" {
            copy_integration(&src, "runs");
        } else {
            fs::copy(example.join("evidence.erl"), src.join("evidence.erl")).unwrap();
        }
    }
    fs::copy(
        root.join("integrations/openai/prices.example.json"),
        dir.join("prices.json"),
    )
    .unwrap();
    dir
}

/// Run without inheriting operator credentials, original recordings or reviews.
fn run_evidence(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hird"))
        .current_dir(dir)
        .env_remove("OPENAI_API_KEY")
        .env("HIRD_CACHE_DIR", dir.join("cache"))
        .env("HIRD_OPENAI_PRICES", "prices.json")
        .env("HIRD_RUN_LOG", "original.jsonl")
        .env("HIRD_REVIEWS", "reviews.jsonl")
        .arg("run")
        .args(args)
        .output()
        .unwrap()
}

/// Parse successful JSONL output, retaining the order of calls within a run.
fn json_lines(output: &Output) -> Vec<serde_json::Value> {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn runs_replay_at_original_prices_and_match_independent_reviews() {
    use serde_json::json;
    if !erlang_available() {
        return;
    }
    let dir = run_example("ffi_run_review");
    let live = run_evidence(&dir, &["runs"]);
    let rows = json_lines(&live);
    fs::write(dir.join("original.jsonl"), &live.stdout).unwrap();
    let ids: Vec<_> = rows
        .iter()
        .filter(|r| r["tool"] == "BeginRun")
        .map(|r| &r["result"]["ok"])
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    let first = json!({"id":ids[0],"artifact":"failure-record","reviewer_seconds":0,
        "outcome":{"verdict":"rejected","evidence":"check/1"}});
    let mut second = json!({"id":ids[1],"artifact":"patch-b","reviewer_seconds":180,
        "outcome":{"verdict":"accepted","evidence":"review/2"}});
    fs::write(dir.join("reviews.jsonl"), format!("{second}\n{first}\n")).unwrap();

    // A changed sheet cannot reprice a recording. Replaying a handler that
    // generated fresh IDs would diverge at the first EndRun.
    fs::write(dir.join("prices.json"), "[]").unwrap();
    let replay = run_evidence(&dir, &["runs", "--replay", "original.jsonl"]);
    assert!(replay.status.success(), "{replay:?}");
    for tool in ["BeginRun", "ReadOpenaiPrices", "Generate", "EndRun"] {
        assert_eq!(records(&live, tool), records(&replay, tool));
    }
    let assess = || run_evidence(&dir, &["assess", "--audit-file", "assessment.jsonl"]);
    let report = json_lines(&assess());
    assert_eq!(report.len(), 2);
    assert_eq!(report[0]["calculated_usd"], "0.040000000000");
    assert_eq!(report[0]["calls"][0]["generation"]["error"], "Refused");
    assert_eq!(report[0]["review"], first);
    assert_eq!(report[1]["run"]["retry_of"], *ids[0]);
    assert_eq!(report[1]["calculated_usd"], "0.068000000000");
    assert_eq!(report[1]["review"], second);
    let audit = fs::read_to_string(dir.join("assessment.jsonl")).unwrap();
    assert!(
        !audit.contains("candidate") && !audit.contains("diagnose"),
        "unexpected content in assessment"
    );

    second["artifact"] = json!("patch-c");
    for reviews in [second.to_string(), format!("{first}\n{first}")] {
        fs::write(dir.join("reviews.jsonl"), reviews).unwrap();
        let out = assess();
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    }
    assert_eq!(fs::read(dir.join("original.jsonl")).unwrap(), live.stdout);
}

#[test]
fn incomplete_evidence_keeps_known_subtotals_and_never_counts_a_run_twice() {
    use serde_json::json;
    if !erlang_available() {
        return;
    }
    let dir = run_example("ffi_run_gaps");
    fs::write(dir.join("reviews.jsonl"), "").unwrap();
    let rows = json_lines(&run_evidence(&dir, &["runs"]));
    let assess = |events: &[serde_json::Value]| {
        let lines: Vec<_> = events.iter().map(ToString::to_string).collect();
        fs::write(dir.join("original.jsonl"), lines.join("\n")).unwrap();
        run_evidence(&dir, &["assess", "--audit-file", "assessment.jsonl"])
    };

    // Lose the first end marker, then stop in the middle of the retry.
    let mut cut = rows.clone();
    cut.retain(|r| r["tool"] != "EndRun");
    let report = json_lines(&assess(&cut));
    assert_eq!(report.len(), 2);
    for item in &report {
        assert!(
            item["execution"].is_null() && item["calculated_usd"].is_null(),
            "{item}"
        );
        assert!(item["review"].is_null(), "{item}");
    }
    assert_eq!(report[0]["known_usd"], "0.040000000000");
    assert_eq!(report[1]["known_usd"], "0.068000000000");

    let mut mixed = rows.clone();
    // A write premium requires a separate count. The first result lacks it.
    mixed[1]["result"]["ok"][0]["usd_micros_per_million"]["cache_write"] = json!(3000000);
    mixed[7]["result"]["ok"] = json!({"ctor":"GenerationFailed","args":[
        {"ctor":"Timeout","args":[]},{"ctor":"None","args":[]}]});
    let report = json_lines(&assess(&mixed));
    assert!(
        report[0]["calculated_usd"].is_null(),
        "missing cache breakdown"
    );
    assert_eq!(report[1]["known_usd"], "0.034000000000");
    assert!(report[1]["calculated_usd"].is_null(), "unmetered timeout");

    // Interleaving another process must not close the first run. Charge
    // premium cache writes once, even alongside discounted cache reads.
    let mut other = rows[4..].to_vec();
    for row in &mut other {
        row["caller"] = json!("Worker.run@workers/b");
    }
    let rates = &mut other[1]["result"]["ok"][0]["usd_micros_per_million"];
    rates["cache_write"] = json!(3000000);
    other[2]["result"]["ok"]["args"][1]["cache_write_tokens"]["args"][0] = json!(1000);
    let mut interleaved = rows[..4].to_vec();
    interleaved[1]["result"]["ok"] = json!([]);
    interleaved.splice(2..2, other);
    let report = json_lines(&assess(&interleaved));
    assert!(report[0]["calculated_usd"].is_null(), "missing price");
    assert_eq!(report[1]["calculated_usd"], "0.069000000000");

    let mut duplicated = rows.clone();
    duplicated.extend(rows);
    let rejected = assess(&duplicated);
    assert!(
        !rejected.status.success(),
        "repeated original counted twice"
    );
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("duplicate_run_id"),
        "{rejected:?}"
    );
}
