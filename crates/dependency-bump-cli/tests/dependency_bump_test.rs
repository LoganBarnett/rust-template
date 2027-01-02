//! Black-box cases over the real binary.
//!
//! Each case gets a scratch workspace with something to move in both lockfiles.
//! Its flake locks two local git repositories, and its one crate dependency
//! comes from a local registry.  The updaters are the real `nix` and the real
//! `cargo`.  What the binary guards is how those two treat a lock, so a
//! stand-in would prove nothing.  Nothing reaches the network.

// Clippy's in-test exemption does not reach the free helper functions of an
// integration-test binary, so the panicking variants are permitted at file
// level here.  Panicking is the failure signal a test wants.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

/// The release of `widget` the workspace locks.
const WIDGET_LOCKED: &str = "1.0.0";

/// The release the registry has gained since.
const WIDGET_NEWEST: &str = "1.1.0";

/// The checksum the registry gives every release.  No case fetches an
/// archive, so nothing verifies it.
const CHECKSUM: &str =
  "0000000000000000000000000000000000000000000000000000000000000000";

/// The revisions of one flake input: the one the lock pins, and the one its
/// repository has moved to since.
struct Input {
  locked: String,
  head: String,
}

struct Case {
  /// Holds the workspace, both input repositories, the registry, and the
  /// scratch home.  Dropping it removes them.
  root: TempDir,
  alpha: Input,
  beta: Input,
}

impl Case {
  /// A committed workspace that locks `widget`, `alpha`, and `beta`, each of
  /// which has gained a release or a commit since.  `holds` is the body of
  /// the hold list.
  fn new(holds: &str) -> Self {
    let root = TempDir::new().expect("a scratch directory");
    ["home", "alpha", "beta", "workspace"]
      .iter()
      .for_each(|name| {
        std::fs::create_dir_all(root.path().join(name)).expect("a case dir");
      });
    let scratch = Scratch { root: root.path() };
    scratch.publish(&[WIDGET_LOCKED]);
    let alpha_locked = scratch.input("alpha");
    let beta_locked = scratch.input("beta");
    scratch.workspace(holds);
    scratch.publish(&[WIDGET_LOCKED, WIDGET_NEWEST]);
    Self {
      alpha: Input {
        locked: alpha_locked,
        head: scratch.advanced("alpha"),
      },
      beta: Input {
        locked: beta_locked,
        head: scratch.advanced("beta"),
      },
      root,
    }
  }

  fn scratch(&self) -> Scratch<'_> {
    Scratch {
      root: self.root.path(),
    }
  }

  fn report_path(&self) -> PathBuf {
    self.root.path().join("home").join("report.tsv")
  }

  /// Run the binary against the workspace.
  fn bump(&self, args: &[&str]) -> Output {
    self
      .scratch()
      .command(
        env!("CARGO_BIN_EXE_rust-template-dependency-bump-cli"),
        "workspace",
      )
      .arg("--report-file")
      .arg(self.report_path())
      .args(args)
      .output()
      .expect("the dependency-bump binary to run")
  }

  /// Run the binary and require that it succeeded.
  fn bump_ok(&self, args: &[&str]) -> String {
    let output = self.bump(args);
    assert!(
      output.status.success(),
      "dependency-bump {args:?} failed: {}",
      String::from_utf8_lossy(&output.stderr),
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
  }

  fn cargo_lock(&self) -> String {
    self.scratch().read("workspace/Cargo.lock")
  }

  fn flake_lock(&self) -> String {
    self.scratch().read("workspace/flake.lock")
  }

  /// Both lockfiles, for a case that requires neither moved.
  fn locks(&self) -> [String; 2] {
    [self.cargo_lock(), self.flake_lock()]
  }

  /// Whether Cargo.lock pins `widget` at `version`.
  fn locks_widget_at(&self, version: &str) -> bool {
    self
      .cargo_lock()
      .contains(&format!("name = \"widget\"\nversion = \"{version}\""))
  }

  fn report(&self) -> String {
    std::fs::read_to_string(self.report_path()).expect("to read the report")
  }

  /// The report rows for both flake inputs moving.
  fn flake_rows(&self) -> String {
    format!("{}{}", flake_row("alpha", &self.alpha), self.beta_row())
  }

  fn beta_row(&self) -> String {
    flake_row("beta", &self.beta)
  }
}

/// The directories of one case, and the commands that run inside them.
struct Scratch<'a> {
  root: &'a Path,
}

impl Scratch<'_> {
  /// A command that sees neither the developer's git configuration nor
  /// their Nix and Cargo state.  Flakes are switched on here because the
  /// scratch home hides the user configuration that would do it.
  fn command(
    &self,
    program: impl AsRef<std::ffi::OsStr>,
    dir: &str,
  ) -> Command {
    let home = self.root.join("home");
    let mut command = Command::new(program);
    command
      .current_dir(self.root.join(dir))
      .env("HOME", &home)
      .env("XDG_CONFIG_HOME", &home)
      .env("XDG_CACHE_HOME", home.join("cache"))
      .env("CARGO_HOME", home.join("cargo"))
      .env("GIT_CONFIG_NOSYSTEM", "1")
      .env("NIX_CONFIG", "extra-experimental-features = nix-command flakes")
      .env_remove("GIT_DIR")
      .env_remove("GIT_INDEX_FILE")
      .env_remove("GIT_WORK_TREE");
    command
  }

  fn run(&self, program: &str, dir: &str, args: &[&str]) -> String {
    let output = self
      .command(program, dir)
      .args(args)
      .output()
      .unwrap_or_else(|error| panic!("{program} to run: {error}"));
    assert!(
      output.status.success(),
      "{program} {args:?} failed: {}",
      String::from_utf8_lossy(&output.stderr),
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
  }

  fn write(&self, path: &str, contents: &str) {
    let full = self.root.join(path);
    full
      .parent()
      .map(std::fs::create_dir_all)
      .transpose()
      .expect("the parent directory");
    std::fs::write(full, contents).expect("to write the file");
  }

  fn read(&self, path: &str) -> String {
    std::fs::read_to_string(self.root.join(path)).expect("to read the file")
  }

  /// An initialised repository.  The identity and signing are pinned so the
  /// developer's own configuration cannot interfere with a commit.
  fn init(&self, dir: &str) {
    self.run("git", dir, &["init", "--quiet", "--initial-branch=main"]);
    self.run("git", dir, &["config", "user.email", "case@example.invalid"]);
    self.run("git", dir, &["config", "user.name", "Case"]);
    self.run("git", dir, &["config", "commit.gpgsign", "false"]);
  }

  /// Commit everything in `dir` and return the new revision.
  fn commit(&self, dir: &str, message: &str) -> String {
    self.run("git", dir, &["add", "--all"]);
    self.run("git", dir, &["commit", "--quiet", "--message", message]);
    self
      .run("git", dir, &["rev-parse", "HEAD"])
      .trim()
      .to_string()
  }

  /// A repository to use as a flake input, at its first revision.  The
  /// content names the input.  Two inputs with the same content, committed
  /// in the same second, would share a revision.
  fn input(&self, dir: &str) -> String {
    self.init(dir);
    self.write(&format!("{dir}/content"), &format!("{dir} one\n"));
    self.commit(dir, "one")
  }

  /// Move an input repository on by one commit and return its revision.
  fn advanced(&self, dir: &str) -> String {
    self.write(&format!("{dir}/content"), &format!("{dir} two\n"));
    self.commit(dir, "two")
  }

  /// Make `versions` the releases of `widget` in the case's registry.  The
  /// registry is an index and nothing else.  Cargo resolves from the index
  /// alone, and no case builds, so no archive is ever fetched.
  fn publish(&self, versions: &[&str]) {
    self.write(
      "registry/index/wi/dg/widget",
      &versions
        .iter()
        .map(|version| {
          format!(
            "{{\"name\":\"widget\",\"vers\":\"{version}\",\"deps\":[],\
             \"cksum\":\"{CHECKSUM}\",\"features\":{{}},\"yanked\":false}}\n"
          )
        })
        .collect::<String>(),
    );
  }

  /// Swap the registry for a vendored directory holding `versions`, laid
  /// out as `cargo vendor` writes one.
  fn vendor(&self, versions: &[&str]) {
    versions.iter().for_each(|version| {
      let dir = format!("vendor/widget-{version}");
      self.write(
        &format!("{dir}/Cargo.toml"),
        &format!(
          "[package]\nname = \"widget\"\nversion = \"{version}\"\n\
           edition = \"2021\"\n"
        ),
      );
      self.write(&format!("{dir}/src/lib.rs"), "");
      self.write(
        &format!("{dir}/.cargo-checksum.json"),
        &format!("{{\"files\":{{}},\"package\":\"{CHECKSUM}\"}}\n"),
      );
    });
    self.source("directory", "vendor");
  }

  /// Point the workspace's crates.io at a source inside the case.  `kind`
  /// is the cargo source key and `dir` is where the source lives.
  fn source(&self, kind: &str, dir: &str) {
    self.write(
      "workspace/.cargo/config.toml",
      &format!(
        "[source.crates-io]\nreplace-with = \"case\"\n\n[source.case]\n\
         {kind} = \"{}\"\n",
        self.root.join(dir).display(),
      ),
    );
  }

  /// The workspace: a cargo workspace that depends on `widget`, and a flake
  /// that locks both inputs.  Nix reads a git flake through the index, so
  /// the flake is staged before it is locked.
  fn workspace(&self, holds: &str) {
    self.init("workspace");
    self.write(
      "workspace/Cargo.toml",
      &format!(
        "[workspace]\nmembers = [\"member\"]\nresolver = \"2\"\n\n\
         [workspace.metadata.dependency-bump]\nhold = [{holds}]\n"
      ),
    );
    self.write(
      "workspace/member/Cargo.toml",
      "[package]\nname = \"member\"\nversion = \"0.1.0\"\n\
       edition = \"2021\"\n\n[dependencies]\nwidget = \"1\"\n",
    );
    self.write("workspace/member/src/lib.rs", "");
    self.source("local-registry", "registry");
    // The advisory probe would fetch the advisory database.  This suite does
    // not judge classification, so the probe is told to stay offline.  It
    // then finds no database and the engine files every bump under
    // Maintenance.  `cargo audit` rejects a `[database]` table that leaves
    // `stale` out.
    self.write(
      "workspace/.cargo/audit.toml",
      "[database]\nfetch = false\nstale = false\n",
    );
    self.write(
      "workspace/flake.nix",
      &format!(
        "{{\n  inputs.alpha = {{\n    url = \"git+file://{alpha}\";\n    \
         flake = false;\n  }};\n  inputs.beta = {{\n    \
         url = \"git+file://{beta}\";\n    flake = false;\n  }};\n  \
         outputs = _: {{}};\n}}\n",
        alpha = self.root.join("alpha").display(),
        beta = self.root.join("beta").display(),
      ),
    );
    self.run("git", "workspace", &["add", "--all"]);
    self.run("nix", "workspace", &["flake", "lock"]);
    self.run("cargo", "workspace", &["generate-lockfile", "--offline"]);
    self.commit("workspace", "initial");
  }
}

/// A revision as the tool prints it.
fn short(revision: &str) -> &str {
  &revision[..7]
}

/// The report row for a flake input that moved to its head.
fn flake_row(name: &str, input: &Input) -> String {
  format!(
    "flake input {name}\t{}\t{}\tMaintenance\n",
    short(&input.locked),
    short(&input.head),
  )
}

/// The report row for `widget` moving to its newest release.
fn widget_row() -> String {
  format!("widget\t{WIDGET_LOCKED}\t{WIDGET_NEWEST}\tMaintenance\n")
}

const HOLD_ALPHA: &str =
  r#"{ type = "flake-input", name = "alpha", reason = "held for the case" }"#;

const HOLD_WIDGET: &str =
  r#"{ type = "crate", name = "widget", reason = "held for the case" }"#;

#[test]
fn a_run_moves_both_lockfiles_and_reports_every_bump() {
  let case = Case::new("");
  assert!(case.locks_widget_at(WIDGET_LOCKED));
  assert!(case.flake_lock().contains(&case.alpha.locked));

  case.bump_ok(&[]);

  let flake_lock = case.flake_lock();
  assert!(case.locks_widget_at(WIDGET_NEWEST), "widget did not move");
  assert!(flake_lock.contains(&case.alpha.head), "alpha did not move");
  assert!(flake_lock.contains(&case.beta.head), "beta did not move");
  assert_eq!(case.report(), format!("{}{}", widget_row(), case.flake_rows()));
}

#[test]
fn the_flake_ecosystem_moves_every_input_and_leaves_cargo_alone() {
  let case = Case::new("");
  let cargo_lock = case.cargo_lock();

  case.bump_ok(&["--ecosystem", "flake"]);

  assert_eq!(case.cargo_lock(), cargo_lock);
  assert_eq!(case.report(), case.flake_rows());
}

#[test]
fn the_cargo_ecosystem_moves_the_crate_and_leaves_the_flake_alone() {
  let case = Case::new("");
  let flake_lock = case.flake_lock();

  case.bump_ok(&["--ecosystem", "cargo"]);

  assert_eq!(case.flake_lock(), flake_lock);
  assert_eq!(case.report(), widget_row());
}

#[test]
fn a_held_flake_input_stays_while_the_others_move() {
  let case = Case::new(HOLD_ALPHA);

  let narration = case.bump_ok(&["--ecosystem", "flake"]);

  let lock = case.flake_lock();
  assert!(lock.contains(&case.alpha.locked), "alpha moved: {lock}");
  assert!(!lock.contains(&case.alpha.head), "alpha moved: {lock}");
  assert!(lock.contains(&case.beta.head), "beta did not move: {lock}");
  assert_eq!(case.report(), case.beta_row());
  assert!(
    narration.contains("flake input alpha: held for the case"),
    "the hold was not reported: {narration}",
  );
}

#[test]
fn a_held_crate_stays_while_everything_else_moves() {
  let case = Case::new(HOLD_WIDGET);

  let narration = case.bump_ok(&[]);

  assert!(case.locks_widget_at(WIDGET_LOCKED), "widget moved");
  assert_eq!(case.report(), case.flake_rows());
  assert!(
    narration.contains("crate widget: held for the case"),
    "the hold was not reported: {narration}",
  );
}

#[test]
fn a_dry_run_names_the_moves_and_touches_nothing() {
  let case = Case::new("");
  let locks = case.locks();

  let output = case.bump(&["--dry-run", "true"]);

  assert!(output.status.success());
  assert_eq!(case.locks(), locks);
  assert!(!case.report_path().exists());
  let narration = String::from_utf8_lossy(&output.stdout);
  assert!(
    narration.contains(&format!(
      "Would bump flake input alpha from {} to {}",
      short(&case.alpha.locked),
      short(&case.alpha.head),
    )),
    "the planned flake move was not named: {narration}",
  );
  // Cargo narrates its own preview, and that is the only place a dry run
  // can learn of the newer release.
  let stderr = String::from_utf8_lossy(&output.stderr);
  assert!(
    stderr.contains(WIDGET_NEWEST),
    "cargo did not preview the widget move: {stderr}",
  );
}

#[test]
fn a_dry_run_previews_a_workspace_with_a_dirty_lockfile() {
  let case = Case::new("");
  let scratch = case.scratch();
  scratch.write("workspace/flake.lock", &format!("{}\n", case.flake_lock()));
  scratch.write("workspace/Cargo.lock", &format!("{}\n", case.cargo_lock()));
  let locks = case.locks();

  let narration = case.bump_ok(&["--dry-run", "true"]);

  assert_eq!(case.locks(), locks);
  assert!(
    narration.contains("Would bump flake input alpha"),
    "the planned flake move was not named: {narration}",
  );
}

#[test]
fn a_dirty_flake_lock_stops_the_run_before_any_update() {
  let case = Case::new("");
  case
    .scratch()
    .write("workspace/flake.lock", &format!("{}\n", case.flake_lock()));
  let locks = case.locks();

  let output = case.bump(&[]);

  assert!(!output.status.success());
  assert_eq!(case.locks(), locks);
  let stderr = String::from_utf8_lossy(&output.stderr);
  assert!(
    stderr.contains("flake.lock already has uncommitted changes"),
    "the dirty lockfile was not the failure: {stderr}",
  );
}

#[test]
fn a_hold_on_an_unknown_flake_input_stops_the_run_before_any_update() {
  let case = Case::new(
    r#"{ type = "flake-input", name = "gamma", reason = "misspelled" }"#,
  );
  let locks = case.locks();

  let output = case.bump(&[]);

  assert!(!output.status.success());
  assert_eq!(case.locks(), locks);
  // The run logs every declared hold, so the input's name alone proves
  // nothing.  The error's own words do.
  let stderr = String::from_utf8_lossy(&output.stderr);
  assert!(
    stderr.contains("the hold on flake input gamma names no direct input"),
    "the unknown hold was not the failure: {stderr}",
  );
}

#[test]
fn a_hold_on_an_unknown_crate_stops_the_run_before_any_update() {
  let case =
    Case::new(r#"{ type = "crate", name = "gamma", reason = "misspelled" }"#);
  let locks = case.locks();

  let output = case.bump(&[]);

  assert!(!output.status.success());
  assert_eq!(case.locks(), locks);
  let stderr = String::from_utf8_lossy(&output.stderr);
  assert!(
    stderr.contains("the hold on crate gamma names no package"),
    "the unknown hold was not the failure: {stderr}",
  );
}

#[test]
fn a_hold_cargo_cannot_re_pin_stops_the_run() {
  let case = Case::new(HOLD_WIDGET);
  let scratch = case.scratch();
  // Cargo ignores `--precise` against a vendored directory.  It exits zero
  // and leaves the crate where the update put it.
  scratch.vendor(&[WIDGET_LOCKED, WIDGET_NEWEST]);
  scratch.commit("workspace", "vendor");

  let output = case.bump(&["--ecosystem", "cargo"]);

  assert!(!output.status.success());
  let stderr = String::from_utf8_lossy(&output.stderr);
  assert!(
    stderr.contains(&format!(
      "held package widget moved from {WIDGET_LOCKED} to {WIDGET_NEWEST}"
    )),
    "the hold that did not hold was not the failure: {stderr}",
  );
}

#[test]
fn a_flake_bump_lands_in_the_changelog_under_maintenance() {
  let case = Case::new(HOLD_ALPHA);
  let scratch = case.scratch();
  scratch
    .write("workspace/CHANGELOG.org", "#+title:     Changelog\n\n* Upcoming\n");
  scratch.commit("workspace", "changelog");

  case.bump_ok(&["--ecosystem", "flake"]);

  let changelog = scratch.read("workspace/CHANGELOG.org");
  assert!(
    changelog.contains("** Maintenance"),
    "no Maintenance heading: {changelog}",
  );
  assert!(
    changelog.contains(&format!(
      "Bump flake input beta from {} to {}",
      short(&case.beta.locked),
      short(&case.beta.head),
    )),
    "no entry for beta: {changelog}",
  );
}
