use serde::{Deserialize, Deserializer, Serialize};

use super::common::IdeaStatus;
use super::common::ProjectStatus;
use super::projects::{ProjectDto, QuickCommand};

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IdeaDto {
    pub id: String,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub project_hint: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub project_name: Option<String>,
    pub source: String,
    pub source_device: Option<String>,
    pub remote_seq: Option<i64>,
    pub status: IdeaStatus,
    pub incubated_project_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ListIdeasQuery {
    pub q: Option<String>,
    pub tag: Option<String>,
    pub status: Option<IdeaStatus>,
    #[serde(default)]
    pub project_id: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreateIdeaRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub project_hint: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub auto_match_project: Option<bool>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub source_device: Option<String>,
    #[serde(default)]
    pub remote_seq: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateIdeaRequest {
    pub title: Option<String>,
    pub body: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    pub tags: Option<Vec<String>>,
    pub project_hint: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub project_id: Option<Option<String>>,
    #[serde(default)]
    pub auto_match_project: Option<bool>,
    pub status: Option<IdeaStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IncubateIdeaRequest {
    pub name: Option<String>,
    pub slug: Option<String>,
    pub description: Option<String>,
    pub initial_status: Option<ProjectStatus>,
    pub next_action: Option<String>,
    pub local_path: Option<String>,
    #[serde(default)]
    pub quick_commands: Vec<QuickCommand>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IncubateIdeaResponse {
    pub idea: IdeaDto,
    pub project: ProjectDto,
}
