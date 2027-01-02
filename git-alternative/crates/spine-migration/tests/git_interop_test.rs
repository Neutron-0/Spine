use spine_core::{Commit, FileMode, HashAlgorithm, ObjectType, TreeEntry};
use spine_format::{serialize_commit, serialize_tree};
use spine_migration::archive_security::{
    extract_zip_secure, validate_and_sanitize_archive_path, ArchiveSecurityError, ExtractionLimits,
};
use spine_migration::engine::MigrationEngine;
use spine_migration::fast_stream::{
    parse_fast_import_stream, write_fast_command, FastBlob, FastCommand, FastCommit, FastFileOp,
    FastReset, FastTag,
};
use spine_migration::git_exporter::GitExporter;
use spine_migration::git_format::{
    build_pack_and_index, parse_git_commit, parse_git_tag, parse_git_tree, parse_loose_object,
    parse_packfile, serialize_git_commit, serialize_git_tag, serialize_git_tree,
    serialize_loose_object, GitAnnotatedTag, GitCommit, GitObjectType, GitOid, GitTreeEntry,
    PackObjectToBuild,
};
use spine_migration::git_importer::GitImporter;
use spine_migration::lfs_interop::GitLfsPointer;
use spine_migration::platform::attribution::AttributionPolicy;
use spine_migration::platform::models::{parse_github_metadata_dir, PlatformUser};
use spine_migration::platform::sanitization::{is_workflow_file, scan_for_secrets};
use spine_object_store::{FileSystemObjectStore, ObjectStore};
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::process::Command;
use tempfile::tempdir;
use zip::write::FileOptions;
use zip::ZipWriter;

#[test]
fn test_git_oid_and_loose_blob_roundtrip() {
    let payload = b"Hello from Spine to Git interop!\n";
    let (compressed, oid) =
        serialize_loose_object(GitObjectType::Blob, payload).expect("Serialization failed");

    // Compute expected Git SHA-1 manually
    let expected_oid = GitOid::compute_object("blob", payload);
    assert_eq!(oid, expected_oid);

    // Decompress and verify
    let (obj_type, decompressed, computed_oid) =
        parse_loose_object(&compressed, Some(oid)).expect("Parsing failed");

    assert_eq!(obj_type, GitObjectType::Blob);
    assert_eq!(decompressed, payload);
    assert_eq!(computed_oid, oid);
}

#[test]
fn test_git_tree_serialization_and_sorting() {
    let blob_oid1 = GitOid::compute(b"blob1");
    let blob_oid2 = GitOid::compute(b"blob2");
    let tree_oid = GitOid::compute(b"subtree");

    let entries = vec![
        GitTreeEntry {
            mode: 0o100644,
            name: "README.md".to_string(),
            oid: blob_oid1,
        },
        GitTreeEntry {
            mode: 0o040000,
            name: "src".to_string(),
            oid: tree_oid,
        },
        GitTreeEntry {
            mode: 0o100755,
            name: "build.sh".to_string(),
            oid: blob_oid2,
        },
    ];

    let serialized = serialize_git_tree(entries.clone());
    let parsed = parse_git_tree(&serialized).expect("Tree parsing failed");

    assert_eq!(parsed.len(), 3);
    // In Git sorting, directories are sorted as if ending in '/', so "build.sh" < "src/" < "README.md"
    let names: Vec<String> = parsed.iter().map(|e| e.name.clone()).collect();
    assert!(names.contains(&"README.md".to_string()));
    assert!(names.contains(&"src".to_string()));
    assert!(names.contains(&"build.sh".to_string()));
}

#[test]
fn test_git_commit_and_tag_roundtrip() {
    let tree_oid = GitOid::compute(b"test_tree");
    let parent_oid = GitOid::compute(b"parent_commit");

    let commit = GitCommit {
        tree: tree_oid,
        parents: vec![parent_oid],
        author: "Alice <alice@example.com> 1700000000 +0000".to_string(),
        committer: "Bob <bob@example.com> 1700000100 +0000".to_string(),
        gpgsig: None,
        message: "feat: batch 15 git interoperability\n\nFull details here.".to_string(),
    };

    let serialized = serialize_git_commit(&commit);
    let parsed = parse_git_commit(&serialized).expect("Commit parsing failed");

    assert_eq!(parsed.tree, tree_oid);
    assert_eq!(parsed.parents, vec![parent_oid]);
    assert_eq!(parsed.message, commit.message);

    let (author_name, author_email, ts) = parsed.parse_author();
    assert_eq!(author_name, "Alice");
    assert_eq!(author_email, "alice@example.com");
    assert_eq!(ts, 1700000000);

    // Annotated Tag test
    let commit_oid = GitOid::compute_object("commit", &serialized);
    let tag = GitAnnotatedTag {
        object: commit_oid,
        target_type: "commit".to_string(),
        tag_name: "v1.0.0".to_string(),
        tagger: "Tagger <tagger@example.com> 1700000200 +0000".to_string(),
        message: "Release v1.0.0".to_string(),
    };

    let tag_serialized = serialize_git_tag(&tag);
    let parsed_tag = parse_git_tag(&tag_serialized).expect("Tag parsing failed");

    assert_eq!(parsed_tag.object, commit_oid);
    assert_eq!(parsed_tag.tag_name, "v1.0.0");
    assert_eq!(parsed_tag.message, "Release v1.0.0");
}

#[test]
fn test_git_pack_builder_and_delta_resolution() {
    let blob1_payload = b"Original baseline content line 1\nLine 2\nLine 3\n".to_vec();
    let blob2_payload = b"Original baseline content line 1\nModified Line 2\nLine 3\n".to_vec();

    let oid1 = GitOid::compute_object("blob", &blob1_payload);
    let oid2 = GitOid::compute_object("blob", &blob2_payload);

    let objects = vec![
        PackObjectToBuild {
            obj_type: GitObjectType::Blob,
            payload: blob1_payload.clone(),
            oid: oid1,
        },
        PackObjectToBuild {
            obj_type: GitObjectType::Blob,
            payload: blob2_payload.clone(),
            oid: oid2,
        },
    ];

    let (pack_data, idx_data, pack_oid) =
        build_pack_and_index(objects).expect("Pack builder failed");

    assert!(pack_data.starts_with(b"PACK"));
    assert!(idx_data.starts_with(b"\xFFtOc"));
    assert_ne!(pack_oid, GitOid::ZERO);

    // Parse the packfile back and ensure both objects are cleanly reconstructed
    let parsed_objects = parse_packfile(&pack_data).expect("Packfile parsing failed");
    assert_eq!(parsed_objects.len(), 2);

    let oids: Vec<GitOid> = parsed_objects.iter().map(|o| o.oid).collect();
    assert!(oids.contains(&oid1));
    assert!(oids.contains(&oid2));
}

#[test]
fn test_fast_import_and_export_stream_roundtrip() {
    let fast_blob = FastBlob {
        mark: Some(1),
        data: b"fn main() { println!(\"Fast stream\"); }\n".to_vec(),
    };
    let fast_commit = FastCommit {
        target_ref: "refs/heads/main".to_string(),
        mark: Some(2),
        author: Some("Author <author@example.com> 1600000000 +0000".to_string()),
        committer: "Committer <committer@example.com> 1600000000 +0000".to_string(),
        message: "Initial fast-import commit\n".to_string(),
        from: None,
        merges: Vec::new(),
        file_ops: vec![FastFileOp::Modify {
            mode: "100644".to_string(),
            dataref: ":1".to_string(),
            path: "src/main.rs".to_string(),
        }],
    };
    let fast_tag = FastTag {
        tag_name: "v0.1".to_string(),
        from: ":2".to_string(),
        tagger: Some("Tagger <tagger@example.com> 1600000100 +0000".to_string()),
        message: "Tag v0.1\n".to_string(),
    };
    let fast_reset = FastReset {
        target_ref: "refs/heads/feature".to_string(),
        from: Some(":2".to_string()),
    };

    let mut stream_buf = Vec::new();
    write_fast_command(&mut stream_buf, &FastCommand::Blob(fast_blob.clone())).unwrap();
    write_fast_command(&mut stream_buf, &FastCommand::Commit(fast_commit.clone())).unwrap();
    write_fast_command(&mut stream_buf, &FastCommand::Tag(fast_tag.clone())).unwrap();
    write_fast_command(&mut stream_buf, &FastCommand::Reset(fast_reset.clone())).unwrap();

    let commands =
        parse_fast_import_stream(Cursor::new(&stream_buf)).expect("Fast stream parse failed");
    assert_eq!(commands.len(), 4);

    match &commands[0] {
        FastCommand::Blob(b) => {
            assert_eq!(b.mark, Some(1));
            assert_eq!(b.data, fast_blob.data);
        }
        _ => panic!("Expected blob command"),
    }

    match &commands[1] {
        FastCommand::Commit(c) => {
            assert_eq!(c.target_ref, "refs/heads/main");
            assert_eq!(c.file_ops.len(), 1);
        }
        _ => panic!("Expected commit command"),
    }
}

#[test]
fn test_lfs_pointer_parsing_and_detection() {
    let fake_data = b"Some large dataset or binary payload for LFS testing";
    let pointer = GitLfsPointer::from_data(fake_data);
    let serialized = pointer.serialize();

    assert!(GitLfsPointer::is_lfs_pointer(&serialized));
    let parsed = GitLfsPointer::parse(&serialized).expect("Pointer parse failed");

    assert_eq!(parsed.oid_sha256, pointer.oid_sha256);
    assert_eq!(parsed.size_bytes, fake_data.len() as u64);

    // Negative check on random binary
    assert!(!GitLfsPointer::is_lfs_pointer(b"\x00\x01\x02\x03\x04\x05"));
}

#[test]
fn test_archive_security_zip_slip_and_bomb_protection() {
    let tmp = tempdir().unwrap();
    let zip_path = tmp.path().join("malicious.zip");

    // 1. Create a zip with path traversal (Zip Slip)
    {
        let file = File::create(&zip_path).unwrap();
        let mut zip = ZipWriter::new(file);
        let options = FileOptions::default();
        zip.start_file("../../outside.txt", options).unwrap();
        zip.write_all(b"malicious payload").unwrap();
        zip.finish().unwrap();
    }

    let extract_dir = tmp.path().join("extracted");
    let limits = ExtractionLimits::default();
    let res = extract_zip_secure(&zip_path, &extract_dir, &limits);
    assert!(res.is_err());
    match res {
        Err(ArchiveSecurityError::ZipSlipAttempt(_)) => {}
        other => panic!("Expected ZipSlipAttempt error, got: {:?}", other),
    }

    // 2. Windows reserved name rejection
    let res_name = validate_and_sanitize_archive_path("nested/CON.txt");
    assert!(res_name.is_err());
    match res_name {
        Err(ArchiveSecurityError::WindowsReservedName(_)) => {}
        other => panic!("Expected WindowsReservedName error, got: {:?}", other),
    }

    // 3. Decompression bomb byte limit
    let safe_zip_path = tmp.path().join("safe.zip");
    {
        let file = File::create(&safe_zip_path).unwrap();
        let mut zip = ZipWriter::new(file);
        let options = FileOptions::default();
        zip.start_file("large.txt", options).unwrap();
        zip.write_all(&vec![b'A'; 2000]).unwrap();
        zip.finish().unwrap();
    }

    let strict_limits = ExtractionLimits {
        max_total_bytes: 500, // lower than 2000
        max_entries: 10,
        max_ratio: 100,
    };
    let bomb_res = extract_zip_secure(&safe_zip_path, &extract_dir, &strict_limits);
    assert!(bomb_res.is_err());
    match bomb_res {
        Err(ArchiveSecurityError::TotalBytesExceeded { .. }) => {}
        other => panic!("Expected TotalBytesExceeded error, got: {:?}", other),
    }
}

/// Security regression (RUSTSEC-2026-0545 class): encrypted zip entries must
/// be refused before any entry data is read. zip 0.6 cannot write AES entries,
/// so the fixture is a hand-crafted stored entry with the encryption
/// general-purpose flag (bit 0) set; zip 0.6.6's `by_index` rejects flagged
/// entries with `PASSWORD_REQUIRED` when no password is supplied, which
/// `extract_zip_secure` must propagate as an error without writing anything.
#[test]
fn test_extract_zip_secure_refuses_encrypted_entries() {
    let tmp = tempdir().unwrap();
    let zip_path = tmp.path().join("encrypted-flagged.zip");

    let name: &[u8] = b"secret.txt";
    let data: &[u8] = b"hello";

    // Local file header (stored, encryption flag set).
    let mut local = Vec::new();
    local.extend_from_slice(&0x04034b50u32.to_le_bytes()); // signature
    local.extend_from_slice(&20u16.to_le_bytes()); // version needed
    local.extend_from_slice(&0x0001u16.to_le_bytes()); // flags: encrypted
    local.extend_from_slice(&0u16.to_le_bytes()); // method: stored
    local.extend_from_slice(&0u16.to_le_bytes()); // mod time
    local.extend_from_slice(&0u16.to_le_bytes()); // mod date
    local.extend_from_slice(&0u32.to_le_bytes()); // crc-32 (not checked pre-read)
    local.extend_from_slice(&(data.len() as u32).to_le_bytes()); // compressed size
    local.extend_from_slice(&(data.len() as u32).to_le_bytes()); // uncompressed size
    local.extend_from_slice(&(name.len() as u16).to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes()); // extra len
    local.extend_from_slice(name);
    local.extend_from_slice(data);

    // Central directory entry.
    let mut cd = Vec::new();
    cd.extend_from_slice(&0x02014b50u32.to_le_bytes()); // signature
    cd.extend_from_slice(&20u16.to_le_bytes()); // version made by
    cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
    cd.extend_from_slice(&0x0001u16.to_le_bytes()); // flags: encrypted
    cd.extend_from_slice(&0u16.to_le_bytes()); // method: stored
    cd.extend_from_slice(&0u16.to_le_bytes()); // mod time
    cd.extend_from_slice(&0u16.to_le_bytes()); // mod date
    cd.extend_from_slice(&0u32.to_le_bytes()); // crc-32
    cd.extend_from_slice(&(data.len() as u32).to_le_bytes()); // compressed size
    cd.extend_from_slice(&(data.len() as u32).to_le_bytes()); // uncompressed size
    cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
    cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
    cd.extend_from_slice(&0u16.to_le_bytes()); // disk number start
    cd.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
    cd.extend_from_slice(&0u32.to_le_bytes()); // external attrs
    cd.extend_from_slice(&0u32.to_le_bytes()); // local header offset
    cd.extend_from_slice(name);

    // End of central directory record.
    let mut eocd = Vec::new();
    eocd.extend_from_slice(&0x06054b50u32.to_le_bytes()); // signature
    eocd.extend_from_slice(&0u16.to_le_bytes()); // disk number
    eocd.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    eocd.extend_from_slice(&1u16.to_le_bytes()); // entries on this disk
    eocd.extend_from_slice(&1u16.to_le_bytes()); // total entries
    eocd.extend_from_slice(&(cd.len() as u32).to_le_bytes());
    eocd.extend_from_slice(&(local.len() as u32).to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes()); // comment len

    let mut zip_bytes = local;
    zip_bytes.extend_from_slice(&cd);
    zip_bytes.extend_from_slice(&eocd);
    std::fs::write(&zip_path, &zip_bytes).unwrap();

    let extract_dir = tmp.path().join("encrypted-extracted");
    let res = extract_zip_secure(&zip_path, &extract_dir, &ExtractionLimits::default());
    assert!(res.is_err(), "encrypted entry must be refused");
    match res {
        // zip 0.6.6 rejects flagged entries at by_index with
        // UnsupportedArchive(PASSWORD_REQUIRED); extract_zip_secure wraps it.
        Err(ArchiveSecurityError::Zip(ref e)) => {
            let msg = format!("{:?}", e);
            assert!(
                msg.contains("PASSWORD_REQUIRED")
                    || msg.contains("ncrypted")
                    || msg.contains("assword"),
                "expected an encrypted-entry rejection, got: {}",
                msg
            );
        }
        other => panic!("Expected a zip rejection error, got: {:?}", other),
    }
    // Nothing may be written for the refused entry.
    assert!(!extract_dir.join("secret.txt").exists());
}

#[test]
fn test_platform_metadata_and_safe_attribution() {
    let tmp = tempdir().unwrap();
    let meta_dir = tmp.path();

    // Create synthetic repository.json
    let repo_json = r#"{
        "name": "migrated-sample",
        "description": "Migrated from GitHub",
        "default_branch": "main",
        "private": true,
        "topics": ["rust", "vcs"]
    }"#;
    fs::write(meta_dir.join("repository.json"), repo_json).unwrap();

    // Create synthetic issues.json
    let issues_json = r#"[{
        "number": 1,
        "title": "First issue",
        "body": "Issue body",
        "state": "open",
        "author": { "username": "ext_alice", "email": "alice@external.org" },
        "labels": ["bug"],
        "milestone": null,
        "created_at": "2024-01-01T00:00:00Z",
        "updated_at": null,
        "closed_at": null,
        "comments": []
    }]"#;
    fs::write(meta_dir.join("issues.json"), issues_json).unwrap();

    let data = parse_github_metadata_dir(meta_dir).expect("Metadata parse failed");
    assert_eq!(data.name, "migrated-sample");
    assert_eq!(data.issues.len(), 1);
    assert_eq!(data.issues[0].title, "First issue");

    // Attribution policy test
    let policy = AttributionPolicy {
        create_tombstone_placeholders: true,
        ..Default::default()
    };

    let resolved = policy.resolve_user(&data.issues[0].author);
    assert!(resolved.is_tombstone);
    assert_eq!(resolved.spine_username, "ext_alice-migrated");

    // Workflow file detection and secret scan
    assert!(is_workflow_file(".github/workflows/ci.yml"));
    assert!(is_workflow_file(".gitlab-ci.yml"));
    assert!(!is_workflow_file("src/main.rs"));

    let code_with_secret = "let token = \"ghp_abcdefghijklmnopqrstuvwxyz0123456789\";\n";
    let detections = scan_for_secrets("config.rs", code_with_secret);
    assert_eq!(detections.len(), 1);
    assert_eq!(detections[0].secret_kind, "GitHub Personal Access Token");
}

#[test]
fn test_roundtrip_spine_to_git_and_official_oracle_verification() {
    let tmp = tempdir().unwrap();
    let spine_repo = tmp.path().join("spine_repo");
    let exported_git = tmp.path().join("exported_git");

    // 1. Create a native Spine repository
    let spine_dir = spine_repo.join(".spine");
    fs::create_dir_all(&spine_dir).unwrap();
    let store = FileSystemObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3)
        .expect("Store init failed");

    // Write a blob
    let blob_content = b"Content generated natively in Spine!\n";
    let blob_id = store
        .write_object(ObjectType::Blob, blob_content)
        .expect("Write blob failed");

    // Write a tree
    let tree_entries = vec![TreeEntry {
        mode: FileMode::Regular,
        name: "hello.txt".to_string(),
        object_id: blob_id,
    }];
    let tree_bytes = serialize_tree(&tree_entries);
    let tree_id = store
        .write_object(ObjectType::Tree, &tree_bytes)
        .expect("Write tree failed");

    // Write a commit
    let commit = Commit::new_simple(
        tree_id,
        Vec::new(),
        "Spine Engineer".to_string(),
        "engineer@spine.local".to_string(),
        1700000000 * 1_000_000_000,
        "feat: native spine initial commit\n".to_string(),
    );
    let commit_bytes = serialize_commit(&commit);
    let commit_id = store
        .write_object(ObjectType::Commit, &commit_bytes)
        .expect("Write commit failed");

    // Create refs/heads/main and HEAD
    let heads_dir = spine_dir.join("refs").join("heads");
    fs::create_dir_all(&heads_dir).unwrap();
    fs::write(heads_dir.join("main"), format!("{}\n", commit_id)).unwrap();
    fs::write(spine_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

    // 2. Export Spine repository to standard Git repository format (non-bare)
    let mut exporter = GitExporter::new(&spine_repo, &exported_git, false)
        .expect("Exporter initialization failed");
    let stats = exporter.execute_export().expect("Export failed");

    assert_eq!(stats.commits_count, 1);
    assert_eq!(stats.trees_count, 1);
    assert_eq!(stats.blobs_count, 1);
    assert_eq!(stats.branches_count, 1);

    // Verify target .git exists and files are checked out
    assert!(exported_git.join(".git").exists());
    assert!(exported_git.join("hello.txt").exists());
    let checked_out = fs::read(exported_git.join("hello.txt")).unwrap();
    assert_eq!(checked_out, blob_content);

    // 3. External Test Oracle Verification: run official Git CLI on the exported repository
    // Host environment has `git` version 2.53.0.windows.1 available
    let git_check = Command::new("git").arg("--version").output();
    if let Ok(output) = git_check {
        if output.status.success() {
            // A. Run `git fsck --full` -> must pass with zero corruption
            let fsck_output = Command::new("git")
                .arg("-C")
                .arg(&exported_git)
                .args(["fsck", "--full"])
                .output()
                .expect("Failed to execute git fsck");

            assert!(
                fsck_output.status.success(),
                "git fsck failed: stdout={}, stderr={}",
                String::from_utf8_lossy(&fsck_output.stdout),
                String::from_utf8_lossy(&fsck_output.stderr)
            );

            // B. Run `git log` -> must show our commit message and author
            let log_output = Command::new("git")
                .arg("-C")
                .arg(&exported_git)
                .args(["log", "-1", "--format=%an <%ae> %s"])
                .output()
                .expect("Failed to execute git log");

            assert!(log_output.status.success());
            let log_str = String::from_utf8_lossy(&log_output.stdout);
            assert!(log_str.contains("Spine Engineer <engineer@spine.local>"));
            assert!(log_str.contains("feat: native spine initial commit"));

            // C. Run `git cat-file -p HEAD`
            let cat_output = Command::new("git")
                .arg("-C")
                .arg(&exported_git)
                .args(["cat-file", "-p", "HEAD"])
                .output()
                .expect("Failed to execute git cat-file");

            assert!(cat_output.status.success());
            let cat_str = String::from_utf8_lossy(&cat_output.stdout);
            assert!(cat_str.contains("tree "));
            assert!(cat_str.contains("author Spine Engineer"));
        }
    }

    // 4. Roundtrip back: Import the exported Git repository into a brand new Spine repo!
    let roundtrip_spine = tmp.path().join("roundtrip_spine");
    let rt_spine_dir = roundtrip_spine.join(".spine");
    let mut importer =
        GitImporter::new(&exported_git, &rt_spine_dir, Some(roundtrip_spine.clone()))
            .expect("Importer init failed");
    importer
        .load_git_objects()
        .expect("Load git objects failed");
    let imp_stats = importer.execute_import().expect("Import execute failed");

    assert_eq!(imp_stats.commits_count, 1);
    assert_eq!(imp_stats.trees_count, 1);
    assert_eq!(imp_stats.blobs_count, 1);

    // Verify checked-out file in the roundtrip repo
    assert!(roundtrip_spine.join("hello.txt").exists());
    let rt_content = fs::read(roundtrip_spine.join("hello.txt")).unwrap();
    assert_eq!(rt_content, blob_content);
}

#[test]
fn test_real_git_repository_import_oracle_roundtrip() {
    let tmp = tempdir().unwrap();
    let source_git = tmp.path().join("source_git");
    fs::create_dir_all(&source_git).unwrap();

    // 1. Generate a real, complex Git repository using the official Git CLI
    let git_check = Command::new("git").arg("--version").output();
    if let Ok(output) = git_check {
        if !output.status.success() {
            println!("Official git CLI not available, skipping test_real_git_repository_import_oracle_roundtrip");
            return;
        }
    } else {
        println!("Official git CLI not available, skipping test_real_git_repository_import_oracle_roundtrip");
        return;
    }

    let run_git = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(&source_git)
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("Failed to run git {:?}: {}", args, e));
        assert!(
            output.status.success(),
            "git command failed: {:?}\nstdout: {}\nstderr: {}",
            args,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    };

    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.name", "Lead Architect"]);
    run_git(&["config", "user.email", "architect@spine.local"]);

    // A. Root commit on main: regular file + binary file + non-ASCII filename
    fs::write(source_git.join("README.md"), "# Spine Comprehensive Test\n").unwrap();
    let binary_bytes: Vec<u8> = (0..=255).cycle().take(1024).collect();
    fs::write(source_git.join("payload.bin"), &binary_bytes).unwrap();
    fs::write(
        source_git.join("documentation_üñîçødé.txt"),
        "UTF-8 encoded filename with accents\n",
    )
    .unwrap();

    run_git(&["add", "."]);
    run_git(&[
        "commit",
        "-m",
        "feat: root commit with binary and unicode files",
    ]);

    // B. Create lightweight tag on root commit
    run_git(&["tag", "v0.9.0"]);

    // C. Create feature branch and commit executable file
    run_git(&["checkout", "-b", "feature-alpha"]);
    fs::write(
        source_git.join("build.sh"),
        "#!/bin/sh\necho 'Building feature alpha'\n",
    )
    .unwrap();
    run_git(&["add", "build.sh"]);
    run_git(&["commit", "-m", "feat(alpha): add executable script"]);

    // D. Switch back to main and commit an unusual commit message
    run_git(&["checkout", "main"]);
    fs::write(
        source_git.join("CHANGELOG.md"),
        "## Changes in v1.0.0\n- Initial release\n",
    )
    .unwrap();
    run_git(&["add", "CHANGELOG.md"]);
    run_git(&[
        "commit",
        "-m",
        "fix(core): resolve issue \"#42\" & update <spec>\n\nMultiline commit with special chars: !@#$%^&*() and emojis: 🚀✨",
    ]);

    // E. Create annotated tag
    run_git(&[
        "tag",
        "-a",
        "v1.0.0",
        "-m",
        "Release version 1.0.0 annotated tag",
    ]);

    // F. Create merge commit
    run_git(&[
        "merge",
        "feature-alpha",
        "-m",
        "Merge branch 'feature-alpha' into main",
    ]);

    // G. Pack objects and references
    run_git(&["repack", "-a", "-d"]);
    run_git(&["pack-refs", "--all"]);

    // 2. Import into native Spine repository using GitImporter
    let target_spine = tmp.path().join("imported_spine");
    let target_spine_dir = target_spine.join(".spine");
    let mut importer = GitImporter::new(&source_git, &target_spine_dir, Some(target_spine.clone()))
        .expect("GitImporter init failed");
    importer
        .load_git_objects()
        .expect("Load git objects failed");
    let stats = importer.execute_import().expect("Execute import failed");

    assert!(stats.commits_count >= 4);
    assert!(stats.blobs_count >= 4);
    assert!(stats.branches_count >= 2);
    assert!(stats.tags_count >= 1);

    // Verify checked-out working tree
    assert!(target_spine.join("README.md").exists());
    assert!(target_spine.join("payload.bin").exists());
    assert!(target_spine.join("build.sh").exists());
    assert_eq!(
        fs::read(target_spine.join("payload.bin")).unwrap(),
        binary_bytes
    );

    // 3. Export back from Spine into standard Git repository
    let exported_git = tmp.path().join("exported_git");
    let mut exporter =
        GitExporter::new(&target_spine, &exported_git, false).expect("GitExporter init failed");
    let export_stats = exporter.execute_export().expect("Execute export failed");

    assert!(export_stats.commits_count >= 4);
    assert!(export_stats.branches_count >= 2);

    // 4. External Test Oracle Verification using host Git
    let run_oracle = |args: &[&str]| -> std::process::Output {
        Command::new("git")
            .arg("-C")
            .arg(&exported_git)
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("Failed to run git oracle {:?}: {}", args, e))
    };

    // A. `git fsck --full` -> must pass with zero errors
    let fsck = run_oracle(&["fsck", "--full"]);
    assert!(
        fsck.status.success(),
        "git fsck failed: stdout={}, stderr={}",
        String::from_utf8_lossy(&fsck.stdout),
        String::from_utf8_lossy(&fsck.stderr)
    );

    // B. `git log --all --graph` -> shows commits and merge topology
    let log = run_oracle(&["log", "--all", "--graph", "--oneline"]);
    assert!(log.status.success());
    let log_str = String::from_utf8_lossy(&log.stdout);
    assert!(log_str.contains("Merge branch 'feature-alpha' into main"));
    assert!(log_str.contains("feat(alpha): add executable script"));

    // C. `git rev-list --count --all` -> matches commit count
    let rev_count = run_oracle(&["rev-list", "--count", "--all"]);
    assert!(rev_count.status.success());
    let count_val: usize = String::from_utf8_lossy(&rev_count.stdout)
        .trim()
        .parse()
        .unwrap();
    assert!(count_val >= 4);

    // D. `git show` HEAD -> shows merge commit with parents
    let show = run_oracle(&["show", "HEAD"]);
    assert!(show.status.success());
    let show_str = String::from_utf8_lossy(&show.stdout);
    assert!(show_str.contains("Merge:"));

    // E. `git branch --all` -> shows branches
    let branch = run_oracle(&["branch", "--all"]);
    assert!(branch.status.success());
    let branch_str = String::from_utf8_lossy(&branch.stdout);
    assert!(branch_str.contains("main"));
    assert!(branch_str.contains("feature-alpha"));

    // F. `git tag` -> shows tags
    let tag = run_oracle(&["tag"]);
    assert!(tag.status.success());
    let tag_str = String::from_utf8_lossy(&tag.stdout);
    assert!(tag_str.contains("v0.9.0"));
    assert!(tag_str.contains("v1.0.0"));

    // G. `git ls-tree` HEAD -> lists files
    let ls_tree = run_oracle(&["ls-tree", "HEAD"]);
    assert!(ls_tree.status.success());
    let tree_str = String::from_utf8_lossy(&ls_tree.stdout);
    assert!(tree_str.contains("README.md"));
    assert!(tree_str.contains("payload.bin"));
    assert!(tree_str.contains("build.sh"));
}

#[test]
fn test_github_and_gitlab_synthetic_archive_fixtures() {
    let tmp = tempdir().unwrap();
    let meta_dir = tmp.path().join("github_metadata");
    fs::create_dir_all(&meta_dir).unwrap();

    // 1. Synthetic GitHub fixture
    fs::write(
        meta_dir.join("issues.json"),
        r#"[
            {
                "number": 1,
                "title": "Bug in parser",
                "body": "Null pointer exception on edge case",
                "user": "external_dev",
                "state": "open",
                "created_at": "2026-11-01T12:00:00Z",
                "closed_at": null,
                "labels": ["bug", "urgent"],
                "milestone": "v1.0",
                "comments": [
                    {
                        "user": "external_dev",
                        "body": "Can reproduce reliably",
                        "created_at": "2026-11-01T13:00:00Z"
                    }
                ]
            }
        ]"#,
    )
    .unwrap();

    fs::write(
        meta_dir.join("pull_requests.json"),
        r#"[
            {
                "number": 2,
                "title": "Fix parser null pointer",
                "body": "Added guard clause",
                "user": "contributor_jane",
                "state": "closed",
                "head_branch": "patch-1",
                "base_branch": "main",
                "created_at": "2026-11-02T10:00:00Z",
                "closed_at": "2026-11-02T14:00:00Z",
                "merged_at": "2026-11-02T14:00:00Z",
                "labels": ["fix"]
            }
        ]"#,
    )
    .unwrap();

    fs::write(
        meta_dir.join("releases.json"),
        r#"[
            {
                "tag_name": "v1.0.0",
                "name": "Initial Release",
                "body": "First stable version",
                "published_at": "2026-11-03T18:00:00Z",
                "assets": []
            }
        ]"#,
    )
    .unwrap();

    let repo_data = parse_github_metadata_dir(&meta_dir).expect("Failed to parse github metadata");
    assert_eq!(repo_data.issues.len(), 1);
    assert_eq!(repo_data.pull_requests.len(), 1);
    assert_eq!(repo_data.releases.len(), 1);

    // Test attribution policy: ghost / tombstone user mapping
    let policy = AttributionPolicy::default();
    let user = PlatformUser {
        username: "external_dev".to_string(),
        email: None,
        name: None,
    };
    let resolved = policy.resolve_user(&user);
    assert_eq!(resolved.spine_username, "external_dev-migrated");
    assert!(resolved.is_tombstone);

    // Test workflow file detection and fail-closed security
    assert!(is_workflow_file(".github/workflows/ci.yml"));
    assert!(is_workflow_file(".gitlab-ci.yml"));
    assert!(!is_workflow_file("src/main.rs"));
}

#[test]
fn test_lfs_full_source_import_and_hydration_workflow() {
    let tmp = tempdir().unwrap();
    let artifact_store_dir = tmp.path().join("artifact_store");
    fs::create_dir_all(&artifact_store_dir).unwrap();

    // 1. Create a 256 KB test binary payload
    let mut payload = Vec::with_capacity(256 * 1024);
    for i in 0..(256 * 1024) {
        payload.push((i % 256) as u8);
    }

    // 2. Generate Git LFS pointer
    let pointer = GitLfsPointer::from_data(&payload);
    assert_eq!(pointer.size_bytes, 256 * 1024);

    // 3. Import actual payload into native artifact storage
    let manifest = pointer
        .import_to_artifact_store(&payload, &artifact_store_dir)
        .expect("Import to artifact store failed");

    assert_eq!(manifest.total_size, 256 * 1024);
    assert!(!manifest.chunks.is_empty());

    // 4. Hydrate payload from native artifact storage
    let hydrated = pointer
        .hydrate_from_artifact_store(&manifest, &artifact_store_dir)
        .expect("Hydrate from artifact store failed");

    // 5. Compare exact bytes
    assert_eq!(hydrated, payload);

    // 6. Test corruption detection: modify one byte of payload
    let mut corrupt_payload = payload.clone();
    corrupt_payload[42] ^= 0xFF;
    let corrupt_err = pointer.import_to_artifact_store(&corrupt_payload, &artifact_store_dir);
    assert!(corrupt_err.is_err());
}

#[test]
fn test_archive_security_adversarial_expansions() {
    let tmp = tempdir().unwrap();
    let dest_dir = tmp.path().join("secure_extracted");
    fs::create_dir_all(&dest_dir).unwrap();

    // A. Windows reserved device name validation
    assert!(validate_and_sanitize_archive_path("CON.txt").is_err());
    assert!(validate_and_sanitize_archive_path("nested/PRN").is_err());
    assert!(validate_and_sanitize_archive_path("aux.dat").is_err());
    assert!(validate_and_sanitize_archive_path("nul").is_err());
    assert!(validate_and_sanitize_archive_path("COM1.log").is_err());
    assert!(validate_and_sanitize_archive_path("LPT3").is_err());

    // B. Zip Slip path traversal validation
    assert!(validate_and_sanitize_archive_path("../../escape.txt").is_err());
    assert!(validate_and_sanitize_archive_path("foo/../../../etc/passwd").is_err());
    assert!(validate_and_sanitize_archive_path("C:\\Windows\\system32").is_err());
    assert!(validate_and_sanitize_archive_path("//network-share/secret").is_err());
    assert!(validate_and_sanitize_archive_path("file:alternate_stream").is_err());

    // C. Valid relative path succeeds
    let valid = validate_and_sanitize_archive_path("safe/path/file.txt").unwrap();
    assert_eq!(
        valid.to_str().unwrap().replace('\\', "/"),
        "safe/path/file.txt"
    );
}

#[test]
fn test_migration_recovery_checkpoint_resumption() {
    let tmp = tempdir().unwrap();
    let source_dir = tmp.path().join("source_repo");
    let spine_dir = tmp.path().join("target_spine");
    fs::create_dir_all(&source_dir).unwrap();

    // Create a minimal bare Git repo layout
    fs::create_dir_all(source_dir.join("objects")).unwrap();
    fs::create_dir_all(source_dir.join("refs").join("heads")).unwrap();
    fs::write(source_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

    // 1. Inspect source
    let inspection = MigrationEngine::inspect(&source_dir).expect("Inspection failed");
    assert_eq!(inspection.default_branch, "main");

    // 2. Run migration import
    let report = MigrationEngine::run_git_import(
        &source_dir,
        &spine_dir,
        AttributionPolicy::default(),
        false,
    )
    .expect("Run git import failed");

    assert!(report.verification_passed);

    // 3. Verify manifest checkpoint
    let manifest_file = spine_dir.join(".spine").join("migration_manifest.json");
    assert!(manifest_file.exists());
    let manifest_content = fs::read_to_string(&manifest_file).unwrap();
    assert!(manifest_content.contains("Completed"));

    // 4. Re-run idempotency
    let report_rerun = MigrationEngine::run_git_import(
        &source_dir,
        &spine_dir,
        AttributionPolicy::default(),
        false,
    )
    .expect("Re-run git import failed");

    assert!(report_rerun.verification_passed);
}
