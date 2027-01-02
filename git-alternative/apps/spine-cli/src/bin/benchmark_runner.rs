//! Batch benchmark comparing Spine VCS operations against official Git.
//!
//! Requirements:
//! - a `spine` binary built next to this runner (same directory as the runner
//!   executable),
//! - `git` available on PATH.
//!
//! Hardening notes (release audit):
//! - Every subprocess failure aborts the whole run with a non-zero exit code
//!   and a descriptive error message. A failed command is never silently
//!   counted as a timing sample (the previous revision computed the exit
//!   status but never checked it).
//! - The per-workload "Memory" figures printed by earlier revisions were
//!   hardcoded literals, never measurements. They have been removed together
//!   with the column: portable peak-memory measurement of short-lived child
//!   processes is not feasible on this platform, and a fabricated number is
//!   worse than no number.
//! - The repack and gc workloads run the real (non-dry-run) commands on both
//!   the Spine and the Git sides. The previous revision timed `spine repack
//!   --dry-run` / `spine gc --dry-run` against real Git executions, which
//!   compared a simulation against actual work.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use tempfile::tempdir;

/// Environment giving every `git` invocation a stable committer identity so
/// the benchmark does not depend on the host's global Git configuration.
const GIT_IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "Spine Benchmark"),
    ("GIT_AUTHOR_EMAIL", "benchmark@spine.invalid"),
    ("GIT_COMMITTER_NAME", "Spine Benchmark"),
    ("GIT_COMMITTER_EMAIL", "benchmark@spine.invalid"),
];

/// Measured iterations per workload, plus one warm-up cycle.
const ITERATIONS: usize = 5;

#[derive(Clone, Copy, Debug)]
struct TimingStats {
    min_ms: f64,
    median_ms: f64,
    p95_ms: f64,
}

fn compute_stats(mut samples: Vec<f64>) -> TimingStats {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let len = samples.len();
    let median_ms = if len.is_multiple_of(2) {
        (samples[len / 2 - 1] + samples[len / 2]) / 2.0
    } else {
        samples[len / 2]
    };
    let p95_idx = ((len as f64) * 0.95).floor() as usize;
    TimingStats {
        min_ms: samples[0],
        median_ms,
        p95_ms: samples[p95_idx.min(len - 1)],
    }
}

struct BenchEntry {
    operation: String,
    workload: String,
    spine_stats: TimingStats,
    git_median_ms: f64,
    speedup: f64,
}

fn bench_entry(
    operation: &str,
    workload: &str,
    spine_stats: TimingStats,
    git_stats: TimingStats,
) -> BenchEntry {
    BenchEntry {
        operation: operation.into(),
        workload: workload.into(),
        speedup: git_stats.median_ms / spine_stats.median_ms,
        git_median_ms: git_stats.median_ms,
        spine_stats,
    }
}

/// A subprocess that failed to spawn or exited non-zero.
struct CmdFailure {
    binary: String,
    args: String,
    cwd: PathBuf,
    detail: String,
}

fn run_cmd(binary: &str, args: &[&str], dir: &Path) -> Result<Duration, CmdFailure> {
    run_cmd_env(binary, args, dir, &[])
}

fn run_cmd_env(
    binary: &str,
    args: &[&str],
    dir: &Path,
    extra_env: &[(&str, &str)],
) -> Result<Duration, CmdFailure> {
    let mut cmd = Command::new(binary);
    cmd.args(args).current_dir(dir);
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let start = Instant::now();
    let output = cmd.output();
    let elapsed = start.elapsed();
    let failure = |detail: String| CmdFailure {
        binary: binary.to_string(),
        args: args.join(" "),
        cwd: dir.to_path_buf(),
        detail,
    };
    match output {
        Ok(out) if out.status.success() => Ok(elapsed),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            Err(failure(format!(
                "exit status: {} | stderr: {}",
                out.status,
                stderr.trim()
            )))
        }
        Err(err) => Err(failure(format!("failed to spawn: {err}"))),
    }
}

/// Runs a command that must succeed. Any failure aborts the whole benchmark
/// with a non-zero exit code and an error message — a failed command is never
/// silently counted as a timing sample.
fn require(binary: &str, args: &[&str], dir: &Path) -> Duration {
    abort_on_failure(run_cmd(binary, args, dir))
}

/// Same as [`require`], but for `git` invocations carrying the benchmark's
/// fixed committer identity.
fn require_git(args: &[&str], dir: &Path) -> Duration {
    abort_on_failure(run_cmd_env("git", args, dir, &GIT_IDENTITY))
}

fn abort_on_failure(result: Result<Duration, CmdFailure>) -> Duration {
    match result {
        Ok(duration) => duration,
        Err(f) => {
            eprintln!("benchmark aborted: command failed");
            eprintln!("  binary: {}", f.binary);
            eprintln!("  args:   {}", f.args);
            eprintln!("  cwd:    {}", f.cwd.display());
            eprintln!("  {}", f.detail);
            std::process::exit(1);
        }
    }
}

fn bench_repeated<F>(mut action: F, iterations: usize) -> TimingStats
where
    F: FnMut() -> Duration,
{
    // Warm-up run (failures abort inside the action).
    let _ = action();

    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let dur = action();
        samples.push(dur.as_secs_f64() * 1000.0);
    }

    compute_stats(samples)
}

fn create_dataset(root: &Path, file_count: usize, file_size_bytes: usize) {
    let payload = vec![b'x'; file_size_bytes];
    for i in 0..file_count {
        let dir_idx = i / 50;
        let dir = root.join(format!("pkg_{}/src", dir_idx));
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join(format!("module_{}.rs", i));
        fs::write(&file_path, &payload).unwrap();
    }
}

/// 1. Init (Warm)
fn bench_init(spine_bin: &str) -> BenchEntry {
    let spine_stats = bench_repeated(
        || {
            let t = tempdir().unwrap();
            require(spine_bin, &["init"], t.path())
        },
        ITERATIONS,
    );

    let git_stats = bench_repeated(
        || {
            let t = tempdir().unwrap();
            require_git(&["init", "-b", "main"], t.path())
        },
        ITERATIONS,
    );

    bench_entry("init", "Warm repo init", spine_stats, git_stats)
}

/// 2. Branch Create
fn bench_branch_create(spine_bin: &str) -> BenchEntry {
    let t_spine = tempdir().unwrap();
    require(spine_bin, &["init"], t_spine.path());
    fs::write(t_spine.path().join("file.txt"), "hello").unwrap();
    require(spine_bin, &["add", "."], t_spine.path());
    require(spine_bin, &["commit", "-m", "init"], t_spine.path());

    let mut branch_idx = 0;
    let spine_stats = bench_repeated(
        || {
            branch_idx += 1;
            let b_name = format!("branch-{}", branch_idx);
            require(spine_bin, &["branch", "create", &b_name], t_spine.path())
        },
        ITERATIONS,
    );

    let t_git = tempdir().unwrap();
    require_git(&["init", "-b", "main"], t_git.path());
    fs::write(t_git.path().join("file.txt"), "hello").unwrap();
    require_git(&["add", "."], t_git.path());
    require_git(&["commit", "-m", "init"], t_git.path());

    let mut git_b_idx = 0;
    let git_stats = bench_repeated(
        || {
            git_b_idx += 1;
            let b_name = format!("branch-{}", git_b_idx);
            require_git(&["branch", &b_name], t_git.path())
        },
        ITERATIONS,
    );

    bench_entry(
        "branch create",
        "Atomic branch ref create",
        spine_stats,
        git_stats,
    )
}

/// 3. Switch Branches (Worktree Update 100 files)
fn bench_branch_switch(spine_bin: &str) -> BenchEntry {
    let t_spine = tempdir().unwrap();
    require(spine_bin, &["init"], t_spine.path());
    create_dataset(t_spine.path(), 100, 512);
    require(spine_bin, &["add", "."], t_spine.path());
    require(
        spine_bin,
        &["commit", "-m", "init 100 files"],
        t_spine.path(),
    );
    require(spine_bin, &["branch", "create", "alt"], t_spine.path());

    // Modify files on alt
    require(spine_bin, &["switch", "alt"], t_spine.path());
    create_dataset(t_spine.path(), 100, 1024);
    require(spine_bin, &["add", "."], t_spine.path());
    require(
        spine_bin,
        &["commit", "-m", "alt 100 files"],
        t_spine.path(),
    );
    require(spine_bin, &["switch", "main"], t_spine.path());

    let mut to_alt = true;
    let spine_stats = bench_repeated(
        || {
            let target = if to_alt { "alt" } else { "main" };
            to_alt = !to_alt;
            require(spine_bin, &["switch", target], t_spine.path())
        },
        ITERATIONS,
    );

    let t_git = tempdir().unwrap();
    require_git(&["init", "-b", "main"], t_git.path());
    create_dataset(t_git.path(), 100, 512);
    require_git(&["add", "."], t_git.path());
    require_git(&["commit", "-m", "init 100 files"], t_git.path());
    require_git(&["branch", "alt"], t_git.path());
    require_git(&["switch", "alt"], t_git.path());
    create_dataset(t_git.path(), 100, 1024);
    require_git(&["add", "."], t_git.path());
    require_git(&["commit", "-m", "alt 100 files"], t_git.path());
    require_git(&["switch", "main"], t_git.path());

    let mut git_to_alt = true;
    let git_stats = bench_repeated(
        || {
            let target = if git_to_alt { "alt" } else { "main" };
            git_to_alt = !git_to_alt;
            require_git(&["switch", target], t_git.path())
        },
        ITERATIONS,
    );

    bench_entry(
        "switch",
        "Switch 100 modified files",
        spine_stats,
        git_stats,
    )
}

/// 4. Diff (Unstaged 100 files)
fn bench_diff(spine_bin: &str) -> BenchEntry {
    let t_spine = tempdir().unwrap();
    require(spine_bin, &["init"], t_spine.path());
    create_dataset(t_spine.path(), 100, 1024);
    require(spine_bin, &["add", "."], t_spine.path());
    require(spine_bin, &["commit", "-m", "init"], t_spine.path());
    // Modify 100 files
    for i in 0..100 {
        let dir_idx = i / 50;
        let file_path = t_spine
            .path()
            .join(format!("pkg_{}/src/module_{}.rs", dir_idx, i));
        fs::write(file_path, "modified line for diff benchmark\n").unwrap();
    }

    let spine_stats = bench_repeated(|| require(spine_bin, &["diff"], t_spine.path()), ITERATIONS);

    let t_git = tempdir().unwrap();
    require_git(&["init", "-b", "main"], t_git.path());
    create_dataset(t_git.path(), 100, 1024);
    require_git(&["add", "."], t_git.path());
    require_git(&["commit", "-m", "init"], t_git.path());
    for i in 0..100 {
        let dir_idx = i / 50;
        let file_path = t_git
            .path()
            .join(format!("pkg_{}/src/module_{}.rs", dir_idx, i));
        fs::write(file_path, "modified line for diff benchmark\n").unwrap();
    }

    let git_stats = bench_repeated(|| require_git(&["diff"], t_git.path()), ITERATIONS);

    bench_entry("diff", "100 modified files diff", spine_stats, git_stats)
}

/// 5. Merge (Fast-Forward)
fn bench_merge_ff(spine_bin: &str) -> BenchEntry {
    let spine_stats = bench_repeated(
        || {
            let t = tempdir().unwrap();
            require(spine_bin, &["init"], t.path());
            fs::write(t.path().join("base.txt"), "base").unwrap();
            require(spine_bin, &["add", "."], t.path());
            require(spine_bin, &["commit", "-m", "base"], t.path());
            require(spine_bin, &["switch", "-c", "feat"], t.path());
            fs::write(t.path().join("feat.txt"), "feat").unwrap();
            require(spine_bin, &["add", "."], t.path());
            require(spine_bin, &["commit", "-m", "feat"], t.path());
            require(spine_bin, &["switch", "main"], t.path());

            require(spine_bin, &["merge", "feat"], t.path())
        },
        ITERATIONS,
    );

    let git_stats = bench_repeated(
        || {
            let t = tempdir().unwrap();
            require_git(&["init", "-b", "main"], t.path());
            fs::write(t.path().join("base.txt"), "base").unwrap();
            require_git(&["add", "."], t.path());
            require_git(&["commit", "-m", "base"], t.path());
            require_git(&["switch", "-c", "feat"], t.path());
            fs::write(t.path().join("feat.txt"), "feat").unwrap();
            require_git(&["add", "."], t.path());
            require_git(&["commit", "-m", "feat"], t.path());
            require_git(&["switch", "main"], t.path());

            require_git(&["merge", "feat"], t.path())
        },
        ITERATIONS,
    );

    bench_entry("merge (ff)", "Fast-forward merge", spine_stats, git_stats)
}

/// 6. Merge (3-Way Clean)
fn bench_merge_3way(spine_bin: &str) -> BenchEntry {
    let spine_stats = bench_repeated(
        || {
            let t = tempdir().unwrap();
            require(spine_bin, &["init"], t.path());
            fs::write(t.path().join("base.txt"), "base").unwrap();
            require(spine_bin, &["add", "."], t.path());
            require(spine_bin, &["commit", "-m", "base"], t.path());

            require(spine_bin, &["switch", "-c", "feat"], t.path());
            fs::write(t.path().join("feat.txt"), "feat").unwrap();
            require(spine_bin, &["add", "."], t.path());
            require(spine_bin, &["commit", "-m", "feat commit"], t.path());

            require(spine_bin, &["switch", "main"], t.path());
            fs::write(t.path().join("main.txt"), "main").unwrap();
            require(spine_bin, &["add", "."], t.path());
            require(spine_bin, &["commit", "-m", "main commit"], t.path());

            require(spine_bin, &["merge", "feat"], t.path())
        },
        ITERATIONS,
    );

    let git_stats = bench_repeated(
        || {
            let t = tempdir().unwrap();
            require_git(&["init", "-b", "main"], t.path());
            fs::write(t.path().join("base.txt"), "base").unwrap();
            require_git(&["add", "."], t.path());
            require_git(&["commit", "-m", "base"], t.path());

            require_git(&["switch", "-c", "feat"], t.path());
            fs::write(t.path().join("feat.txt"), "feat").unwrap();
            require_git(&["add", "."], t.path());
            require_git(&["commit", "-m", "feat commit"], t.path());

            require_git(&["switch", "main"], t.path());
            fs::write(t.path().join("main.txt"), "main").unwrap();
            require_git(&["add", "."], t.path());
            require_git(&["commit", "-m", "main commit"], t.path());

            require_git(&["merge", "feat", "-m", "merge"], t.path())
        },
        ITERATIONS,
    );

    bench_entry(
        "merge (3-way clean)",
        "3-way divergent clean merge",
        spine_stats,
        git_stats,
    )
}

/// 7. Undo / Redo (Native Journal vs Git Reset)
fn bench_undo_redo(spine_bin: &str) -> BenchEntry {
    let t_spine = tempdir().unwrap();
    require(spine_bin, &["init"], t_spine.path());
    fs::write(t_spine.path().join("f1.txt"), "c1").unwrap();
    require(spine_bin, &["add", "."], t_spine.path());
    require(spine_bin, &["commit", "-m", "c1"], t_spine.path());
    fs::write(t_spine.path().join("f2.txt"), "c2").unwrap();
    require(spine_bin, &["add", "."], t_spine.path());
    require(spine_bin, &["commit", "-m", "c2"], t_spine.path());

    let spine_stats = bench_repeated(
        || {
            let d_undo = require(spine_bin, &["undo"], t_spine.path());
            require(spine_bin, &["redo"], t_spine.path());
            d_undo
        },
        ITERATIONS,
    );

    let t_git = tempdir().unwrap();
    require_git(&["init", "-b", "main"], t_git.path());
    fs::write(t_git.path().join("f1.txt"), "c1").unwrap();
    require_git(&["add", "."], t_git.path());
    require_git(&["commit", "-m", "c1"], t_git.path());
    fs::write(t_git.path().join("f2.txt"), "c2").unwrap();
    require_git(&["add", "."], t_git.path());
    require_git(&["commit", "-m", "c2"], t_git.path());

    let git_stats = bench_repeated(
        || {
            let d_reset = require_git(&["reset", "--hard", "HEAD~1"], t_git.path());
            require_git(&["reset", "--hard", "HEAD@{1}"], t_git.path());
            d_reset
        },
        ITERATIONS,
    );

    bench_entry(
        "undo",
        "State rollback (journal vs reset)",
        spine_stats,
        git_stats,
    )
}

/// 8. Repack — real repack on both sides.
///
/// Each iteration first stages one fresh file (untimed) so the measured
/// repack always consolidates real loose objects instead of being a no-op.
fn bench_repack(spine_bin: &str) -> BenchEntry {
    let t_spine = tempdir().unwrap();
    require(spine_bin, &["init"], t_spine.path());
    create_dataset(t_spine.path(), 200, 1024);
    require(spine_bin, &["add", "."], t_spine.path());
    require(spine_bin, &["commit", "-m", "Pack dataset"], t_spine.path());

    let mut gen_idx = 0;
    let spine_stats = bench_repeated(
        || {
            gen_idx += 1;
            let name = format!("repack_gen_{}.txt", gen_idx);
            fs::write(t_spine.path().join(&name), format!("payload {gen_idx}")).unwrap();
            require(spine_bin, &["add", &name], t_spine.path());
            require(spine_bin, &["repack"], t_spine.path())
        },
        ITERATIONS,
    );

    let t_git = tempdir().unwrap();
    require_git(&["init", "-b", "main"], t_git.path());
    create_dataset(t_git.path(), 200, 1024);
    require_git(&["add", "."], t_git.path());
    require_git(&["commit", "-m", "Pack dataset"], t_git.path());

    let mut git_gen_idx = 0;
    let git_stats = bench_repeated(
        || {
            git_gen_idx += 1;
            let name = format!("repack_gen_{}.txt", git_gen_idx);
            fs::write(t_git.path().join(&name), format!("payload {git_gen_idx}")).unwrap();
            require_git(&["add", &name], t_git.path());
            require_git(&["repack", "-d"], t_git.path())
        },
        ITERATIONS,
    );

    bench_entry(
        "repack",
        "Consolidate loose objects into pack + fanout index (real repack)",
        spine_stats,
        git_stats,
    )
}

/// 9. Pack Traversal (spine log on packed objects vs git log)
fn bench_log_packed(spine_bin: &str) -> BenchEntry {
    let t_spine = tempdir().unwrap();
    require(spine_bin, &["init"], t_spine.path());
    for i in 0..50 {
        fs::write(t_spine.path().join("f.txt"), format!("v{i}")).unwrap();
        require(spine_bin, &["add", "."], t_spine.path());
        require(
            spine_bin,
            &["commit", "-m", &format!("c{i}")],
            t_spine.path(),
        );
    }
    require(spine_bin, &["repack"], t_spine.path());

    let spine_stats = bench_repeated(
        || require(spine_bin, &["log", "-l", "50"], t_spine.path()),
        ITERATIONS,
    );

    let t_git = tempdir().unwrap();
    require_git(&["init", "-b", "main"], t_git.path());
    for i in 0..50 {
        fs::write(t_git.path().join("f.txt"), format!("v{i}")).unwrap();
        require_git(&["add", "."], t_git.path());
        require_git(&["commit", "-m", &format!("c{i}")], t_git.path());
    }
    require_git(&["repack", "-d"], t_git.path());

    let git_stats = bench_repeated(
        || require_git(&["log", "-n", "50"], t_git.path()),
        ITERATIONS,
    );

    bench_entry(
        "log (packed)",
        "Traverse 50 commits from packfile",
        spine_stats,
        git_stats,
    )
}

/// 10. Garbage Collection — real gc on both sides.
///
/// Each iteration first creates one unreachable loose object by staging and
/// then unstaging a fresh file (untimed), so the measured gc always has real
/// pruning work instead of being a no-op.
fn bench_gc(spine_bin: &str) -> BenchEntry {
    let t_spine = tempdir().unwrap();
    require(spine_bin, &["init"], t_spine.path());
    fs::write(t_spine.path().join("f1.txt"), "live").unwrap();
    require(spine_bin, &["add", "."], t_spine.path());
    require(spine_bin, &["commit", "-m", "live"], t_spine.path());

    let mut gen_idx = 0;
    let spine_stats = bench_repeated(
        || {
            gen_idx += 1;
            let name = format!("gc_gen_{}.txt", gen_idx);
            fs::write(t_spine.path().join(&name), format!("garbage {gen_idx}")).unwrap();
            require(spine_bin, &["add", &name], t_spine.path());
            require(spine_bin, &["reset", &name], t_spine.path());
            require(spine_bin, &["gc", "--prune-before", "0s"], t_spine.path())
        },
        ITERATIONS,
    );

    let t_git = tempdir().unwrap();
    require_git(&["init", "-b", "main"], t_git.path());
    fs::write(t_git.path().join("f1.txt"), "live").unwrap();
    require_git(&["add", "."], t_git.path());
    require_git(&["commit", "-m", "live"], t_git.path());

    let mut git_gen_idx = 0;
    let git_stats = bench_repeated(
        || {
            git_gen_idx += 1;
            let name = format!("gc_gen_{}.txt", git_gen_idx);
            fs::write(t_git.path().join(&name), format!("garbage {git_gen_idx}")).unwrap();
            require_git(&["add", &name], t_git.path());
            require_git(&["reset", "--", &name], t_git.path());
            require_git(&["gc", "--prune=now"], t_git.path())
        },
        ITERATIONS,
    );

    bench_entry(
        "gc",
        "Reachability analysis and pruning of unreachable objects (real gc)",
        spine_stats,
        git_stats,
    )
}

/// 11. Network Clone (spine clone via SPWP daemon vs git clone)
fn bench_clone(spine_bin: &str) -> BenchEntry {
    let server_root = tempdir().unwrap();
    let server_repo = server_root.path().join("bench-repo");
    fs::create_dir_all(&server_repo).unwrap();
    require(spine_bin, &["init"], &server_repo);
    create_dataset(&server_repo, 50, 1024);
    require(spine_bin, &["add", "."], &server_repo);
    require(
        spine_bin,
        &["commit", "-m", "Bench remote commit"],
        &server_repo,
    );

    let (port_tx, port_rx) = std::sync::mpsc::channel();
    let daemon_root = server_root.path().to_path_buf();
    let secret = *spine_net::DEFAULT_SECRET_KEY;

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            port_tx.send(port).unwrap();
            while let Ok((socket, _)) = listener.accept().await {
                let root = daemon_root.clone();
                tokio::spawn(async move {
                    let _ = spine_net::handle_server_session(socket, root, secret).await;
                });
            }
        });
    });

    let port = port_rx.recv().unwrap();
    let spine_url = format!("spine://127.0.0.1:{}/bench-repo", port);

    let spine_stats = bench_repeated(
        || {
            let client_temp = tempdir().unwrap();
            let dest = client_temp.path().join("cloned");
            let dest_str = dest.to_string_lossy().into_owned();
            require(
                spine_bin,
                &["clone", &spine_url, &dest_str],
                client_temp.path(),
            )
        },
        ITERATIONS,
    );

    let git_server_root = tempdir().unwrap();
    let git_server_repo = git_server_root.path().join("bench-repo");
    fs::create_dir_all(&git_server_repo).unwrap();
    require_git(&["init", "-b", "main"], &git_server_repo);
    create_dataset(&git_server_repo, 50, 1024);
    require_git(&["add", "."], &git_server_repo);
    require_git(&["commit", "-m", "Bench remote commit"], &git_server_repo);
    let git_url = git_server_repo.to_string_lossy().into_owned();

    let git_stats = bench_repeated(
        || {
            let client_temp = tempdir().unwrap();
            let dest = client_temp.path().join("cloned");
            let dest_str = dest.to_string_lossy().into_owned();
            require_git(&["clone", &git_url, &dest_str], client_temp.path())
        },
        ITERATIONS,
    );

    bench_entry(
        "clone (SPWP)",
        "Full clone over loopback wire protocol",
        spine_stats,
        git_stats,
    )
}

fn main() {
    println!("===========================================================");
    println!("    SPINE VCS BATCH 02 vs OFFICIAL GIT BENCHMARK SUITE    ");
    println!("===========================================================\n");

    let current_exe =
        std::env::current_exe().expect("cannot determine benchmark runner executable path");
    let bin_dir = current_exe
        .parent()
        .expect("benchmark runner executable has no parent directory");
    let spine_name = if cfg!(windows) { "spine.exe" } else { "spine" };
    let spine_bin_path = bin_dir.join(spine_name);
    if !spine_bin_path.exists() {
        eprintln!(
            "error: spine binary not found at '{}'.\n\
             Build it first with `cargo build --bin spine`; it must sit next to benchmark_runner.",
            spine_bin_path.display()
        );
        std::process::exit(1);
    }
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!(
            "error: 'git' was not found on PATH — this benchmark compares against official Git."
        );
        std::process::exit(1);
    }

    let spine_bin_str = spine_bin_path.to_string_lossy().into_owned();
    println!("Spine Binary: {}", spine_bin_str);
    println!(
        "Target OS:    {} ({})",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "Warm-up:      1 cycle | Measured: {} iterations per operation\n",
        ITERATIONS
    );

    let entries = vec![
        bench_init(&spine_bin_str),
        bench_branch_create(&spine_bin_str),
        bench_branch_switch(&spine_bin_str),
        bench_diff(&spine_bin_str),
        bench_merge_ff(&spine_bin_str),
        bench_merge_3way(&spine_bin_str),
        bench_undo_redo(&spine_bin_str),
        bench_repack(&spine_bin_str),
        bench_log_packed(&spine_bin_str),
        bench_gc(&spine_bin_str),
        bench_clone(&spine_bin_str),
    ];

    println!(
        "| Operation | Workload | Spine Min | Spine Median | Spine P95 | Git Median | Speedup |"
    );
    println!("|---|---|---|---|---|---|---|");
    for e in &entries {
        println!(
            "| **spine {}** | {} | {:.2} ms | **{:.2} ms** | {:.2} ms | {:.2} ms | **{:.2}x** |",
            e.operation,
            e.workload,
            e.spine_stats.min_ms,
            e.spine_stats.median_ms,
            e.spine_stats.p95_ms,
            e.git_median_ms,
            e.speedup
        );
    }
    println!();
    println!(
        "Note: the Memory column from earlier revisions of this runner was removed. Its \n\
         per-workload figures were hardcoded literals, never measurements, and portable \n\
         peak-memory measurement is not feasible on this platform."
    );
    println!("Note: repack and gc execute the real (non-dry-run) commands on both sides.");
}
