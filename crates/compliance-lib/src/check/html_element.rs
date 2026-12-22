use super::{read_file, FileRead, Verdict};
use crate::manifest::HtmlSelector;
use std::path::Path;

/// Read and parse `target` as HTML, applying `check` to the document.  HTML5
/// parsing is error-tolerant by specification, so there is no parse failure
/// arm.  `missing` is the verdict for an absent target.
fn with_html(
  dir: &Path,
  target: &str,
  missing: Verdict,
  check: impl FnOnce(&scraper::Html) -> Verdict,
) -> Verdict {
  match read_file(&dir.join(target)) {
    FileRead::Found(text) => check(&scraper::Html::parse_document(&text)),
    FileRead::Missing => missing,
    FileRead::Error(detail) => Verdict::Error { detail },
  }
}

/// How many elements of `document` match `selector`.
fn match_count(document: &scraper::Html, selector: &HtmlSelector) -> usize {
  document.select(&selector.parsed).count()
}

/// Pass when at least one element of `target` matches `selector`.  A missing
/// target fails: the file is the point of the check.
pub(super) fn html_element_present(
  dir: &Path,
  target: &str,
  selector: &HtmlSelector,
) -> Verdict {
  with_html(
    dir,
    target,
    Verdict::Fail {
      detail: format!("{target} not found"),
    },
    |document| {
      if match_count(document, selector) > 0 {
        Verdict::Pass
      } else {
        Verdict::Fail {
          detail: format!("{target}: no element matches `{}`", selector.text),
        }
      }
    },
  )
}

/// Pass when no element of `target` matches `selector`.  A missing target
/// skips: there is nothing to judge, and a presence check reports the file.
pub(super) fn html_element_absent(
  dir: &Path,
  target: &str,
  selector: &HtmlSelector,
) -> Verdict {
  with_html(
    dir,
    target,
    Verdict::Skip {
      reason: format!("{target} not present"),
    },
    |document| match match_count(document, selector) {
      0 => Verdict::Pass,
      count => Verdict::Fail {
        detail: format!(
          "{target}: `{}` matches {count} element(s)",
          selector.text
        ),
      },
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  const TEMPLATE_INDEX: &str = r#"<!doctype html>
<html lang="en">
  <head>
    <link rel="stylesheet" href="/style.css" />
  </head>
  <body>
    <div id="app"></div>
  </body>
</html>
"#;

  const INLINED_INDEX: &str = r#"<!doctype html>
<html lang="en">
  <head>
    <style>
      body { margin: 0; }
    </style>
  </head>
  <body></body>
</html>
"#;

  const STYLESHEET_LINK: &str = r#"link[rel="stylesheet"][href="/style.css"]"#;

  fn selector(text: &str) -> HtmlSelector {
    HtmlSelector::parse(text).unwrap()
  }

  fn write_index(contents: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), contents).unwrap();
    dir
  }

  #[test]
  fn present_finds_the_stylesheet_link() {
    let dir = write_index(TEMPLATE_INDEX);
    assert!(matches!(
      html_element_present(
        dir.path(),
        "index.html",
        &selector(STYLESHEET_LINK)
      ),
      Verdict::Pass
    ));
  }

  #[test]
  fn present_fails_naming_the_selector() {
    let dir = write_index(INLINED_INDEX);
    assert!(matches!(
      html_element_present(
        dir.path(),
        "index.html",
        &selector(STYLESHEET_LINK)
      ),
      Verdict::Fail { detail } if detail.contains(STYLESHEET_LINK)
    ));
  }

  #[test]
  fn present_fails_a_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
      html_element_present(dir.path(), "index.html", &selector("link")),
      Verdict::Fail { .. }
    ));
  }

  #[test]
  fn absent_passes_without_a_style_block() {
    let dir = write_index(TEMPLATE_INDEX);
    assert!(matches!(
      html_element_absent(dir.path(), "index.html", &selector("style")),
      Verdict::Pass
    ));
  }

  #[test]
  fn absent_fails_on_a_style_block() {
    let dir = write_index(INLINED_INDEX);
    assert!(matches!(
      html_element_absent(dir.path(), "index.html", &selector("style")),
      Verdict::Fail { detail } if detail.contains("style")
    ));
  }

  #[test]
  fn absent_skips_a_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
      html_element_absent(dir.path(), "index.html", &selector("style")),
      Verdict::Skip { .. }
    ));
  }

  #[test]
  fn matching_reads_the_document_not_its_text() {
    let dir = write_index(
      "<!doctype html><html><head><!-- <style> --></head>\
       <body>&lt;style&gt;</body></html>",
    );
    assert!(matches!(
      html_element_absent(dir.path(), "index.html", &selector("style")),
      Verdict::Pass
    ));
  }

  #[test]
  fn selector_parse_rejects_an_unclosed_attribute() {
    assert!(HtmlSelector::parse("style[").is_err());
  }
}
