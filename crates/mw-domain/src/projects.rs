//! Project aggregate: a named collection of assets. Phase 1 keeps this
//! minimal — no status/archived flags, no paths on the project row. The
//! project's folder is a separate [`ProjectRoot`] (exactly one per project).

use mw_common::{DateTime, Error, Id, Result};

/// A user-facing project grouping assets. Deliberately dumb: identity,
/// name, description and timestamps only.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub id: Id,
    /// Required, non-blank. Duplicate names are allowed (no uniqueness).
    pub name: String,
    /// Optional free-form description.
    pub description: Option<String>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

/// Validated input for creating a project.
#[derive(Debug, Clone)]
pub struct NewProject {
    pub name: String,
    pub description: Option<String>,
}

/// The single folder a project points at (one project, one root).
///
/// No volume/fs-id/relative-path columns in phase 1 — those belong to the
/// future relocation (0008) work.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectRoot {
    pub id: Id,
    pub project_id: Id,
    /// Filesystem path of the project folder, normalized before storage.
    pub path: String,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

/// Validated input for a project's root folder.
#[derive(Debug, Clone)]
pub struct NewProjectRoot {
    pub project_id: Id,
    pub path: String,
}

impl Project {
    /// Build a fresh project from validated input.
    pub fn new(input: NewProject) -> Result<Self> {
        Self::validate_name(&input.name)?;
        let now = DateTime::now();
        Ok(Self {
            id: Id::new(),
            name: input.name.trim().to_string(),
            description: input
                .description
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty()),
            created_at: now,
            updated_at: now,
        })
    }

    /// Business rule: name must be non-blank (after trimming).
    pub fn validate_name(name: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Err(Error::InvalidParam {
                message: "project name must not be empty".into(),
            });
        }
        Ok(())
    }
}

impl ProjectRoot {
    /// Build a fresh root from validated input.
    pub fn new(input: NewProjectRoot) -> Result<Self> {
        Self::validate_path(&input.path)?;
        let now = DateTime::now();
        Ok(Self {
            id: Id::new(),
            project_id: input.project_id,
            path: input.path,
            created_at: now,
            updated_at: now,
        })
    }

    /// Business rule: a root needs a non-blank path.
    pub fn validate_path(path: &str) -> Result<()> {
        if path.trim().is_empty() {
            return Err(Error::InvalidParam {
                message: "project root path must not be empty".into(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_new_trims_and_rejects_blank_name() {
        assert!(
            Project::new(NewProject {
                name: "   ".into(),
                description: None,
            })
            .is_err()
        );
        let p = Project::new(NewProject {
            name: "  Trip  ".into(),
            description: Some(" 2026 ".into()),
        })
        .unwrap();
        assert_eq!(p.name, "Trip");
        assert_eq!(p.description.as_deref(), Some("2026"));
    }

    #[test]
    fn blank_description_becomes_none() {
        let p = Project::new(NewProject {
            name: "x".into(),
            description: Some("   ".into()),
        })
        .unwrap();
        assert!(p.description.is_none());
    }

    #[test]
    fn root_rejects_blank_path() {
        assert!(
            ProjectRoot::new(NewProjectRoot {
                project_id: Id::new(),
                path: " ".into(),
            })
            .is_err()
        );
        let r = ProjectRoot::new(NewProjectRoot {
            project_id: Id::new(),
            path: "/tmp/project".into(),
        })
        .unwrap();
        assert_eq!(r.path, "/tmp/project");
    }
}
