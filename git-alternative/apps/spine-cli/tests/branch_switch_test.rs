use std::fs;
use std::process::Command;
use tempfile::tempdir;

fn spine_bin() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("CARGO_BIN_EXE_spine") {
        return std::path::PathBuf::from(p);
    }
    let mut path = std::env::current_exe().expect("failed to get current test exe");
    path.pop(); // deps
    path.pop(); // debug
    if cfg!(windows) {
        path.join("spine.exe")
    } else {
        path.join("spine")
    }
}

fn run_spine(cwd: &std::path::Path, args: &[&str]) -> (bool, String, String) {
    let output = Command::new(spine_bin())
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("failed to run spine");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (output.status.success(), stdout, stderr)
}

#[test]
fn test_branch_management_and_safe_switching() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    // 1. Init
    let (ok, out, _) = run_spine(root, &["init"]);
    assert!(ok, "init failed: {}", out);

    // 2. Initial commit on main
    fs::write(root.join("common.txt"), "common content\n").unwrap();
    fs::write(root.join("main_only.txt"), "main branch content\n").unwrap();
    let (ok, _, _) = run_spine(root, &["add", "."]);
    assert!(ok);
    let (ok, _, _) = run_spine(root, &["commit", "-m", "Initial commit on main"]);
    assert!(ok);

    // 3. Create branch feature-a and feature-b
    let (ok, _, _) = run_spine(root, &["branch", "create", "feature-a"]);
    assert!(ok);
    let (ok, _, _) = run_spine(root, &["branch", "create", "feature-b"]);
    assert!(ok);

    // List branches
    let (ok, out, _) = run_spine(root, &["branch"]);
    assert!(ok);
    assert!(out.contains("* main"));
    assert!(out.contains("  feature-a"));
    assert!(out.contains("  feature-b"));

    // 4. Cannot delete current branch
    let (ok, _, err) = run_spine(root, &["branch", "delete", "main"]);
    assert!(!ok);
    assert!(err.contains("Cannot delete the branch 'main' which you are currently on"));

    // 5. Switch to feature-a
    let (ok, out, _) = run_spine(root, &["switch", "feature-a"]);
    assert!(ok, "switch failed: {}", out);
    assert!(out.contains("Switched to branch 'feature-a'"));

    // Make a commit on feature-a that adds feature_file.txt and deletes main_only.txt
    fs::write(root.join("feature_file.txt"), "feature A specific\n").unwrap();
    fs::remove_file(root.join("main_only.txt")).unwrap();
    run_spine(root, &["add", "."]);
    let (ok, _, _) = run_spine(root, &["commit", "-m", "feat: work on feature A"]);
    assert!(ok);

    assert!(root.join("feature_file.txt").exists());
    assert!(!root.join("main_only.txt").exists());

    // 6. Switch back to main: feature_file.txt should disappear, main_only.txt should be restored
    let (ok, out, _) = run_spine(root, &["switch", "main"]);
    assert!(ok, "switch back to main failed: {}", out);
    assert!(
        !root.join("feature_file.txt").exists(),
        "feature_file should be removed on main"
    );
    assert!(
        root.join("main_only.txt").exists(),
        "main_only should be restored on main"
    );

    // 7. Test dirty tree protection: create an uncommitted file on a touched path
    fs::write(
        root.join("feature_file.txt"),
        "dirty untracked file that clashes\n",
    )
    .unwrap();
    let (ok, _, err) = run_spine(root, &["switch", "feature-a"]);
    assert!(!ok, "switch should have failed due to untracked collision");
    assert!(err.contains("untracked working tree files would be overwritten"));
    fs::remove_file(root.join("feature_file.txt")).unwrap();

    // 8. Test switch with uncommitted modification on UNRELATED file (common.txt was not changed between branches)
    fs::write(root.join("unrelated_dirty.txt"), "unrelated dirty work\n").unwrap();
    let (ok, out, _) = run_spine(root, &["switch", "feature-a"]);
    assert!(ok, "switch with unrelated file should succeed: {}", out);
    assert!(
        root.join("unrelated_dirty.txt").exists(),
        "unrelated dirty file must be preserved"
    );

    // 9. Rename branch feature-b to feature-c
    let (ok, _, _) = run_spine(root, &["branch", "rename", "feature-b", "feature-c"]);
    assert!(ok);
    let (ok, out, _) = run_spine(root, &["branch"]);
    assert!(ok);
    assert!(!out.contains("feature-b"));
    assert!(out.contains("feature-c"));

    // 10. Delete branch feature-c
    let (ok, out, _) = run_spine(root, &["branch", "delete", "feature-c"]);
    assert!(ok);
    assert!(out.contains("Deleted branch feature-c."));
}

#[test]
fn test_branch_git_style_flags_and_positionals() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    let (ok, _, _) = run_spine(root, &["init"]);
    assert!(ok);
    fs::write(root.join("base.txt"), "base\n").unwrap();
    let (ok, _, _) = run_spine(root, &["add", "."]);
    assert!(ok);
    let (ok, _, _) = run_spine(root, &["commit", "-m", "base commit"]);
    assert!(ok);

    // Positional create: `spine branch topic`
    let (ok, _, err) = run_spine(root, &["branch", "topic"]);
    assert!(ok, "positional branch create failed: {}", err);

    // Switch to topic and make an unmerged commit
    let (ok, _, err) = run_spine(root, &["switch", "topic"]);
    assert!(ok, "switch topic failed: {}", err);
    fs::write(root.join("topic.txt"), "topic\n").unwrap();
    let (ok, _, _) = run_spine(root, &["add", "."]);
    assert!(ok);
    let (ok, _, _) = run_spine(root, &["commit", "-m", "topic commit"]);
    assert!(ok);

    // Rename current branch with single-arg `-m`
    let (ok, _, err) = run_spine(root, &["branch", "-m", "topic-v2"]);
    assert!(ok, "branch -m current failed: {}", err);

    // Rename with two-arg `-m`
    let (ok, _, err) = run_spine(root, &["branch", "-m", "topic-v2", "topic-v3"]);
    assert!(ok, "branch -m two-arg failed: {}", err);

    // Switch back to main
    let (ok, _, _) = run_spine(root, &["switch", "main"]);
    assert!(ok);

    // `-d` rejects unmerged branch
    let (ok, _, err) = run_spine(root, &["branch", "-d", "topic-v3"]);
    assert!(!ok);
    assert!(err.contains("not fully merged"));

    // `-D` force-deletes unmerged branch
    let (ok, out, err) = run_spine(root, &["branch", "-D", "topic-v3"]);
    assert!(ok, "branch -D failed: {}", err);
    assert!(out.contains("Deleted branch topic-v3."));
}

#[test]
fn test_tag_git_style_flags_and_positionals() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    let (ok, _, _) = run_spine(root, &["init"]);
    assert!(ok);
    fs::write(root.join("base.txt"), "base\n").unwrap();
    let (ok, _, _) = run_spine(root, &["add", "."]);
    assert!(ok);
    let (ok, _, _) = run_spine(root, &["commit", "-m", "base commit"]);
    assert!(ok);

    // Lightweight tag via positional arg
    let (ok, _, err) = run_spine(root, &["tag", "v0.1.0"]);
    assert!(ok, "positional tag failed: {}", err);

    // Annotated tag via `-a <name> -m <msg>`
    let (ok, _, err) = run_spine(root, &["tag", "-a", "v0.2.0", "-m", "release v0.2.0"]);
    assert!(ok, "annotated tag failed: {}", err);

    // List tags
    let (ok, out, _) = run_spine(root, &["tag"]);
    assert!(ok);
    assert!(out.contains("v0.1.0"));
    assert!(out.contains("v0.2.0"));

    // Delete tag via `-d`
    let (ok, _, err) = run_spine(root, &["tag", "-d", "v0.1.0"]);
    assert!(ok, "tag -d failed: {}", err);

    // Conflicting flags `-d` and `-a` must fail
    let (ok, _, _) = run_spine(root, &["tag", "-d", "-a", "v0.2.0"]);
    assert!(!ok);
}

#[test]
fn test_linked_worktree_cli_workflow() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("main-repo");
    fs::create_dir_all(&root).unwrap();

    let (ok, _, _) = run_spine(&root, &["init"]);
    assert!(ok);
    fs::write(root.join("app.txt"), "v1\n").unwrap();
    let (ok, _, _) = run_spine(&root, &["add", "."]);
    assert!(ok);
    let (ok, _, _) = run_spine(&root, &["commit", "-m", "initial"]);
    assert!(ok);

    // Create linked worktree on a new branch
    let wt_dir = dir.path().join("wt-feature");
    let wt_str = wt_dir.to_string_lossy().to_string();
    let (ok, _, err) = run_spine(&root, &["worktree", "add", &wt_str, "feature-wt"]);
    assert!(ok, "worktree add failed: {}", err);

    // Run status, add, diff, commit inside the linked worktree
    fs::write(wt_dir.join("wt_file.txt"), "from linked worktree\n").unwrap();
    let (ok, out, err) = run_spine(&wt_dir, &["status", "--short"]);
    assert!(ok, "status in linked worktree failed: {}", err);
    assert!(out.contains("wt_file.txt"));

    let (ok, _, err) = run_spine(&wt_dir, &["add", "wt_file.txt"]);
    assert!(ok, "add in linked worktree failed: {}", err);

    let (ok, out, err) = run_spine(&wt_dir, &["diff", "--staged"]);
    assert!(ok, "diff --staged in linked worktree failed: {}", err);
    assert!(out.contains("from linked worktree"));

    let (ok, _, err) = run_spine(&wt_dir, &["commit", "-m", "worktree commit"]);
    assert!(ok, "commit in linked worktree failed: {}", err);

    // Primary repo should still be on main without wt_file.txt, and able to merge feature-wt
    assert!(!root.join("wt_file.txt").exists());
    let (ok, _, err) = run_spine(&root, &["merge", "feature-wt"]);
    assert!(ok, "merge feature-wt failed: {}", err);
    assert!(root.join("wt_file.txt").exists());
}

#[test]
fn test_reset_deleted_and_dotdot_paths_from_subdir() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    let (ok, _, _) = run_spine(root, &["init"]);
    assert!(ok);
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("gone.txt"), "hello\n").unwrap();
    fs::write(root.join("sub/keep.txt"), "keep\n").unwrap();
    let (ok, _, _) = run_spine(root, &["add", "."]);
    assert!(ok);
    let (ok, _, _) = run_spine(root, &["commit", "-m", "initial"]);
    assert!(ok);

    // Stage deletion of gone.txt
    fs::remove_file(root.join("gone.txt")).unwrap();
    let (ok, _, err) = run_spine(root, &["add", "gone.txt"]);
    assert!(ok, "add deleted file failed: {}", err);

    // Unstage deleted file from subdirectory using `../gone.txt`
    let (ok, _, err) = run_spine(&root.join("sub"), &["reset", "../gone.txt"]);
    assert!(ok, "reset ../gone.txt from subdir failed: {}", err);

    // Status should now show gone.txt as unstaged deleted, not staged
    let (ok, out, err) = run_spine(root, &["status", "--short"]);
    assert!(ok, "status failed: {}", err);
    assert!(
        !out.contains("D  gone.txt"),
        "gone.txt should be unstaged, got:\n{}",
        out
    );
}
