pub mod git_ctx;
pub mod github;
pub mod health;
pub mod ideas;
pub mod intelligence;
pub mod mcp_http;
pub mod pipeline;
pub mod projects;
pub mod sessions;
pub mod settings;
pub mod sync_skills;
pub mod usage;

use axum::routing::{get, post};
use axum::Router;

use crate::error::ApiError;
use crate::state::AppState;

pub fn api_v1_router() -> Router<AppState> {
    Router::new()
        // Health & SSE
        .route("/health", get(health::health))
        .route("/events", get(health::events))
        // Ideas
        .route("/ideas", get(ideas::list_ideas).post(ideas::create_idea))
        .route(
            "/ideas/{id}",
            get(ideas::get_idea)
                .patch(ideas::update_idea)
                .delete(ideas::delete_idea),
        )
        .route("/ideas/{id}/incubate", post(ideas::incubate_idea))
        // Projects, Discovery, Import, Analytics, Review, Capsule & Open-Dir
        .route(
            "/projects",
            get(projects::list_projects).post(projects::create_project),
        )
        .route("/projects/discover", get(projects::discover_projects))
        .route("/projects/import", post(projects::import_projects))
        .route(
            "/projects/{id}",
            get(projects::get_project)
                .patch(projects::update_project)
                .delete(projects::delete_project),
        )
        .route("/projects/{id}/analytics", get(projects::project_analytics))
        .route("/analytics/global", get(projects::global_analytics))
        .route("/achievements/recent", get(projects::global_shipped_pulse))
        .route("/projects/{id}/progress", get(projects::project_progress))
        .route(
            "/projects/{id}/github/sync",
            post(github::sync_project_github),
        )
        .route("/github/status", get(github::get_status))
        .route("/github/auth-options", get(github::get_auth_options))
        .route("/github/oauth/start", post(github::start_oauth))
        .route(
            "/github/oauth/status/{flow_id}",
            get(github::get_oauth_status),
        )
        .route("/github/oauth/cancel/{flow_id}", post(github::cancel_oauth))
        .route("/github/connect-gh-cli", post(github::connect_gh_cli))
        .route(
            "/github/token",
            axum::routing::put(github::save_token).delete(github::clear_token),
        )
        .route("/github/repos", get(github::list_repos))
        .route("/github/auto-match", post(github::auto_match))
        .route(
            "/github/repos/{owner}/{repo}/pulls/{number}",
            get(github::get_pr_detail),
        )
        .route(
            "/github/repos/{owner}/{repo}/runner-token",
            post(github::create_runner_token),
        )
        .route(
            "/github/repos/{owner}/{repo}/actions/runs",
            get(github::list_actions_runs),
        )
        .route(
            "/github/repos/{owner}/{repo}/actions/dispatch",
            post(github::dispatch_actions_workflow),
        )
        .route(
            "/projects/{id}/milestones",
            get(projects::list_milestones).post(projects::create_milestone),
        )
        .route(
            "/projects/{id}/milestones/template",
            post(projects::apply_milestone_template),
        )
        .route(
            "/milestones/{id}",
            axum::routing::patch(projects::update_milestone).delete(projects::delete_milestone),
        )
        .route("/projects/{id}/review", get(projects::project_review))
        .route("/projects/{id}/changelog", post(projects::export_changelog))
        .route("/projects/{id}/capsule", get(projects::project_capsule))
        .route("/projects/{id}/open-dir", post(projects::open_dir))
        .route("/projects/{id}/context", get(projects::project_context))
        .route("/projects/{id}/handoffs", get(projects::project_handoffs))
        .route("/handoffs", post(projects::create_handoff))
        // Git & Context
        .route("/projects/{id}/git/status", get(git_ctx::git_status))
        .route("/projects/{id}/git/snapshot", post(git_ctx::git_snapshot))
        .route("/projects/{id}/git/wip", post(git_ctx::git_wip))
        .route(
            "/projects/{id}/git/wip-rollback",
            post(git_ctx::git_wip_rollback),
        )
        .route(
            "/projects/{id}/git/head-rollback",
            post(git_ctx::git_head_rollback),
        )
        .route(
            "/projects/{id}/context-health",
            get(git_ctx::context_health),
        )
        .route("/projects/{id}/slim", post(git_ctx::slim_context))
        .route("/projects/{id}/promote", post(git_ctx::promote_knowledge))
        // Skills Workbench, Live Instructions, Prompts, Rules, Sync & MCP Registration
        .route(
            "/skills/workbench",
            get(sync_skills::list_skills_workbench).post(sync_skills::upsert_skill_workbench),
        )
        .route(
            "/skills/workbench/batch-delete",
            post(sync_skills::batch_delete_skills_workbench),
        )
        .route(
            "/skills/workbench/{slug}/sync",
            post(sync_skills::sync_skill_workbench),
        )
        .route(
            "/skills/workbench/{slug}",
            get(sync_skills::get_skill_workbench_detail)
                .delete(sync_skills::delete_skill_workbench),
        )
        .route("/instructions", get(sync_skills::get_instructions))
        .route("/instructions/sync", post(sync_skills::sync_instructions))
        .route(
            "/instructions/{client}",
            axum::routing::put(sync_skills::update_instruction),
        )
        .route(
            "/skills/discover",
            get(sync_skills::discover_skills_get).post(sync_skills::discover_skills),
        )
        .route("/skills/import", post(sync_skills::import_skills))
        .route("/skills", get(sync_skills::list_skills))
        .route(
            "/prompts",
            get(sync_skills::list_prompts).post(sync_skills::create_prompt),
        )
        .route(
            "/prompts/{id}",
            axum::routing::patch(sync_skills::update_prompt).delete(sync_skills::delete_prompt),
        )
        .route(
            "/rules",
            get(sync_skills::get_rules).put(sync_skills::update_rules),
        )
        .route("/sync/preview", post(sync_skills::sync_preview))
        .route("/sync/apply", post(sync_skills::sync_apply))
        .route("/sync/rollback", post(sync_skills::sync_rollback))
        .route("/sync/watcher-status", get(sync_skills::get_watcher_status))
        .route("/sync/trigger", post(sync_skills::trigger_sync))
        .route("/sync/watcher", post(sync_skills::toggle_watcher))
        .route("/mcp/register", post(sync_skills::mcp_register))
        .route("/mcp/rollback", post(sync_skills::mcp_rollback))
        // Sessions & Memory Search
        .route("/sessions/index", post(sessions::index_sessions))
        .route("/sessions/search", get(sessions::search_sessions))
        .route("/sessions/export-zip", post(sessions::export_sessions_zip))
        .route("/sessions/{id}", get(sessions::get_session_detail))
        .route("/sessions/{id}/export", get(sessions::export_session_zip))
        .route("/memory/search", get(sessions::search_memory))
        // Settings & Relay Placeholder
        .route(
            "/settings",
            get(settings::get_settings).put(settings::update_settings),
        )
        .route("/relay/sync-now", post(settings::relay_sync_now))
        // Read-Only Usage & Token Statistics (R3)
        .route("/usage/summary", get(usage::get_usage_summary))
        // Internal MCP Bridge for wp-mcp
        .route(
            "/internal/mcp/capture_idea",
            post(mcp_http::internal_capture_idea),
        )
        .route(
            "/internal/mcp/get_project_context",
            post(mcp_http::internal_get_project_context),
        )
        .route(
            "/internal/mcp/handoff_update",
            post(mcp_http::internal_handoff_update),
        )
        .route(
            "/internal/mcp/search_memory",
            post(mcp_http::internal_search_memory),
        )
        .route(
            "/internal/mcp/get_workflow_brief",
            post(mcp_http::internal_get_workflow_brief),
        )
        .route(
            "/internal/mcp/pipeline_get_routing",
            post(mcp_http::internal_pipeline_get_routing),
        )
        .route(
            "/internal/mcp/pipeline_get_contract",
            post(mcp_http::internal_pipeline_get_contract),
        )
        .route(
            "/internal/mcp/pipeline_submit_evidence",
            post(mcp_http::internal_pipeline_submit_evidence),
        )
        .route(
            "/internal/mcp/pipeline_submit_review",
            post(mcp_http::internal_pipeline_submit_review),
        )
        .route(
            "/internal/mcp/pipeline_record_decision",
            post(mcp_http::internal_pipeline_record_decision),
        )
        // Multi-Client Model-Agnostic Delivery Pipeline
        .route("/pipeline/roles", get(pipeline::list_roles))
        .route("/pipeline/roles/preset", post(pipeline::apply_role_preset))
        .route(
            "/pipeline/roles/{role_key}",
            axum::routing::put(pipeline::update_role),
        )
        .route(
            "/pipeline/runs",
            get(pipeline::list_runs).post(pipeline::create_run),
        )
        .route(
            "/pipeline/runs/{id}",
            get(pipeline::get_run)
                .patch(pipeline::update_run)
                .delete(pipeline::delete_run),
        )
        .route("/pipeline/runs/{id}/slices", post(pipeline::create_slice))
        .route(
            "/pipeline/runs/{id}/audits",
            post(pipeline::submit_run_audit),
        )
        .route(
            "/pipeline/slices/{id}",
            axum::routing::patch(pipeline::update_slice).delete(pipeline::delete_slice),
        )
        .route(
            "/pipeline/slices/{id}/commit-plan",
            post(pipeline::commit_plan),
        )
        .route(
            "/pipeline/slices/{id}/design-decision",
            post(pipeline::record_design_decision),
        )
        .route(
            "/pipeline/slices/{id}/worktree",
            post(pipeline::create_worktree),
        )
        .route(
            "/pipeline/slices/{id}/evidence",
            post(pipeline::submit_evidence),
        )
        .route(
            "/pipeline/slices/{id}/reviews",
            post(pipeline::submit_slice_review),
        )
        .route(
            "/pipeline/slices/{id}/rework",
            post(pipeline::request_rework),
        )
        .route(
            "/pipeline/slices/{id}/merge-dry-run",
            get(pipeline::merge_dry_run),
        )
        .route(
            "/pipeline/slices/{id}/main-verify",
            post(pipeline::submit_main_verify),
        )
        .route(
            "/pipeline/slices/{id}/merge-archive",
            post(pipeline::merge_and_archive),
        )
        .route(
            "/pipeline/slices/{id}/revert",
            post(pipeline::revert_merged),
        )
        .route(
            "/pipeline/slices/{id}/candidate-sessions",
            get(pipeline::find_candidate_sessions),
        )
        .route(
            "/pipeline/reviews/{id}/triage",
            axum::routing::patch(pipeline::triage_review),
        )
        .route(
            "/pipeline/reviews/{id}/spawn-cleanup",
            post(pipeline::spawn_cleanup_slice),
        )
        .route(
            "/pipeline/guardrail-templates",
            get(pipeline::get_guardrail_template),
        )
        // Workflow Intelligence, Skill Reputation, Instructions Audit & Read-Only Advisor
        .route("/intelligence/habits", get(intelligence::get_habits))
        .route(
            "/intelligence/project-tags",
            get(intelligence::get_project_hover_tags),
        )
        .route(
            "/intelligence/experiences",
            get(intelligence::list_experiences).post(intelligence::create_experience),
        )
        .route(
            "/intelligence/experiences/{id}",
            axum::routing::patch(intelligence::patch_experience)
                .delete(intelligence::delete_experience),
        )
        .route(
            "/intelligence/work-modes",
            get(intelligence::list_work_modes).post(intelligence::upsert_work_mode),
        )
        .route(
            "/intelligence/work-modes/{id}/activate",
            post(intelligence::activate_work_mode),
        )
        .route(
            "/intelligence/work-modes/{id}",
            axum::routing::delete(intelligence::delete_work_mode),
        )
        .route(
            "/intelligence/sessions/{id}/feedback",
            axum::routing::put(intelligence::upsert_session_feedback),
        )
        .route(
            "/intelligence/sessions/resume-groups",
            get(intelligence::list_session_resume_groups),
        )
        .route(
            "/intelligence/skills/audit",
            get(intelligence::get_skills_audit),
        )
        .route(
            "/intelligence/skills/{slug}/refresh-reputation",
            post(intelligence::refresh_skill_reputation),
        )
        .route(
            "/intelligence/skills/{slug}/review",
            axum::routing::put(intelligence::upsert_skill_review),
        )
        .route(
            "/intelligence/skills/simulate-trigger",
            post(intelligence::simulate_skill_trigger),
        )
        .route(
            "/intelligence/instructions/audit",
            get(intelligence::get_instructions_audit),
        )
        .route(
            "/intelligence/snapshots",
            get(intelligence::list_snapshots).post(intelligence::create_snapshot),
        )
        .route(
            "/intelligence/snapshots/{id}/diff",
            get(intelligence::diff_snapshot),
        )
        .route("/intelligence/portfolio", get(intelligence::get_portfolio))
        .route(
            "/intelligence/projects/{id}/brief",
            get(intelligence::get_project_brief),
        )
        .route(
            "/intelligence/projects/{id}/worktrees",
            get(intelligence::get_project_worktrees),
        )
        .route(
            "/intelligence/projects/{id}/worktrees/open",
            post(intelligence::open_project_worktree),
        )
        .route(
            "/intelligence/projects/{id}/secret-scan",
            post(intelligence::secret_scan_project),
        )
        .route("/intelligence/sanitize", post(intelligence::sanitize_text))
        .route(
            "/intelligence/friction",
            get(intelligence::get_friction_report),
        )
        .route(
            "/intelligence/idea-radar",
            get(intelligence::get_idea_radar),
        )
        .route("/intelligence/snippets", get(intelligence::search_snippets))
        .route(
            "/intelligence/error-triage",
            post(intelligence::triage_error),
        )
        .route(
            "/intelligence/task-route",
            post(intelligence::recommend_task_route),
        )
        .route("/intelligence/retro", get(intelligence::get_weekly_retro))
        .route(
            "/intelligence/advisor/context",
            post(intelligence::build_advisor_context),
        )
        .route(
            "/intelligence/advisor/reports",
            get(intelligence::list_advisor_reports).post(intelligence::create_advisor_report),
        )
        .route(
            "/intelligence/advisor/reports/{id}",
            axum::routing::patch(intelligence::patch_advisor_report)
                .delete(intelligence::delete_advisor_report),
        )
        .route(
            "/intelligence/advisor/conversations",
            get(intelligence::list_advisor_conversations)
                .post(intelligence::create_advisor_conversation),
        )
        .route(
            "/intelligence/advisor/conversations/{id}",
            axum::routing::delete(intelligence::delete_advisor_conversation),
        )
        .route(
            "/intelligence/advisor/conversations/{id}/messages",
            get(intelligence::list_advisor_messages).post(intelligence::append_advisor_message),
        )
        .route("/system/dev-ports", get(intelligence::get_dev_ports))
        // Guard unknown /api/v1/* paths
        .fallback(api_not_found)
}

pub async fn api_not_found() -> ApiError {
    ApiError::not_found("API endpoint not found")
}
