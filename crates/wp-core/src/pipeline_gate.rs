use std::collections::BTreeSet;
use std::path::Path;

use chrono::Utc;

use crate::dto::pipeline::{PreflightCheckItemDto, PreflightReportDto};
use crate::error::{WpError, WpResult};
use crate::git::run_git_bytes;

pub fn glob_match(pattern: &str, candidate: &str) -> bool {
    let norm_pat = pattern.trim().replace('\\', "/");
    let norm_cand = candidate.trim().replace('\\', "/");
    let norm_pat = norm_pat.trim_start_matches("./");
    let norm_cand = norm_cand.trim_start_matches("./");
    if norm_pat.is_empty() {
        return false;
    }
    let pat_segs: Vec<&str> = norm_pat.split('/').filter(|s| !s.is_empty()).collect();
    let cand_segs: Vec<&str> = norm_cand.split('/').filter(|s| !s.is_empty()).collect();
    match_segments(&pat_segs, &cand_segs)
}

fn match_segments(pat: &[&str], cand: &[&str]) -> bool {
    if pat.is_empty() {
        return cand.is_empty();
    }
    if pat[0] == "**" {
        if match_segments(&pat[1..], cand) {
            return true;
        }
        return !cand.is_empty() && match_segments(pat, &cand[1..]);
    }
    if cand.is_empty() {
        return false;
    }
    match_single_segment(pat[0], cand[0]) && match_segments(&pat[1..], &cand[1..])
}

fn match_single_segment(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (m, n) = (p.len(), t.len());
    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[0][0] = true;
    for i in 1..=m {
        if p[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=m {
        for j in 1..=n {
            if p[i - 1] == '*' {
                dp[i][j] = dp[i - 1][j] || dp[i][j - 1];
            } else if p[i - 1] == '?' || p[i - 1] == t[j - 1] {
                dp[i][j] = dp[i - 1][j - 1];
            }
        }
    }
    dp[m][n]
}

fn is_frontend_path(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    p.starts_with("web/src/")
        || p.ends_with(".tsx")
        || p.ends_with(".jsx")
        || p.ends_with(".css")
        || p.ends_with(".scss")
        || p.ends_with(".html")
}

fn is_backend_path(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    p.starts_with("crates/")
        || p.ends_with(".rs")
        || p.ends_with(".sql")
        || p.ends_with(".toml")
        || p.starts_with(".github/")
        || p.starts_with("scripts/")
}

fn is_high_risk_path(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    p.contains("/migrations/")
        || p.contains("remote_servers")
        || p.contains("mcp")
        || p.contains("auth")
        || p.contains("security")
        || p.starts_with(".github/workflows/")
        || p.ends_with("cargo.toml")
}

fn is_test_file_path(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    p.contains("/tests/")
        || p.starts_with("tests/")
        || p.ends_with("_test.rs")
        || p.ends_with(".test.ts")
        || p.ends_with(".test.tsx")
        || p.ends_with(".spec.ts")
}

pub fn analyze_diff_and_paths(
    changed_files: &[String],
    diff_text: &str,
    allowed_globs: &[String],
    forbidden_globs: &[String],
) -> PreflightReportDto {
    let mut checks: Vec<PreflightCheckItemDto> = Vec::new();
    let mut clean_files: Vec<String> = changed_files
        .iter()
        .map(|s| s.trim().replace('\\', "/"))
        .filter(|s| !s.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    // 1. Scope Guard against contract globs
    let has_allowed = allowed_globs.iter().any(|g| !g.trim().is_empty());
    for file in &clean_files {
        if forbidden_globs.iter().any(|g| glob_match(g, file)) {
            checks.push(PreflightCheckItemDto {
                rule: "SCOPE_FORBIDDEN_PATH".to_string(),
                severity: "blocking".to_string(),
                file_path: Some(file.clone()),
                line: None,
                detail: format!("File '{file}' matches contract forbidden_globs."),
            });
            continue;
        }
        if has_allowed && !allowed_globs.iter().any(|g| glob_match(g, file)) {
            checks.push(PreflightCheckItemDto {
                rule: "SCOPE_OUTSIDE_ALLOWED".to_string(),
                severity: "blocking".to_string(),
                file_path: Some(file.clone()),
                line: None,
                detail: format!("File '{file}' is outside slice contract allowed_globs."),
            });
        }
    }

    // 2. Scan unified diff hunks for Anti-Cheat, E07 Perf, Secrets & Host Path Leaks
    let mut current_file: Option<String> = None;
    let mut cur_new_line: usize = 0;
    let mut in_test_mod = false;

    let gh_prefix = concat!("gh", "p_");
    let gh_pat_prefix = "github_pat_";
    let sk_prefix = concat!("sk", "-");
    let aws_prefix = concat!("AK", "IA");
    let pem_hdr = concat!("-----BEGIN ", "OPENSSH ", "PRIVATE KEY-----");
    let pem_rsa = concat!("-----BEGIN ", "RSA ", "PRIVATE KEY-----");

    let mut diff_files_seen: BTreeSet<String> = BTreeSet::new();
    for raw_line in diff_text.lines() {
        if let Some(rest) = raw_line.strip_prefix("+++ b/") {
            let clean = rest.trim().replace('\\', "/");
            if clean != "/dev/null" {
                diff_files_seen.insert(clean.clone());
                current_file = Some(clean);
            } else {
                current_file = None;
            }
            in_test_mod = false;
            continue;
        }
        if raw_line.starts_with("@@") {
            // Format: @@ -a,b +c,d @@
            if let Some(plus_part) = raw_line.split('+').nth(1) {
                let num_str = plus_part.split([',', ' ']).next().unwrap_or("1");
                cur_new_line = num_str.parse::<usize>().unwrap_or(1);
            }
            continue;
        }

        let Some(ref file) = current_file else {
            continue;
        };

        if let Some(added) = raw_line.strip_prefix('+') {
            if added.contains("#[cfg(test)]") || added.contains("mod tests") {
                in_test_mod = true;
            }
            let trim_added = added.trim();
            let line_no = cur_new_line;
            cur_new_line += 1;

            // Secret leak checks (exclude fixtures/test files)
            if !is_test_file_path(file)
                && (added.contains(gh_prefix)
                    || added.contains(gh_pat_prefix)
                    || added.contains(pem_hdr)
                    || added.contains(pem_rsa)
                    || added.contains(aws_prefix)
                    || (added.contains(sk_prefix) && added.len() > 28))
            {
                checks.push(PreflightCheckItemDto {
                    rule: "SECRET_LEAK".to_string(),
                    severity: "blocking".to_string(),
                    file_path: Some(file.clone()),
                    line: Some(line_no),
                    detail: "Potential secret or private key literal detected in added diff line."
                        .to_string(),
                });
            }

            // Anti-Cheat: skipped tests
            if trim_added.contains("#[ignore")
                || trim_added.contains(".skip(")
                || trim_added.contains("test.skip(")
                || trim_added.starts_with("xit(")
            {
                checks.push(PreflightCheckItemDto {
                    rule: "ANTI_CHEAT_TEST_SKIP".to_string(),
                    severity: "blocking".to_string(),
                    file_path: Some(file.clone()),
                    line: Some(line_no),
                    detail: "Added ignored/skipped test in diff (forbidden by verification gate)."
                        .to_string(),
                });
            }

            // E07 UI perf rules in web/src
            if is_frontend_path(file)
                && (trim_added.contains("backdrop-blur") || trim_added.contains("feDropShadow"))
            {
                checks.push(PreflightCheckItemDto {
                    rule: "E07_FORBIDDEN_STYLE".to_string(),
                    severity: "blocking".to_string(),
                    file_path: Some(file.clone()),
                    line: Some(line_no),
                    detail: "Added backdrop-blur or feDropShadow violates Work Flow E07 GPU zero-idle rules.".to_string(),
                });
            }

            if !is_test_file_path(file) && !in_test_mod && file.ends_with(".rs") {
                if trim_added.contains(".unwrap()") && !trim_added.starts_with("//") {
                    checks.push(PreflightCheckItemDto {
                        rule: "RUST_UNWRAP_WARNING".to_string(),
                        severity: "warning".to_string(),
                        file_path: Some(file.clone()),
                        line: Some(line_no),
                        detail: "New .unwrap() introduced in non-test Rust code; prefer explicit WpResult/error propagation.".to_string(),
                    });
                }
                if trim_added.contains("unimplemented!(") || trim_added.contains("todo!(") {
                    checks.push(PreflightCheckItemDto {
                        rule: "STUB_MACRO".to_string(),
                        severity: "blocking".to_string(),
                        file_path: Some(file.clone()),
                        line: Some(line_no),
                        detail: "Added todo!() or unimplemented!() macro in non-test Rust code."
                            .to_string(),
                    });
                }
            }
        } else if !raw_line.starts_with('-') {
            cur_new_line += 1;
        }
    }

    if clean_files.is_empty() && !diff_files_seen.is_empty() {
        clean_files = diff_files_seen.into_iter().collect();
    }

    // 3. Diff Risk Router
    let has_fe = clean_files.iter().any(|p| is_frontend_path(p));
    let has_be = clean_files.iter().any(|p| is_backend_path(p));
    let inferred_scope_kind = match (has_fe, has_be) {
        (true, true) => "fullstack",
        (true, false) => "frontend",
        (false, true) => "backend",
        (false, false) => "backend",
    }
    .to_string();

    let mut required_reviews = Vec::new();
    if has_fe {
        required_reviews.push("frontend".to_string());
    }
    if has_be || required_reviews.is_empty() {
        required_reviews.push("backend".to_string());
    }

    let risk_level = if clean_files.iter().any(|p| is_high_risk_path(p)) {
        "high_risk".to_string()
    } else {
        "standard".to_string()
    };

    let blocking_count = checks.iter().filter(|c| c.severity == "blocking").count();
    let warning_count = checks.iter().filter(|c| c.severity != "blocking").count();

    PreflightReportDto {
        passed: blocking_count == 0,
        blocking_count,
        warning_count,
        inferred_scope_kind,
        required_reviews,
        risk_level,
        changed_files: clean_files,
        checks,
        checked_at: Utc::now().to_rfc3339(),
    }
}

pub fn run_preflight_gate(
    worktree_path: &Path,
    base_branch: &str,
    allowed_globs: &[String],
    forbidden_globs: &[String],
) -> WpResult<PreflightReportDto> {
    if !worktree_path.is_dir() {
        return Err(WpError::PathSafety(format!(
            "Worktree directory does not exist: {}",
            worktree_path.display()
        )));
    }

    let range = format!("{base_branch}...HEAD");
    let (ok_names, out_names, err_names) =
        run_git_bytes(worktree_path, &["diff", "--name-only", &range], None)?;
    if !ok_names {
        return Err(WpError::Git(format!(
            "Failed listing changed files against {base_branch}: {err_names}"
        )));
    }
    let changed_files: Vec<String> = String::from_utf8_lossy(&out_names)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();

    let (ok_diff, out_diff, _) =
        run_git_bytes(worktree_path, &["diff", "--unified=0", &range], None)?;
    let diff_text = if ok_diff {
        String::from_utf8_lossy(&out_diff).into_owned()
    } else {
        String::new()
    };

    Ok(analyze_diff_and_paths(
        &changed_files,
        &diff_text,
        allowed_globs,
        forbidden_globs,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matcher_handles_double_star_and_wildcards() {
        assert!(glob_match(
            "crates/wp-core/src/*.rs",
            "crates/wp-core/src/pipeline.rs"
        ));
        assert!(!glob_match(
            "crates/wp-core/src/*.rs",
            "crates/wp-hub/src/routes/pipeline.rs"
        ));
        assert!(glob_match(
            "web/src/**",
            "web/src/views/advisor/PipelinePanel.tsx"
        ));
        assert!(glob_match("*.md", "README.md"));
    }

    #[test]
    fn preflight_blocks_scope_violation_test_skip_and_e07_blur() {
        let changed = vec![
            "web/src/components/BadCard.tsx".to_string(),
            "crates/wp-hub/src/routes/outside.rs".to_string(),
        ];
        let diff = r#"+++ b/web/src/components/BadCard.tsx
@@ -1,0 +1,3 @@
+export const X = () => <div className="backdrop-blur-md">hi</div>;
+++ b/crates/wp-hub/src/routes/outside.rs
@@ -10,0 +11,2 @@
+#[ignore]
+fn skipped_test() {}
"#;
        let report = analyze_diff_and_paths(&changed, diff, &["web/src/**".to_string()], &[]);
        assert!(!report.passed);
        assert_eq!(report.inferred_scope_kind, "fullstack");
        assert!(report
            .checks
            .iter()
            .any(|c| c.rule == "SCOPE_OUTSIDE_ALLOWED"));
        assert!(report
            .checks
            .iter()
            .any(|c| c.rule == "E07_FORBIDDEN_STYLE"));
        assert!(report
            .checks
            .iter()
            .any(|c| c.rule == "ANTI_CHEAT_TEST_SKIP"));
    }
}
