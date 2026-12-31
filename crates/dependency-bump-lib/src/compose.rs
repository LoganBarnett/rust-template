//! Changelog entry composition: pure text assembly, kept separate from the
//! subprocess that inserts it so the wording is unit-testable.

use crate::audit::Advisories;
use crate::lockfile::Bump;
use std::fmt;

/// The changelog heading a bump files under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heading {
  Security,
  Maintenance,
}

impl fmt::Display for Heading {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(match self {
      Heading::Security => "Security",
      Heading::Maintenance => "Maintenance",
    })
  }
}

/// One composed changelog entry for a bump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
  pub heading: Heading,
  pub body: String,
}

/// One landed bump with its composed changelog entry.
#[derive(Debug, Clone)]
pub struct AppliedBump {
  pub name: String,
  pub from: String,
  pub to: String,
  pub entry: Entry,
}

impl AppliedBump {
  pub fn new(bump: &Bump, entry: Entry) -> Self {
    Self {
      name: bump.name.clone(),
      from: bump.from.clone(),
      to: bump.to.clone(),
      entry,
    }
  }
}

/// Composes the entry for a bump: Security with the advisory ids appended
/// when the pre-update lockfile carried an advisory against the package,
/// Maintenance otherwise.
pub fn entry(advisories: &Advisories, bump: &Bump) -> Entry {
  advisories.get(&bump.name).map_or_else(
    || maintenance_entry(bump),
    |ids| Entry {
      heading: Heading::Security,
      body: format!(
        "Bump {} from {} to {} ({})",
        bump.name,
        bump.from,
        bump.to,
        ids.join(", ")
      ),
    },
  )
}

/// Composes the entry for a bump that clears no advisory.  A flake input
/// always files here, since no advisory database covers one.
pub fn maintenance_entry(bump: &Bump) -> Entry {
  Entry {
    heading: Heading::Maintenance,
    body: format!("Bump {} from {} to {}", bump.name, bump.from, bump.to),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn bump() -> Bump {
    Bump {
      name: "time".to_string(),
      from: "0.3.20".to_string(),
      to: "0.3.36".to_string(),
    }
  }

  #[test]
  fn a_plain_bump_files_under_maintenance() {
    let composed = entry(&Advisories::new(), &bump());
    assert_eq!(composed.heading, Heading::Maintenance);
    assert_eq!(composed.body, "Bump time from 0.3.20 to 0.3.36");
  }

  #[test]
  fn an_advisory_hit_files_under_security_with_the_ids() {
    let advisories = Advisories::from([(
      "time".to_string(),
      vec!["RUSTSEC-2020-0071".to_string()],
    )]);
    let composed = entry(&advisories, &bump());
    assert_eq!(composed.heading, Heading::Security);
    assert_eq!(
      composed.body,
      "Bump time from 0.3.20 to 0.3.36 (RUSTSEC-2020-0071)"
    );
  }
}
