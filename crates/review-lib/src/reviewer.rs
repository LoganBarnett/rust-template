//! The reviewer: what it is told, and how its verdict is read back.
//!
//! The packet is assembled here rather than left to the reviewer to gather,
//! so nothing about the scope depends on what the tree under review says.

use crate::disk::{self, Content};
use crate::error::{panic_detail, ReviewError};
use crate::markup::Markup;
use crate::patch;
use crate::prompt::REVIEWER;
use crate::reference::{self, Reference};
use crate::worktree::Worktree;
use gix::ObjectId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tempfile::NamedTempFile;
use tracing::{debug, info, warn};

/// The verdict's shape, enforced by the CLI's structured output.
const SCHEMA: &str = r#"{"type":"object","properties":{"findings":{"type":"array","items":{"type":"object","properties":{"path":{"type":"string"},"line":{"type":"integer"},"convention":{"type":"string"},"document":{"type":"string"},"fix":{"type":"string"}},"required":["path","line","convention","document","fix"]}}},"required":["findings"]}"#;

/// The convention documents, README first so what the project is frames the
/// rest, with the template's emitted copies last.  A spawn has the first three
/// only; a path absent from the working tree is skipped.
const CONVENTION_PATHS: [&str; 6] = [
  "README.org",
  "CONTRIBUTING.org",
  "llms.org",
  "template/README.org",
  "template/CONTRIBUTING.org",
  "template/llms.org",
];

/// The changelog.  Its authoring section is a convention.  Its release history
/// is not.
const CHANGELOG_PATH: &str = "CHANGELOG.org";

/// The changelog's top-level heading over the rules for an entry.
const AUTHORING_HEADING: &str = "* Authoring";

/// The reviewer may look but not touch.
const READ_ONLY_TOOLS: &str = "Read,Grep,Glob";

/// A top-level licence is boilerplate the conventions do not govern.
const LICENSE: &str = "LICENSE";

/// How much of an unreadable reviewer output to carry in the error.
const EXCERPT_CHARS: usize = 2000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
  pub path: String,
  pub line: u64,
  pub convention: String,
  pub document: String,
  pub fix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Verdict {
  pub findings: Vec<Finding>,
}

/// How the nested reviewer is run.
#[derive(Debug, Clone)]
pub struct Options {
  pub model: Option<String>,
  pub max_turns: u32,
  pub timeout_secs: u64,
  /// The markup the reviewer is told to write its prose in.
  pub markup: crate::markup::Markup,
  /// A shell command run in place of the real reviewer, for tests.  It is fed
  /// the packet on stdin and must print the same JSON envelope `claude --print
  /// --output-format json` does.
  pub command: Option<String>,
}

/// Everything the reviewer is allowed to know.
pub struct Scope<'a> {
  /// The repository, read for the conventions, the diff, and the untracked
  /// files regardless of the working directory the tool was run from.
  pub worktree: &'a Worktree,
  /// The object the diff is taken against.
  pub base: &'a ObjectId,
  /// The paths this round judges; the diff is restricted to them.
  pub stale: &'a [String],
  /// Where a path under review was renamed from, keyed by the path.
  pub origins: &'a BTreeMap<String, String>,
  /// What earlier rounds reported, pre-rendered by the record.
  pub history: &'a str,
  /// Largest patch or untracked file inlined, in bytes.  `None` inlines
  /// everything.
  pub inline_max_bytes: Option<usize>,
}

pub fn packet(scope: &Scope) -> Result<String, ReviewError> {
  Ok(
    [
      "REVIEW PACKET\n=============\n\nAssembled by rust-template-review.  \
       It is the complete scope of the review: every hunk of the diff and \
       every untracked file below must be judged against the conventions \
       below.  Files judged on an earlier round and unchanged since are \
       deliberately absent.  An entry by reference is in scope too.  Its \
       content was too large to inline, so read the path it names with the \
       Read tool.\n\n"
        .to_string(),
      format!("CONVENTIONS (working tree)\n{}\n\n", "-".repeat(40)),
      conventions(scope.worktree.root())?,
      global_instructions()?,
      history_section(scope.history),
      format!(
        "CHANGES UNDER REVIEW\n--------------------\n\n{}",
        block(
          &format!("DIFF (against {})", scope.base),
          &patch::render(
            scope.worktree,
            scope.base,
            scope.stale,
            scope.origins,
            scope.inline_max_bytes,
          )?
        )
      ),
      untracked_sections(scope.worktree, scope.stale, scope.inline_max_bytes)?,
      "Review every change above against the conventions above and report \
       through the structured output.\n"
        .to_string(),
    ]
    .concat(),
  )
}

fn history_section(history: &str) -> String {
  if history.is_empty() {
    String::new()
  } else {
    format!(
      "REVIEW HISTORY\n--------------\n\n{}",
      block("REVIEW HISTORY", history)
    )
  }
}

fn block(label: &str, body: &str) -> String {
  format!(
    "----- BEGIN {label} -----\n{}\n----- END {label} -----\n\n",
    body.trim_end_matches('\n')
  )
}

/// The convention documents as the working tree holds them, each as a packet
/// block; a path the tree lacks contributes nothing.  A copy read at the diff
/// base lacks any edit the change set under review makes to it, so the tree is
/// read even though the diff is taken against the base.
fn conventions(root: &Path) -> Result<String, ReviewError> {
  CONVENTION_PATHS
    .iter()
    .map(|path| convention(root, path))
    .chain(std::iter::once(changelog_authoring(root)))
    .collect::<Result<Vec<_>, _>>()
    .map(|blocks| blocks.into_iter().flatten().collect())
}

fn convention(root: &Path, path: &str) -> Result<Option<String>, ReviewError> {
  convention_text(root, path)
    .map(|text| text.map(|text| block(&format!("CONVENTIONS: {path}"), &text)))
}

/// The changelog's rules for its own entries, as a packet block.
fn changelog_authoring(root: &Path) -> Result<Option<String>, ReviewError> {
  convention_text(root, CHANGELOG_PATH).map(|text| {
    text.as_deref().and_then(authoring_section).map(|section| {
      block(
        &format!("CONVENTIONS: {CHANGELOG_PATH} (Authoring section)"),
        &section,
      )
    })
  })
}

/// A document's text, or `None` when the working tree lacks the document.
fn convention_text(
  root: &Path,
  path: &str,
) -> Result<Option<String>, ReviewError> {
  match std::fs::read_to_string(root.join(path)) {
    Ok(text) => Ok(Some(text)),
    Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
    Err(source) => Err(ReviewError::ConventionRead {
      path: root.join(path),
      source,
    }),
  }
}

/// The lines of `changelog` from its authoring heading up to the next
/// top-level heading, or `None` when it has no authoring heading.  Org reads
/// a line that opens with `* ` as a top-level heading even inside a block.
fn authoring_section(changelog: &str) -> Option<String> {
  let section = changelog
    .lines()
    .skip_while(|line| line.trim_end() != AUTHORING_HEADING)
    .enumerate()
    .take_while(|(index, line)| *index == 0 || !line.starts_with("* "))
    .map(|(_, line)| line)
    .collect::<Vec<_>>()
    .join("\n");
  (!section.is_empty()).then_some(section)
}

/// The user's global instructions, which the conventions defer to on matters
/// like prose spacing.  They live outside the repository, so they are read
/// from disk; a user without the file simply contributes nothing.
fn global_instructions() -> Result<String, ReviewError> {
  std::env::var_os("HOME")
    .map(|home| PathBuf::from(home).join(".claude").join("CLAUDE.md"))
    .map_or(Ok(String::new()), |path| match std::fs::read_to_string(&path) {
      Ok(text) => Ok(format!(
        "GLOBAL INSTRUCTIONS\n-------------------\n\n{}",
        block(&format!("GLOBAL INSTRUCTIONS: {}", path.display()), &text)
      )),
      Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
      Err(source) => Err(ReviewError::GlobalInstructionsRead { path, source }),
    })
}

/// The diff cannot show an untracked file, so each one this round judges
/// travels whole.  Past `inline_max_bytes` it goes by reference instead.
fn untracked_sections(
  worktree: &Worktree,
  stale: &[String],
  inline_max_bytes: Option<usize>,
) -> Result<String, ReviewError> {
  worktree.untracked_files().map(|paths| {
    paths
      .into_iter()
      .filter(|path| path != LICENSE && stale.contains(path))
      .map(|path| untracked_block(worktree.root(), &path, inline_max_bytes))
      .collect()
  })
}

/// One untracked path as the reviewer sees it.  A path that cannot be read by
/// the time the packet is built, though it was readable when it was hashed
/// moments earlier, is marked rather than dropped, so the reviewer knows there
/// was something there.
fn untracked_block(
  root: &Path,
  path: &str,
  inline_max_bytes: Option<usize>,
) -> String {
  disk::read(root, path).map_or_else(
    |error| {
      warn!(path, %error, "could not read the untracked path for the packet");
      block(
        &format!("UNTRACKED FILE: {path}"),
        &format!("(could not be read: {error}; not shown)"),
      )
    },
    |content| content_block(path, content, inline_max_bytes),
  )
}

/// An untracked path's content as a packet block.  A link is its target, as
/// git stores it; a path that vanished contributes nothing.
fn content_block(
  path: &str,
  content: Content,
  inline_max_bytes: Option<usize>,
) -> String {
  match content {
    Content::Missing => String::new(),
    Content::Link(target) => {
      block(&format!("UNTRACKED SYMLINK: {path}"), &target.to_string_lossy())
    }
    Content::File(bytes) => block(
      &format!("UNTRACKED FILE: {path}"),
      &String::from_utf8(bytes).map_or_else(
        |error| {
          format!(
            "(binary content, {} bytes; not shown)",
            error.as_bytes().len()
          )
        },
        |text| Untracked::of(path, text, inline_max_bytes).to_string(),
      ),
    ),
  }
}

/// What an untracked file's block carries: its text, or a reference to the
/// working tree when it is too large to inline.
enum Untracked<'a> {
  Text(String),
  Reference {
    reference: Reference<'a>,
    lines: usize,
  },
}

impl<'a> Untracked<'a> {
  fn of(path: &'a str, text: String, inline_max_bytes: Option<usize>) -> Self {
    match reference::exceeded(inline_max_bytes, text.len()) {
      Some(limit) => {
        info!(
          path,
          bytes = text.len(),
          limit,
          "the untracked file goes to the reviewer by reference"
        );
        Self::Reference {
          reference: Reference {
            what: "Content",
            path: Some(path),
            bytes: text.len(),
            limit,
          },
          lines: text.lines().count(),
        }
      }
      None => Self::Text(text),
    }
  }
}

impl fmt::Display for Untracked<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Text(text) => f.write_str(text),
      Self::Reference { reference, lines } => {
        write!(f, "{reference}  {lines} lines.")
      }
    }
  }
}

/// Run the reviewer over the packet and read back its verdict.  Anything
/// short of a verdict is a failure, never a pass.
pub fn review(options: &Options, packet: &str) -> Result<Verdict, ReviewError> {
  let prompt = prompt_file(options.markup)?;
  let mut command = command(options, prompt.path())?;
  let description = format!("{command:?}");
  debug!(command = %description, "running the reviewer");
  info!(
    model = options.model.as_deref().unwrap_or("the CLI default"),
    packet_bytes = packet.len(),
    timeout_secs = options.timeout_secs,
    "handing the changes to the reviewer"
  );
  let invocation = |source| ReviewError::ReviewerInvocation {
    command: description.clone(),
    source,
  };
  let mut child = command
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(&invocation)?;
  let pipe_broke = feed(child.stdin.take(), packet).map_err(&invocation)?;
  let finished = wait_with_deadline(
    child,
    Duration::from_secs(options.timeout_secs),
    &invocation,
  )?;
  if finished.timed_out {
    Err(ReviewError::ReviewerTimedOut {
      secs: options.timeout_secs,
    })
  } else if !finished.status.success() {
    Err(ReviewError::ReviewerFailed {
      status: finished.status.to_string(),
      stderr: String::from_utf8_lossy(&finished.stderr).trim().to_string(),
    })
  } else if pipe_broke {
    Err(ReviewError::ReviewerIgnoredPacket)
  } else {
    verdict(&String::from_utf8_lossy(&finished.stdout))
  }
}

/// How long between checks of whether the reviewer has exited.
const POLL: Duration = Duration::from_millis(200);

/// How often the wait reports that the reviewer is still running.  Frequent
/// enough that a run never looks hung, rare enough not to bury the findings.
const HEARTBEAT: Duration = Duration::from_secs(15);

struct Finished {
  status: ExitStatus,
  stdout: Vec<u8>,
  stderr: Vec<u8>,
  timed_out: bool,
}

/// Wait for the reviewer up to `limit`, draining its stdout and stderr on
/// their own threads so neither can fill its pipe and deadlock the wait, and
/// killing it once the deadline passes.  A kill is reported as `timed_out`
/// rather than through the exit status, since the status of a killed process
/// says nothing useful.
fn wait_with_deadline(
  mut child: Child,
  limit: Duration,
  invocation: &impl Fn(std::io::Error) -> ReviewError,
) -> Result<Finished, ReviewError> {
  let received = Arc::new(AtomicUsize::new(0));
  let stdout = drain(child.stdout.take(), Arc::clone(&received));
  let stderr = drain(child.stderr.take(), Arc::clone(&received));
  let started = Instant::now();
  let deadline = started + limit;
  let mut beat = started;
  loop {
    if let Some(status) = child.try_wait().map_err(invocation)? {
      info!(
        seconds = started.elapsed().as_secs(),
        bytes = received.load(Ordering::Relaxed),
        "the reviewer finished"
      );
      break Ok(Finished {
        status,
        stdout: join_drain(stdout, "stdout", invocation)?,
        stderr: join_drain(stderr, "stderr", invocation)?,
        timed_out: false,
      });
    } else if Instant::now() >= deadline {
      child.kill().map_err(invocation)?;
      let status = child.wait().map_err(invocation)?;
      // A timed-out reviewer's partial output is not needed, and a killed
      // process may leave descendants holding the pipes open, which would
      // block a join.  Leave the drain threads to finish on their own rather
      // than wait on them.
      drop((stdout, stderr));
      break Ok(Finished {
        status,
        stdout: Vec::new(),
        stderr: Vec::new(),
        timed_out: true,
      });
    }
    if beat.elapsed() >= HEARTBEAT {
      beat = Instant::now();
      // A review is minutes of silence otherwise, and silence reads the same
      // whether the reviewer is thinking or wedged.  The byte count stays zero
      // for most of a run because the CLI buffers its JSON to the end, so this
      // reports that the process is alive rather than that a model is
      // answering.
      info!(
        seconds = started.elapsed().as_secs(),
        of = limit.as_secs(),
        bytes = received.load(Ordering::Relaxed),
        "still waiting for the reviewer"
      );
    }
    thread::sleep(POLL);
  }
}

/// A reader that reports every byte it yields to a shared counter, so the
/// wait loop can see progress on a stream another thread owns.
struct Counted<R> {
  inner: R,
  received: Arc<AtomicUsize>,
}

impl<R: Read> Read for Counted<R> {
  fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
    self.inner.read(buf).inspect(|&read| {
      self.received.fetch_add(read, Ordering::Relaxed);
    })
  }
}

/// Read a child stream to its end on its own thread, counting the bytes as
/// they arrive so the wait loop can report whether anything is coming back.
fn drain(
  pipe: Option<impl Read + Send + 'static>,
  received: Arc<AtomicUsize>,
) -> JoinHandle<std::io::Result<Vec<u8>>> {
  thread::spawn(move || {
    pipe.map_or(Ok(Vec::new()), |stream| {
      let mut buffer = Vec::new();
      Counted {
        inner: stream,
        received,
      }
      .read_to_end(&mut buffer)
      .map(|_| buffer)
    })
  })
}

/// Collect a drain thread's bytes, distinguishing a panicked thread from a
/// read error so neither is swallowed.
fn join_drain(
  handle: JoinHandle<std::io::Result<Vec<u8>>>,
  stream: &'static str,
  invocation: &impl Fn(std::io::Error) -> ReviewError,
) -> Result<Vec<u8>, ReviewError> {
  handle
    .join()
    .map_err(|payload| ReviewError::ReviewerOutputThreadPanicked {
      stream,
      detail: panic_detail(payload.as_ref()),
    })?
    .map_err(invocation)
}

/// Write the packet to the reviewer's stdin and close it, reporting whether
/// the reviewer closed its end before the packet was fully written.  A broken
/// pipe is not itself an error to return — `review` weighs it against the exit
/// status, since a reviewer that failed will also have broken the pipe — but a
/// reviewer that exits *successfully* without draining the packet never saw
/// what it was meant to judge.
///
/// This catches only a packet larger than the pipe buffer.  A small one is
/// written whole into the buffer and reports success even if nothing ever
/// reads it, so the check cannot be relied on for a short change set.
fn feed(stdin: Option<ChildStdin>, packet: &str) -> std::io::Result<bool> {
  stdin.map_or(Ok(false), |mut stdin| {
    match stdin.write_all(packet.as_bytes()) {
      Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(true),
      Err(error) => Err(error),
      Ok(()) => Ok(false),
    }
  })
}

/// The prompt in a temporary file for `--append-system-prompt-file`, created
/// in the system temp directory so the error can name a location either way.
fn prompt_file(markup: Markup) -> Result<NamedTempFile, ReviewError> {
  let dir = std::env::temp_dir();
  let mut file = tempfile::Builder::new()
    .prefix("review-reviewer-")
    .suffix(".md")
    .tempfile_in(&dir)
    .map_err(|source| ReviewError::ReviewerPromptWrite {
      path: dir.clone(),
      source,
    })?;
  let path = file.path().to_path_buf();
  file
    .write_all(format!("{REVIEWER}{}", markup.instruction()).as_bytes())
    .map(|()| file)
    .map_err(|source| ReviewError::ReviewerPromptWrite { path, source })
}

fn command(options: &Options, prompt: &Path) -> Result<Command, ReviewError> {
  options
    .command
    .as_deref()
    .map_or_else(|| claude(options, prompt), |seam| Ok(shell(seam)))
}

/// The seam is a shell string.  (`bash -c` runs the string as a command; bash
/// has no long-form spelling of the flag.)
fn shell(seam: &str) -> Command {
  let mut command = Command::new("bash");
  command.args(["-c", seam]);
  command
}

/// The real reviewer: a headless `claude` run, or `ReviewerNotOnPath` when the
/// command is absent.
fn claude(options: &Options, prompt: &Path) -> Result<Command, ReviewError> {
  on_path("claude")
    .then(|| {
      let mut command = Command::new("claude");
      command
        .args([
          "--print",
          "--output-format",
          "json",
          "--json-schema",
          SCHEMA,
          "--append-system-prompt-file",
        ])
        .arg(prompt)
        .args([
          "--tools",
          READ_ONLY_TOOLS,
          "--allowedTools",
          READ_ONLY_TOOLS,
          "--no-session-persistence",
          "--max-turns",
        ])
        .arg(options.max_turns.to_string());
      if let Some(model) = options.model.as_deref() {
        command.args(["--model", model]);
      }
      command
    })
    .ok_or(ReviewError::ReviewerNotOnPath)
}

/// Whether `program` resolves on `PATH`.
fn on_path(program: &str) -> bool {
  std::env::var_os("PATH").is_some_and(|paths| {
    std::env::split_paths(&paths).any(|dir| dir.join(program).is_file())
  })
}

/// The verdict inside the CLI's result envelope: `structured_output` carries
/// it parsed, and `result` carries the same JSON as text, which serves as the
/// fallback when only one of them is present.
fn verdict(stdout: &str) -> Result<Verdict, ReviewError> {
  let excerpt = || -> String { stdout.chars().take(EXCERPT_CHARS).collect() };
  let envelope: serde_json::Value = serde_json::from_str(stdout.trim())
    .map_err(|source| ReviewError::VerdictUnparseable {
      excerpt: excerpt(),
      source,
    })?;
  if envelope
    .get("is_error")
    .and_then(serde_json::Value::as_bool)
    == Some(true)
  {
    Err(ReviewError::ReviewerReportedError {
      message: envelope
        .get("result")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("no detail in the envelope")
        .to_string(),
    })
  } else {
    reported(&envelope).map_or_else(
      || Err(ReviewError::VerdictMissing { excerpt: excerpt() }),
      |parsed| {
        parsed.map_err(|source| ReviewError::VerdictUnparseable {
          excerpt: excerpt(),
          source,
        })
      },
    )
  }
}

/// The verdict from whichever envelope field carries it.  `None` means the
/// envelope carried neither field, which is a different failure from one
/// carrying a malformed verdict and reads differently to whoever has to fix
/// it — so the parse error travels back rather than being discarded.
fn reported(
  envelope: &serde_json::Value,
) -> Option<Result<Verdict, serde_json::Error>> {
  let as_text = || {
    envelope
      .get("result")
      .and_then(serde_json::Value::as_str)
      .map(serde_json::from_str::<Verdict>)
  };
  match envelope
    .get("structured_output")
    .filter(|value| !value.is_null())
    .map(|value| serde_json::from_value::<Verdict>(value.clone()))
  {
    // A malformed structured field still lets the text field answer, since
    // the CLI may populate only one of the two meaningfully.
    Some(Err(malformed)) => as_text().or(Some(Err(malformed))),
    parsed => parsed.or_else(as_text),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_structured_verdict_is_read() {
    let verdict =
      verdict(r#"{"is_error":false,"structured_output":{"findings":[]}}"#);
    assert!(verdict.is_ok_and(|found| found.findings.is_empty()));
  }

  #[test]
  fn a_result_string_verdict_is_read() {
    let verdict = verdict(r#"{"is_error":false,"result":"{\"findings\":[]}"}"#);
    assert!(verdict.is_ok());
  }

  #[test]
  fn an_error_envelope_is_never_a_pass() {
    assert!(matches!(
      verdict(r#"{"is_error":true,"result":"context exhausted"}"#),
      Err(ReviewError::ReviewerReportedError { .. }),
    ));
  }

  #[test]
  fn an_envelope_carrying_no_verdict_says_which_failure_it_is() {
    assert!(matches!(
      verdict(r#"{"is_error":false}"#),
      Err(ReviewError::VerdictMissing { .. }),
    ));
  }

  #[test]
  fn a_malformed_verdict_keeps_the_parse_error() {
    assert!(matches!(
      verdict(r#"{"is_error":false,"structured_output":{"nope":1}}"#),
      Err(ReviewError::VerdictUnparseable { .. }),
    ));
  }

  #[test]
  fn output_that_is_not_a_verdict_is_never_a_pass() {
    assert!(matches!(
      verdict("I could not complete the review."),
      Err(ReviewError::VerdictUnparseable { .. }),
    ));
  }

  #[test]
  fn the_history_section_is_omitted_when_empty() {
    assert!(history_section("").is_empty());
    assert!(history_section("Round 1").contains("REVIEW HISTORY"));
  }

  /// A changelog with its rules above its release history.  It is flush-left
  /// because org requires a heading at column zero.
  const CHANGELOG: &str = r"
#+title: Changelog

* Authoring

Keep entries short.

** Examples

1. A short entry.

* Upcoming
** Added
1. A released feature.
* v0.1.0
";

  #[test]
  fn the_changelog_sends_its_authoring_section_without_its_history() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join(CHANGELOG_PATH), CHANGELOG).unwrap();
    let packet = conventions(root.path()).unwrap();
    assert!(packet.contains("Keep entries short."), "{packet}");
    assert!(packet.contains("A short entry."), "{packet}");
    assert!(!packet.contains("A released feature."), "{packet}");
  }

  #[test]
  fn a_changelog_without_an_authoring_section_sends_nothing() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join(CHANGELOG_PATH), "* Upcoming\n** Added\n")
      .unwrap();
    assert!(conventions(root.path()).unwrap().is_empty());
  }
}
