use spine_diff::{compute_line_diff, DiffOp};

#[test]
fn test_large_diff_efficiency() {
    // 5000 lines identical with changes in the middle
    let mut old_lines = Vec::new();
    let mut new_lines = Vec::new();

    for i in 0..5000 {
        if i == 2500 {
            old_lines.push("original middle line");
            new_lines.push("replaced middle line 1");
            new_lines.push("replaced middle line 2");
        } else {
            let line = format!("line {}", i);
            old_lines.push(Box::leak(line.clone().into_boxed_str()) as &'static str);
            new_lines.push(Box::leak(line.into_boxed_str()) as &'static str);
        }
    }

    let old_text = old_lines.join("\n");
    let new_text = new_lines.join("\n");

    let start = std::time::Instant::now();
    let ops = compute_line_diff(&old_text, &new_text);
    let duration = start.elapsed();

    // Must finish quickly (< 500ms) without allocating huge matrices
    assert!(
        duration.as_millis() < 500,
        "Diff took too long: {:?}",
        duration
    );

    let has_add = ops.iter().any(|op| match op {
        DiffOp::Addition(s) => s == "replaced middle line 1",
        _ => false,
    });
    let has_del = ops.iter().any(|op| match op {
        DiffOp::Deletion(s) => s == "original middle line",
        _ => false,
    });

    assert!(has_add, "Expected addition of middle line 1");
    assert!(has_del, "Expected deletion of original middle line");
}

#[test]
fn test_diff_accuracy_interleaved() {
    let old_text = "A\nB\nC\nD\nE\nF\nG\n";
    let new_text = "A\nX\nC\nE\nY\nG\nZ\n";

    let ops = compute_line_diff(old_text, new_text);

    let mut reconstructed = Vec::new();
    for op in &ops {
        match op {
            DiffOp::Context(l) | DiffOp::Addition(l) => {
                reconstructed.push(l.as_str());
            }
            DiffOp::Deletion(_) => {}
        }
    }

    assert_eq!(reconstructed, vec!["A", "X", "C", "E", "Y", "G", "Z"]);
}

fn lcs_len(a: &[String], b: &[String]) -> usize {
    let mut prev = vec![0usize; b.len() + 1];
    let mut curr = vec![0usize; b.len() + 1];
    for x in a {
        for (j, y) in b.iter().enumerate() {
            curr[j + 1] = if x == y {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
        curr.fill(0);
    }
    prev[b.len()]
}

fn assert_minimal_reconstructing_diff(old: &[String], new: &[String]) {
    let old_text = old.join("\n");
    let new_text = new.join("\n");
    let ops = compute_line_diff(&old_text, &new_text);

    let mut rebuilt_old = Vec::new();
    let mut rebuilt_new = Vec::new();
    let mut edits = 0usize;
    for op in &ops {
        match op {
            DiffOp::Context(line) => {
                rebuilt_old.push(line.clone());
                rebuilt_new.push(line.clone());
            }
            DiffOp::Deletion(line) => {
                rebuilt_old.push(line.clone());
                edits += 1;
            }
            DiffOp::Addition(line) => {
                rebuilt_new.push(line.clone());
                edits += 1;
            }
        }
    }

    assert_eq!(&rebuilt_old, old, "deletions/context did not rebuild old");
    assert_eq!(&rebuilt_new, new, "additions/context did not rebuild new");
    let expected = old.len() + new.len() - 2 * lcs_len(old, new);
    assert_eq!(edits, expected, "diff was not minimal (edits vs LCS)");
}

fn random_lines(count: usize, alphabet: usize, seed: &mut u64) -> Vec<String> {
    let mut lines = Vec::with_capacity(count);
    for _ in 0..count {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        lines.push(format!("t{}", (*seed >> 33) as usize % alphabet));
    }
    lines
}

#[test]
fn test_small_diff_is_minimal_lcs() {
    // This case previously took the bounded-DP branch but computed a wrong LCS table,
    // emitting 3 additions and 1 deletion instead of the minimal 2 additions.
    let old = vec!["a".to_string(), "a".to_string(), "b".to_string()];
    let new = vec![
        "a".to_string(),
        "a".to_string(),
        "b".to_string(),
        "a".to_string(),
        "a".to_string(),
    ];
    let ops = compute_line_diff(&old.join("\n"), &new.join("\n"));
    let additions = ops
        .iter()
        .filter(|op| matches!(op, DiffOp::Addition(_)))
        .count();
    let deletions = ops
        .iter()
        .filter(|op| matches!(op, DiffOp::Deletion(_)))
        .count();
    assert_eq!((additions, deletions), (2, 0));
    assert_minimal_reconstructing_diff(&old, &new);
}

#[test]
fn test_large_diff_exercises_middle_snake_without_panic() {
    // Products above 64*64 force the Myers divide-and-conquer middle-snake path.
    // Cover n == m, n < m and n > m so both delta signs are exercised.
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    for (old_len, new_len) in [(110usize, 110usize), (95, 140), (140, 95)] {
        let mut old = random_lines(old_len, 7, &mut seed);
        let mut new = random_lines(new_len, 7, &mut seed);
        // Prevent common prefix/suffix trimming from shrinking the recursive range.
        old[0] = "old-only-start".into();
        new[0] = "new-only-start".into();
        old[old_len - 1] = "old-only-end".into();
        new[new_len - 1] = "new-only-end".into();
        assert!(old.len() * new.len() > 64 * 64);
        assert_minimal_reconstructing_diff(&old, &new);
    }
}

#[test]
fn test_disjoint_large_diffs_terminate_and_reconstruct() {
    let old: Vec<String> = (0..80).map(|i| format!("old-{i}")).collect();
    let new: Vec<String> = (0..200).map(|i| format!("new-{i}")).collect();
    assert_minimal_reconstructing_diff(&old, &new);
    assert_minimal_reconstructing_diff(&new, &old);
}
