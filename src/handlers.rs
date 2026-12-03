use axum::{
    extract::{ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    Extension, Json,
};
use chrono::{Datelike, DateTime, Duration, Local, Utc};
use rusqlite::Connection;
use serde::Deserialize;
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};
use uuid::Uuid;

use crate::{
    models::*,
    reports::{
        render_audit_csv, render_augmentation_report, render_budget_summary_csv,
        render_budget_summary_report, render_dv_report, render_dvs_csv,
        render_monthly_obligations_csv, render_monthly_obligations_html, render_obr_report,
        render_obrs_csv, render_pr_report, render_prs_csv,
    },
    services::{self, ServiceError},
};

const SESSION_TTL_HOURS: i64 = 8;

#[derive(Clone)]
pub struct SessionEntry {
    pub user: User,
    pub expires_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Mutex<Connection>>,
    pub sessions: Arc<RwLock<HashMap<String, SessionEntry>>>,
    pub exports_dir: PathBuf,
}

pub struct ApiError(ServiceError);

impl From<ServiceError> for ApiError {
    fn from(err: ServiceError) -> Self {
        Self(err)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            ServiceError::NotFound(_) => StatusCode::NOT_FOUND,
            ServiceError::Validation(_) => StatusCode::BAD_REQUEST,
            ServiceError::Forbidden(_) => StatusCode::FORBIDDEN,
            ServiceError::Conflict(_) => StatusCode::CONFLICT,
            ServiceError::Database(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let body = serde_json::json!({ "error": self.0.to_string() });
        (status, Json(body)).into_response()
    }
}

#[derive(Deserialize, Default)]
pub struct TokenQuery {
    pub token: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct FyQuery {
    pub fy: Option<i32>,
    pub token: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct MonthlyReportQuery {
    pub fy: Option<i32>,
    pub month: Option<u32>,
    pub token: Option<String>,
}

fn extract_client_ip(
    headers: &HeaderMap,
    conn_info: Option<&Extension<ConnectInfo<SocketAddr>>>,
) -> Option<String> {
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = xff.split(',').next() {
            let trimmed = first.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    conn_info.map(|Extension(ConnectInfo(addr))| addr.ip().to_string())
}

fn extract_token(headers: &HeaderMap, query_token: Option<&str>) -> Option<String> {
    if let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(stripped) = auth.strip_prefix("Bearer ") {
            return Some(stripped.trim().to_string());
        }
    }
    query_token
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn require_user(
    state: &AppState,
    headers: &HeaderMap,
    query_token: Option<&str>,
) -> Result<User, ApiError> {
    let token = extract_token(headers, query_token)
        .ok_or_else(|| ApiError(ServiceError::Forbidden("Authentication required".to_string())))?;

    let now = Utc::now();
    let mut sessions = state.sessions.write().unwrap();
    sessions.retain(|_, entry| entry.expires_at > now);

    if let Some(entry) = sessions.get_mut(&token) {
        entry.expires_at = now + Duration::hours(SESSION_TTL_HOURS);
        return Ok(entry.user.clone());
    }
    Err(ApiError(ServiceError::Forbidden(
        "Invalid or expired session".to_string(),
    )))
}

fn require_writer(
    state: &AppState,
    headers: &HeaderMap,
    query_token: Option<&str>,
) -> Result<User, ApiError> {
    let user = require_user(state, headers, query_token)?;
    if !user.role.can_write() {
        return Err(ApiError(ServiceError::Forbidden(
            "Encoder or Admin role required for this action".to_string(),
        )));
    }
    Ok(user)
}

fn require_admin(
    state: &AppState,
    headers: &HeaderMap,
    query_token: Option<&str>,
) -> Result<User, ApiError> {
    let user = require_user(state, headers, query_token)?;
    if user.role != UserRole::Admin {
        return Err(ApiError(ServiceError::Forbidden(
            "Admin role required for this action".to_string(),
        )));
    }
    Ok(user)
}

// ============================================================================
// FISCAL YEARS & YEAR-END ROLLOVER HANDLERS
// ============================================================================

pub async fn list_fiscal_years(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<FiscalYearInfo>>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    Ok(Json(services::list_fiscal_years(&conn)?))
}

pub async fn create_fiscal_year(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<CreateFiscalYearRequest>,
) -> Result<(StatusCode, Json<FiscalYearInfo>), ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    let fy = services::create_fiscal_year(&conn, &req, &admin.username, ip.as_deref())?;
    Ok((StatusCode::CREATED, Json(fy)))
}

pub async fn close_fiscal_year(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(year): Path<i32>,
) -> Result<Json<FiscalYearInfo>, ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    Ok(Json(services::set_fiscal_year_status(
        &conn,
        year,
        "Closed",
        &admin.username,
        ip.as_deref(),
    )?))
}

pub async fn reopen_fiscal_year(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(year): Path<i32>,
) -> Result<Json<FiscalYearInfo>, ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    Ok(Json(services::set_fiscal_year_status(
        &conn,
        year,
        "Open",
        &admin.username,
        ip.as_deref(),
    )?))
}

pub async fn set_default_fiscal_year(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(year): Path<i32>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    let fy = services::set_default_fiscal_year(&conn, year, &admin.username, ip.as_deref())?;
    Ok(Json(serde_json::json!({ "fiscal_year": fy })))
}

pub async fn rollover_preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(year): Path<i32>,
) -> Result<Json<RolloverPreviewResponse>, ApiError> {
    require_admin(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    Ok(Json(services::get_rollover_preview(&conn, year)?))
}

pub async fn execute_rollover(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<RolloverRequest>,
) -> Result<(StatusCode, Json<RolloverResult>), ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let mut conn = state.db.lock().unwrap();
    let res = services::execute_rollover(&mut conn, &req, &admin.username, ip.as_deref())?;
    Ok((StatusCode::CREATED, Json(res)))
}

// ============================================================================
// AUTH, USERS & SETTINGS HANDLERS
// ============================================================================

pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    let user = services::authenticate_user(&conn, &req.username, &req.password)?;
    services::log_audit(
        &conn,
        &user.username,
        "Login",
        "tblUsers",
        user.user_id,
        None,
        ip.as_deref(),
    );

    let token = Uuid::new_v4().to_string();
    let entry = SessionEntry {
        user: user.clone(),
        expires_at: Utc::now() + Duration::hours(SESSION_TTL_HOURS),
    };
    state.sessions.write().unwrap().insert(token.clone(), entry);
    Ok(Json(LoginResponse { token, user }))
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    if let Some(token) = extract_token(&headers, None) {
        if let Some(entry) = state.sessions.write().unwrap().remove(&token) {
            let conn = state.db.lock().unwrap();
            services::log_audit(
                &conn,
                &entry.user.username,
                "Logout",
                "tblUsers",
                entry.user.user_id,
                None,
                ip.as_deref(),
            );
        }
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<User>, ApiError> {
    let user = require_user(&state, &headers, None)?;
    Ok(Json(user))
}

pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = require_user(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    services::change_password(&conn, user.user_id, &req, &user.username, ip.as_deref())?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<User>>, ApiError> {
    require_admin(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    Ok(Json(services::list_users(&conn)?))
}

pub async fn create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<CreateUserRequest>,
) -> Result<(StatusCode, Json<User>), ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    let user = services::create_user(&conn, &req, &admin.username, ip.as_deref())?;
    Ok((StatusCode::CREATED, Json(user)))
}

pub async fn update_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateUserRequest>,
) -> Result<Json<User>, ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    let updated = services::update_user(&conn, id, &req, &admin.username, ip.as_deref())?;

    state.sessions.write().unwrap().retain(|_, s| {
        if s.user.user_id == id {
            updated.is_active && s.user.role == updated.role
        } else {
            true
        }
    });

    Ok(Json(updated))
}

pub async fn public_info(
    State(state): State<AppState>,
) -> Result<Json<PublicOfficeInfo>, ApiError> {
    let conn = state.db.lock().unwrap();
    let s = services::get_settings(&conn)?;
    Ok(Json(PublicOfficeInfo {
        office_name: s.office_name,
        department_short: s.department_short,
    }))
}

pub async fn get_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AppSettings>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    Ok(Json(services::get_settings(&conn)?))
}

pub async fn update_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<AppSettings>,
) -> Result<Json<AppSettings>, ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    Ok(Json(services::update_settings(
        &conn,
        &req,
        &admin.username,
        ip.as_deref(),
    )?))
}

pub async fn download_backup(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Response, ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let ts = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let temp_path = std::env::temp_dir().join(format!(
        "bm_backup_{}_{}.db",
        ts,
        Uuid::new_v4().simple()
    ));

    let bytes = {
        let conn = state.db.lock().unwrap();
        let path_str = temp_path.to_string_lossy().replace('\'', "''");
        conn.execute(&format!("VACUUM INTO '{}'", path_str), [])
            .map_err(ServiceError::Database)?;
        services::log_audit(
            &conn,
            &admin.username,
            "Database Backup",
            "SYSTEM",
            0,
            Some(&format!("Downloaded snapshot budget_monitor_backup_{}.db", ts)),
            ip.as_deref(),
        );
        std::fs::read(&temp_path).map_err(|e| {
            ServiceError::Validation(format!("Failed to read backup snapshot: {}", e))
        })?
    };
    let _ = std::fs::remove_file(&temp_path);

    let disp = format!(
        "attachment; filename=\"budget_monitor_backup_{}.db\"",
        ts
    );
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, disp),
        ],
        bytes,
    )
        .into_response())
}

// ============================================================================
// DASHBOARD & CHART OF ACCOUNTS
// ============================================================================

pub async fn dashboard(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Json<DashboardSummary>, ApiError> {
    let user = require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let mut summary = services::get_dashboard_summary(&conn, fy)?;
    if user.role != UserRole::Admin {
        summary.recent_activities.clear();
    }
    Ok(Json(summary))
}

pub async fn list_coa(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<ChartOfAccount>>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    Ok(Json(services::list_chart_of_accounts(&conn)?))
}

pub async fn create_coa(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<CreateChartOfAccountRequest>,
) -> Result<(StatusCode, Json<ChartOfAccount>), ApiError> {
    let user = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    let coa = services::create_chart_of_account(&conn, &req, &user.username, ip.as_deref())?;
    Ok((StatusCode::CREATED, Json(coa)))
}

// ============================================================================
// BUDGET ACCOUNTS
// ============================================================================

pub async fn list_accounts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Json<Vec<Account>>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    Ok(Json(services::list_accounts(&conn, fy)?))
}

pub async fn account_ledger(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Json<AccountLedgerResponse>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    Ok(Json(services::get_account_ledger(&conn, id)?))
}

pub async fn create_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Query(q): Query<FyQuery>,
    Json(req): Json<CreateAccountRequest>,
) -> Result<(StatusCode, Json<Account>), ApiError> {
    let user = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let acc = services::create_account(&conn, fy, &req, &user.username, ip.as_deref())?;
    Ok((StatusCode::CREATED, Json(acc)))
}

pub async fn update_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateAccountRequest>,
) -> Result<Json<Account>, ApiError> {
    let user = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    Ok(Json(services::update_account(
        &conn,
        id,
        &req,
        &user.username,
        ip.as_deref(),
    )?))
}

pub async fn delete_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    services::delete_account(&conn, id, &user.username, ip.as_deref())?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn recalculate_budgets(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Query(q): Query<FyQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let count = services::recalculate_all_available(&conn, fy, &user.username, ip.as_deref())?;
    Ok(Json(serde_json::json!({ "recalculated": count, "fiscal_year": fy })))
}

// ============================================================================
// PURCHASE REQUESTS
// ============================================================================

pub async fn list_prs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Json<Vec<PurchaseRequest>>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    Ok(Json(services::list_prs(&conn, fy)?))
}

pub async fn get_pr(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Json<PurchaseRequest>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    Ok(Json(services::get_pr(&conn, id)?))
}

pub async fn create_pr(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Query(q): Query<FyQuery>,
    Json(req): Json<SavePRRequest>,
) -> Result<(StatusCode, Json<PurchaseRequest>), ApiError> {
    let user = require_writer(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let mut conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let pr = services::create_pr(&mut conn, fy, &req, &user.username, ip.as_deref())?;
    Ok((StatusCode::CREATED, Json(pr)))
}

pub async fn update_pr(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
    Json(req): Json<SavePRRequest>,
) -> Result<Json<PurchaseRequest>, ApiError> {
    let user = require_writer(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let mut conn = state.db.lock().unwrap();
    Ok(Json(services::update_pr(
        &mut conn,
        id,
        &req,
        &user.username,
        ip.as_deref(),
    )?))
}

pub async fn cancel_pr(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
    Json(req): Json<CancelVoucherRequest>,
) -> Result<Json<PurchaseRequest>, ApiError> {
    let user = require_writer(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    Ok(Json(services::cancel_pr(
        &conn,
        id,
        &req.reason,
        &user.username,
        ip.as_deref(),
    )?))
}

pub async fn delete_pr(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = require_writer(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    services::delete_pr(&conn, id, &user.username, ip.as_deref())?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

// ============================================================================
// OBLIGATION REQUESTS (OBR), AUGMENTATIONS & DISBURSEMENT VOUCHERS (DV)
// ============================================================================

pub async fn list_obrs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Json<Vec<ObligationRequest>>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    Ok(Json(services::list_obrs(&conn, fy)?))
}

pub async fn convert_pr_to_obr(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<ConvertPRToOBRRequest>,
) -> Result<Json<ConvertPRToOBRResponse>, ApiError> {
    let user = require_writer(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let mut conn = state.db.lock().unwrap();
    Ok(Json(services::convert_pr_to_obr(
        &mut conn,
        &req,
        &user.username,
        ip.as_deref(),
    )?))
}

pub async fn create_direct_obr(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Query(q): Query<FyQuery>,
    Json(req): Json<CreateDirectOBRRequest>,
) -> Result<Json<ConvertPRToOBRResponse>, ApiError> {
    let user = require_writer(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let mut conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    Ok(Json(services::create_direct_obr(
        &mut conn,
        fy,
        &req,
        &user.username,
        ip.as_deref(),
    )?))
}

pub async fn cancel_obr(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
    Json(req): Json<CancelVoucherRequest>,
) -> Result<Json<ObligationRequest>, ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let mut conn = state.db.lock().unwrap();
    Ok(Json(services::cancel_obr(
        &mut conn,
        id,
        &req,
        &admin.username,
        ip.as_deref(),
    )?))
}

pub async fn list_augmentations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Json<Vec<Augmentation>>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    Ok(Json(services::list_augmentations(&conn, fy)?))
}

pub async fn create_augmentation(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Query(q): Query<FyQuery>,
    Json(req): Json<CreateAugmentationRequest>,
) -> Result<(StatusCode, Json<Augmentation>), ApiError> {
    let user = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let mut conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let aug = services::create_augmentation(&mut conn, fy, &req, &user.username, ip.as_deref())?;
    Ok((StatusCode::CREATED, Json(aug)))
}

pub async fn list_dvs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Json<Vec<DisbursementVoucher>>, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    Ok(Json(services::list_dvs(&conn, fy)?))
}

pub async fn create_dv(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<CreateDVRequest>,
) -> Result<(StatusCode, Json<DisbursementVoucher>), ApiError> {
    let user = require_writer(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let mut conn = state.db.lock().unwrap();
    let dv = services::create_dv(&mut conn, &req, &user.username, ip.as_deref())?;
    Ok((StatusCode::CREATED, Json(dv)))
}

pub async fn update_dv(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateDVRequest>,
) -> Result<Json<DisbursementVoucher>, ApiError> {
    let user = require_writer(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    Ok(Json(services::update_dv(
        &conn,
        id,
        &req,
        &user.username,
        ip.as_deref(),
    )?))
}

pub async fn cancel_dv(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
    Json(req): Json<CancelVoucherRequest>,
) -> Result<Json<DisbursementVoucher>, ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let mut conn = state.db.lock().unwrap();
    Ok(Json(services::cancel_dv(
        &mut conn,
        id,
        &req.reason,
        &admin.username,
        ip.as_deref(),
    )?))
}

// ============================================================================
// AUDIT TRAIL, CSV EXPORTS & PRINT REPORTS
// ============================================================================

pub async fn list_audit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(filter): Query<AuditFilter>,
) -> Result<Json<Vec<AuditEntry>>, ApiError> {
    require_admin(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    Ok(Json(services::list_audit_trail(&conn, &filter, Some(500))?))
}

fn csv_response(filename: &str, csv: String) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", filename),
            ),
        ],
        csv,
    )
        .into_response()
}

pub async fn export_audit_csv(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(filter): Query<AuditFilter>,
    Query(tq): Query<TokenQuery>,
) -> Result<Response, ApiError> {
    require_admin(&state, &headers, tq.token.as_deref())?;
    let conn = state.db.lock().unwrap();
    let entries = services::list_audit_trail(&conn, &filter, None)?;
    Ok(csv_response("AuditTrail.csv", render_audit_csv(&entries)))
}

pub async fn export_budget_summary_csv(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Response, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let summary = services::get_dashboard_summary(&conn, fy)?;
    Ok(csv_response(
        &format!("BudgetSummary_FY{}.csv", fy),
        render_budget_summary_csv(&summary),
    ))
}

pub async fn export_prs_csv(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Response, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let prs = services::list_prs(&conn, fy)?;
    Ok(csv_response(
        &format!("PurchaseRequests_FY{}.csv", fy),
        render_prs_csv(&prs),
    ))
}

pub async fn export_obrs_csv(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Response, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let obrs = services::list_obrs(&conn, fy)?;
    Ok(csv_response(
        &format!("ObligationRequests_FY{}.csv", fy),
        render_obrs_csv(&obrs),
    ))
}

pub async fn export_dvs_csv(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Response, ApiError> {
    require_user(&state, &headers, None)?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let dvs = services::list_dvs(&conn, fy)?;
    Ok(csv_response(
        &format!("DisbursementVouchers_FY{}.csv", fy),
        render_dvs_csv(&dvs),
    ))
}

fn save_report_file(exports_dir: &PathBuf, filename: &str, html: &str) {
    let _ = std::fs::create_dir_all(exports_dir);
    let path = exports_dir.join(filename);
    let _ = std::fs::write(path, html);
}

pub async fn report_pr(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(tq): Query<TokenQuery>,
) -> Result<Html<String>, ApiError> {
    require_user(&state, &headers, tq.token.as_deref())?;
    let conn = state.db.lock().unwrap();
    let pr = services::get_pr(&conn, id)?;
    let settings = services::get_settings(&conn)?;
    let html = render_pr_report(&pr, &settings);
    save_report_file(&state.exports_dir, &format!("{}.html", pr.pr_number), &html);
    Ok(Html(html))
}

pub async fn report_obr(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(tq): Query<TokenQuery>,
) -> Result<Html<String>, ApiError> {
    require_user(&state, &headers, tq.token.as_deref())?;
    let conn = state.db.lock().unwrap();
    let obr = services::get_obr(&conn, id)?;
    let settings = services::get_settings(&conn)?;
    let html = render_obr_report(&obr, &settings);
    save_report_file(&state.exports_dir, &format!("{}.html", obr.obr_number), &html);
    Ok(Html(html))
}

pub async fn report_dv(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(tq): Query<TokenQuery>,
) -> Result<Html<String>, ApiError> {
    require_user(&state, &headers, tq.token.as_deref())?;
    let conn = state.db.lock().unwrap();
    let dv = services::get_dv(&conn, id)?;
    let obr = services::get_obr(&conn, dv.obr_id)?;
    let settings = services::get_settings(&conn)?;
    let html = render_dv_report(&dv, &obr.account_code, &settings);
    save_report_file(&state.exports_dir, &format!("{}.html", dv.dv_number), &html);
    Ok(Html(html))
}

pub async fn report_budget_summary(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FyQuery>,
) -> Result<Html<String>, ApiError> {
    require_user(&state, &headers, q.token.as_deref())?;
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let summary = services::get_dashboard_summary(&conn, fy)?;
    let settings = services::get_settings(&conn)?;
    let html = render_budget_summary_report(&summary, &settings);
    save_report_file(
        &state.exports_dir,
        &format!("Budget_Summary_FY{}.html", fy),
        &html,
    );
    Ok(Html(html))
}

pub async fn report_monthly_obligations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<MonthlyReportQuery>,
) -> Result<Html<String>, ApiError> {
    require_user(&state, &headers, q.token.as_deref())?;
    let month = q.month.unwrap_or_else(|| Local::now().month());
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let report = services::get_monthly_obligations_report(&conn, fy, month)?;
    let html = render_monthly_obligations_html(&report);
    save_report_file(
        &state.exports_dir,
        &format!("Monthly_Report_of_Obligations_{:04}-{:02}.html", fy, month),
        &html,
    );
    Ok(Html(html))
}

pub async fn export_monthly_obligations_csv(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<MonthlyReportQuery>,
) -> Result<Response, ApiError> {
    require_user(&state, &headers, q.token.as_deref())?;
    let month = q.month.unwrap_or_else(|| Local::now().month());
    let conn = state.db.lock().unwrap();
    let fy = services::resolve_fiscal_year(&conn, q.fy)?;
    let report = services::get_monthly_obligations_report(&conn, fy, month)?;
    let csv = render_monthly_obligations_csv(&report);
    Ok(csv_response(
        &format!("Monthly_Report_of_Obligations_{:04}-{:02}.csv", fy, month),
        csv,
    ))
}

pub async fn update_augmentation_signatory(
    State(state): State<AppState>,
    headers: HeaderMap,
    conn_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateAugmentationSignatoryRequest>,
) -> Result<Json<Augmentation>, ApiError> {
    let admin = require_admin(&state, &headers, None)?;
    let ip = extract_client_ip(&headers, conn_info.as_ref());
    let conn = state.db.lock().unwrap();
    Ok(Json(services::update_augmentation_signatory(
        &conn,
        id,
        &req,
        &admin.username,
        ip.as_deref(),
    )?))
}

pub async fn report_augmentation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(tq): Query<TokenQuery>,
) -> Result<Html<String>, ApiError> {
    require_user(&state, &headers, tq.token.as_deref())?;
    let conn = state.db.lock().unwrap();
    let aug = services::get_augmentation(&conn, id)?;
    let settings = services::get_settings(&conn)?;
    let html = render_augmentation_report(&aug, &settings);
    save_report_file(
        &state.exports_dir,
        &format!("Request_for_Augmentation_AUG-{:03}.html", aug.augmentation_id),
        &html,
    );
    Ok(Html(html))
}
