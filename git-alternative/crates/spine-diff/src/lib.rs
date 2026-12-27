//! # spine-diff
//!
//! Myers diff and longest common subsequence algorithms for line-level file comparison
//! and unified diff generation.

use spine_core::{FileMode, ObjectId};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffOp {
    Context(String),
    Addition(String),
    Deletion(String),
}

/// Represents a change to a single tracked path between two tree snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeChange {
    Added {
        path: String,
        object_id: ObjectId,
    },
    Deleted {
        path: String,
        object_id: ObjectId,
    },
    Modified {
        path: String,
        old_id: ObjectId,
        new_id: ObjectId,
    },
}

impl TreeChange {
    pub fn path(&self) -> &str {
        match self {
            Self::Added { path, .. } => path,
            Self::Deleted { path, .. } => path,
            Self::Modified { path, .. } => path,
        }
    }
}

/// Computes differences between two flattened tree structures.
pub fn compare_trees(
    tree_a: &BTreeMap<String, (FileMode, ObjectId)>,
    tree_b: &BTreeMap<String, (FileMode, ObjectId)>,
) -> Vec<TreeChange> {
    let mut changes = Vec::new();
    let mut iter_a = tree_a.iter().peekable();
    let mut iter_b = tree_b.iter().peekable();

    loop {
        match (iter_a.peek(), iter_b.peek()) {
            (Some(&(path_a, &(_mode_a, oid_a))), Some(&(path_b, &(_mode_b, oid_b)))) => {
                match path_a.cmp(path_b) {
                    std::cmp::Ordering::Less => {
                        changes.push(TreeChange::Deleted {
                            path: path_a.clone(),
                            object_id: oid_a,
                        });
                        iter_a.next();
                    }
                    std::cmp::Ordering::Greater => {
                        changes.push(TreeChange::Added {
                            path: path_b.clone(),
                            object_id: oid_b,
                        });
                        iter_b.next();
                    }
                    std::cmp::Ordering::Equal => {
                        if oid_a != oid_b {
                            changes.push(TreeChange::Modified {
                                path: path_a.clone(),
                                old_id: oid_a,
                                new_id: oid_b,
                            });
                        }
                        iter_a.next();
                        iter_b.next();
                    }
                }
            }
            (Some(&(path_a, &(_mode_a, oid_a))), None) => {
                changes.push(TreeChange::Deleted {
                    path: path_a.clone(),
                    object_id: oid_a,
                });
                iter_a.next();
            }
            (None, Some(&(path_b, &(_mode_b, oid_b)))) => {
                changes.push(TreeChange::Added {
                    path: path_b.clone(),
                    object_id: oid_b,
                });
                iter_b.next();
            }
            (None, None) => break,
        }
    }

    changes
}

/// Statistics summary for a diff.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DiffSummary {
    pub files_changed: usize,
    pub insertions: usize,
    pub deletions: usize,
    pub file_stats: Vec<(String, usize, usize, bool)>, // (path, adds, dels, is_binary)
}

/// Formats diff summary into standard `--stat` display table.
pub fn format_diff_stat(summary: &DiffSummary) -> String {
    use std::fmt::Write;
    let mut out = String::new();

    if summary.file_stats.is_empty() {
        return out;
    }

    let max_path_len = summary
        .file_stats
        .iter()
        .map(|(p, _, _, _)| p.len())
        .max()
        .unwrap_or(0);

    for (path, adds, dels, is_bin) in &summary.file_stats {
        if *is_bin {
            let _ = writeln!(&mut out, " {:width$} | Bin", path, width = max_path_len);
        } else {
            let total = adds + dels;
            let pluses = "+".repeat((*adds).min(30));
            let minuses = "-".repeat((*dels).min(30));
            let _ = writeln!(
                &mut out,
                " {:width$} | {:>3} {}{}",
                path,
                total,
                pluses,
                minuses,
                width = max_path_len
            );
        }
    }

    let _ = writeln!(
        &mut out,
        " {} files changed, {} insertions(+), {} deletions(-)",
        summary.files_changed, summary.insertions, summary.deletions
    );

    out
}

struct MyersScratch {
    vf: Vec<isize>,
    vr: Vec<isize>,
}

/// Computes line-by-line diff between two text documents using Myers linear-space algorithm.
fn myers_diff_slice(a: &[&str], b: &[&str], out: &mut Vec<DiffOp>) {
    let mut scratch = MyersScratch {
        vf: Vec::new(),
        vr: Vec::new(),
    };
    myers_diff_slice_inner(a, b, out, &mut scratch);
}

fn myers_diff_slice_inner(
    a: &[&str],
    b: &[&str],
    out: &mut Vec<DiffOp>,
    scratch: &mut MyersScratch,
) {
    let n = a.len();
    let m = b.len();

    if n == 0 {
        for line in b {
            out.push(DiffOp::Addition((*line).to_string()));
        }
        return;
    }
    if m == 0 {
        for line in a {
            out.push(DiffOp::Deletion((*line).to_string()));
        }
        return;
    }

    // Common prefix
    let mut p = 0;
    while p < n && p < m && a[p] == b[p] {
        out.push(DiffOp::Context(a[p].to_string()));
        p += 1;
    }

    // Common suffix
    let mut s = 0;
    while s < (n - p) && s < (m - p) && a[n - 1 - s] == b[m - 1 - s] {
        s += 1;
    }

    let a_mid = &a[p..n - s];
    let b_mid = &b[p..m - s];

    if a_mid.is_empty() {
        for line in b_mid {
            out.push(DiffOp::Addition((*line).to_string()));
        }
    } else if b_mid.is_empty() {
        for line in a_mid {
            out.push(DiffOp::Deletion((*line).to_string()));
        }
    } else if a_mid
        .len()
        .checked_mul(b_mid.len())
        .is_some_and(|product| product <= 64 * 64)
    {
        let an = a_mid.len();
        let bm = b_mid.len();
        let mut dp = vec![0usize; (an + 1) * (bm + 1)];
        let idx = |i: usize, j: usize| i * (bm + 1) + j;

        for i in 0..an {
            for j in 0..bm {
                dp[idx(i + 1, j + 1)] = if a_mid[i] == b_mid[j] {
                    dp[idx(i, j)] + 1
                } else {
                    dp[idx(i, j + 1)].max(dp[idx(i + 1, j)])
                };
            }
        }

        let mut i = an;
        let mut j = bm;
        let mut local_ops = Vec::new();
        while i > 0 || j > 0 {
            if i > 0 && j > 0 && a_mid[i - 1] == b_mid[j - 1] {
                local_ops.push(DiffOp::Context(a_mid[i - 1].to_string()));
                i -= 1;
                j -= 1;
            } else if j > 0 && (i == 0 || dp[idx(i, j - 1)] >= dp[idx(i - 1, j)]) {
                local_ops.push(DiffOp::Addition(b_mid[j - 1].to_string()));
                j -= 1;
            } else if i > 0 && (j == 0 || dp[idx(i, j - 1)] < dp[idx(i - 1, j)]) {
                local_ops.push(DiffOp::Deletion(a_mid[i - 1].to_string()));
                i -= 1;
            }
        }
        local_ops.reverse();
        out.extend(local_ops);
    } else {
        let (split_a, split_b) = find_middle_snake(a_mid, b_mid, scratch);
        if (split_a == 0 && split_b == 0) || (split_a == a_mid.len() && split_b == b_mid.len()) {
            // Defensive progress guarantee: never recurse on an unchanged range.
            for line in a_mid {
                out.push(DiffOp::Deletion((*line).to_string()));
            }
            for line in b_mid {
                out.push(DiffOp::Addition((*line).to_string()));
            }
        } else {
            myers_diff_slice_inner(&a_mid[..split_a], &b_mid[..split_b], out, scratch);
            myers_diff_slice_inner(&a_mid[split_a..], &b_mid[split_b..], out, scratch);
        }
    }

    // Emit suffix
    for item in &a[(n - s)..n] {
        out.push(DiffOp::Context(item.to_string()));
    }
}

fn find_middle_snake(a: &[&str], b: &[&str], scratch: &mut MyersScratch) -> (usize, usize) {
    let n = a.len() as isize;
    let m = b.len() as isize;
    let max = n + m;
    let delta = n - m;
    let odd = delta % 2 != 0;

    // One extra sentinel slot on each side lets neighbor reads at k +/- 1 stay in bounds.
    let size = (2 * max + 3) as usize;
    scratch.vf.clear();
    scratch.vf.resize(size, -1);
    scratch.vr.clear();
    scratch.vr.resize(size, -1);
    let vf = &mut scratch.vf;
    let vr = &mut scratch.vr; // reverse-space furthest x' values indexed by reverse diagonal j

    let offset = max + 1;
    let index = |diag: isize| (offset + diag) as usize;

    vf[index(1)] = 0;
    vr[index(1)] = 0;

    let max_d = (max + 1) / 2;

    for d in 0..=max_d {
        // Forward pass: k is the absolute diagonal x - y.
        let lo = -(d - 2 * (d - m).max(0));
        let hi = d.min(n);
        let mut k = lo;
        while k <= hi {
            let x = if k == -d || (k != d && vf[index(k - 1)] < vf[index(k + 1)]) {
                vf[index(k + 1)]
            } else {
                vf[index(k - 1)] + 1
            };
            let y = x - k;
            if x < 0 || y < 0 || x > n || y > m {
                vf[index(k)] = -1;
                k += 2;
                continue;
            }
            let mut x = x;
            let mut y = y;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            vf[index(k)] = x;

            if odd {
                let j = delta - k;
                if j.abs() < d {
                    let rev_xp = vr[index(j)];
                    if rev_xp >= 0 {
                        let rev_x = n - rev_xp;
                        if x >= rev_x {
                            return (x as usize, y as usize);
                        }
                    }
                }
            }
            k += 2;
        }

        // Reverse pass over reversed coordinates: x' measures distance from the respective ends.
        let mut j = lo;
        while j <= hi {
            let xp = if j == -d || (j != d && vr[index(j - 1)] < vr[index(j + 1)]) {
                vr[index(j + 1)]
            } else {
                vr[index(j - 1)] + 1
            };
            let yp = xp - j;
            if xp < 0 || yp < 0 || xp > n || yp > m {
                vr[index(j)] = -1;
                j += 2;
                continue;
            }
            let mut xp = xp;
            let mut yp = yp;
            while xp < n && yp < m && a[(n - 1 - xp) as usize] == b[(m - 1 - yp) as usize] {
                xp += 1;
                yp += 1;
            }
            vr[index(j)] = xp;

            if !odd {
                let k = delta - j;
                if k.abs() <= d && k >= -m && k <= n {
                    let fwd_x = vf[index(k)];
                    if fwd_x >= 0 {
                        let rx = n - xp;
                        let ry = rx - k;
                        if fwd_x >= rx && rx >= 0 && ry >= 0 && rx <= n && ry <= m {
                            return (rx as usize, ry as usize);
                        }
                    }
                }
            }
            j += 2;
        }
    }

    ((n / 2) as usize, (m / 2) as usize)
}

pub fn compute_line_diff(old_text: &str, new_text: &str) -> Vec<DiffOp> {
    if old_text == new_text {
        return old_text
            .lines()
            .map(|l| DiffOp::Context(l.to_string()))
            .collect();
    }

    let old_lines: Vec<&str> = old_text.lines().collect();
    let new_lines: Vec<&str> = new_text.lines().collect();

    let mut ops = Vec::new();
    myers_diff_slice(&old_lines, &new_lines, &mut ops);
    ops
}

/// Formats line diff into a standard unified diff string with ±3-line hunks.
pub fn format_unified_diff(path: &str, old_text: &str, new_text: &str) -> String {
    let ops = compute_line_diff(old_text, new_text);
    let mut out = String::new();

    let has_changes = ops
        .iter()
        .any(|op| matches!(op, DiffOp::Addition(_) | DiffOp::Deletion(_)));
    if !has_changes {
        return out;
    }

    use std::fmt::Write;
    let _ = writeln!(&mut out, "--- a/{}", path);
    let _ = writeln!(&mut out, "+++ b/{}", path);

    const CONTEXT: usize = 3;
    let n = ops.len();
    // Track 1-based line numbers before each op
    let mut old_line_at = Vec::with_capacity(n + 1);
    let mut new_line_at = Vec::with_capacity(n + 1);
    let (mut ol, mut nl) = (1usize, 1usize);
    for op in &ops {
        old_line_at.push(ol);
        new_line_at.push(nl);
        match op {
            DiffOp::Context(_) => {
                ol += 1;
                nl += 1;
            }
            DiffOp::Deletion(_) => ol += 1,
            DiffOp::Addition(_) => nl += 1,
        }
    }
    old_line_at.push(ol);
    new_line_at.push(nl);

    // Build merged hunk index ranges [start..end) over `ops`
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for (idx, op) in ops.iter().enumerate() {
        if matches!(op, DiffOp::Addition(_) | DiffOp::Deletion(_)) {
            let start = idx.saturating_sub(CONTEXT);
            let end = (idx + CONTEXT + 1).min(n);
            if let Some(last) = hunks.last_mut() {
                if start <= last.1 {
                    last.1 = last.1.max(end);
                    continue;
                }
            }
            hunks.push((start, end));
        }
    }

    for (start, end) in hunks {
        let mut old_count = 0usize;
        let mut new_count = 0usize;
        for op in &ops[start..end] {
            match op {
                DiffOp::Context(_) => {
                    old_count += 1;
                    new_count += 1;
                }
                DiffOp::Deletion(_) => old_count += 1,
                DiffOp::Addition(_) => new_count += 1,
            }
        }
        let old_start = if old_count == 0 {
            old_line_at[start].saturating_sub(1)
        } else {
            old_line_at[start]
        };
        let new_start = if new_count == 0 {
            new_line_at[start].saturating_sub(1)
        } else {
            new_line_at[start]
        };
        let _ = writeln!(
            &mut out,
            "@@ -{},{} +{},{} @@",
            old_start, old_count, new_start, new_count
        );
        for op in &ops[start..end] {
            match op {
                DiffOp::Context(line) => {
                    let _ = writeln!(&mut out, " {}", line);
                }
                DiffOp::Addition(line) => {
                    let _ = writeln!(&mut out, "+{}", line);
                }
                DiffOp::Deletion(line) => {
                    let _ = writeln!(&mut out, "-{}", line);
                }
            }
        }
    }

    out
}

/// Checks if byte slice represents binary content by scanning for null bytes.
pub fn is_binary(bytes: &[u8]) -> bool {
    let check_len = bytes.len().min(8000);
    bytes[..check_len].contains(&0x00)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_diff_operations() {
        let old = "line 1\nline 2\nline 3";
        let new = "line 1\nline 2 modified\nline 3\nline 4";

        let ops = compute_line_diff(old, new);
        assert!(ops.contains(&DiffOp::Context("line 1".into())));
        assert!(ops.contains(&DiffOp::Deletion("line 2".into())));
        assert!(ops.contains(&DiffOp::Addition("line 2 modified".into())));
        assert!(ops.contains(&DiffOp::Addition("line 4".into())));
    }

    #[test]
    fn test_compare_trees_and_stats() {
        let mut a = BTreeMap::new();
        a.insert(
            "file1.txt".into(),
            (FileMode::Regular, ObjectId::from_bytes([1u8; 32])),
        );
        a.insert(
            "file2.txt".into(),
            (FileMode::Regular, ObjectId::from_bytes([2u8; 32])),
        );

        let mut b = BTreeMap::new();
        b.insert(
            "file1.txt".into(),
            (FileMode::Regular, ObjectId::from_bytes([1u8; 32])),
        ); // unchanged
        b.insert(
            "file2.txt".into(),
            (FileMode::Regular, ObjectId::from_bytes([3u8; 32])),
        ); // modified
        b.insert(
            "file3.txt".into(),
            (FileMode::Regular, ObjectId::from_bytes([4u8; 32])),
        ); // added

        let changes = compare_trees(&a, &b);
        assert_eq!(changes.len(), 2);
        assert!(matches!(changes[0], TreeChange::Modified { .. }));
        assert!(matches!(changes[1], TreeChange::Added { .. }));

        let summary = DiffSummary {
            files_changed: 2,
            insertions: 5,
            deletions: 1,
            file_stats: vec![
                ("file2.txt".into(), 2, 1, false),
                ("file3.txt".into(), 3, 0, false),
            ],
        };
        let stat_str = format_diff_stat(&summary);
        assert!(stat_str.contains("file2.txt |   3 ++-"));
        assert!(stat_str.contains("2 files changed, 5 insertions(+), 1 deletions(-)"));
    }
}
