//! Host-authored presentation identity. Provider success is not consumer completion.
use super::model::PackageGeneration;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Accepting,
    Running,
    Recovering,
    NeedsAttention,
    Completed,
    Error,
    Cancelled,
    Discarded,
}
impl JobState {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Error | Self::Cancelled | Self::Discarded
        )
    }

    /// The row's state text (`jobStateLabel`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Accepting => "Preparing",
            Self::Running => "Generating",
            Self::Recovering | Self::NeedsAttention => "Recovering original operation",
            Self::Completed => "Complete",
            Self::Error => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Discarded => "Discarded",
        }
    }

    /// Whether Cancel is offered (`accepting`, `running`, `recovering`).
    pub fn cancellable(self) -> bool {
        matches!(self, Self::Accepting | Self::Running | Self::Recovering)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JobRecord {
    pub job_key: String,
    pub owner: PackageGeneration,
    /// Host-authorized preparation ownership transfers; never consumer-authored.
    #[serde(default)]
    pub ownership_epoch: u64,
    pub operation_id: String,
    pub job_id: u64,
    pub kind: String,
    pub label: String,
    /// Opaque timing cohort, pinned by the first prepared consumer receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_key: Option<String>,
    /// A per-model estimate calculated from the consumer's durable run history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_estimate_ms: Option<u64>,
    pub origin_window: String,
    pub revision: u64,
    #[serde(default)]
    pub source_revision: u64,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    /// When the row first became retained (terminal or parked). Unlike
    /// `updated_at_ms` it never moves afterwards, so it is the end of the
    /// job's duration. Absent on rows settled before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at_ms: Option<u64>,
    pub state: JobState,
    pub phase: Option<String>,
    pub output_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cost"
    )]
    pub cost: Option<JobCost>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reveal"
    )]
    pub reveal: Option<JobReveal>,
    pub run_id: Option<i64>,
    pub error: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JobSnapshot {
    pub watermark: u64,
    pub jobs: Vec<JobRecord>,
}

#[derive(Default)]
pub struct JobPresentation {
    pub cost: Option<JobCost>,
    pub reveal: Option<JobReveal>,
    pub model_estimate_ms: Option<u64>,
}

pub fn valid_model_estimate_ms(value: u64) -> bool {
    (1_000..=3_600_000).contains(&value)
}

/// Optional job metadata is untrusted: discard it without losing the job.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JobCost {
    pub amount: String,
    pub currency: String,
    pub estimated: bool,
    pub source: String,
}
impl JobCost {
    pub fn valid(&self) -> bool {
        let mut parts = self.amount.split('.');
        let whole = parts.next().unwrap_or("");
        let fraction = parts.next();
        !whole.is_empty()
            && whole.bytes().all(|b| b.is_ascii_digit())
            && fraction.is_none_or(|s| {
                !s.is_empty() && s.len() <= 6 && s.bytes().all(|b| b.is_ascii_digit())
            })
            && parts.next().is_none()
            && self.currency.len() == 3
            && self.currency.bytes().all(|b| b.is_ascii_uppercase())
            && !self.source.is_empty()
            && self.source.chars().count() <= 64
            && !self.source.chars().any(char::is_control)
    }

    /// Exact decimal display ("US$0.08", "≈<US$0.01"); empty if invalid or
    /// wider than 12 whole digits.
    pub fn format(&self) -> String {
        if !self.valid() {
            return String::new();
        }
        let (whole, fraction) = self.amount.split_once('.').unwrap_or((&self.amount, ""));
        if whole.len() > 12 {
            return String::new();
        }
        let micros: u128 = whole.parse::<u128>().unwrap_or(0) * 1_000_000
            + format!("{fraction:0<6}").parse::<u128>().unwrap_or(0);
        let prefix = if self.estimated { "≈" } else { "" };
        let symbol = if self.currency == "USD" {
            "US$".to_string()
        } else {
            format!("{} ", self.currency)
        };
        if self.currency == "USD" && micros > 0 && micros < 10_000 {
            return format!("{prefix}<{symbol}0.01");
        }
        let cents = (micros + 5_000) / 10_000;
        format!("{prefix}{symbol}{}.{:02}", cents / 100, cents % 100)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum JobReveal {
    File {
        path: String,
    },
    View {
        view_id: String,
        directory: String,
        target_id: String,
    },
}
impl JobReveal {
    pub fn valid(&self) -> bool {
        let text =
            |s: &str, max| !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control);
        match self {
            Self::File { path } => text(path, 4096),
            Self::View {
                view_id,
                directory,
                target_id,
            } => {
                text(directory, 4096)
                    && text(target_id, 128)
                    && !view_id.is_empty()
                    && view_id.len() <= 128
                    && view_id.as_bytes()[0].is_ascii_alphanumeric()
                    && view_id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            }
        }
    }
}
pub fn cost(value: &serde_json::Value) -> Option<JobCost> {
    serde_json::from_value::<JobCost>(value.clone())
        .ok()
        .filter(JobCost::valid)
}
pub fn reveal(value: &serde_json::Value) -> Option<JobReveal> {
    serde_json::from_value::<JobReveal>(value.clone())
        .ok()
        .filter(JobReveal::valid)
}
fn deserialize_cost<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<JobCost>, D::Error> {
    Ok(cost(&serde_json::Value::deserialize(d)?))
}
fn deserialize_reveal<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<JobReveal>, D::Error> {
    Ok(reveal(&serde_json::Value::deserialize(d)?))
}
