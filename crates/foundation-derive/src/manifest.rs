//! The app name a crate's `rust-template.json` entry records.
//!
//! `MergeConfig` and `env_name!` both read the crate's `workspaces` entry in
//! the nearest manifest above `CARGO_MANIFEST_DIR`.  Cargo sets that variable
//! on the rustc process a proc macro runs in.  The entry's `app-name` is the
//! app name.  A cli or server entry without one goes by its key.

use proc_macro2::Span;
use quote::quote;
use std::path::{Path, PathBuf};
use syn::LitStr;
use thiserror::Error;

/// The manifest's file name.  `new-project.sh` keeps it literal in every
/// spawn.
const MANIFEST_FILE: &str = "rust-template.json";

#[derive(Debug, Error)]
pub(crate) enum ManifestError {
  #[error("CARGO_MANIFEST_DIR is unset, so the crate directory is unknown")]
  CargoManifestDirUnset,
  #[error("crate directory {dir:?} has no name to look up in {MANIFEST_FILE}")]
  CrateDirUnnamed { dir: PathBuf },
  #[error("crate directory {dir:?} is not UTF-8, so it cannot key a {MANIFEST_FILE} entry")]
  CrateDirNotUtf8 { dir: PathBuf },
  #[error("failed to read {path:?} while resolving the app name: {source}")]
  ManifestRead {
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("failed to parse {path:?} while resolving the app name: {source}")]
  ManifestParse {
    path: PathBuf,
    #[source]
    source: serde_json::Error,
  },
  #[error("{path:?}: workspaces.{member}.app-name is not a string")]
  AppNameNotString { path: PathBuf, member: String },
  #[error("{path:?} is not UTF-8, so include_str! cannot track it")]
  ManifestPathNotUtf8 { path: PathBuf },
}

/// What the nearest manifest says about the crate.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
  /// The manifest names the crate.
  Named {
    manifest: PathBuf,
    member: String,
    app_name: String,
  },
  /// The manifest has no app name for the crate.
  Unnamed { manifest: PathBuf, member: String },
  /// No manifest sits above the crate.
  Absent { dir: PathBuf },
}

/// The app name a `MergeConfig` struct uses, and the manifest whose edits
/// must recompile the crate.
#[derive(Debug)]
pub(crate) struct ResolvedAppName {
  pub app_name: String,
  pub tracked_manifest: Option<String>,
}

/// The consuming crate's directory, as cargo reports it.
fn crate_dir() -> Result<PathBuf, ManifestError> {
  std::env::var_os("CARGO_MANIFEST_DIR")
    .map(PathBuf::from)
    .ok_or(ManifestError::CargoManifestDirUnset)
}

/// The nearest `rust-template.json` at or above `crate_dir`.
fn nearest_manifest(crate_dir: &Path) -> Option<PathBuf> {
  crate_dir
    .ancestors()
    .map(|dir| dir.join(MANIFEST_FILE))
    .find(|path| path.is_file())
}

/// The crate directory's name.  It keys the crate's `workspaces` entry.
fn member_name(crate_dir: &Path) -> Result<String, ManifestError> {
  crate_dir
    .file_name()
    .ok_or_else(|| ManifestError::CrateDirUnnamed {
      dir: crate_dir.to_path_buf(),
    })?
    .to_str()
    .map(str::to_string)
    .ok_or_else(|| ManifestError::CrateDirNotUtf8 {
      dir: crate_dir.to_path_buf(),
    })
}

/// The manifest parsed as JSON.
fn manifest_value(manifest: &Path) -> Result<serde_json::Value, ManifestError> {
  let text = std::fs::read_to_string(manifest).map_err(|source| {
    ManifestError::ManifestRead {
      path: manifest.to_path_buf(),
      source,
    }
  })?;
  serde_json::from_str(&text).map_err(|source| ManifestError::ManifestParse {
    path: manifest.to_path_buf(),
    source,
  })
}

/// The app name an entry gives `member`.  An explicit `app-name` wins.  A cli
/// or server entry without one goes by its key.  Anything else has none.
fn entry_app_name(
  manifest: &Path,
  member: &str,
  entry: Option<&serde_json::Value>,
) -> Result<Option<String>, ManifestError> {
  let explicit = entry.and_then(|entry| entry.get("app-name"));
  let binary = entry
    .and_then(|entry| entry.get("type"))
    .and_then(serde_json::Value::as_str)
    .is_some_and(|role| role == "cli" || role == "server");
  match (explicit, binary) {
    (Some(serde_json::Value::String(app_name)), _) => {
      Ok(Some(app_name.clone()))
    }
    (Some(_), _) => Err(ManifestError::AppNameNotString {
      path: manifest.to_path_buf(),
      member: member.to_string(),
    }),
    (None, true) => Ok(Some(member.to_string())),
    (None, false) => Ok(None),
  }
}

/// The manifest's verdict on the crate at `crate_dir`.
pub(crate) fn lookup(crate_dir: &Path) -> Result<Lookup, ManifestError> {
  nearest_manifest(crate_dir).map_or_else(
    || {
      Ok(Lookup::Absent {
        dir: crate_dir.to_path_buf(),
      })
    },
    |manifest| {
      let member = member_name(crate_dir)?;
      let value = manifest_value(&manifest)?;
      let entry = value
        .get("workspaces")
        .and_then(|workspaces| workspaces.get(&member));
      // Both arms move the same two values, which two closures cannot share.
      match entry_app_name(&manifest, &member, entry)? {
        Some(app_name) => Ok(Lookup::Named {
          manifest,
          member,
          app_name,
        }),
        None => Ok(Lookup::Unnamed { manifest, member }),
      }
    },
  )
}

/// The manifest path as the UTF-8 text `include_str!` takes.
fn manifest_literal(manifest: &Path) -> Result<String, ManifestError> {
  manifest.to_str().map(str::to_string).ok_or_else(|| {
    ManifestError::ManifestPathNotUtf8 {
      path: manifest.to_path_buf(),
    }
  })
}

fn call_site_error(error: ManifestError) -> syn::Error {
  syn::Error::new(Span::call_site(), error.to_string())
}

/// What the manifest says about the consuming crate.
fn crate_lookup() -> syn::Result<Lookup> {
  let dir = crate_dir().map_err(call_site_error)?;
  lookup(&dir).map_err(call_site_error)
}

/// An item that makes rustc recompile the crate when the manifest changes.
/// `include_str!` lands the path in the dep-info cargo watches.
pub(crate) fn manifest_tracker(manifest: &str) -> proc_macro2::TokenStream {
  let path = LitStr::new(manifest, Span::call_site());
  quote! { const _: &str = include_str!(#path); }
}

/// The env-var prefix for `app_name`.
///
/// `example-server` becomes `example_server`.  Lowercase per POSIX 8.1: the
/// namespace of env-var names containing lowercase letters is reserved for
/// applications.  Hyphens become underscores because POSIX env-var names are
/// restricted to letters, digits, and underscore.
pub(crate) fn env_prefix(app_name: &str) -> String {
  app_name.to_lowercase().replace('-', "_")
}

/// The app name for a `MergeConfig` struct, from its `app_name` attribute or
/// the manifest.  Exactly one of the two must supply it.
pub(crate) fn resolved_app_name(
  attribute: Option<&LitStr>,
) -> syn::Result<ResolvedAppName> {
  resolution(attribute, crate_lookup()?)
}

/// The app name `attribute` and `found` agree on, or the error naming the fix.
fn resolution(
  attribute: Option<&LitStr>,
  found: Lookup,
) -> syn::Result<ResolvedAppName> {
  match (attribute, found) {
    (
      Some(attribute),
      Lookup::Named {
        manifest, member, ..
      },
    ) => Err(syn::Error::new(
      attribute.span(),
      format!(
        "`app_name` is also set by {}, whose workspaces.{member} entry names \
         this binary.  Delete the attribute.",
        manifest.display()
      ),
    )),
    (Some(attribute), Lookup::Unnamed { manifest, .. }) => {
      Ok(ResolvedAppName {
        app_name: attribute.value(),
        tracked_manifest: Some(
          manifest_literal(&manifest).map_err(call_site_error)?,
        ),
      })
    }
    (Some(attribute), Lookup::Absent { .. }) => Ok(ResolvedAppName {
      app_name: attribute.value(),
      tracked_manifest: None,
    }),
    (
      None,
      Lookup::Named {
        manifest, app_name, ..
      },
    ) => Ok(ResolvedAppName {
      app_name,
      tracked_manifest: Some(
        manifest_literal(&manifest).map_err(call_site_error)?,
      ),
    }),
    (None, Lookup::Unnamed { manifest, member }) => Err(syn::Error::new(
      Span::call_site(),
      format!(
        "no app name for crate `{member}`.  {} has no cli or server entry \
         for it.  Add one, or add `app_name = \"...\"` to the merge_config \
         attribute.",
        manifest.display()
      ),
    )),
    (None, Lookup::Absent { dir }) => Err(syn::Error::new(
      Span::call_site(),
      format!(
        "no app name.  No {MANIFEST_FILE} sits above {}.  Add \
         `app_name = \"...\"` to the merge_config attribute.",
        dir.display()
      ),
    )),
  }
}

/// The expansion of `env_name!(flag)`: a block yielding the full variable
/// name, with the manifest tracked so an edit recompiles the crate.
pub(crate) fn env_name_expansion(
  flag: &LitStr,
) -> syn::Result<proc_macro2::TokenStream> {
  env_name_block(flag, crate_lookup()?)
}

/// The `env_name!` block for `flag` under what the manifest says.
fn env_name_block(
  flag: &LitStr,
  found: Lookup,
) -> syn::Result<proc_macro2::TokenStream> {
  match found {
    Lookup::Named {
      manifest, app_name, ..
    } => {
      let tracker = manifest_tracker(
        &manifest_literal(&manifest).map_err(call_site_error)?,
      );
      let name = format!("{}_{}", env_prefix(&app_name), flag.value());
      Ok(quote! { { #tracker #name } })
    }
    Lookup::Unnamed { manifest, member } => Err(syn::Error::new(
      flag.span(),
      format!(
        "env_name! needs a cli or server entry for `{member}` in {}.",
        manifest.display()
      ),
    )),
    Lookup::Absent { dir } => Err(syn::Error::new(
      flag.span(),
      format!(
        "env_name! needs a {MANIFEST_FILE} above {} that names this crate.",
        dir.display()
      ),
    )),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A workspace tree whose manifest is `manifest`, with a `crates/foo` crate.
  fn tree(manifest: &str) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().expect("a temp dir");
    std::fs::write(root.path().join(MANIFEST_FILE), manifest)
      .expect("the manifest to be written");
    let crate_dir = root.path().join("crates").join("foo");
    std::fs::create_dir_all(&crate_dir).expect("the crate dir to be created");
    (root, crate_dir)
  }

  fn literal(text: &str) -> LitStr {
    LitStr::new(text, Span::call_site())
  }

  #[test]
  fn a_manifest_above_the_crate_names_it() {
    let (root, crate_dir) = tree(
      r#"{"workspaces": {"foo": {"type": "cli", "app-name": "foo-app"}}}"#,
    );
    assert_eq!(
      lookup(&crate_dir).unwrap(),
      Lookup::Named {
        manifest: root.path().join(MANIFEST_FILE),
        member: "foo".to_string(),
        app_name: "foo-app".to_string(),
      }
    );
  }

  #[test]
  fn a_binary_entry_without_app_name_goes_by_its_key() {
    let (root, crate_dir) =
      tree(r#"{"workspaces": {"foo": {"type": "server"}}}"#);
    assert_eq!(
      lookup(&crate_dir).unwrap(),
      Lookup::Named {
        manifest: root.path().join(MANIFEST_FILE),
        member: "foo".to_string(),
        app_name: "foo".to_string(),
      }
    );
  }

  #[test]
  fn a_lib_entry_without_app_name_is_unnamed() {
    let (root, crate_dir) = tree(r#"{"workspaces": {"foo": {"type": "lib"}}}"#);
    assert_eq!(
      lookup(&crate_dir).unwrap(),
      Lookup::Unnamed {
        manifest: root.path().join(MANIFEST_FILE),
        member: "foo".to_string(),
      }
    );
  }

  #[test]
  fn a_crate_without_an_entry_is_unnamed() {
    let (root, crate_dir) = tree(r#"{"workspaces": {"bar": {"type": "cli"}}}"#);
    assert_eq!(
      lookup(&crate_dir).unwrap(),
      Lookup::Unnamed {
        manifest: root.path().join(MANIFEST_FILE),
        member: "foo".to_string(),
      }
    );
  }

  #[test]
  fn no_manifest_above_the_crate_is_absent() {
    let root = tempfile::tempdir().expect("a temp dir");
    let crate_dir = root.path().join("crates").join("foo");
    assert_eq!(
      lookup(&crate_dir).unwrap(),
      Lookup::Absent {
        dir: crate_dir.clone()
      }
    );
  }

  #[test]
  fn a_malformed_manifest_is_a_parse_error() {
    let (_root, crate_dir) = tree("{not json");
    assert!(matches!(
      lookup(&crate_dir),
      Err(ManifestError::ManifestParse { .. })
    ));
  }

  #[test]
  fn a_non_string_app_name_is_refused() {
    let (_root, crate_dir) =
      tree(r#"{"workspaces": {"foo": {"type": "cli", "app-name": 7}}}"#);
    assert!(matches!(
      lookup(&crate_dir),
      Err(ManifestError::AppNameNotString { .. })
    ));
  }

  #[test]
  fn the_attribute_beside_a_manifest_entry_is_refused() {
    let found = Lookup::Named {
      manifest: PathBuf::from("/w/rust-template.json"),
      member: "foo".to_string(),
      app_name: "foo-app".to_string(),
    };
    let error = resolution(Some(&literal("foo-app")), found)
      .unwrap_err()
      .to_string();
    assert!(error.contains("Delete the attribute"), "{error}");
  }

  #[test]
  fn the_attribute_alone_wins_and_tracks_an_unnamed_manifest() {
    let found = Lookup::Unnamed {
      manifest: PathBuf::from("/w/rust-template.json"),
      member: "foo".to_string(),
    };
    let resolved = resolution(Some(&literal("env-test")), found).unwrap();
    assert_eq!(resolved.app_name, "env-test");
    assert_eq!(
      resolved.tracked_manifest,
      Some("/w/rust-template.json".to_string())
    );
  }

  #[test]
  fn the_manifest_alone_supplies_the_name() {
    let found = Lookup::Named {
      manifest: PathBuf::from("/w/rust-template.json"),
      member: "foo".to_string(),
      app_name: "foo-app".to_string(),
    };
    let resolved = resolution(None, found).unwrap();
    assert_eq!(resolved.app_name, "foo-app");
    assert!(resolved.tracked_manifest.is_some());
  }

  #[test]
  fn neither_source_names_the_manifest_entry_to_add() {
    let found = Lookup::Unnamed {
      manifest: PathBuf::from("/w/rust-template.json"),
      member: "foo".to_string(),
    };
    let error = resolution(None, found).unwrap_err().to_string();
    assert!(error.contains("no cli or server entry"), "{error}");
  }

  #[test]
  fn no_manifest_and_no_attribute_names_the_attribute() {
    let found = Lookup::Absent {
      dir: PathBuf::from("/elsewhere/foo"),
    };
    let error = resolution(None, found).unwrap_err().to_string();
    assert!(error.contains("app_name"), "{error}");
  }

  #[test]
  fn env_name_spells_the_prefixed_variable() {
    let found = Lookup::Named {
      manifest: PathBuf::from("/w/rust-template.json"),
      member: "server".to_string(),
      app_name: "My-App-Server".to_string(),
    };
    let expansion = env_name_block(&literal("oidc_issuer"), found)
      .unwrap()
      .to_string();
    assert!(expansion.contains("\"my_app_server_oidc_issuer\""), "{expansion}");
    assert!(expansion.contains("include_str !"), "{expansion}");
  }

  #[test]
  fn env_name_without_an_entry_is_refused() {
    let found = Lookup::Unnamed {
      manifest: PathBuf::from("/w/rust-template.json"),
      member: "server".to_string(),
    };
    let error = env_name_block(&literal("oidc_issuer"), found)
      .unwrap_err()
      .to_string();
    assert!(error.contains("cli or server entry"), "{error}");
  }

  #[test]
  fn env_prefix_lowercases_and_underscores() {
    assert_eq!(env_prefix("Example-Server"), "example_server");
  }
}
