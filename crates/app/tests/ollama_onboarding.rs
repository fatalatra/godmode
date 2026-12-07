use godmode_api::{
    CreateTaskCommand, OpenProjectCommand, ProviderDiscoveryDetail, ProviderInventoryQuery,
    ProviderSelectionCommand, StartTurnCommand, UsageQuery,
};
use godmode_app::{provider_registry_with_ollama, GodmodeApp};
use godmode_types::{CostStatus, ProviderHealthStatus, TurnStatus};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

#[derive(Clone)]
struct Route {
    method: &'static str,
    path: &'static str,
    status: u16,
    body: String,
}

struct TestServer {
    base_url: String,
    shutdown: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<String>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn start_server(routes: Vec<Route>) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = Arc::new(AtomicBool::new(false));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let thread_shutdown = shutdown.clone();
    let thread_requests = requests.clone();
    let handle = thread::spawn(move || {
        while !thread_shutdown.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream
                        .set_read_timeout(Some(Duration::from_millis(500)))
                        .unwrap();
                    let mut request_bytes = Vec::new();
                    let mut buffer = [0u8; 8192];
                    let mut header_end = None;
                    for _ in 0..8 {
                        match stream.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(count) => {
                                request_bytes.extend_from_slice(&buffer[..count]);
                                header_end = request_bytes
                                    .windows(4)
                                    .position(|window| window == b"\r\n\r\n")
                                    .map(|position| position + 4);
                                if header_end.is_some() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let Some(header_end) = header_end else {
                        continue;
                    };
                    let header_text =
                        String::from_utf8_lossy(&request_bytes[..header_end]).to_string();
                    let first_line = header_text.lines().next().unwrap_or("").to_string();
                    let content_length = header_text
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            (name.eq_ignore_ascii_case("content-length"))
                                .then(|| value.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    while request_bytes.len() < header_end + content_length {
                        match stream.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(count) => request_bytes.extend_from_slice(&buffer[..count]),
                            Err(_) => break,
                        }
                    }
                    thread_requests.lock().unwrap().push(first_line.clone());
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("").split('?').next().unwrap_or("");
                    let route = routes
                        .iter()
                        .find(|route| route.method == method && route.path == path);
                    let (status, body) = route
                        .map(|route| (route.status, route.body.as_str()))
                        .unwrap_or((404, "{\"error\":\"not found\"}"));
                    let reason = if status == 200 { "OK" } else { "Status" };
                    write!(
                        stream,
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .unwrap();
                    stream.flush().unwrap();
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
    });
    TestServer {
        base_url: format!("http://{addr}"),
        shutdown,
        requests,
        handle: Some(handle),
    }
}

fn tags_body() -> String {
    "{\"models\":[{\"name\":\"test:latest\",\"model\":\"test:latest\",\"size\":1234,\"modified_at\":\"2026-11-26T00:00:00Z\",\"capabilities\":[\"tools\"],\"details\":{\"parameter_size\":\"1B\"}}]}".to_string()
}

fn ndjson_body() -> String {
    concat!(
        "{\"model\":\"test:latest\",\"message\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"done\":false}\n",
        "{\"model\":\"test:latest\",\"message\":{\"role\":\"assistant\",\"content\":\"lo\"},\"done\":false}\n",
        "{\"model\":\"test:latest\",\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":9,\"eval_count\":3}\n",
    )
    .to_string()
}

fn ollama_server(tags: String) -> TestServer {
    start_server(vec![
        Route {
            method: "GET",
            path: "/api/tags",
            status: 200,
            body: tags,
        },
        Route {
            method: "POST",
            path: "/api/chat",
            status: 200,
            body: ndjson_body(),
        },
    ])
}

fn unused_loopback_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    url
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn fixture() -> (TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = TempDir::new().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir(&project).unwrap();
    git(&project, &["init", "-b", "main"]);
    git(
        &project,
        &["config", "user.email", "godmode-test@example.invalid"],
    );
    git(&project, &["config", "user.name", "godmode-test"]);
    std::fs::write(project.join("README.md"), "# fixture\n").unwrap();
    git(&project, &["add", "README.md"]);
    git(&project, &["commit", "-m", "initial"]);
    let db = temp.path().join("godmode.db");
    let evidence = temp.path().join("evidence");
    (temp, project, db, evidence)
}

fn app_for(base_url: &str, db: &Path, evidence: &Path) -> GodmodeApp {
    GodmodeApp::open(
        db,
        evidence,
        provider_registry_with_ollama(Some(base_url), false),
    )
    .unwrap()
}

async fn project_and_task(app: &GodmodeApp, project: &Path) -> (String, String) {
    let snapshot = app
        .open_project(OpenProjectCommand::current_or_explicit(
            Some(project.to_string_lossy().into_owned()),
            Some("ollama fixture".to_string()),
        ))
        .unwrap();
    let project_id = snapshot.project.id.to_string();
    let task = app
        .create_task(CreateTaskCommand::new(
            project_id.clone(),
            "ollama onboarding task",
            "prove real adapter routing",
        ))
        .unwrap();
    (project_id, task.task.id)
}

fn ollama_entry(
    inventory: &godmode_api::ProviderInventorySnapshot,
) -> &godmode_api::ProviderInventoryEntry {
    inventory
        .entries
        .iter()
        .find(|entry| entry.provider_id == "ollama")
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ollama_discovery_selection_persists_and_turn_routes_to_real_adapter() {
    let server = ollama_server(tags_body());
    let (_temp, project, db, evidence_root) = fixture();
    let app = app_for(&server.base_url, &db, &evidence_root);
    let (project_id, task_id) = project_and_task(&app, &project).await;

    let inventory = app
        .provider_inventory(ProviderInventoryQuery::for_project(project_id.clone()))
        .await
        .unwrap();
    let entry = ollama_entry(&inventory);
    assert_eq!(entry.health.status, ProviderHealthStatus::Healthy);
    assert_eq!(entry.discovery_detail, ProviderDiscoveryDetail::ModelsReady);
    assert_eq!(entry.models.len(), 1);
    assert_eq!(
        entry.models[0].source,
        godmode_providers::ModelInfoSource::LiveApi
    );

    let selected = app
        .select_provider_model(ProviderSelectionCommand::new(
            project_id.clone(),
            "ollama",
            "test:latest",
        ))
        .await
        .unwrap();
    assert_eq!(selected.selection.as_ref().unwrap().model_id, "test:latest");
    drop(app);

    // Reopen against the same durable DB while the server is still live. The
    // selection hydrates from project settings, while readiness is freshly probed.
    let reopened = app_for(&server.base_url, &db, &evidence_root);
    let hydrated = reopened
        .provider_inventory(ProviderInventoryQuery::for_project(project_id.clone()))
        .await
        .unwrap();
    assert_eq!(hydrated.selection.as_ref().unwrap().provider_id, "ollama");
    let entry = ollama_entry(&hydrated);
    assert_eq!(entry.selected_model_id.as_deref(), Some("test:latest"));
    assert_eq!(entry.discovery_detail, ProviderDiscoveryDetail::ModelsReady);

    let mut command = StartTurnCommand::mock(task_id.clone(), "reply through the real adapter");
    command.provider_id = "ollama".to_string();
    command.model_id = "test:latest".to_string();
    command.preflight_estimate_micro_usd = 0;
    let outcome = reopened.run_turn_and_wait(command).await.unwrap();
    assert_eq!(outcome, godmode_orchestrator::LifecycleOutcome::Completed);

    let requests = server.requests.lock().unwrap().clone();
    assert!(requests.iter().any(|line| line == "GET /api/tags HTTP/1.1"));
    assert!(requests
        .iter()
        .any(|line| line == "POST /api/chat HTTP/1.1"));

    let turn = reopened
        .store()
        .list_turns(&godmode_types::TaskId::from_string(task_id))
        .unwrap()[0]
        .clone();
    assert_eq!(turn.status, TurnStatus::Completed);
    let usage = reopened
        .list_usage(UsageQuery::for_project(project_id))
        .unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].provider, "ollama");
    assert_eq!(usage[0].cost_micro_usd, Some(0));
    assert_eq!(usage[0].cost_status, CostStatus::Reported);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unreachable_endpoint_is_offline_with_exact_actionable_detail() {
    let endpoint = unused_loopback_url();
    let (_temp, project, db, evidence_root) = fixture();
    let app = app_for(&endpoint, &db, &evidence_root);
    let snapshot = app
        .open_project(OpenProjectCommand::current_or_explicit(
            Some(project.to_string_lossy().into_owned()),
            Some("offline fixture".to_string()),
        ))
        .unwrap();
    let inventory = app
        .provider_inventory(ProviderInventoryQuery::for_project(
            snapshot.project.id.to_string(),
        ))
        .await
        .unwrap();
    let entry = ollama_entry(&inventory);
    assert_eq!(entry.health.status, ProviderHealthStatus::Offline);
    assert_eq!(
        entry.discovery_detail,
        ProviderDiscoveryDetail::EndpointUnreachable
    );
    assert!(entry.models.is_empty());
    assert!(entry
        .health
        .remediation
        .as_ref()
        .unwrap()
        .iter()
        .any(|item| item.contains("install or start Ollama")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reachable_endpoint_with_no_models_is_distinct_and_not_selectable() {
    let server = ollama_server("{\"models\":[]}".to_string());
    let (_temp, project, db, evidence_root) = fixture();
    let app = app_for(&server.base_url, &db, &evidence_root);
    let snapshot = app
        .open_project(OpenProjectCommand::current_or_explicit(
            Some(project.to_string_lossy().into_owned()),
            Some("empty fixture".to_string()),
        ))
        .unwrap();
    let project_id = snapshot.project.id.to_string();
    let inventory = app
        .provider_inventory(ProviderInventoryQuery::for_project(project_id.clone()))
        .await
        .unwrap();
    let entry = ollama_entry(&inventory);
    assert_eq!(entry.health.status, ProviderHealthStatus::Degraded);
    assert_eq!(
        entry.discovery_detail,
        ProviderDiscoveryDetail::NoUsableModels
    );
    assert!(entry.models.is_empty());
    let error = app
        .select_provider_model(ProviderSelectionCommand::new(
            project_id,
            "ollama",
            "test:latest",
        ))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("no usable models"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_hydrates_selection_but_reprobes_stale_readiness() {
    let server = ollama_server(tags_body());
    let endpoint = server.base_url.clone();
    let (_temp, project, db, evidence_root) = fixture();
    let app = app_for(&endpoint, &db, &evidence_root);
    let snapshot = app
        .open_project(OpenProjectCommand::current_or_explicit(
            Some(project.to_string_lossy().into_owned()),
            Some("stale readiness fixture".to_string()),
        ))
        .unwrap();
    let project_id = snapshot.project.id.to_string();
    app.select_provider_model(ProviderSelectionCommand::new(
        project_id.clone(),
        "ollama",
        "test:latest",
    ))
    .await
    .unwrap();
    drop(app);
    drop(server);

    let reopened = app_for(&endpoint, &db, &evidence_root);
    let inventory = reopened
        .provider_inventory(ProviderInventoryQuery::for_project(project_id))
        .await
        .unwrap();
    assert_eq!(
        inventory.selection.as_ref().unwrap().model_id,
        "test:latest"
    );
    let entry = ollama_entry(&inventory);
    assert_eq!(entry.selected_model_id.as_deref(), Some("test:latest"));
    assert_eq!(entry.health.status, ProviderHealthStatus::Offline);
    assert_eq!(
        entry.discovery_detail,
        ProviderDiscoveryDetail::EndpointUnreachable
    );
    assert!(entry.models.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn error_discovery_response_is_distinct_and_does_not_panic() {
    let server = start_server(vec![Route {
        method: "GET",
        path: "/api/tags",
        status: 500,
        body: "{\"error\":\"boom\"}".to_string(),
    }]);
    let (_temp, project, db, evidence_root) = fixture();
    let app = app_for(&server.base_url, &db, &evidence_root);
    let snapshot = app
        .open_project(OpenProjectCommand::current_or_explicit(
            Some(project.to_string_lossy().into_owned()),
            Some("error fixture".to_string()),
        ))
        .unwrap();
    let inventory = app
        .provider_inventory(ProviderInventoryQuery::for_project(
            snapshot.project.id.to_string(),
        ))
        .await
        .unwrap();
    let entry = ollama_entry(&inventory);
    assert_eq!(entry.health.status, ProviderHealthStatus::Degraded);
    assert_eq!(
        entry.discovery_detail,
        ProviderDiscoveryDetail::ErrorResponse
    );
    assert!(entry.models.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_discovery_is_honest_and_does_not_fall_back_to_fixtures() {
    let server = ollama_server("this is not json".to_string());
    let (_temp, project, db, evidence_root) = fixture();
    let app = app_for(&server.base_url, &db, &evidence_root);
    let (project_id, task_id) = project_and_task(&app, &project).await;
    let inventory = app
        .provider_inventory(ProviderInventoryQuery::for_project(project_id))
        .await
        .unwrap();
    let entry = ollama_entry(&inventory);
    assert_eq!(entry.health.status, ProviderHealthStatus::Degraded);
    assert_eq!(
        entry.discovery_detail,
        ProviderDiscoveryDetail::MalformedResponse
    );
    assert!(entry.models.is_empty());

    let mut command = StartTurnCommand::mock(task_id.clone(), "must not use mock fallback");
    command.provider_id = "ollama".to_string();
    command.model_id = "test:latest".to_string();
    command.preflight_estimate_micro_usd = 0;
    let error = app.run_turn_and_wait(command).await.unwrap_err();
    assert!(
        error.to_string().contains("protocol violation") || error.to_string().contains("Ollama")
    );
    let turn = app
        .store()
        .list_turns(&godmode_types::TaskId::from_string(task_id))
        .unwrap()[0]
        .clone();
    assert_eq!(turn.status, TurnStatus::Failed);
    let requests = server.requests.lock().unwrap().clone();
    assert!(requests
        .iter()
        .all(|line| line != "POST /api/chat HTTP/1.1"));
}
