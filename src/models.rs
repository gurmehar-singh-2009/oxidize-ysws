use serde::{Deserialize, Serialize};

/// Lifecycle of a project. Only `Draft` and `Submitted` are reachable from the
/// player dashboard; the remaining states exist so a future reviewer system
/// can drop in without reshaping the data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    #[default]
    Draft,
    Submitted,
    NeedsChanges,
    Approved,
    Rejected,
}

impl ProjectStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ProjectStatus::Draft => "draft",
            ProjectStatus::Submitted => "submitted",
            ProjectStatus::NeedsChanges => "needs_changes",
            ProjectStatus::Approved => "approved",
            ProjectStatus::Rejected => "rejected",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ProjectStatus::Draft => "Draft",
            ProjectStatus::Submitted => "In review",
            ProjectStatus::NeedsChanges => "Changes requested",
            ProjectStatus::Approved => "Approved",
            ProjectStatus::Rejected => "Rejected",
        }
    }
}

/// What the player actually built. Kept in sync with the dropdown values in
/// Pixl's `apps/server/src/routes/projects.ts` (`PROJECT_TYPES`), minus the
/// hardware-only entries because this program is software only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectType {
    Web,
    Windows,
    Mac,
    Linux,
    CrossPlatform,
    Python,
    Android,
    Ios,
    #[default]
    Other,
}

impl ProjectType {
    pub const ALL: [ProjectType; 9] = [
        ProjectType::Web,
        ProjectType::Windows,
        ProjectType::Mac,
        ProjectType::Linux,
        ProjectType::CrossPlatform,
        ProjectType::Python,
        ProjectType::Android,
        ProjectType::Ios,
        ProjectType::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ProjectType::Web => "web",
            ProjectType::Windows => "windows",
            ProjectType::Mac => "mac",
            ProjectType::Linux => "linux",
            ProjectType::CrossPlatform => "cross_platform",
            ProjectType::Python => "python",
            ProjectType::Android => "android",
            ProjectType::Ios => "ios",
            ProjectType::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ProjectType::Web => "Web app",
            ProjectType::Windows => "Windows",
            ProjectType::Mac => "macOS",
            ProjectType::Linux => "Linux",
            ProjectType::CrossPlatform => "Cross-platform",
            ProjectType::Python => "Python",
            ProjectType::Android => "Android",
            ProjectType::Ios => "iOS",
            ProjectType::Other => "Something else",
        }
    }

    pub fn parse(value: &str) -> Option<ProjectType> {
        ProjectType::ALL
            .iter()
            .copied()
            .find(|t| t.as_str() == value)
    }
}

/// The editable fields of a project, as they arrive from a form. This is the
/// type both the browser and the server validate, so the client-side checks
/// are byte-for-byte the same rules the server enforces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectInput {
    pub name: String,
    pub description: String,
    pub repo_url: String,
    pub demo_url: String,
    pub image_url: String,
    pub project_type: ProjectType,
    pub is_game: bool,
    pub used_ai: bool,
    pub ai_notes: String,
    pub other_ysws: bool,
    pub other_ysws_notes: String,
    pub hackatime_projects: Vec<String>,
}

impl Default for ProjectInput {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            repo_url: String::new(),
            demo_url: String::new(),
            image_url: String::new(),
            project_type: ProjectType::Other,
            is_game: false,
            used_ai: false,
            ai_notes: String::new(),
            other_ysws: false,
            other_ysws_notes: String::new(),
            hackatime_projects: Vec::new(),
        }
    }
}

/// A stored project. `id`, `owner_id` and the timestamps are assigned by the
/// server; the rest is the validated `ProjectInput` plus lifecycle state.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub owner_id: String,
    pub name: String,
    pub description: String,
    pub repo_url: String,
    pub demo_url: String,
    pub image_url: String,
    pub project_type: ProjectType,
    pub is_game: bool,
    pub used_ai: bool,
    pub ai_notes: String,
    pub other_ysws: bool,
    pub other_ysws_notes: String,
    pub hackatime_projects: Vec<String>,
    pub status: ProjectStatus,
    pub eligibility_attested: bool,
    pub ship_note: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub submitted_at: Option<i64>,
}

impl Project {
    pub fn input(&self) -> ProjectInput {
        ProjectInput {
            name: self.name.clone(),
            description: self.description.clone(),
            repo_url: self.repo_url.clone(),
            demo_url: self.demo_url.clone(),
            image_url: self.image_url.clone(),
            project_type: self.project_type,
            is_game: self.is_game,
            used_ai: self.used_ai,
            ai_notes: self.ai_notes.clone(),
            other_ysws: self.other_ysws,
            other_ysws_notes: self.other_ysws_notes.clone(),
            hackatime_projects: self.hackatime_projects.clone(),
        }
    }
}

/// One failed check, tied to a form field so the UI can show it inline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub field: String,
    pub message: String,
}

impl ValidationIssue {
    pub fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

/// The signed-in person, as authenticated by Hack Club Auth.
///
/// `id` is the HCA OIDC subject (`ident!…`), not anything the client chooses.
/// It is the only owner key the store trusts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub slack_id: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    /// From the `verification_status` scope. `None` = claim not granted.
    #[serde(default)]
    pub verification_status: Option<String>,
    /// From the `verification_status` scope. `None` = claim not granted.
    #[serde(default)]
    pub ysws_eligible: Option<bool>,
}

/// The player's Hackatime connection state and tracked projects, sent to the
/// dashboard so it can show "Connect Hackatime" vs. verified hours.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HackatimeStatus {
    /// Whether the server has Hackatime OAuth credentials configured at all.
    pub configured: bool,
    /// Whether this player has stored a token.
    pub connected: bool,
    /// Total tracked hours across all their projects, to one decimal.
    pub total_hours: f64,
    #[serde(default)]
    pub projects: Vec<HackatimeProject>,
    #[serde(default)]
    pub error: Option<String>,
}

/// One Hackatime project the player can link to an Oxidize project.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HackatimeProject {
    pub name: String,
    pub seconds: i64,
}

impl HackatimeProject {
    /// Tracked time as hours, to one decimal.
    pub fn hours(&self) -> f64 {
        (self.seconds as f64 / 3600.0 * 10.0).round() / 10.0
    }
}

/// Result of a create/update/delete/submit call. Validation failures come
/// back as data (not a transport error) so the form can highlight fields.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SaveOutcome {
    pub ok: bool,
    pub project: Option<Project>,
    pub projects: Vec<Project>,
    pub issues: Vec<ValidationIssue>,
    pub error: Option<String>,
}

impl SaveOutcome {
    pub fn failure(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            project: None,
            projects: Vec::new(),
            issues: Vec::new(),
            error: Some(error.into()),
        }
    }

    pub fn invalid(issues: Vec<ValidationIssue>) -> Self {
        Self {
            ok: false,
            project: None,
            projects: Vec::new(),
            issues,
            error: None,
        }
    }
}

/// Format an epoch-millis timestamp as a UTC calendar date (YYYY-MM-DD).
/// Hand-rolled so we do not need a date crate on the WASM side.
pub fn format_date_ms(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    // Howard Hinnant's civil_from_days.
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_dates() {
        assert_eq!(format_date_ms(0), "1970-01-01");
        // 2026-12-06T00:00:00Z
        assert_eq!(format_date_ms(1_796_515_200_000), "2026-12-06");
        // 2027-01-01T00:00:00Z
        assert_eq!(format_date_ms(1_798_761_600_000), "2027-01-01");
    }

    #[test]
    fn project_types_round_trip() {
        for t in ProjectType::ALL {
            assert_eq!(ProjectType::parse(t.as_str()), Some(t));
        }
        assert_eq!(ProjectType::parse("hardware"), None);
        assert_eq!(ProjectType::parse("cad"), None);
    }
}
