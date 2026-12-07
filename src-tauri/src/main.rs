#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(clippy::result_large_err)]

use godmode_api::{
    CancelTurnCommand, CreateTaskCommand, EventsQuery, EvidenceReadQuery, OpenProjectCommand,
    ProviderInventoryQuery, ProviderInventorySnapshot, ProviderSelectionCommand, StartTurnCommand,
    TaskWorktreeQuery, UsageQuery,
};
use godmode_app::{default_provider_registry, GodmodeApp, DOMAIN_EVENT_TOPIC};
use godmode_core::TaskStatus;
use godmode_cost::{pricing_catalog, ModelPricing};
use godmode_providers::ModelDescriptor;
use godmode_store::{ProjectStateSnapshot, RecoveryReport, TurnRecord};
use godmode_types::{ErrorEnvelope, EventEnvelope, TaskWorkerStateSnapshot, UsageCostRecord};
use serde::Serialize;
use std::path::PathBuf;
use tauri::{Emitter, State};

#[derive(Serialize)]
struct BootstrapState {
    contract_version: u8,
    app_name: &'static str,
    task_statuses: Vec<TaskStatus>,
    models: Vec<ModelDescriptor>,
    pricing: Vec<ModelPricing>,
    startup_recovery: RecoveryReport,
}

fn command_error(error: godmode_app::AppError) -> ErrorEnvelope {
    error.into()
}

#[tauri::command]
fn bootstrap_state(app: State<'_, GodmodeApp>) -> BootstrapState {
    BootstrapState {
        contract_version: godmode_app::TYPE_CONTRACT_VERSION,
        app_name: "godmode",
        task_statuses: vec![
            TaskStatus::Draft,
            TaskStatus::Queued,
            TaskStatus::Provisioning,
            TaskStatus::Running,
            TaskStatus::Blocked,
            TaskStatus::ReviewPending,
            TaskStatus::ChangesRequested,
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ],
        models: app.provider_models(),
        pricing: pricing_catalog(),
        startup_recovery: app.startup_recovery(),
    }
}

#[tauri::command]
fn open_project(
    request: OpenProjectCommand,
    app: State<'_, GodmodeApp>,
) -> Result<ProjectStateSnapshot, ErrorEnvelope> {
    app.open_project(request).map_err(command_error)
}

#[tauri::command]
fn create_task(
    request: CreateTaskCommand,
    app: State<'_, GodmodeApp>,
) -> Result<TaskWorkerStateSnapshot, ErrorEnvelope> {
    app.create_task(request).map_err(command_error)
}

#[tauri::command]
async fn start_turn(
    request: StartTurnCommand,
    app: State<'_, GodmodeApp>,
) -> Result<TurnRecord, ErrorEnvelope> {
    app.start_turn(request).await.map_err(command_error)
}

#[tauri::command]
fn cancel_turn(
    request: CancelTurnCommand,
    app: State<'_, GodmodeApp>,
) -> Result<godmode_store::CancellationOutcome, ErrorEnvelope> {
    app.cancel_turn(request).map_err(command_error)
}

#[tauri::command]
fn get_project_snapshot(
    project_id: String,
    app: State<'_, GodmodeApp>,
) -> Result<ProjectStateSnapshot, ErrorEnvelope> {
    app.project_snapshot(&project_id).map_err(command_error)
}

#[tauri::command]
fn get_task_snapshot(
    task_id: String,
    app: State<'_, GodmodeApp>,
) -> Result<TaskWorkerStateSnapshot, ErrorEnvelope> {
    app.task_snapshot(&task_id).map_err(command_error)
}

#[tauri::command]
fn list_events(
    request: EventsQuery,
    app: State<'_, GodmodeApp>,
) -> Result<Vec<EventEnvelope>, ErrorEnvelope> {
    app.list_events(request).map_err(command_error)
}

#[tauri::command]
fn list_task_evidence(
    request: TaskWorktreeQuery,
    app: State<'_, GodmodeApp>,
) -> Result<Vec<godmode_types::EvidenceReference>, ErrorEnvelope> {
    app.list_task_evidence(request).map_err(command_error)
}

#[tauri::command]
fn list_usage(
    request: UsageQuery,
    app: State<'_, GodmodeApp>,
) -> Result<Vec<UsageCostRecord>, ErrorEnvelope> {
    app.list_usage(request).map_err(command_error)
}

#[tauri::command]
fn inspect_task_worktree(
    request: TaskWorktreeQuery,
    app: State<'_, GodmodeApp>,
) -> Result<Option<godmode_git::WorktreeInspection>, ErrorEnvelope> {
    app.inspect_task_worktree(request).map_err(command_error)
}

#[tauri::command]
fn read_evidence_text(
    request: EvidenceReadQuery,
    app: State<'_, GodmodeApp>,
) -> Result<String, ErrorEnvelope> {
    app.read_evidence_text(request).map_err(command_error)
}

#[tauri::command]
async fn provider_inventory(
    request: ProviderInventoryQuery,
    app: State<'_, GodmodeApp>,
) -> Result<ProviderInventorySnapshot, ErrorEnvelope> {
    app.provider_inventory(request).await.map_err(command_error)
}

#[tauri::command]
async fn select_provider_model(
    request: ProviderSelectionCommand,
    app: State<'_, GodmodeApp>,
) -> Result<ProviderInventorySnapshot, ErrorEnvelope> {
    app.select_provider_model(request)
        .await
        .map_err(command_error)
}

#[tauri::command]
fn startup_recovery(app: State<'_, GodmodeApp>) -> RecoveryReport {
    app.startup_recovery()
}

fn default_database_path() -> PathBuf {
    if let Some(path) = std::env::var_os("GODMODE_DB_PATH") {
        return PathBuf::from(path);
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".godmode").join("godmode.db");
    }
    PathBuf::from("godmode.db")
}

fn default_evidence_root() -> PathBuf {
    if let Some(path) = std::env::var_os("GODMODE_EVIDENCE_ROOT") {
        return PathBuf::from(path);
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".godmode").join("evidence");
    }
    PathBuf::from("godmode-evidence")
}

fn main() {
    let database_path = default_database_path();
    if let Some(parent) = database_path.parent() {
        std::fs::create_dir_all(parent).expect("create godmode database directory");
    }
    let app = GodmodeApp::open(
        database_path,
        default_evidence_root(),
        default_provider_registry(),
    )
    .expect("open composed godmode application");

    tauri::Builder::default()
        .manage(app.clone())
        .setup(move |tauri_app| {
            let handle = tauri_app.handle().clone();
            let event_app = app.clone();
            tauri::async_runtime::spawn(async move {
                let mut receiver = event_app.subscribe_events();
                loop {
                    match receiver.recv().await {
                        Ok(event) => {
                            if let Err(error) = handle.emit(DOMAIN_EVENT_TOPIC, event) {
                                eprintln!("failed to emit godmode domain event: {error}");
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                            eprintln!("godmode event receiver lagged; skipped {skipped} events");
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            tauri::async_runtime::spawn(async move {
                loop {
                    let _ = app.publish_new_events();
                    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap_state,
            open_project,
            create_task,
            start_turn,
            cancel_turn,
            get_project_snapshot,
            get_task_snapshot,
            list_events,
            list_usage,
            list_task_evidence,
            inspect_task_worktree,
            read_evidence_text,
            provider_inventory,
            select_provider_model,
            startup_recovery,
        ])
        .run(tauri::generate_context!())
        .expect("failed to run godmode desktop shell");
}
