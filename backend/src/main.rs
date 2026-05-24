use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc::{channel, Sender}};
use std::time::Duration;
use std::path::PathBuf;
use tokio::sync::oneshot;
use uuid::Uuid;
use axum::{
    routing::{post, get, delete, put},
    Router, Json, Extension,
    http::StatusCode,
    response::IntoResponse,
    extract::{Multipart, Path},
    http::HeaderMap,
};
use serde::{Deserialize, Serialize};
use tower_http::{cors::CorsLayer, services::ServeDir};
use sqlx::{SqlitePool, Row};

use isideload::{
    anisette::remote_v3::RemoteV3AnisetteProvider,
    auth::apple_account::AppleAccount,
    dev::{
        certificates::CertificatesApi,
        developer_session::DeveloperSession,
        devices::DevicesApi,
    },
    sideload::{sideloader::Sideloader, SideloaderBuilder, builder::MaxCertsBehavior},
    util::fs_storage::FsStorage,
};

#[derive(Clone)]
struct AppState {
    sessions: Arc<Mutex<HashMap<String, ActiveSession>>>,
    sideloaders: Arc<Mutex<HashMap<String, Arc<Mutex<Sideloader>>>>>,
    db: SqlitePool,
}

struct ActiveSession {
    tfa_sender: Sender<String>,
    result_receiver: oneshot::Receiver<Result<(LoginSuccessData, Sideloader), String>>,
}

enum LoginStep {
    TwoFactorRequired,
}

#[derive(Deserialize)]
struct LoginRequest {
    email: String,
    password: String,
}

#[derive(Serialize)]
struct LoginResponse {
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<LoginSuccessData>,
}

#[derive(Deserialize)]
struct TfaRequest {
    session_id: String,
    code: String,
}

#[derive(Serialize, Clone, Debug)]
struct LoginSuccessData {
    email: String,
    certificates: Vec<CertInfo>,
}

#[derive(Serialize, Clone, Debug)]
struct CertInfo {
    name: Option<String>,
    certificate_id: Option<String>,
    serial_number: Option<String>,
    machine_name: Option<String>,
    machine_id: Option<String>,
}

#[tokio::main]
async fn main() {
    // Create folders
    let _ = std::fs::create_dir_all("./public/icons");
    let _ = std::fs::create_dir_all("./public/signed");
    let _ = std::fs::create_dir_all("./uploads");
    let _ = std::fs::create_dir_all("./data");

    let pool = SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename("data/signer.db")
            .create_if_missing(true)
    )
    .await
    .expect("Failed to connect to SQLite database");

    // Run migrations
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run database migrations");

    // Create default user with ID 1 if not exists
    let default_exists = sqlx::query("SELECT 1 FROM users WHERE id = 1")
        .fetch_optional(&pool)
        .await
        .unwrap_or(None);
    if default_exists.is_none() {
        let dummy_hash = bcrypt::hash("default_password", bcrypt::DEFAULT_COST).unwrap();
        let _ = sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (1, 'default_user', ?)")
            .bind(dummy_hash)
            .execute(&pool)
            .await;
    }

    // Start cleanup worker
    start_cleanup_worker(pool.clone());

    // Initialize cryptography provider and error reporting
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("Failed to install rustls crypto provider");

    isideload::init().expect("Failed to initialize error reporting");

    let state = AppState {
        sessions: Arc::new(Mutex::new(HashMap::new())),
        sideloaders: Arc::new(Mutex::new(HashMap::new())),
        db: pool,
    };

    let app = Router::new()
        .route("/api/auth/apple/login", post(login_handler))
        .route("/api/auth/apple/2fa", post(tfa_handler))
        .route("/api/ipa/parse", post(ipa_parse_handler))
        .route("/api/ipa/sign", post(ipa_sign_handler))
        .route("/api/auth/register", post(register_handler))
        .route("/api/auth/login", post(login_user_handler))
        .route("/api/admin/apps", post(admin_create_app_handler))
        .route("/api/admin/apps/:id", put(admin_update_app_handler).delete(admin_delete_app_handler))
        .route("/api/apps", get(get_apps_handler))
        .route("/api/user/udids", post(create_udid_handler).get(get_udids_handler))
        .route("/api/user/udids/:id", delete(delete_udid_handler))
        .nest_service("/api/static", ServeDir::new("./public"))
        .layer(CorsLayer::permissive())
        .layer(Extension(state));

    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await.unwrap();
    println!("Backend server running on http://localhost:8080");
    axum::serve(listener, app).await.unwrap();
}

async fn login_handler(
    Extension(state): Extension<AppState>,
    Json(payload): Json<LoginRequest>,
) -> impl IntoResponse {
    let session_id = Uuid::new_v4().to_string();
    let (tfa_tx, tfa_rx) = channel::<String>();
    let (status_tx, status_rx) = oneshot::channel::<LoginStep>();
    let (result_tx, result_rx) = oneshot::channel::<Result<(LoginSuccessData, Sideloader), String>>();

    let email = payload.email.clone();
    let password = payload.password.clone();

    // Default local port from Giai đoạn 1 is 6969
    let anisette_url = "http://localhost:6969".to_string();

    let status_tx_mutex = Arc::new(Mutex::new(Some(status_tx)));

    tokio::task::spawn_blocking(move || {
        let rt = tokio::runtime::Handle::current();
        
        let login_future = async {
            let data_dir1 = PathBuf::from("./data");
            let storage1 = FsStorage::new(data_dir1);
            let data_dir2 = PathBuf::from("./data");
            let storage2 = FsStorage::new(data_dir2);

            let anisette_provider = match RemoteV3AnisetteProvider::default() {
                Ok(prov) => prov.set_serial_number("0".to_string())
                                .set_storage(Box::new(storage1))
                                .set_url(&anisette_url),
                Err(e) => return Err(format!("Anisette provider init failed: {:?}", e)),
            };

            let status_tx_clone = status_tx_mutex.clone();
            let tfa_closure = move || -> Option<String> {
                if let Ok(mut guard) = status_tx_clone.lock() {
                    if let Some(tx) = guard.take() {
                        let _ = tx.send(LoginStep::TwoFactorRequired);
                    }
                }
                
                match tfa_rx.recv_timeout(Duration::from_secs(120)) {
                    Ok(code) => Some(code.trim().to_string()),
                    Err(_) => None,
                }
            };

            let mut account = match AppleAccount::builder(&email.to_lowercase())
                .anisette_provider(anisette_provider)
                .login(&password, tfa_closure)
                .await 
            {
                Ok(acc) => acc,
                Err(e) => return Err(format!("Apple account login failed: {:?}", e)),
            };

            let dev_session = match DeveloperSession::from_account(&mut account).await {
                Ok(ds) => ds,
                Err(e) => return Err(format!("DeveloperSession init failed: {:?}", e)),
            };

            // Build Sideloader to perform dev portal api tasks (e.g. team & certificates fetch)
            let max_certs_callback = |_certs: &Vec<isideload::dev::certificates::DevelopmentCertificate>| -> Option<Vec<String>> {
                None
            };

            let mut sideloader = SideloaderBuilder::new(dev_session, email.to_lowercase())
                .machine_name("websigner".into())
                .storage(Box::new(storage2))
                .max_certs_behavior(MaxCertsBehavior::Prompt(Box::new(max_certs_callback)))
                .build();

            let team = match sideloader.get_team().await {
                Ok(t) => t,
                Err(e) => return Err(format!("Failed to get team: {:?}", e)),
            };

            let dev_session_ref = sideloader.get_dev_session();
            let certs = match dev_session_ref.list_all_development_certs(&team, None).await {
                Ok(c) => c,
                Err(e) => return Err(format!("Failed to list development certificates: {:?}", e)),
            };

            let cert_infos = certs.into_iter().map(|c| CertInfo {
                name: c.name,
                certificate_id: c.certificate_id,
                serial_number: c.serial_number,
                machine_name: c.machine_name,
                machine_id: c.machine_id,
            }).collect();

            let success_data = LoginSuccessData {
                email: email.to_lowercase(),
                certificates: cert_infos,
            };

            Ok((success_data, sideloader))
        };

        let res = rt.block_on(login_future);
        let _ = result_tx.send(res);
    });

    match status_rx.await {
        Ok(LoginStep::TwoFactorRequired) => {
            let active_session = ActiveSession {
                tfa_sender: tfa_tx,
                result_receiver: result_rx,
            };
            state.sessions.lock().unwrap().insert(session_id.clone(), active_session);

            (StatusCode::OK, Json(LoginResponse {
                status: "2fa_required".to_string(),
                session_id: Some(session_id),
                error: None,
                data: None,
            }))
        }
        Err(_) => {
            match result_rx.await {
                Ok(Ok((data, sideloader))) => {
                    state.sideloaders.lock().unwrap().insert(data.email.clone(), Arc::new(Mutex::new(sideloader)));

                    (StatusCode::OK, Json(LoginResponse {
                        status: "success".to_string(),
                        session_id: None,
                        error: None,
                        data: Some(data),
                    }))
                }
                Ok(Err(err_msg)) => {
                    (StatusCode::BAD_REQUEST, Json(LoginResponse {
                        status: "error".to_string(),
                        session_id: None,
                        error: Some(err_msg),
                        data: None,
                    }))
                }
                Err(_) => {
                    (StatusCode::INTERNAL_SERVER_ERROR, Json(LoginResponse {
                        status: "error".to_string(),
                        session_id: None,
                        error: Some("Login worker thread panicked".to_string()),
                        data: None,
                    }))
                }
            }
        }
    }
}

async fn tfa_handler(
    Extension(state): Extension<AppState>,
    Json(payload): Json<TfaRequest>,
) -> impl IntoResponse {
    let session = {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.remove(&payload.session_id)
    };

    let session = match session {
        Some(s) => s,
        None => return (StatusCode::NOT_FOUND, Json(LoginResponse {
            status: "error".to_string(),
            session_id: None,
            error: Some("Session not found or expired".to_string()),
            data: None,
        })),
    };

    if session.tfa_sender.send(payload.code).is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(LoginResponse {
            status: "error".to_string(),
            session_id: None,
            error: Some("Failed to send 2FA code to login worker".to_string()),
            data: None,
        }));
    }

    match session.result_receiver.await {
        Ok(Ok((data, sideloader))) => {
            state.sideloaders.lock().unwrap().insert(data.email.clone(), Arc::new(Mutex::new(sideloader)));

            (StatusCode::OK, Json(LoginResponse {
                status: "success".to_string(),
                session_id: None,
                error: None,
                data: Some(data),
            }))
        }
        Ok(Err(err_msg)) => {
            (StatusCode::BAD_REQUEST, Json(LoginResponse {
                status: "error".to_string(),
                session_id: None,
                error: Some(err_msg),
                data: None,
            }))
        }
        Err(_) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(LoginResponse {
                status: "error".to_string(),
                session_id: None,
                error: Some("Login worker dropped result channel after 2FA".to_string()),
                data: None,
            }))
        }
    }
}

#[derive(Serialize)]
struct IpaMetadata {
    bundle_id: String,
    app_name: String,
    version: String,
    icon_url: Option<String>,
    ipa_path: String,
}

fn parse_ipa_metadata(ipa_path: PathBuf) -> Result<IpaMetadata, String> {
    let app = isideload::sideload::application::Application::new(ipa_path.clone())
        .map_err(|e| format!("Failed to extract/parse app bundle: {:?}", e))?;
    
    let bundle_id = app.main_bundle_id()
        .map_err(|e| format!("Failed to get main bundle ID: {:?}", e))?;
    
    let app_name = app.main_app_name()
        .map_err(|e| format!("Failed to get main app name: {:?}", e))?;
    
    let version = app.bundle.app_info.get("CFBundleShortVersionString")
        .and_then(|v| v.as_string())
        .unwrap_or("1.0.0")
        .to_string();

    let icon_url = extract_app_icon(&app, &bundle_id);

    Ok(IpaMetadata {
        bundle_id,
        app_name,
        version,
        icon_url,
        ipa_path: ipa_path.to_string_lossy().to_string(),
    })
}

fn extract_app_icon(app: &isideload::sideload::application::Application, bundle_id: &str) -> Option<String> {
    let app_info = &app.bundle.app_info;
    let mut icon_names = Vec::new();

    let mut get_dict_icon_names = |dict_key: &str| {
        if let Some(cf_icons) = app_info.get(dict_key).and_then(|v| v.as_dictionary()) {
            if let Some(primary) = cf_icons.get("CFBundlePrimaryIcon").and_then(|v| v.as_dictionary()) {
                if let Some(files) = primary.get("CFBundleIconFiles").and_then(|v| v.as_array()) {
                    for file in files {
                        if let Some(name) = file.as_string() {
                            icon_names.push(name.to_string());
                        }
                    }
                }
            }
        }
    };

    get_dict_icon_names("CFBundleIcons");
    get_dict_icon_names("CFBundleIcons~ipad");

    if let Some(files) = app_info.get("CFBundleIconFiles").and_then(|v| v.as_array()) {
        for file in files {
            if let Some(name) = file.as_string() {
                icon_names.push(name.to_string());
            }
        }
    }

    if let Some(name) = app_info.get("CFBundleIconFile").and_then(|v| v.as_string()) {
        icon_names.push(name.to_string());
    }

    icon_names.push("AppIcon".to_string());
    icon_names.push("Icon".to_string());

    let icons_dir = PathBuf::from("./public/icons");
    let _ = std::fs::create_dir_all(&icons_dir);

    let bundle_dir = &app.bundle.bundle_dir;
    let mut best_icon_path = None;
    let mut max_size = 0;

    if let Ok(entries) = std::fs::read_dir(bundle_dir) {
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_file() {
                if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
                    let file_name_lower = file_name.to_lowercase();
                    if file_name_lower.ends_with(".png") {
                        for icon_name in &icon_names {
                            let prefix = icon_name.to_lowercase();
                            if file_name_lower.starts_with(&prefix) {
                                if let Ok(meta) = entry.metadata() {
                                    if meta.len() > max_size {
                                        max_size = meta.len();
                                        best_icon_path = Some(path.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if best_icon_path.is_none() {
        if let Ok(entries) = std::fs::read_dir(bundle_dir) {
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                if path.is_file() {
                    if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
                        let file_name_lower = file_name.to_lowercase();
                        if file_name_lower.ends_with(".png") && file_name_lower.contains("icon") {
                            if let Ok(meta) = entry.metadata() {
                                if meta.len() > max_size {
                                    max_size = meta.len();
                                    best_icon_path = Some(path.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(icon_path) = best_icon_path {
        let safe_bundle_id = bundle_id.replace(|c: char| !c.is_alphanumeric() && c != '.' && c != '-', "_");
        let dest_filename = format!("{}.png", safe_bundle_id);
        let dest_path = icons_dir.join(&dest_filename);
        if std::fs::copy(&icon_path, &dest_path).is_ok() {
            return Some(format!("/api/static/icons/{}", dest_filename));
        }
    }

    None
}

async fn ipa_parse_handler(
    Extension(_state): Extension<AppState>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    let mut ipa_data = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            match field.bytes().await {
                Ok(bytes) => {
                    ipa_data = Some(bytes);
                }
                Err(e) => {
                    return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
                        "status": "error",
                        "error": format!("Failed to read file bytes: {}", e)
                    })));
                }
            }
        }
    }

    let ipa_data = match ipa_data {
        Some(data) => data,
        None => {
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
                "status": "error",
                "error": "No file uploaded"
            })));
        }
    };

    let upload_id = Uuid::new_v4().to_string();
    let uploads_dir = PathBuf::from("./uploads");
    if let Err(e) = tokio::fs::create_dir_all(&uploads_dir).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": format!("Failed to create uploads directory: {}", e)
        })));
    }
    let ipa_path = uploads_dir.join(format!("{}.ipa", upload_id));
    if let Err(e) = tokio::fs::write(&ipa_path, &ipa_data).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": format!("Failed to write uploaded file: {}", e)
        })));
    }

    let ipa_path_clone = ipa_path.clone();
    let parse_res = tokio::task::spawn_blocking(move || {
        parse_ipa_metadata(ipa_path_clone)
    }).await;

    match parse_res {
        Ok(Ok(meta)) => {
            (StatusCode::OK, Json(serde_json::json!({
                "status": "success",
                "data": meta
            })))
        }
        Ok(Err(e)) => {
            let _ = std::fs::remove_file(&ipa_path);
            (StatusCode::BAD_REQUEST, Json(serde_json::json!({
                "status": "error",
                "error": format!("Failed to parse IPA: {}", e)
            })))
        }
        Err(_) => {
            let _ = std::fs::remove_file(&ipa_path);
            (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                "status": "error",
                "error": "Worker thread panicked during IPA parsing"
            })))
        }
    }
}

#[derive(Deserialize)]
struct SignRequest {
    email: String,
    udid: String,
    device_name: Option<String>,
    ipa_path: String,
}

async fn ipa_sign_handler(
    Extension(state): Extension<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SignRequest>,
) -> impl IntoResponse {
    let email = payload.email.to_lowercase();
    let udid = payload.udid.trim().to_string();
    let device_name = payload.device_name.unwrap_or_else(|| "iPhone".to_string());
    let ipa_path = PathBuf::from(&payload.ipa_path);

    if !ipa_path.exists() {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "status": "error",
            "error": format!("IPA file not found: {:?}", ipa_path)
        })));
    }

    let user_id = headers.get("X-User-Id")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(1);

    let db_pool = state.db.clone();

    let sideloader_arc = {
        let guard = state.sideloaders.lock().unwrap();
        match guard.get(&email) {
            Some(s) => s.clone(),
            None => {
                return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
                    "status": "error",
                    "error": format!("Apple ID {} is not logged in or session expired", email)
                })));
            }
        }
    };

    let sign_res = tokio::task::spawn_blocking(move || {
        let mut sideloader = sideloader_arc.lock().unwrap();
        let rt = tokio::runtime::Handle::current();
        
        let sign_future = async {
            let team = sideloader.get_team().await
                .map_err(|e| format!("Failed to get developer team: {:?}", e))?;
            
            println!("Registering device UDID {} for email {}", udid, email);
            sideloader.get_dev_session()
                .ensure_device_registered(&team, &device_name, &udid, None)
                .await
                .map_err(|e| format!("Failed to register device: {:?}", e))?;
            
            println!("Signing application at {:?}", ipa_path);
            let (signed_app_dir, special_app) = sideloader
                .sign_app(ipa_path, Some(team), false)
                .await
                .map_err(|e| format!("Failed to sign app: {:?}", e))?;
            
            println!("App signed successfully at {:?}", signed_app_dir);
            
            let signed_uuid = Uuid::new_v4().to_string();
            let signed_dir = PathBuf::from("./public/signed");
            std::fs::create_dir_all(&signed_dir)
                .map_err(|e| format!("Failed to create signed output directory: {}", e))?;
            
            let output_ipa_path = signed_dir.join(format!("{}.ipa", signed_uuid));
            let output_ipa_path_str = output_ipa_path.to_string_lossy().to_string();
            
            let payload_parent = signed_app_dir.parent()
                .and_then(|p| p.parent())
                .ok_or_else(|| "Invalid signed app path hierarchy".to_string())?;
            
            println!("Zipping payload from parent: {:?}", payload_parent);
            zip_dir(payload_parent, &output_ipa_path)?;
            
            let _ = std::fs::remove_dir_all(payload_parent);

            // Record in signing history db
            let db = db_pool.clone();
            let _ = sqlx::query("INSERT INTO signing_history (user_id, app_id, udid, signed_ipa_path) VALUES (?, NULL, ?, ?)")
                .bind(user_id)
                .bind(&udid)
                .bind(&output_ipa_path_str)
                .execute(&db)
                .await;

            Ok::<(String, Option<isideload::sideload::application::SpecialApp>), String>((signed_uuid, special_app))
        };
        
        rt.block_on(sign_future)
    }).await;

    match sign_res {
        Ok(Ok((signed_uuid, special_app))) => {
            (StatusCode::OK, Json(serde_json::json!({
                "status": "success",
                "data": {
                    "download_url": format!("/api/static/signed/{}.ipa", signed_uuid),
                    "special_app": special_app.map(|s| s.to_string()),
                    "filename": "signed.ipa"
                }
            })))
        }
        Ok(Err(e)) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                "status": "error",
                "error": e
            })))
        }
        Err(_) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                "status": "error",
                "error": "Signing worker thread panicked"
            })))
        }
    }
}

fn walk_dir_recursive(dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>, std::io::Error> {
    let mut result = Vec::new();
    let mut dirs_to_visit = vec![dir.to_path_buf()];
    
    while let Some(current_dir) = dirs_to_visit.pop() {
        for entry in std::fs::read_dir(&current_dir)? {
            let entry = entry?;
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path)?;
            if metadata.is_dir() {
                dirs_to_visit.push(path.clone());
                result.push(path);
            } else {
                result.push(path);
            }
        }
    }
    Ok(result)
}

fn zip_dir(src_parent_dir: &std::path::Path, dst_file_path: &std::path::Path) -> Result<(), String> {
    use std::fs::File;
    use std::os::unix::fs::MetadataExt;
    use zip::{write::SimpleFileOptions, ZipWriter};

    let file = File::create(dst_file_path)
        .map_err(|e| format!("Failed to create destination zip file: {}", e))?;
    
    let mut zip = ZipWriter::new(file);

    let walk = walk_dir_recursive(src_parent_dir)
        .map_err(|e| format!("Failed to read source directory: {}", e))?;
    
    for path in walk {
        let name = path.strip_prefix(src_parent_dir)
            .map_err(|e| format!("Failed to get relative path: {}", e))?;
        
        let path_str = name.to_string_lossy().to_string();
        if path_str.is_empty() {
            continue;
        }

        let metadata = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("Failed to get metadata for {:?}: {}", path, e))?;
        
        let file_type = metadata.file_type();
        
        let mode = metadata.mode();
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(mode);

        if file_type.is_dir() {
            zip.add_directory(&path_str, options)
                .map_err(|e| format!("Failed to add directory to zip: {}", e))?;
        } else if file_type.is_symlink() {
            let target = std::fs::read_link(&path)
                .map_err(|e| format!("Failed to read link: {}", e))?;
            let target_str = target.to_string_lossy().to_string();
            zip.add_symlink(&path_str, target_str, options)
                .map_err(|e| format!("Failed to add symlink to zip: {}", e))?;
        } else {
            zip.start_file(&path_str, options)
                .map_err(|e| format!("Failed to start file in zip: {}", e))?;
            let mut f = File::open(&path)
                .map_err(|e| format!("Failed to open file {:?}: {}", path, e))?;
            std::io::copy(&mut f, &mut zip)
                .map_err(|e| format!("Failed to copy file {:?} contents to zip: {}", path, e))?;
        }
    }

    zip.finish()
        .map_err(|e| format!("Failed to finalize zip file: {}", e))?;
    
    Ok(())
}

fn get_user_id(headers: &HeaderMap) -> Result<i64, (StatusCode, Json<serde_json::Value>)> {
    let user_id_str = headers.get("X-User-Id")
        .and_then(|h| h.to_str().ok())
        .ok_or_else(|| (StatusCode::UNAUTHORIZED, Json(serde_json::json!({
            "status": "error",
            "error": "Missing X-User-Id header"
        }))))?;
    
    user_id_str.parse::<i64>().map_err(|_| (StatusCode::BAD_REQUEST, Json(serde_json::json!({
        "status": "error",
        "error": "Invalid X-User-Id header"
    }))))
}

#[derive(Deserialize)]
struct AuthRequest {
    username: String,
    password: String,
}

async fn register_handler(
    Extension(state): Extension<AppState>,
    Json(payload): Json<AuthRequest>,
) -> impl IntoResponse {
    let password_hash = match bcrypt::hash(&payload.password, bcrypt::DEFAULT_COST) {
        Ok(h) => h,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": format!("Failed to hash password: {}", e)
        })))
    };

    match sqlx::query(
        "INSERT INTO users (username, password_hash) VALUES (?, ?)"
    )
    .bind(&payload.username)
    .bind(&password_hash)
    .execute(&state.db)
    .await
    {
        Ok(_) => (StatusCode::OK, Json(serde_json::json!({
            "status": "success",
            "message": "User registered successfully"
        }))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "status": "error",
            "error": format!("Username already exists or database error: {}", e)
        })))
    }
}

async fn login_user_handler(
    Extension(state): Extension<AppState>,
    Json(payload): Json<AuthRequest>,
) -> impl IntoResponse {
    let user_row = match sqlx::query(
        "SELECT id, password_hash FROM users WHERE username = ?"
    )
    .bind(&payload.username)
    .fetch_optional(&state.db)
    .await
    {
        Ok(Some(u)) => u,
        Ok(None) => return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({
            "status": "error",
            "error": "Invalid username or password"
        }))),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": e.to_string()
        })))
    };

    let id: i64 = user_row.get("id");
    let password_hash: String = user_row.get("password_hash");

    match bcrypt::verify(&payload.password, &password_hash) {
        Ok(true) => (StatusCode::OK, Json(serde_json::json!({
            "status": "success",
            "user_id": id,
            "username": payload.username
        }))),
        _ => (StatusCode::UNAUTHORIZED, Json(serde_json::json!({
            "status": "error",
            "error": "Invalid username or password"
        })))
    }
}

#[derive(Deserialize)]
struct CreateAppRequest {
    name: String,
    ipa_url: String,
    version: String,
    icon_url: String,
}

async fn admin_create_app_handler(
    Extension(state): Extension<AppState>,
    Json(payload): Json<CreateAppRequest>,
) -> impl IntoResponse {
    match sqlx::query(
        "INSERT INTO apps (name, ipa_url, version, icon_url) VALUES (?, ?, ?, ?)"
    )
    .bind(&payload.name)
    .bind(&payload.ipa_url)
    .bind(&payload.version)
    .bind(&payload.icon_url)
    .execute(&state.db)
    .await
    {
        Ok(_) => (StatusCode::OK, Json(serde_json::json!({
            "status": "success",
            "message": "App added successfully"
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": e.to_string()
        })))
    }
}

async fn admin_update_app_handler(
    Extension(state): Extension<AppState>,
    Path(id): Path<i64>,
    Json(payload): Json<CreateAppRequest>,
) -> impl IntoResponse {
    match sqlx::query(
        "UPDATE apps SET name = ?, ipa_url = ?, version = ?, icon_url = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?"
    )
    .bind(&payload.name)
    .bind(&payload.ipa_url)
    .bind(&payload.version)
    .bind(&payload.icon_url)
    .bind(id)
    .execute(&state.db)
    .await
    {
        Ok(res) => {
            if res.rows_affected() == 0 {
                (StatusCode::NOT_FOUND, Json(serde_json::json!({
                    "status": "error",
                    "error": "App not found"
                })))
            } else {
                (StatusCode::OK, Json(serde_json::json!({
                    "status": "success",
                    "message": "App updated successfully"
                })))
            }
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": e.to_string()
        })))
    }
}

async fn admin_delete_app_handler(
    Extension(state): Extension<AppState>,
    Path(id): Path<i64>,
) -> impl IntoResponse {
    match sqlx::query("DELETE FROM apps WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await
    {
        Ok(res) => {
            if res.rows_affected() == 0 {
                (StatusCode::NOT_FOUND, Json(serde_json::json!({
                    "status": "error",
                    "error": "App not found"
                })))
            } else {
                (StatusCode::OK, Json(serde_json::json!({
                    "status": "success",
                    "message": "App deleted successfully"
                })))
            }
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": e.to_string()
        })))
    }
}

async fn get_apps_handler(
    Extension(state): Extension<AppState>,
) -> impl IntoResponse {
    match sqlx::query("SELECT id, name, ipa_url, version, icon_url, updated_at FROM apps")
        .fetch_all(&state.db)
        .await
    {
        Ok(rows) => {
            let apps: Vec<_> = rows.into_iter().map(|r| {
                let id: i64 = r.get("id");
                let name: String = r.get("name");
                let ipa_url: String = r.get("ipa_url");
                let version: String = r.get("version");
                let icon_url: String = r.get("icon_url");
                let updated_at: String = r.get("updated_at");
                serde_json::json!({
                    "id": id,
                    "name": name,
                    "ipa_url": ipa_url,
                    "version": version,
                    "icon_url": icon_url,
                    "updated_at": updated_at
                })
            }).collect();
            (StatusCode::OK, Json(serde_json::json!({
                "status": "success",
                "data": apps
            })))
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": e.to_string()
        })))
    }
}

#[derive(Deserialize)]
struct CreateUdidRequest {
    udid: String,
    device_name: String,
    device_color: String,
}

async fn create_udid_handler(
    Extension(state): Extension<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateUdidRequest>,
) -> impl IntoResponse {
    let user_id = match get_user_id(&headers) {
        Ok(uid) => uid,
        Err(err_response) => return err_response,
    };

    match sqlx::query(
        "INSERT INTO device_udids (user_id, udid, device_name, device_color) VALUES (?, ?, ?, ?)"
    )
    .bind(user_id)
    .bind(&payload.udid)
    .bind(&payload.device_name)
    .bind(&payload.device_color)
    .execute(&state.db)
    .await
    {
        Ok(_) => (StatusCode::OK, Json(serde_json::json!({
            "status": "success",
            "message": "UDID registered successfully"
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": e.to_string()
        })))
    }
}

async fn get_udids_handler(
    Extension(state): Extension<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let user_id = match get_user_id(&headers) {
        Ok(uid) => uid,
        Err(err_response) => return err_response,
    };

    match sqlx::query(
        "SELECT id, udid, device_name, device_color FROM device_udids WHERE user_id = ?"
    )
    .bind(user_id)
    .fetch_all(&state.db)
    .await
    {
        Ok(rows) => {
            let udids: Vec<_> = rows.into_iter().map(|r| {
                let id: i64 = r.get("id");
                let udid: String = r.get("udid");
                let device_name: String = r.get("device_name");
                let device_color: String = r.get("device_color");
                serde_json::json!({
                    "id": id,
                    "udid": udid,
                    "device_name": device_name,
                    "device_color": device_color
                })
            }).collect();
            (StatusCode::OK, Json(serde_json::json!({
                "status": "success",
                "data": udids
            })))
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": e.to_string()
        })))
    }
}

async fn delete_udid_handler(
    Extension(state): Extension<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> impl IntoResponse {
    let user_id = match get_user_id(&headers) {
        Ok(uid) => uid,
        Err(err_response) => return err_response,
    };

    match sqlx::query(
        "DELETE FROM device_udids WHERE id = ? AND user_id = ?"
    )
    .bind(id)
    .bind(user_id)
    .execute(&state.db)
    .await
    {
        Ok(res) => {
            if res.rows_affected() == 0 {
                (StatusCode::NOT_FOUND, Json(serde_json::json!({
                    "status": "error",
                    "error": "UDID not found or unauthorized"
                })))
            } else {
                (StatusCode::OK, Json(serde_json::json!({
                    "status": "success",
                    "message": "UDID deleted successfully"
                })))
            }
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "status": "error",
            "error": e.to_string()
        })))
    }
}

fn start_cleanup_worker(pool: SqlitePool) {
    tokio::spawn(async move {
        let expiration_secs: u64 = std::env::var("CLEANUP_EXPIRATION_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(86400);
        
        let check_interval_secs = if expiration_secs <= 60 { 2 } else { 3600 };
        
        println!(
            "Starting cleanup worker: check interval = {}s, expiration = {}s",
            check_interval_secs, expiration_secs
        );

        loop {
            tokio::time::sleep(tokio::time::Duration::from_secs(check_interval_secs)).await;
            
            let cutoff_time = format!("-{} seconds", expiration_secs);
            match sqlx::query(
                "SELECT id, signed_ipa_path FROM signing_history WHERE created_at < datetime('now', ?)"
            )
            .bind(&cutoff_time)
            .fetch_all(&pool)
            .await
            {
                Ok(records) => {
                    for record in records {
                        let record_id: i64 = record.get("id");
                        let signed_ipa_path: String = record.get("signed_ipa_path");
                        
                        println!("Cleanup worker: deleting expired signed IPA at {:?}", signed_ipa_path);
                        let path = std::path::PathBuf::from(&signed_ipa_path);
                        if path.exists() {
                            let _ = std::fs::remove_file(path);
                        }
                        
                        let _ = sqlx::query("DELETE FROM signing_history WHERE id = ?")
                            .bind(record_id)
                            .execute(&pool)
                            .await;
                    }
                }
                Err(e) => {
                    eprintln!("Cleanup worker error: {:?}", e);
                }
            }
        }
    });
}
