use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationPolicy {
    All,
    Attention,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    PullOnly,
    PushOnly,
    #[default]
    TwoWay,
}

impl SyncMode {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::PullOnly => "Pull only",
            Self::PushOnly => "Push only",
            Self::TwoWay => "Two-way",
        }
    }

    #[must_use]
    pub const fn pulls(self) -> bool {
        matches!(self, Self::PullOnly | Self::TwoWay)
    }

    #[must_use]
    pub const fn pushes(self) -> bool {
        matches!(self, Self::PushOnly | Self::TwoWay)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncWeekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl SyncWeekday {
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Monday => "Mon",
            Self::Tuesday => "Tue",
            Self::Wednesday => "Wed",
            Self::Thursday => "Thu",
            Self::Friday => "Fri",
            Self::Saturday => "Sat",
            Self::Sunday => "Sun",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncWindow {
    pub days: Vec<SyncWeekday>,
    pub start_minute: u16,
    pub end_minute: u16,
}

impl SyncWindow {
    /// # Errors
    /// Rejects empty/duplicate weekdays, invalid clock values, and equal boundaries.
    pub fn validate(&self) -> Result<()> {
        super::validate_sync_window(Some(self))
    }
}
