use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    Incubating,
    InProgress,
    Paused,
    Completed,
    Archived,
}

impl ProjectStatus {
    pub const ALL: [Self; 5] = [
        Self::Incubating,
        Self::InProgress,
        Self::Paused,
        Self::Completed,
        Self::Archived,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Incubating => "incubating",
            Self::InProgress => "in_progress",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Archived => "archived",
        }
    }

    pub fn from_db_str(s: &str) -> Option<Self> {
        match s {
            "incubating" => Some(Self::Incubating),
            "in_progress" => Some(Self::InProgress),
            "paused" => Some(Self::Paused),
            "completed" => Some(Self::Completed),
            "archived" => Some(Self::Archived),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum IdeaStatus {
    Inbox,
    Incubated,
    Archived,
}

impl IdeaStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Incubated => "incubated",
            Self::Archived => "archived",
        }
    }

    pub fn from_db_str(s: &str) -> Option<Self> {
        match s {
            "inbox" => Some(Self::Inbox),
            "incubated" => Some(Self::Incubated),
            "archived" => Some(Self::Archived),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ClientSource {
    Antigravity,
    Codex,
    Cindy,
    T3,
    Claude,
    Manual,
}

impl ClientSource {
    pub const ALL: [Self; 6] = [
        Self::Antigravity,
        Self::Codex,
        Self::Cindy,
        Self::T3,
        Self::Claude,
        Self::Manual,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::Codex => "codex",
            Self::Cindy => "cindy",
            Self::T3 => "t3",
            Self::Claude => "claude",
            Self::Manual => "manual",
        }
    }

    pub fn from_db_str(s: &str) -> Option<Self> {
        match s {
            "antigravity" => Some(Self::Antigravity),
            "codex" => Some(Self::Codex),
            "cindy" => Some(Self::Cindy),
            "t3" => Some(Self::T3),
            "claude" => Some(Self::Claude),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum HubEvent {
    IdeaCreated {
        idea_id: String,
        title: String,
        source: String,
    },
    ProjectUpdated {
        project_id: String,
        slug: String,
        status: ProjectStatus,
    },
    ProjectDeleted {
        project_id: String,
    },
    HandoffCreated {
        handoff_id: String,
        project_id: String,
        client_source: ClientSource,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_label: Option<String>,
    },
    SyncCompleted {
        synced_targets: Vec<String>,
        drift_count: usize,
    },
    SessionIndexed {
        indexed_files: usize,
        indexed_messages: usize,
    },
    WatcherSynced {
        indexed_files: usize,
        updated_projects: usize,
        unimported_projects_count: usize,
        synced_at: String,
    },
    SessionReplyDetected {
        client: ClientSource,
        project_name: Option<String>,
        session_title: String,
        session_id: String,
        detected_at: String,
    },
    WorkflowUpdated {
        workflow_id: String,
        action: String,
    },
    RegistryUpdated {
        kind: String,
    },
    ThemeChanged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        theme_name: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub uptime_sec: u64,
    pub rss_bytes: u64,
}
