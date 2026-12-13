//! Sandboxed local code execution engine (`java`, `python`, `bash`) with
//! strict timeouts, bounded output, and exact zyBooks-style stdout diffing.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use uuid::Uuid;

use crate::store::{TestCaseSpec, sanitize_filename};

#[cfg(unix)]
unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

#[cfg(unix)]
fn kill_process_group(pid: u32) {
    if let Ok(pgid) = i32::try_from(pid)
        && pgid > 0
    {
        // SAFETY: sending SIGKILL (9) to the child's own process group created via process_group(0).
        unsafe {
            let _ = kill(-pgid, 9);
        }
    }
}

#[cfg(not(unix))]
fn kill_process_group(_pid: u32) {}

const COMPILE_TIMEOUT: Duration = Duration::from_secs(15);
const RUN_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OUTPUT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct CaseResult {
    pub name: String,
    pub input: String,
    pub expected: String,
    pub actual: String,
    pub stderr: String,
    pub ok: bool,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExecutionOutcome {
    pub ok: bool,
    pub mode: String,
    pub duration_ms: i64,
    pub summary: String,
    pub output: Value,
}

pub async fn execute(
    language: &str,
    main_class: &str,
    files: &BTreeMap<String, String>,
    mode: &str,
    stdin: &str,
    tests: &[TestCaseSpec],
) -> ExecutionOutcome {
    let started = Instant::now();
    let tmp_dir = std::env::temp_dir().join(format!("learn-run-{}", Uuid::new_v4()));
    if let Err(e) = tokio::fs::create_dir_all(&tmp_dir).await {
        return fail_outcome(mode, started, format!("Could not create temp dir: {e}"));
    }

    let result = match language.to_ascii_lowercase().as_str() {
        "java" => run_java(&tmp_dir, main_class, files, mode, stdin, tests, started).await,
        "python" | "py" => {
            run_script(
                &tmp_dir, "python3", "py", main_class, files, mode, stdin, tests, started,
            )
            .await
        }
        "bash" | "sh" => {
            run_script(
                &tmp_dir, "bash", "sh", main_class, files, mode, stdin, tests, started,
            )
            .await
        }
        other => fail_outcome(mode, started, format!("Unsupported language: {other}")),
    };

    let _ = tokio::fs::remove_dir_all(&tmp_dir).await;
    result
}

async fn run_java(
    tmp_dir: &Path,
    main_class: &str,
    files: &BTreeMap<String, String>,
    mode: &str,
    stdin: &str,
    tests: &[TestCaseSpec],
    started: Instant,
) -> ExecutionOutcome {
    let mut java_files = Vec::new();
    for (name, content) in files {
        let Ok(safe) = sanitize_filename(name) else {
            continue;
        };
        if !safe.ends_with(".java") {
            continue;
        }
        let path = tmp_dir.join(&safe);
        if let Err(e) = tokio::fs::write(&path, content).await {
            return fail_outcome(mode, started, format!("Write {safe}: {e}"));
        }
        java_files.push(safe);
    }
    if java_files.is_empty() {
        return fail_outcome(mode, started, "No .java files to compile.".into());
    }

    let compile = run_process(tmp_dir, "javac", &java_files, "", COMPILE_TIMEOUT).await;
    if compile.timed_out {
        return fail_outcome(mode, started, "javac timed out after 15s.".into());
    }
    if compile.spawn_err.is_some() {
        return fail_outcome(
            mode,
            started,
            format!(
                "javac unavailable: {}",
                compile.spawn_err.unwrap_or_default()
            ),
        );
    }
    if compile.exit_code != Some(0) {
        let msg = if !compile.stderr.trim().is_empty() {
            compile.stderr
        } else {
            compile.stdout
        };
        return ExecutionOutcome {
            ok: false,
            mode: mode.to_string(),
            duration_ms: started.elapsed().as_millis() as i64,
            summary: "Compilation error".into(),
            output: json!({
                "stage": "compile",
                "output": msg.trim_end(),
            }),
        };
    }

    let entry = if main_class.trim().is_empty() {
        java_files
            .first()
            .and_then(|s| s.strip_suffix(".java"))
            .unwrap_or("LabProgram")
    } else {
        main_class.trim()
    };

    let run_args = vec![
        "-Xmx256m".to_string(),
        "-cp".to_string(),
        ".".to_string(),
        entry.to_string(),
    ];
    execute_against_modes(tmp_dir, "java", &run_args, mode, stdin, tests, started).await
}

#[allow(clippy::too_many_arguments)]
async fn run_script(
    tmp_dir: &Path,
    bin: &str,
    ext: &str,
    main_file: &str,
    files: &BTreeMap<String, String>,
    mode: &str,
    stdin: &str,
    tests: &[TestCaseSpec],
    started: Instant,
) -> ExecutionOutcome {
    let mut entry: Option<String> = None;
    for (name, content) in files {
        let Ok(safe) = sanitize_filename(name) else {
            continue;
        };
        let path = tmp_dir.join(&safe);
        if let Err(e) = tokio::fs::write(&path, content).await {
            return fail_outcome(mode, started, format!("Write {safe}: {e}"));
        }
        if safe == main_file || (entry.is_none() && safe.ends_with(&format!(".{ext}"))) {
            entry = Some(safe);
        }
    }
    let Some(script) = entry else {
        return fail_outcome(mode, started, format!("No .{ext} file to run."));
    };
    let run_args = vec![script];
    execute_against_modes(tmp_dir, bin, &run_args, mode, stdin, tests, started).await
}

async fn execute_against_modes(
    tmp_dir: &Path,
    bin: &str,
    args: &[String],
    mode: &str,
    stdin: &str,
    tests: &[TestCaseSpec],
    started: Instant,
) -> ExecutionOutcome {
    if mode == "test" && !tests.is_empty() {
        let mut cases = Vec::with_capacity(tests.len());
        let mut passed = 0usize;
        for t in tests {
            let res = run_process(tmp_dir, bin, args, &t.input, RUN_TIMEOUT).await;
            let actual = if res.timed_out {
                "[Timed out after 5s — check for infinite loop or missing input]".to_string()
            } else if let Some(err) = res.spawn_err {
                format!("[Runner error: {err}]")
            } else {
                res.stdout
            };
            let ok = !res.timed_out
                && res.exit_code == Some(0)
                && res.stderr.is_empty()
                && actual == t.expected;
            if ok {
                passed += 1;
            }
            cases.push(CaseResult {
                name: t.name.clone(),
                input: t.input.clone(),
                expected: t.expected.clone(),
                actual,
                stderr: res.stderr,
                ok,
                timed_out: res.timed_out,
            });
        }
        let all_ok = passed == cases.len();
        return ExecutionOutcome {
            ok: all_ok,
            mode: "test".into(),
            duration_ms: started.elapsed().as_millis() as i64,
            summary: format!("{passed}/{} tests passed", cases.len()),
            output: json!({
                "stage": "test",
                "passed": passed,
                "total": cases.len(),
                "cases": cases,
            }),
        };
    }

    let res = run_process(tmp_dir, bin, args, stdin, RUN_TIMEOUT).await;
    if res.timed_out {
        return fail_outcome(
            "run",
            started,
            "[Timed out after 5s — check for infinite loop or missing input]".into(),
        );
    }
    if let Some(err) = res.spawn_err {
        return fail_outcome("run", started, format!("Could not run {bin}: {err}"));
    }
    let ok = res.exit_code == Some(0);
    let mut combined = res.stdout.clone();
    if !res.stderr.is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str("[stderr]\n");
        combined.push_str(&res.stderr);
    }
    ExecutionOutcome {
        ok,
        mode: "run".into(),
        duration_ms: started.elapsed().as_millis() as i64,
        summary: if ok {
            "Exited 0".into()
        } else {
            format!("Exited {}", res.exit_code.unwrap_or(-1))
        },
        output: json!({
            "stage": "run",
            "stdin": stdin,
            "stdout": res.stdout,
            "stderr": res.stderr,
            "output": combined,
            "exit_code": res.exit_code,
        }),
    }
}

struct ProcOut {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
    spawn_err: Option<String>,
}

async fn read_bounded<R: AsyncRead + Unpin>(mut reader: R, limit: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out.len() < limit {
                    let take = (limit - out.len()).min(n);
                    out.extend_from_slice(&buf[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
        }
    }
    (out, truncated)
}

async fn run_process(
    cwd: &Path,
    bin: &str,
    args: &[String],
    stdin_data: &str,
    timeout: Duration,
) -> ProcOut {
    let mut cmd = Command::new(bin);
    cmd.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    cmd.env("HOME", cwd)
        .env("TMPDIR", cwd)
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8");
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return ProcOut {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                spawn_err: Some(e.to_string()),
            };
        }
    };
    let child_pid = child.id();

    if let Some(mut stdin_pipe) = child.stdin.take() {
        let bytes = stdin_data.as_bytes().to_vec();
        tokio::spawn(async move {
            let _ = stdin_pipe.write_all(&bytes).await;
            let _ = stdin_pipe.shutdown().await;
        });
    }

    let stdout_task = child
        .stdout
        .take()
        .map(|p| tokio::spawn(read_bounded(p, MAX_OUTPUT_BYTES)));
    let stderr_task = child
        .stderr
        .take()
        .map(|p| tokio::spawn(read_bounded(p, MAX_OUTPUT_BYTES)));

    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            if let Some(pid) = child_pid {
                kill_process_group(pid);
            }
            let (out_bytes, out_trunc) = match stdout_task {
                Some(t) => tokio::time::timeout(Duration::from_millis(500), t)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default(),
                None => (Vec::new(), false),
            };
            let (err_bytes, err_trunc) = match stderr_task {
                Some(t) => tokio::time::timeout(Duration::from_millis(500), t)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default(),
                None => (Vec::new(), false),
            };
            ProcOut {
                exit_code: status.code(),
                stdout: format_clamped(&out_bytes, out_trunc),
                stderr: format_clamped(&err_bytes, err_trunc),
                timed_out: false,
                spawn_err: None,
            }
        }
        Ok(Err(e)) => {
            if let Some(pid) = child_pid {
                kill_process_group(pid);
            }
            if let Some(t) = stdout_task {
                t.abort();
            }
            if let Some(t) = stderr_task {
                t.abort();
            }
            ProcOut {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                spawn_err: Some(e.to_string()),
            }
        }
        Err(_) => {
            if let Some(pid) = child_pid {
                kill_process_group(pid);
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            if let Some(t) = stdout_task {
                t.abort();
            }
            if let Some(t) = stderr_task {
                t.abort();
            }
            ProcOut {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: true,
                spawn_err: None,
            }
        }
    }
}

fn format_clamped(bytes: &[u8], truncated: bool) -> String {
    let mut s = String::from_utf8_lossy(bytes).into_owned();
    if truncated {
        s.push_str("\n...[output truncated]");
    }
    s
}

fn fail_outcome(mode: &str, started: Instant, msg: String) -> ExecutionOutcome {
    ExecutionOutcome {
        ok: false,
        mode: mode.to_string(),
        duration_ms: started.elapsed().as_millis() as i64,
        summary: "Execution error".into(),
        output: json!({
            "stage": "error",
            "output": msg,
        }),
    }
}
