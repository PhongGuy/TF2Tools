//! The CI workflow's shape: a Windows job that lints and tests what Linux does, pinned like the gate.

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ci() -> String {
    std::fs::read_to_string(repo().join(".github/workflows/ci.yml")).expect("ci.yml")
}

/// Job `name`'s lines: from `  name:` under `jobs:` to the next two-space key.
fn job(text: &str, name: &str) -> String {
    let header = format!("  {name}:");
    let mut out = Vec::new();
    for line in text.lines().skip_while(|l| *l != "jobs:").skip(1) {
        let key = line.starts_with("  ") && !line.starts_with("   ") && !line.trim().is_empty();
        if key && !out.is_empty() {
            break;
        }
        if line == header || !out.is_empty() {
            out.push(line);
        }
    }
    assert!(!out.is_empty(), "no job {name}");
    out.join("\n")
}

fn uses(job: &str) -> Vec<String> {
    job.lines()
        .filter_map(|l| l.trim().strip_prefix("- uses: ").map(str::to_owned))
        .collect()
}

#[test]
fn a_windows_job_lints_and_tests_the_workspace() {
    let windows = job(&ci(), "windows");
    for want in [
        "runs-on: windows-2025",
        "shell: bash",
        "AWS_LC_SYS_PREBUILT_NASM: \"1\"",
        "persist-credentials: false",
        "components: clippy",
        "run: cargo clippy --locked --workspace --all-targets --all-features -- -Dwarnings",
        "run: cargo test --locked --workspace --no-fail-fast",
    ] {
        assert!(
            windows.lines().any(|l| l.trim() == want),
            "missing `{want}`:\n{windows}"
        );
    }
}

/// A job cancelled at its limit never saves its cache, so the next run starts cold too; the
/// Windows limit leaves room for a cold build to finish.
#[test]
fn the_windows_job_has_room_to_finish_a_cold_build() {
    let windows = job(&ci(), "windows");
    let minutes: u32 = windows
        .lines()
        .find_map(|l| l.trim().strip_prefix("timeout-minutes: "))
        .and_then(|m| m.parse().ok())
        .expect("the windows job sets timeout-minutes");
    assert!(minutes >= 60, "windows timeout-minutes is {minutes}");
}

/// GitHub keeps 10 GB of caches per repo, and no other PR can read the ones a PR saves, so a PR
/// that saves its own pushes out master's and leaves the next run building from scratch.
#[test]
fn only_master_saves_the_build_caches() {
    let mut steps = 0;
    for entry in std::fs::read_dir(repo().join(".github/workflows")).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for step in text.split("\n      - ") {
            if !step.starts_with("uses: Swatinem/rust-cache@") {
                continue;
            }
            steps += 1;
            assert!(
                step.lines().map(str::trim).any(|l| l == "save-if: false"
                    || l == "save-if: ${{ github.ref == 'refs/heads/master' }}"),
                "{}: a rust-cache step may save from a PR:\n{step}",
                path.display()
            );
        }
    }
    assert!(steps >= 4, "found only {steps} rust-cache steps");
}

/// Lint and test unify dev-dependency features into the app, so only a plain check sees the
/// release binary as release.yml builds it.
#[test]
fn the_gate_checks_the_app_binary_without_dev_features() {
    let gate = job(&ci(), "gate");
    let want = "run: cargo check --locked -p tf2tools-app --bin tf2tools";
    assert!(
        gate.lines().any(|l| l.trim() == want),
        "missing `{want}`:\n{gate}"
    );
}

#[test]
fn the_windows_job_uses_the_gates_pinned_actions() {
    let text = ci();
    assert_eq!(uses(&job(&text, "windows")), uses(&job(&text, "gate")));
}

#[test]
fn checkouts_keep_bytes_exact_on_windows() {
    let attributes =
        std::fs::read_to_string(repo().join(".gitattributes")).expect(".gitattributes");
    assert!(
        attributes.lines().any(|l| l.trim() == "* -text"),
        "{attributes}"
    );
}

/// The gate fails on stale notices or a disallowed licence, with the cargo-about the script pins.
#[test]
fn the_gate_checks_the_third_party_notices_with_the_pinned_cargo_about() {
    let script = std::fs::read_to_string(repo().join("scripts/third-party-notices.sh"))
        .expect("third-party-notices.sh");
    let version = script
        .lines()
        .find_map(|l| l.strip_prefix("VERSION="))
        .expect("the script pins a VERSION");
    let gate = job(&ci(), "gate");
    for want in [
        format!("cargo install --locked cargo-about --version {version} --features cli"),
        "scripts/third-party-notices.sh --check".to_owned(),
    ] {
        assert!(
            gate.lines().any(|l| l.trim() == want),
            "missing `{want}`:\n{gate}"
        );
    }
}

/// `make check` runs no script tests, and a broken issue lookup would only show at a release.
#[test]
fn the_gate_tests_the_release_note_scripts() {
    let gate = job(&ci(), "gate");
    for want in [
        "scripts/test-release-notes.sh",
        "scripts/tests/release-issues-test.sh",
    ] {
        assert!(
            gate.lines().any(|l| l.trim() == want),
            "missing `{want}`:\n{gate}"
        );
        let makefile = std::fs::read_to_string(repo().join("Makefile")).expect("Makefile");
        assert!(makefile.lines().any(|l| l.trim() == want), "{want}");
    }
}

/// The app's GPU test needs a Vulkan driver, and GitHub's Ubuntu runners have none, so every job
/// that runs `make check` installs lavapipe.
#[test]
fn every_job_that_runs_the_suite_installs_a_software_vulkan_driver() {
    for (file, name) in [
        ("ci.yml", "gate"),
        ("release.yml", "gate"),
        ("rolling.yml", "rolling"),
    ] {
        let text =
            std::fs::read_to_string(repo().join(".github/workflows").join(file)).expect(file);
        let job = job(&text, name);
        assert!(
            job.contains("make check"),
            "{file} {name} no longer runs make check"
        );
        let apt = job
            .lines()
            .find(|l| l.contains("apt-get install"))
            .unwrap_or_else(|| panic!("{file} {name} installs nothing"));
        assert!(
            apt.split_whitespace().any(|w| w == "mesa-vulkan-drivers"),
            "{file} {name}: {apt}"
        );
    }
}

/// The workflow's trigger block: the lines from `on:` up to the next top-level key.
fn triggers(text: &str) -> String {
    text.lines()
        .skip_while(|l| *l != "on:")
        .skip(1)
        .take_while(|l| l.is_empty() || l.starts_with(' '))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One trigger's own lines under `on:`, from `  name:` to the next two-space key.
fn trigger(on: &str, name: &str) -> String {
    let header = format!("  {name}:");
    let mut lines = on.lines().skip_while(|l| *l != header);
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("no {name} trigger:\n{on}"));
    std::iter::once(first)
        .chain(lines.take_while(|l| l.starts_with("   ")))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_required_checks_run_on_every_pr() {
    // A required check whose workflow a path filter skips leaves a PR waiting on it forever.
    let on = triggers(&ci());
    assert_eq!(trigger(&on, "pull_request"), "  pull_request:");
    for name in ["gate", "windows", "zizmor"] {
        job(&ci(), name);
    }
}

/// Every PR already ran the checks, so a merge repeats them only when it changes what the build
/// caches hold: PRs restore the caches master saved. A release commit can be checked by hand.
#[test]
fn master_runs_the_checks_when_the_build_caches_change_or_by_hand() {
    let on = triggers(&ci());
    let push = trigger(&on, "push");
    let paths: Vec<&str> = push
        .lines()
        .skip_while(|l| l.trim() != "paths:")
        .skip(1)
        .map(|l| l.trim().trim_start_matches("- ").trim_matches('"'))
        .collect();
    assert!(push.contains("branches: [master]"), "{push}");
    assert_eq!(
        paths,
        ["**/Cargo.toml", "**/Cargo.lock", ".github/workflows/ci.yml"]
    );
    trigger(&on, "workflow_dispatch");
}

#[test]
fn the_dependency_audit_runs_daily_and_by_hand() {
    let audit =
        std::fs::read_to_string(repo().join(".github/workflows/audit.yml")).expect("audit.yml");
    let on = triggers(&audit);
    let cron = on
        .lines()
        .find_map(|l| l.trim().strip_prefix("- cron: "))
        .expect("a schedule");
    let fields: Vec<&str> = cron.trim_matches('"').split_whitespace().collect();
    assert_eq!(
        fields[2..],
        ["*", "*", "*"],
        "audit must run every day: {cron}"
    );
    assert!(on.contains("  workflow_dispatch:"), "{on}");
}

/// The QA pilot workspace sits outside the main one, so only its own job notices when a core
/// change breaks it.
#[test]
fn a_pilot_job_checks_the_qa_pilot_workspace() {
    let text = ci();
    let pilot = job(&text, "pilot");
    assert!(pilot.contains("run: make pilot-check"), "{pilot}");
    assert_eq!(uses(&pilot), uses(&job(&text, "gate")));
    let apt = pilot
        .lines()
        .find(|l| l.contains("apt-get install"))
        .expect("the pilot job installs no system libraries");
    assert!(
        apt.split_whitespace().any(|w| w == "mesa-vulkan-drivers"),
        "{apt}"
    );
}
