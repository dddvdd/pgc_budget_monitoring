use chrono::{Local, NaiveDate};
use rusqlite::{params, types::Value, Connection, OptionalExtension};
use std::collections::HashSet;
use std::fmt;

use crate::db::{
    current_calendar_year, ensure_fy_sequences, hash_password, is_hashed_password,
    next_sequence_number, verify_password,
};
use crate::models::*;

#[derive(Debug)]
pub enum ServiceError {
    NotFound(String),
    Validation(String),
    Forbidden(String),
    Conflict(String),
    Database(rusqlite::Error),
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServiceError::NotFound(m) => write!(f, "{}", m),
            ServiceError::Validation(m) => write!(f, "{}", m),
            ServiceError::Forbidden(m) => write!(f, "{}", m),
            ServiceError::Conflict(m) => write!(f, "{}", m),
            ServiceError::Database(e) => write!(f, "Database error: {}", e),
        }
    }
}

impl From<rusqlite::Error> for ServiceError {
    fn from(err: rusqlite::Error) -> Self {
        ServiceError::Database(err)
    }
}

pub type ServiceResult<T> = Result<T, ServiceError>;

fn now_timestamp() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn today_date() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

fn compute_base_available(budget_cents: i64, contingency: bool) -> i64 {
    if contingency {
        (budget_cents as f64 * 0.9).round() as i64
    } else {
        budget_cents
    }
}

/// Single source of truth for recalculating an account's stored Available & Status
/// within a specific Fiscal Year from its Budget, Contingency flag, and active OBRs.
fn recompute_account_available(
    conn: &Connection,
    fiscal_year: i32,
    account_code: &str,
) -> ServiceResult<(i64, String)> {
    let (budget_cents, contingency): (i64, bool) = conn
        .query_row(
            "SELECT Budget, Contingency FROM tblAccounts WHERE FiscalYear = ?1 AND AccountCode = ?2",
            params![fiscal_year, account_code],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
        )
        .optional()?
        .ok_or_else(|| {
            ServiceError::NotFound(format!(
                "Budget account '{}' not found in FY {}",
                account_code, fiscal_year
            ))
        })?;

    let base_cents = compute_base_available(budget_cents, contingency);
    let obr_sum: i64 = conn.query_row(
        "SELECT COALESCE(SUM(Amount), 0) FROM tblOBR
         WHERE FiscalYear = ?1 AND AccountCode = ?2 AND Status != 'Cancelled'",
        params![fiscal_year, account_code],
        |r| r.get(0),
    )?;
    let available_cents = base_cents - obr_sum;
    let status = if available_cents <= 0 {
        "Exhausted".to_string()
    } else {
        "Active".to_string()
    };

    conn.execute(
        "UPDATE tblAccounts SET Available = ?1, Status = ?2
         WHERE FiscalYear = ?3 AND AccountCode = ?4",
        params![available_cents, status, fiscal_year, account_code],
    )?;

    Ok((available_cents, status))
}

// ============================================================================
// FISCAL YEARS & YEAR-END ROLLOVER
// ============================================================================

pub fn get_default_fiscal_year(conn: &Connection) -> ServiceResult<i32> {
    let from_settings = conn
        .query_row(
            "SELECT Value FROM tblSettings WHERE Key = 'fiscal_year'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok());

    if let Some(fy) = from_settings {
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tblFiscalYears WHERE FiscalYear = ?1",
            params![fy],
            |r| r.get(0),
        )?;
        if exists > 0 {
            return Ok(fy);
        }
    }

    let latest: Option<i32> = conn
        .query_row(
            "SELECT FiscalYear FROM tblFiscalYears ORDER BY FiscalYear DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(latest.unwrap_or_else(current_calendar_year))
}

pub fn resolve_fiscal_year(conn: &Connection, requested: Option<i32>) -> ServiceResult<i32> {
    match requested {
        Some(fy) => {
            let exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM tblFiscalYears WHERE FiscalYear = ?1",
                params![fy],
                |r| r.get(0),
            )?;
            if exists == 0 {
                return Err(ServiceError::NotFound(format!(
                    "Fiscal Year {} does not exist",
                    fy
                )));
            }
            Ok(fy)
        }
        None => get_default_fiscal_year(conn),
    }
}

pub fn get_fiscal_year_status(conn: &Connection, fiscal_year: i32) -> ServiceResult<String> {
    conn.query_row(
        "SELECT Status FROM tblFiscalYears WHERE FiscalYear = ?1",
        params![fiscal_year],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| ServiceError::NotFound(format!("Fiscal Year {} does not exist", fiscal_year)))
}

fn require_open_fy(conn: &Connection, fiscal_year: i32) -> ServiceResult<()> {
    let status = get_fiscal_year_status(conn, fiscal_year)?;
    if status != "Open" {
        return Err(ServiceError::Conflict(format!(
            "Fiscal Year {} is closed (read-only). Reopen it in Fiscal Years & Rollover to make changes.",
            fiscal_year
        )));
    }
    Ok(())
}

pub fn list_fiscal_years(conn: &Connection) -> ServiceResult<Vec<FiscalYearInfo>> {
    let default_fy = get_default_fiscal_year(conn)?;
    let mut stmt = conn.prepare(
        "SELECT f.FiscalYear, f.Status, f.Notes, f.CreatedDate, f.ClosedDate,
                (SELECT COUNT(*) FROM tblAccounts a WHERE a.FiscalYear = f.FiscalYear) AS AccCount,
                COALESCE((SELECT SUM(a.Budget) FROM tblAccounts a WHERE a.FiscalYear = f.FiscalYear), 0) AS TotalBudget,
                COALESCE((SELECT SUM(o.Amount) FROM tblOBR o WHERE o.FiscalYear = f.FiscalYear AND o.Status != 'Cancelled'), 0) AS TotalObligated,
                COALESCE((SELECT SUM(a.Available) FROM tblAccounts a WHERE a.FiscalYear = f.FiscalYear), 0) AS TotalAvailable
         FROM tblFiscalYears f
         ORDER BY f.FiscalYear DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        let fy: i32 = r.get(0)?;
        let budget_c: i64 = r.get(6)?;
        let ob_c: i64 = r.get(7)?;
        let avail_c: i64 = r.get(8)?;
        Ok(FiscalYearInfo {
            fiscal_year: fy,
            status: r.get(1)?,
            notes: r.get(2)?,
            created_date: r.get(3)?,
            closed_date: r.get(4)?,
            account_count: r.get(5)?,
            total_budget: cents_to_pesos(budget_c),
            total_obligated: cents_to_pesos(ob_c),
            total_available: cents_to_pesos(avail_c),
            is_default: fy == default_fy,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn create_fiscal_year(
    conn: &Connection,
    req: &CreateFiscalYearRequest,
    actor: &str,
    ip: Option<&str>,
) -> ServiceResult<FiscalYearInfo> {
    if !(2000..=2100).contains(&req.fiscal_year) {
        return Err(ServiceError::Validation(
            "Fiscal Year must be between 2000 and 2100".to_string(),
        ));
    }
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblFiscalYears WHERE FiscalYear = ?1",
        params![req.fiscal_year],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Err(ServiceError::Conflict(format!(
            "Fiscal Year {} already exists",
            req.fiscal_year
        )));
    }

    let now = now_timestamp();
    let notes = req
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    conn.execute(
        "INSERT INTO tblFiscalYears (FiscalYear, Status, Notes, CreatedDate)
         VALUES (?1, 'Open', ?2, ?3)",
        params![req.fiscal_year, notes, now],
    )?;
    ensure_fy_sequences(conn, req.fiscal_year)?;

    if req.set_as_default {
        conn.execute(
            "INSERT INTO tblSettings (Key, Value) VALUES ('fiscal_year', ?1)
             ON CONFLICT(Key) DO UPDATE SET Value = excluded.Value",
            params![req.fiscal_year.to_string()],
        )?;
    }

    log_audit(
        conn,
        actor,
        "Fiscal Year Created",
        "tblFiscalYears",
        req.fiscal_year as i64,
        Some(&format!("Created blank FY {}", req.fiscal_year)),
        ip,
    );

    list_fiscal_years(conn)?
        .into_iter()
        .find(|f| f.fiscal_year == req.fiscal_year)
        .ok_or_else(|| ServiceError::NotFound("Fiscal year not found".to_string()))
}

pub fn set_fiscal_year_status(
    conn: &Connection,
    fiscal_year: i32,
    new_status: &str,
    actor: &str,
    ip: Option<&str>,
) -> ServiceResult<FiscalYearInfo> {
    if new_status != "Open" && new_status != "Closed" {
        return Err(ServiceError::Validation(
            "Status must be Open or Closed".to_string(),
        ));
    }
    let _ = get_fiscal_year_status(conn, fiscal_year)?;
    let closed_date = if new_status == "Closed" {
        Some(now_timestamp())
    } else {
        None
    };

    conn.execute(
        "UPDATE tblFiscalYears SET Status = ?1, ClosedDate = ?2 WHERE FiscalYear = ?3",
        params![new_status, closed_date, fiscal_year],
    )?;

    log_audit(
        conn,
        actor,
        if new_status == "Closed" {
            "Fiscal Year Closed"
        } else {
            "Fiscal Year Reopened"
        },
        "tblFiscalYears",
        fiscal_year as i64,
        Some(&format!("FY {} status set to {}", fiscal_year, new_status)),
        ip,
    );

    list_fiscal_years(conn)?
        .into_iter()
        .find(|f| f.fiscal_year == fiscal_year)
        .ok_or_else(|| ServiceError::NotFound("Fiscal year not found".to_string()))
}

pub fn set_default_fiscal_year(
    conn: &Connection,
    fiscal_year: i32,
    actor: &str,
    ip: Option<&str>,
) -> ServiceResult<i32> {
    let _ = get_fiscal_year_status(conn, fiscal_year)?;
    conn.execute(
        "INSERT INTO tblSettings (Key, Value) VALUES ('fiscal_year', ?1)
         ON CONFLICT(Key) DO UPDATE SET Value = excluded.Value",
        params![fiscal_year.to_string()],
    )?;
    log_audit(
        conn,
        actor,
        "Default Fiscal Year Changed",
        "tblSettings",
        fiscal_year as i64,
        Some(&format!("Default Fiscal Year set to {}", fiscal_year)),
        ip,
    );
    Ok(fiscal_year)
}

pub fn get_rollover_preview(
    conn: &Connection,
    source_year: i32,
) -> ServiceResult<RolloverPreviewResponse> {
    let _ = get_fiscal_year_status(conn, source_year)?;
    let accounts = list_accounts(conn, source_year)?;
    let open_pr_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblPR WHERE FiscalYear = ?1 AND Status NOT IN ('Served', 'Cancelled')",
        params![source_year],
        |r| r.get(0),
    )?;
    Ok(RolloverPreviewResponse {
        source_year,
        suggested_target_year: source_year + 1,
        open_pr_count,
        accounts,
    })
}

pub fn execute_rollover(
    conn: &mut Connection,
    req: &RolloverRequest,
    actor: &str,
    ip: Option<&str>,
) -> ServiceResult<RolloverResult> {
    if !(2000..=2100).contains(&req.target_year) {
        return Err(ServiceError::Validation(
            "Target Fiscal Year must be between 2000 and 2100".to_string(),
        ));
    }
    if req.target_year == req.source_year {
        return Err(ServiceError::Validation(
            "Target Fiscal Year must be different from Source Fiscal Year".to_string(),
        ));
    }
    let _ = get_fiscal_year_status(conn, req.source_year)?;

    if req.accounts.is_empty() {
        return Err(ServiceError::Validation(
            "Select at least one account to roll over into the new Fiscal Year".to_string(),
        ));
    }

    // Prevent accidental double rollover into a target year that already has accounts
    let existing_target_accounts: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblAccounts WHERE FiscalYear = ?1",
        params![req.target_year],
        |r| r.get(0),
    )?;
    if existing_target_accounts > 0 {
        return Err(ServiceError::Conflict(format!(
            "Fiscal Year {} already has {} budget account(s). Cannot roll over into a populated year.",
            req.target_year, existing_target_accounts
        )));
    }

    // Validate all accounts before opening transaction
    let mut seen_codes = HashSet::new();
    let mut validated: Vec<(String, String, i64, bool)> = Vec::with_capacity(req.accounts.len());
    let mut total_budget_cents: i64 = 0;

    for item in &req.accounts {
        let code = item.account_code.trim();
        if code.is_empty() {
            return Err(ServiceError::Validation(
                "All rollover accounts must have an Account Code".to_string(),
            ));
        }
        if !seen_codes.insert(code.to_string()) {
            return Err(ServiceError::Validation(format!(
                "Duplicate account code '{}' in rollover list",
                code
            )));
        }
        if !item.new_budget.is_finite() || item.new_budget <= 0.0 {
            return Err(ServiceError::Validation(format!(
                "Budget for account '{}' must be greater than zero",
                code
            )));
        }
        let coa_name: String = conn
            .query_row(
                "SELECT AccountName FROM tblChartOfAccounts WHERE AccountCode = ?1",
                params![code],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| {
                ServiceError::Validation(format!(
                    "Account Code '{}' does not exist in Chart of Accounts",
                    code
                ))
            })?;
        let name = item
            .account_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&coa_name)
            .to_string();
        let budget_cents = pesos_to_cents(item.new_budget);
        total_budget_cents += budget_cents;
        validated.push((code.to_string(), name, budget_cents, item.contingency));
    }

    let now = now_timestamp();
    let notes = req
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| format!("Rolled over from FY {}", req.source_year));

    let tx = conn.transaction()?;

    tx.execute(
        "INSERT OR IGNORE INTO tblFiscalYears (FiscalYear, Status, Notes, CreatedDate)
         VALUES (?1, 'Open', ?2, ?3)",
        params![req.target_year, notes, now],
    )?;
    ensure_fy_sequences(&tx, req.target_year)?;

    for (code, name, budget_cents, contingency) in &validated {
        let available_cents = compute_base_available(*budget_cents, *contingency);
        let status = if available_cents <= 0 {
            "Exhausted"
        } else {
            "Active"
        };
        tx.execute(
            "INSERT INTO tblAccounts (FiscalYear, AccountCode, AccountName, Budget, Contingency, Available, Status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                req.target_year,
                code,
                name,
                budget_cents,
                if *contingency { 1 } else { 0 },
                available_cents,
                status
            ],
        )?;
    }

    if req.close_source_year {
        tx.execute(
            "UPDATE tblFiscalYears SET Status = 'Closed', ClosedDate = ?1 WHERE FiscalYear = ?2",
            params![now, req.source_year],
        )?;
    }

    if req.set_as_default {
        tx.execute(
            "INSERT INTO tblSettings (Key, Value) VALUES ('fiscal_year', ?1)
             ON CONFLICT(Key) DO UPDATE SET Value = excluded.Value",
            params![req.target_year.to_string()],
        )?;
    }

    log_audit(
        &tx,
        actor,
        "Fiscal Year Rollover",
        "tblFiscalYears",
        req.target_year as i64,
        Some(&format!(
            "FY {} -> FY {}: {} accounts, Total Budget: {}, Source Closed: {}",
            req.source_year,
            req.target_year,
            validated.len(),
            format_currency(total_budget_cents),
            if req.close_source_year { "Yes" } else { "No" }
        )),
        ip,
    );

    tx.commit()?;

    Ok(RolloverResult {
        target_year: req.target_year,
        accounts_created: validated.len(),
        total_budget: cents_to_pesos(total_budget_cents),
        source_closed: req.close_source_year,
    })
}

// ============================================================================
// AUTH, USERS, SETTINGS & AUDIT
// ============================================================================

pub fn authenticate_user(
    conn: &Connection,
    username: &str,
    password: &str,
) -> ServiceResult<User> {
    let row = conn
        .query_row(
            "SELECT UserID, Username, Password, Role, FullName, IsActive, CreatedDate
             FROM tblUsers
             WHERE Username = ?1 AND IsActive = 1",
            params![username.trim()],
            |r| {
                let role_str: String = r.get(3)?;
                Ok((
                    User {
                        user_id: r.get(0)?,
                        username: r.get(1)?,
                        role: UserRole::from_str(&role_str),
                        full_name: r.get(4)?,
                        is_active: r.get::<_, i64>(5)? != 0,
                        created_date: r.get(6)?,
                    },
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;

    let (user, stored_hash) = row
        .ok_or_else(|| ServiceError::Validation("Invalid username or password".to_string()))?;

    if !verify_password(&stored_hash, password) {
        return Err(ServiceError::Validation(
            "Invalid username or password".to_string(),
        ));
    }

    if !is_hashed_password(&stored_hash) {
        if let Ok(hashed) = hash_password(password) {
            let _ = conn.execute(
                "UPDATE tblUsers SET Password = ?1 WHERE UserID = ?2",
                params![hashed, user.user_id],
            );
        }
    }

    Ok(user)
}

pub fn list_users(conn: &Connection) -> ServiceResult<Vec<User>> {
    let mut stmt = conn.prepare(
        "SELECT UserID, Username, Role, FullName, IsActive, CreatedDate
         FROM tblUsers
         ORDER BY UserID ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        let role_str: String = r.get(2)?;
        Ok(User {
            user_id: r.get(0)?,
            username: r.get(1)?,
            role: UserRole::from_str(&role_str),
            full_name: r.get(3)?,
            is_active: r.get::<_, i64>(4)? != 0,
            created_date: r.get(5)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn get_user(conn: &Connection, user_id: i64) -> ServiceResult<User> {
    conn.query_row(
        "SELECT UserID, Username, Role, FullName, IsActive, CreatedDate
         FROM tblUsers WHERE UserID = ?1",
        params![user_id],
        |r| {
            let role_str: String = r.get(2)?;
            Ok(User {
                user_id: r.get(0)?,
                username: r.get(1)?,
                role: UserRole::from_str(&role_str),
                full_name: r.get(3)?,
                is_active: r.get::<_, i64>(4)? != 0,
                created_date: r.get(5)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| ServiceError::NotFound("User not found".to_string()))
}

pub fn create_user(
    conn: &Connection,
    req: &CreateUserRequest,
    actor: &str,
    ip: Option<&str>,
) -> ServiceResult<User> {
    let username = req.username.trim();
    let full_name = req.full_name.trim();
    if username.len() < 3 {
        return Err(ServiceError::Validation(
            "Username must be at least 3 characters".to_string(),
        ));
    }
    if full_name.is_empty() {
        return Err(ServiceError::Validation(
            "Full Name is required".to_string(),
        ));
    }
    if req.password.len() < 6 {
        return Err(ServiceError::Validation(
            "Password must be at least 6 characters".to_string(),
        ));
    }
    let role = UserRole::parse_strict(req.role.trim()).ok_or_else(|| {
        ServiceError::Validation("Role must be Admin, Encoder, or Viewer".to_string())
    })?;

    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblUsers WHERE lower(Username) = lower(?1)",
        params![username],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Err(ServiceError::Conflict(format!(
            "Username '{}' already exists",
            username
        )));
    }

    let hashed = hash_password(&req.password).map_err(ServiceError::Validation)?;
    let now = now_timestamp();
    conn.execute(
        "INSERT INTO tblUsers (Username, Password, Role, FullName, IsActive, CreatedDate)
         VALUES (?1, ?2, ?3, ?4, 1, ?5)",
        params![username, hashed, role.as_str(), full_name, now],
    )?;
    let id = conn.last_insert_rowid();
    log_audit(
        conn,
        actor,
        "User Created",
        "tblUsers",
        id,
        Some(&format!("Username: {}, Role: {}", username, role.as_str())),
        ip,
    );
    get_user(conn, id)
}

pub fn update_user(
    conn: &Connection,
    user_id: i64,
    req: &UpdateUserRequest,
    actor: &str,
    ip: Option<&str>,
) -> ServiceResult<User> {
    let existing = get_user(conn, user_id)?;
    let full_name = req.full_name.trim();
    if full_name.is_empty() {
        return Err(ServiceError::Validation(
            "Full Name is required".to_string(),
        ));
    }
    let role = UserRole::parse_strict(req.role.trim()).ok_or_else(|| {
        ServiceError::Validation("Role must be Admin, Encoder, or Viewer".to_string())
    })?;

    if existing.role == UserRole::Admin
        && existing.is_active
        && (role != UserRole::Admin || !req.is_active)
    {
        let other_admins: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tblUsers WHERE Role = 'Admin' AND IsActive = 1 AND UserID <> ?1",
            params![user_id],
            |r| r.get(0),
        )?;
        if other_admins == 0 {
            return Err(ServiceError::Conflict(
                "Cannot demote or deactivate the last active Admin account".to_string(),
            ));
        }
    }

    if let Some(ref new_pwd) = req.new_password {
        if !new_pwd.is_empty() {
            if new_pwd.len() < 6 {
                return Err(ServiceError::Validation(
                    "New password must be at least 6 characters".to_string(),
                ));
            }
            let hashed = hash_password(new_pwd).map_err(ServiceError::Validation)?;
            conn.execute(
                "UPDATE tblUsers SET FullName = ?1, Role = ?2, IsActive = ?3, Password = ?4 WHERE UserID = ?5",
                params![full_name, role.as_str(), if req.is_active { 1 } else { 0 }, hashed, user_id],
            )?;
        } else {
            conn.execute(
                "UPDATE tblUsers SET FullName = ?1, Role = ?2, IsActive = ?3 WHERE UserID = ?4",
                params![full_name, role.as_str(), if req.is_active { 1 } else { 0 }, user_id],
            )?;
        }
    } else {
        conn.execute(
            "UPDATE tblUsers SET FullName = ?1, Role = ?2, IsActive = ?3 WHERE UserID = ?4",
            params![full_name, role.as_str(), if req.is_active { 1 } else { 0 }, user_id],
        )?;
    }

    log_audit(
        conn,
        actor,
        "User Updated",
        "tblUsers",
        user_id,
        Some(&format!(
            "Username: {}, Role: {}, Active: {}",
            existing.username,
            role.as_str(),
            req.is_active
        )),
        ip,
    );
    get_user(conn, user_id)
}

pub fn change_password(
    conn: &Connection,
    user_id: i64,
    req: &ChangePasswordRequest,
    actor: &str,
    ip: Option<&str>,
) -> ServiceResult<()> {
    if req.new_password.len() < 6 {
        return Err(ServiceError::Validation(
            "New password must be at least 6 characters".to_string(),
        ));
    }
    let stored: String = conn
        .query_row(
            "SELECT Password FROM tblUsers WHERE UserID = ?1",
            params![user_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| ServiceError::NotFound("User not found".to_string()))?;

    if !verify_password(&stored, &req.current_password) {
        return Err(ServiceError::Validation(
            "Current password is incorrect".to_string(),
        ));
    }

    let hashed = hash_password(&req.new_password).map_err(ServiceError::Validation)?;
    conn.execute(
        "UPDATE tblUsers SET Password = ?1 WHERE UserID = ?2",
        params![hashed, user_id],
    )?;
    log_audit(
        conn,
        actor,
        "Password Changed",
        "tblUsers",
        user_id,
        Some("User changed own password"),
        ip,
    );
    Ok(())
}

pub fn get_settings(conn: &Connection) -> ServiceResult<AppSettings> {
    let get_val = |key: &str, default: &str| -> String {
        conn.query_row(
            "SELECT Value FROM tblSettings WHERE Key = ?1",
            params![key],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_else(|_| default.to_string())
    };
    let current_year = current_calendar_year().to_string();
    Ok(AppSettings {
        office_name: get_val("office_name", "Provincial Government of Cagayan"),
        department_short: get_val("department_short", "PGC Office"),
        pr_prefix: get_val("pr_prefix", "1011-"),
        pr_approver: get_val("pr_approver", "Approving Officer"),
        obr_certifier: get_val("obr_certifier", "Budget Officer / Approving Officer"),
        dv_approver: get_val("dv_approver", "Provincial Treasurer / Approving Officer"),
        fiscal_year: get_val("fiscal_year", &current_year),
    })
}

pub fn update_settings(
    conn: &Connection,
    req: &AppSettings,
    actor: &str,
    ip: Option<&str>,
) -> ServiceResult<AppSettings> {
    if req.office_name.trim().is_empty() {
        return Err(ServiceError::Validation(
            "Office Name cannot be empty".to_string(),
        ));
    }
    let dept_short = if req.department_short.trim().is_empty() {
        req.office_name.trim()
    } else {
        req.department_short.trim()
    };
    let raw_prefix = req.pr_prefix.trim();
    let normalized_prefix = if raw_prefix.is_empty() {
        "1011-".to_string()
    } else if raw_prefix.ends_with('-') {
        raw_prefix.to_string()
    } else {
        format!("{}-", raw_prefix)
    };

    let pairs = [
        ("office_name", req.office_name.trim()),
        ("department_short", dept_short),
        ("pr_prefix", normalized_prefix.as_str()),
        ("pr_approver", req.pr_approver.trim()),
        ("obr_certifier", req.obr_certifier.trim()),
        ("dv_approver", req.dv_approver.trim()),
    ];
    for (k, v) in pairs {
        conn.execute(
            "INSERT INTO tblSettings (Key, Value) VALUES (?1, ?2)
             ON CONFLICT(Key) DO UPDATE SET Value = excluded.Value",
            params![k, v],
        )?;
    }

    // Apply updated PR Responsibility Center prefix immediately to PR sequences
    conn.execute(
        "UPDATE tblSequence SET Prefix = ?1 WHERE SeqName = 'PR' OR SeqName LIKE 'PR-%'",
        params![normalized_prefix],
    )?;

    // Only update default fiscal_year if it matches an existing Fiscal Year
    if let Ok(fy) = req.fiscal_year.trim().parse::<i32>() {
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tblFiscalYears WHERE FiscalYear = ?1",
            params![fy],
            |r| r.get(0),
        )?;
        if exists > 0 {
            conn.execute(
                "INSERT INTO tblSettings (Key, Value) VALUES ('fiscal_year', ?1)
                 ON CONFLICT(Key) DO UPDATE SET Value = excluded.Value",
                params![fy.to_string()],
            )?;
        }
    }
    log_audit(
        conn,
        actor,
        "Settings Updated",
        "tblSettings",
        0,
        Some(&format!(
            "Office: {}, PR Prefix: {}",
            req.office_name.trim(),
            normalized_prefix
        )),
        ip,
    );
    get_settings(conn)
}

pub fn log_audit(
    conn: &Connection,
    username: &str,
    action: &str,
    table_name: &str,
    record_id: i64,
    details: Option<&str>,
    ip_address: Option<&str>,
) {
    let _ = conn.execute(
        "INSERT INTO tblAuditTrail (Timestamp, Username, Action, TableName, RecordID, Details, IPAddress)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            now_timestamp(),
            username,
            action,
            table_name,
            record_id,
            details,
            ip_address
        ],
    );
}

// ============================================================================
// CHART OF ACCOUNTS
// ============================================================================

pub fn list_chart_of_accounts(conn: &Connection) -> ServiceResult<Vec<ChartOfAccount>> {
    let mut stmt = conn.prepare(
        "SELECT COAID, AccountCode, AccountName, Category
         FROM tblChartOfAccounts
         ORDER BY AccountCode ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(ChartOfAccount {
            coa_id: r.get(0)?,
            account_code: r.get(1)?,
            account_name: r.get(2)?,
            category: r.get(3)?,
        })
    })?;
    let mut items = Vec::new();
    for row in rows {
        items.push(row?);
    }
    Ok(items)
}

pub fn create_chart_of_account(
    conn: &Connection,
    req: &CreateChartOfAccountRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<ChartOfAccount> {
    let code = req.account_code.trim();
    let name = req.account_name.trim();
    if code.is_empty() || name.is_empty() {
        return Err(ServiceError::Validation(
            "Account code and account name are required".to_string(),
        ));
    }

    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblChartOfAccounts WHERE AccountCode = ?1",
        params![code],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Err(ServiceError::Conflict(format!(
            "Chart of Accounts code '{}' already exists",
            code
        )));
    }

    conn.execute(
        "INSERT INTO tblChartOfAccounts (AccountCode, AccountName, Category) VALUES (?1, ?2, ?3)",
        params![code, name, req.category.as_deref()],
    )?;
    let id = conn.last_insert_rowid();
    log_audit(
        conn,
        username,
        "COA Created",
        "tblChartOfAccounts",
        id,
        Some(&format!("Code: {} - {}", code, name)),
        ip,
    );

    Ok(ChartOfAccount {
        coa_id: id,
        account_code: code.to_string(),
        account_name: name.to_string(),
        category: req.category.clone(),
    })
}

// ============================================================================
// BUDGET ACCOUNTS
// ============================================================================

fn row_to_account(r: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    let budget_cents: i64 = r.get(5)?;
    let contingency = r.get::<_, i64>(6)? != 0;
    let available_cents: i64 = r.get(7)?;
    let unobligated_cents: i64 = r.get(9)?;
    let obligated_cents: i64 = r.get(10)?;
    let base_cents = compute_base_available(budget_cents, contingency);

    Ok(Account {
        account_id: r.get(0)?,
        fiscal_year: r.get(1)?,
        account_code: r.get(2)?,
        account_name: r.get(3)?,
        category: r.get(4)?,
        budget: cents_to_pesos(budget_cents),
        contingency,
        base_available: cents_to_pesos(base_cents),
        unobligated: cents_to_pesos(unobligated_cents),
        obligated: cents_to_pesos(obligated_cents),
        available: cents_to_pesos(available_cents),
        status: r.get(8)?,
    })
}

const ACCOUNT_SELECT: &str = "
    SELECT a.AccountID, a.FiscalYear, a.AccountCode, a.AccountName, c.Category,
           a.Budget, a.Contingency, a.Available, a.Status,
           COALESCE((SELECT SUM(p.TotalAmount) FROM tblPR p
                     WHERE p.FiscalYear = a.FiscalYear AND p.AccountCode = a.AccountCode
                       AND p.Status NOT IN ('Served', 'Cancelled')), 0) AS Unobligated,
           COALESCE((SELECT SUM(o.Amount) FROM tblOBR o
                     WHERE o.FiscalYear = a.FiscalYear AND o.AccountCode = a.AccountCode
                       AND o.Status != 'Cancelled'), 0) AS Obligated
    FROM tblAccounts a
    LEFT JOIN tblChartOfAccounts c ON c.AccountCode = a.AccountCode
";

pub fn list_accounts(conn: &Connection, fiscal_year: i32) -> ServiceResult<Vec<Account>> {
    let sql = format!(
        "{} WHERE a.FiscalYear = ?1 ORDER BY a.AccountCode ASC",
        ACCOUNT_SELECT
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![fiscal_year], row_to_account)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn get_account(conn: &Connection, account_id: i64) -> ServiceResult<Account> {
    let sql = format!("{} WHERE a.AccountID = ?1", ACCOUNT_SELECT);
    conn.query_row(&sql, params![account_id], row_to_account)
        .optional()?
        .ok_or_else(|| ServiceError::NotFound("Account not found".to_string()))
}

pub fn create_account(
    conn: &Connection,
    fiscal_year: i32,
    req: &CreateAccountRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<Account> {
    require_open_fy(conn, fiscal_year)?;
    let code = req.account_code.trim();
    if code.is_empty() {
        return Err(ServiceError::Validation("Account Code is required".to_string()));
    }
    if !req.budget.is_finite() || req.budget <= 0.0 {
        return Err(ServiceError::Validation(
            "Budget must be greater than zero".to_string(),
        ));
    }

    let coa_name: Option<String> = conn
        .query_row(
            "SELECT AccountName FROM tblChartOfAccounts WHERE AccountCode = ?1",
            params![code],
            |r| r.get(0),
        )
        .optional()?;
    let coa_name = coa_name.ok_or_else(|| {
        ServiceError::Validation(format!(
            "Account Code '{}' does not exist in Chart of Accounts",
            code
        ))
    })?;

    let existing: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblAccounts WHERE FiscalYear = ?1 AND AccountCode = ?2",
        params![fiscal_year, code],
        |r| r.get(0),
    )?;
    if existing > 0 {
        return Err(ServiceError::Conflict(format!(
            "Budget account '{}' already exists in FY {}",
            code, fiscal_year
        )));
    }

    let account_name = req
        .account_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&coa_name);

    let budget_cents = pesos_to_cents(req.budget);
    let available_cents = compute_base_available(budget_cents, req.contingency);
    let status = if available_cents <= 0 {
        "Exhausted"
    } else {
        "Active"
    };

    conn.execute(
        "INSERT INTO tblAccounts (FiscalYear, AccountCode, AccountName, Budget, Contingency, Available, Status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            fiscal_year,
            code,
            account_name,
            budget_cents,
            if req.contingency { 1 } else { 0 },
            available_cents,
            status
        ],
    )?;

    let account_id = conn.last_insert_rowid();
    log_audit(
        conn,
        username,
        "Account Created",
        "tblAccounts",
        account_id,
        Some(&format!(
            "FY {}, Code: {}, Budget: {}, Contingency: {}",
            fiscal_year,
            code,
            format_currency(budget_cents),
            if req.contingency { "Yes" } else { "No" }
        )),
        ip,
    );

    get_account(conn, account_id)
}

pub fn update_account(
    conn: &Connection,
    account_id: i64,
    req: &UpdateAccountRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<Account> {
    let existing = get_account(conn, account_id)?;
    let fy = existing.fiscal_year;
    require_open_fy(conn, fy)?;

    let code = req.account_code.trim();
    let name = req.account_name.trim();

    if code.is_empty() {
        return Err(ServiceError::Validation("Account Code is required".to_string()));
    }
    if name.is_empty() {
        return Err(ServiceError::Validation("Account Name is required".to_string()));
    }
    if !req.budget.is_finite() || req.budget <= 0.0 {
        return Err(ServiceError::Validation(
            "Budget must be greater than zero".to_string(),
        ));
    }

    if code != existing.account_code {
        let coa_exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tblChartOfAccounts WHERE AccountCode = ?1",
            params![code],
            |r| r.get(0),
        )?;
        if coa_exists == 0 {
            return Err(ServiceError::Validation(format!(
                "Account Code '{}' does not exist in Chart of Accounts",
                code
            )));
        }

        let pr_refs: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tblPR WHERE FiscalYear = ?1 AND AccountCode = ?2",
            params![fy, existing.account_code],
            |r| r.get(0),
        )?;
        let obr_refs: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tblOBR WHERE FiscalYear = ?1 AND AccountCode = ?2",
            params![fy, existing.account_code],
            |r| r.get(0),
        )?;
        let aug_refs: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tblAugmentations
             WHERE FiscalYear = ?1 AND (SourceAccountCode = ?2 OR DestinationAccountCode = ?2)",
            params![fy, existing.account_code],
            |r| r.get(0),
        )?;
        if pr_refs > 0 || obr_refs > 0 || aug_refs > 0 {
            return Err(ServiceError::Conflict(format!(
                "Cannot change Account Code '{}' in FY {} because it is referenced by {} PR(s), {} OBR(s), and {} augmentation(s)",
                existing.account_code, fy, pr_refs, obr_refs, aug_refs
            )));
        }

        let dup: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tblAccounts WHERE FiscalYear = ?1 AND AccountCode = ?2 AND AccountID <> ?3",
            params![fy, code, account_id],
            |r| r.get(0),
        )?;
        if dup > 0 {
            return Err(ServiceError::Conflict(format!(
                "Account Code '{}' already exists in FY {}",
                code, fy
            )));
        }
    }

    let old_budget_cents = pesos_to_cents(existing.budget);
    let budget_cents = pesos_to_cents(req.budget);
    let base_cents = compute_base_available(budget_cents, req.contingency);

    let total_obr_cents: i64 = conn.query_row(
        "SELECT COALESCE(SUM(Amount), 0) FROM tblOBR
         WHERE FiscalYear = ?1 AND AccountCode = ?2 AND Status != 'Cancelled'",
        params![fy, code],
        |r| r.get(0),
    )?;
    let available_cents = base_cents - total_obr_cents;
    let status = req
        .status
        .as_deref()
        .filter(|s| *s == "Active" || *s == "Exhausted")
        .unwrap_or(if available_cents <= 0 {
            "Exhausted"
        } else {
            "Active"
        });

    conn.execute(
        "UPDATE tblAccounts
         SET AccountCode = ?1, AccountName = ?2, Budget = ?3, Contingency = ?4, Available = ?5, Status = ?6
         WHERE AccountID = ?7",
        params![
            code,
            name,
            budget_cents,
            if req.contingency { 1 } else { 0 },
            available_cents,
            status,
            account_id
        ],
    )?;

    let reason_note = req
        .adjustment_reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|r| format!(" Reason: {}", r))
        .unwrap_or_default();
    let budget_change = if old_budget_cents != budget_cents {
        format!(
            "Budget: {} -> {}",
            format_currency(old_budget_cents),
            format_currency(budget_cents)
        )
    } else {
        format!("Budget: {}", format_currency(budget_cents))
    };

    log_audit(
        conn,
        username,
        if old_budget_cents != budget_cents {
            "Budget Adjusted"
        } else {
            "Account Updated"
        },
        "tblAccounts",
        account_id,
        Some(&format!(
            "FY {}, Code: {}, {}, Contingency: {}{}",
            fy,
            code,
            budget_change,
            if req.contingency { "Yes" } else { "No" },
            reason_note
        )),
        ip,
    );

    get_account(conn, account_id)
}

pub fn delete_account(
    conn: &Connection,
    account_id: i64,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<()> {
    let existing = get_account(conn, account_id)?;
    let fy = existing.fiscal_year;
    require_open_fy(conn, fy)?;

    let pr_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblPR WHERE FiscalYear = ?1 AND AccountCode = ?2",
        params![fy, existing.account_code],
        |r| r.get(0),
    )?;
    let obr_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblOBR WHERE FiscalYear = ?1 AND AccountCode = ?2",
        params![fy, existing.account_code],
        |r| r.get(0),
    )?;
    let aug_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblAugmentations
         WHERE FiscalYear = ?1 AND (SourceAccountCode = ?2 OR DestinationAccountCode = ?2)",
        params![fy, existing.account_code],
        |r| r.get(0),
    )?;

    if pr_count > 0 || obr_count > 0 || aug_count > 0 {
        return Err(ServiceError::Conflict(format!(
            "Cannot delete account '{}' in FY {} because it is referenced by {} PR(s), {} OBR(s), and {} augmentation(s)",
            existing.account_code, fy, pr_count, obr_count, aug_count
        )));
    }

    conn.execute(
        "DELETE FROM tblAccounts WHERE AccountID = ?1",
        params![account_id],
    )?;

    log_audit(
        conn,
        username,
        "Account Deleted",
        "tblAccounts",
        account_id,
        Some(&format!(
            "FY {}, Code: {} - {}",
            fy, existing.account_code, existing.account_name
        )),
        ip,
    );

    Ok(())
}

/// Reconcile stored Available and Status for all accounts in a Fiscal Year from active tblOBR sums.
pub fn recalculate_all_available(
    conn: &Connection,
    fiscal_year: i32,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<usize> {
    require_open_fy(conn, fiscal_year)?;
    let accounts = list_accounts(conn, fiscal_year)?;
    let mut updated = 0usize;
    for acc in accounts {
        recompute_account_available(conn, fiscal_year, &acc.account_code)?;
        updated += 1;
    }

    log_audit(
        conn,
        username,
        "Budgets Recalculated",
        "tblAccounts",
        fiscal_year as i64,
        Some(&format!("FY {}: Recalculated {} accounts", fiscal_year, updated)),
        ip,
    );

    Ok(updated)
}

pub fn get_account_ledger(conn: &Connection, account_id: i64) -> ServiceResult<AccountLedgerResponse> {
    let account = get_account(conn, account_id)?;
    let fy = account.fiscal_year;
    let code = &account.account_code;
    let mut entries: Vec<AccountLedgerEntry> = Vec::new();

    {
        let mut stmt = conn.prepare(
            "SELECT PRDate, PRNumber, Payee, Purpose, TotalAmount, Status
             FROM tblPR WHERE FiscalYear = ?1 AND AccountCode = ?2",
        )?;
        let rows = stmt.query_map(params![fy, code], |r| {
            let amt: i64 = r.get(4)?;
            let payee: String = r.get(2)?;
            let purpose: String = r.get(3)?;
            Ok(AccountLedgerEntry {
                date: r.get(0)?,
                kind: "PR".to_string(),
                reference: r.get(1)?,
                particulars: format!("{} — {}", payee, purpose),
                amount: cents_to_pesos(amt),
                status: r.get(5)?,
            })
        })?;
        for r in rows {
            entries.push(r?);
        }
    }

    {
        let mut stmt = conn.prepare(
            "SELECT OBRDate, OBRNumber, Payee, Purpose, Amount, Status
             FROM tblOBR WHERE FiscalYear = ?1 AND AccountCode = ?2",
        )?;
        let rows = stmt.query_map(params![fy, code], |r| {
            let amt: i64 = r.get(4)?;
            let payee: String = r.get(2)?;
            let purpose: String = r.get(3)?;
            Ok(AccountLedgerEntry {
                date: r.get(0)?,
                kind: "OBR".to_string(),
                reference: r.get(1)?,
                particulars: format!("{} — {}", payee, purpose),
                amount: cents_to_pesos(amt),
                status: r.get(5)?,
            })
        })?;
        for r in rows {
            entries.push(r?);
        }
    }

    {
        // Multi-line augmentations
        let mut stmt = conn.prepare(
            "SELECT a.AugmentationDate, a.AugmentationID, l.Direction, l.Amount, a.Justification
             FROM tblAugmentationLines l
             JOIN tblAugmentations a ON a.AugmentationID = l.AugmentationID
             WHERE a.FiscalYear = ?1 AND l.AccountCode = ?2",
        )?;
        let rows = stmt.query_map(params![fy, code], |r| {
            let dir: String = r.get(2)?;
            let amt: i64 = r.get(3)?;
            let just: String = r.get(4)?;
            let is_in = dir == "TO";
            Ok(AccountLedgerEntry {
                date: r.get(0)?,
                kind: if is_in {
                    "Augmentation In".to_string()
                } else {
                    "Augmentation Out".to_string()
                },
                reference: format!("AUG-{:03}", r.get::<_, i64>(1)?),
                particulars: just,
                amount: if is_in {
                    cents_to_pesos(amt)
                } else {
                    -cents_to_pesos(amt)
                },
                status: "Completed".to_string(),
            })
        })?;
        for r in rows {
            entries.push(r?);
        }

        // Legacy 1-to-1 augmentations without child lines
        let mut stmt_legacy = conn.prepare(
            "SELECT a.AugmentationDate, a.AugmentationID, a.SourceAccountCode, a.DestinationAccountCode, a.Amount, a.Justification
             FROM tblAugmentations a
             WHERE a.FiscalYear = ?1
               AND (a.SourceAccountCode = ?2 OR a.DestinationAccountCode = ?2)
               AND NOT EXISTS (SELECT 1 FROM tblAugmentationLines l WHERE l.AugmentationID = a.AugmentationID)",
        )?;
        let rows_legacy = stmt_legacy.query_map(params![fy, code], |r| {
            let src: String = r.get(2)?;
            let dst: String = r.get(3)?;
            let amt: i64 = r.get(4)?;
            let just: String = r.get(5)?;
            let is_in = dst == *code;
            Ok(AccountLedgerEntry {
                date: r.get(0)?,
                kind: if is_in {
                    "Augmentation In".to_string()
                } else {
                    "Augmentation Out".to_string()
                },
                reference: format!("AUG-{:03}", r.get::<_, i64>(1)?),
                particulars: format!("{} ({} → {})", just, src, dst),
                amount: if is_in {
                    cents_to_pesos(amt)
                } else {
                    -cents_to_pesos(amt)
                },
                status: "Completed".to_string(),
            })
        })?;
        for r in rows_legacy {
            entries.push(r?);
        }
    }

    entries.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| b.reference.cmp(&a.reference)));

    Ok(AccountLedgerResponse { account, entries })
}

// ============================================================================
// PURCHASE REQUESTS (PR + ITEMS)
// ============================================================================

pub fn list_prs(conn: &Connection, fiscal_year: i32) -> ServiceResult<Vec<PurchaseRequest>> {
    let mut stmt = conn.prepare(
        "SELECT
            p.PRID, p.FiscalYear, p.PRNumber, p.PRDate, p.Department, p.FundSource, p.AIPCode,
            p.AccountCode, p.Payee, p.Purpose, p.TotalAmount, p.Status,
            p.CreatedBy, p.CreatedDate, p.Remarks, p.CancelReason, COUNT(i.ItemID) AS ItemCount
         FROM tblPR p
         LEFT JOIN tblPRItems i ON p.PRID = i.PRID
         WHERE p.FiscalYear = ?1
         GROUP BY p.PRID
         ORDER BY p.PRID DESC",
    )?;
    let rows = stmt.query_map(params![fiscal_year], |r| {
        let total_cents: i64 = r.get(10)?;
        Ok(PurchaseRequest {
            pr_id: r.get(0)?,
            fiscal_year: r.get(1)?,
            pr_number: r.get(2)?,
            pr_date: r.get(3)?,
            department: r.get(4)?,
            fund_source: r.get(5)?,
            aip_code: r.get(6)?,
            account_code: r.get(7)?,
            payee: r.get(8)?,
            purpose: r.get(9)?,
            total_amount: cents_to_pesos(total_cents),
            status: r.get(11)?,
            created_by: r.get(12)?,
            created_date: r.get(13)?,
            remarks: r.get(14)?,
            cancel_reason: r.get(15)?,
            item_count: r.get(16)?,
            items: None,
        })
    })?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn get_pr(conn: &Connection, pr_id: i64) -> ServiceResult<PurchaseRequest> {
    let mut pr = conn
        .query_row(
            "SELECT
                PRID, FiscalYear, PRNumber, PRDate, Department, FundSource, AIPCode,
                AccountCode, Payee, Purpose, TotalAmount, Status,
                CreatedBy, CreatedDate, Remarks, CancelReason
             FROM tblPR WHERE PRID = ?1",
            params![pr_id],
            |r| {
                let total_cents: i64 = r.get(10)?;
                Ok(PurchaseRequest {
                    pr_id: r.get(0)?,
                    fiscal_year: r.get(1)?,
                    pr_number: r.get(2)?,
                    pr_date: r.get(3)?,
                    department: r.get(4)?,
                    fund_source: r.get(5)?,
                    aip_code: r.get(6)?,
                    account_code: r.get(7)?,
                    payee: r.get(8)?,
                    purpose: r.get(9)?,
                    total_amount: cents_to_pesos(total_cents),
                    status: r.get(11)?,
                    created_by: r.get(12)?,
                    created_date: r.get(13)?,
                    remarks: r.get(14)?,
                    cancel_reason: r.get(15)?,
                    item_count: 0,
                    items: None,
                })
            },
        )
        .optional()?
        .ok_or_else(|| ServiceError::NotFound("Purchase Request not found".to_string()))?;

    let mut stmt = conn.prepare(
        "SELECT ItemID, PRID, LineNumber, Unit, Description, Quantity, UnitCost, TotalCost
         FROM tblPRItems WHERE PRID = ?1 ORDER BY LineNumber ASC",
    )?;
    let rows = stmt.query_map(params![pr_id], |r| {
        let unit_cost_cents: i64 = r.get(6)?;
        let total_cost_cents: i64 = r.get(7)?;
        Ok(PRItem {
            item_id: r.get(0)?,
            pr_id: r.get(1)?,
            line_number: r.get(2)?,
            unit: r.get(3)?,
            description: r.get(4)?,
            quantity: r.get(5)?,
            unit_cost: cents_to_pesos(unit_cost_cents),
            total_cost: cents_to_pesos(total_cost_cents),
        })
    })?;

    let mut items = Vec::new();
    for r in rows {
        items.push(r?);
    }
    pr.item_count = items.len() as i64;
    pr.items = Some(items);
    Ok(pr)
}

fn validate_pr_request(
    conn: &Connection,
    fiscal_year: i32,
    req: &SavePRRequest,
) -> ServiceResult<i64> {
    if req.department.trim().is_empty() {
        return Err(ServiceError::Validation(
            "Please enter Department/Office".to_string(),
        ));
    }
    let acc_code = req.account_code.trim();
    if acc_code.is_empty() {
        return Err(ServiceError::Validation(
            "Please select Account Code".to_string(),
        ));
    }
    let acc_exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblAccounts WHERE FiscalYear = ?1 AND AccountCode = ?2",
        params![fiscal_year, acc_code],
        |r| r.get(0),
    )?;
    if acc_exists == 0 {
        return Err(ServiceError::Validation(format!(
            "Budget account '{}' does not exist in FY {}",
            acc_code, fiscal_year
        )));
    }

    if req.payee.trim().is_empty() {
        return Err(ServiceError::Validation("Please enter Payee".to_string()));
    }
    if req.items.is_empty() {
        return Err(ServiceError::Validation(
            "Please add line items".to_string(),
        ));
    }
    if let Some(ref status) = req.status {
        let s = status.trim();
        if !s.is_empty() && !matches!(s, "Draft" | "Pending" | "Approved") {
            return Err(ServiceError::Validation(
                "PR status must be Draft, Pending, or Approved".to_string(),
            ));
        }
    }

    let mut total_cents: i64 = 0;
    for (idx, item) in req.items.iter().enumerate() {
        if item.unit.trim().is_empty() || item.description.trim().is_empty() {
            return Err(ServiceError::Validation(format!(
                "Line item {} requires unit and description",
                idx + 1
            )));
        }
        if !item.quantity.is_finite()
            || !item.unit_cost.is_finite()
            || item.quantity <= 0.0
            || item.unit_cost <= 0.0
        {
            return Err(ServiceError::Validation(format!(
                "Line item {} must have positive quantity and unit cost",
                idx + 1
            )));
        }
        let unit_cost_cents = pesos_to_cents(item.unit_cost);
        let line_total = ((item.quantity * unit_cost_cents as f64).round()) as i64;
        total_cents += line_total;
    }

    if total_cents <= 0 {
        return Err(ServiceError::Validation(
            "Please add line items with valid amounts".to_string(),
        ));
    }
    Ok(total_cents)
}

pub fn create_pr(
    conn: &mut Connection,
    fiscal_year: i32,
    req: &SavePRRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<PurchaseRequest> {
    require_open_fy(conn, fiscal_year)?;
    let total_cents = validate_pr_request(conn, fiscal_year, req)?;
    let tx = conn.transaction()?;

    let pr_number = next_sequence_number(&tx, "PR", fiscal_year)?;
    let pr_date = req
        .pr_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(today_date);
    let status = req
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Draft");
    let created_date = now_timestamp();

    tx.execute(
        "INSERT INTO tblPR (
            FiscalYear, PRNumber, PRDate, Department, FundSource, AIPCode,
            AccountCode, Payee, Purpose, TotalAmount, Status,
            CreatedBy, CreatedDate, Remarks
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            fiscal_year,
            pr_number,
            pr_date,
            req.department.trim(),
            req.fund_source.trim(),
            req.aip_code.as_deref().map(str::trim),
            req.account_code.trim(),
            req.payee.trim(),
            req.purpose.trim(),
            total_cents,
            status,
            username,
            created_date,
            req.remarks.as_deref().map(str::trim),
        ],
    )?;
    let pr_id = tx.last_insert_rowid();

    for (idx, item) in req.items.iter().enumerate() {
        let unit_cost_cents = pesos_to_cents(item.unit_cost);
        let line_total_cents = ((item.quantity * unit_cost_cents as f64).round()) as i64;
        tx.execute(
            "INSERT INTO tblPRItems (PRID, LineNumber, Unit, Description, Quantity, UnitCost, TotalCost)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                pr_id,
                (idx + 1) as i64,
                item.unit.trim(),
                item.description.trim(),
                item.quantity,
                unit_cost_cents,
                line_total_cents
            ],
        )?;
    }

    log_audit(
        &tx,
        username,
        "PR Created",
        "tblPR",
        pr_id,
        Some(&format!("FY {}, PR: {}", fiscal_year, pr_number)),
        ip,
    );
    tx.commit()?;

    get_pr(conn, pr_id)
}

pub fn update_pr(
    conn: &mut Connection,
    pr_id: i64,
    req: &SavePRRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<PurchaseRequest> {
    let existing = get_pr(conn, pr_id)?;
    let fy = existing.fiscal_year;
    require_open_fy(conn, fy)?;
    if existing.status == "Served" || existing.status == "Cancelled" {
        return Err(ServiceError::Conflict(format!(
            "Cannot edit Purchase Request '{}' because its status is '{}'",
            existing.pr_number, existing.status
        )));
    }

    let total_cents = validate_pr_request(conn, fy, req)?;
    let tx = conn.transaction()?;

    let pr_date = req
        .pr_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.pr_date);
    let status = req
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.status);

    tx.execute(
        "UPDATE tblPR SET
            PRDate = ?1, Department = ?2, FundSource = ?3, AIPCode = ?4,
            AccountCode = ?5, Payee = ?6, Purpose = ?7, TotalAmount = ?8,
            Status = ?9, Remarks = ?10
         WHERE PRID = ?11",
        params![
            pr_date,
            req.department.trim(),
            req.fund_source.trim(),
            req.aip_code.as_deref().map(str::trim),
            req.account_code.trim(),
            req.payee.trim(),
            req.purpose.trim(),
            total_cents,
            status,
            req.remarks.as_deref().map(str::trim),
            pr_id
        ],
    )?;

    tx.execute("DELETE FROM tblPRItems WHERE PRID = ?1", params![pr_id])?;
    for (idx, item) in req.items.iter().enumerate() {
        let unit_cost_cents = pesos_to_cents(item.unit_cost);
        let line_total_cents = ((item.quantity * unit_cost_cents as f64).round()) as i64;
        tx.execute(
            "INSERT INTO tblPRItems (PRID, LineNumber, Unit, Description, Quantity, UnitCost, TotalCost)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                pr_id,
                (idx + 1) as i64,
                item.unit.trim(),
                item.description.trim(),
                item.quantity,
                unit_cost_cents,
                line_total_cents
            ],
        )?;
    }

    log_audit(
        &tx,
        username,
        "PR Updated",
        "tblPR",
        pr_id,
        Some(&format!("FY {}, PR: {}", fy, existing.pr_number)),
        ip,
    );
    tx.commit()?;

    get_pr(conn, pr_id)
}

pub fn cancel_pr(
    conn: &Connection,
    pr_id: i64,
    reason: &str,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<PurchaseRequest> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(ServiceError::Validation(
            "Cancellation reason is required".to_string(),
        ));
    }
    let existing = get_pr(conn, pr_id)?;
    require_open_fy(conn, existing.fiscal_year)?;
    if existing.status == "Served" || existing.status == "Cancelled" {
        return Err(ServiceError::Conflict(format!(
            "Cannot cancel PR '{}' with status '{}'",
            existing.pr_number, existing.status
        )));
    }
    let active_obr: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblOBR WHERE PRID = ?1 AND Status != 'Cancelled'",
        params![pr_id],
        |r| r.get(0),
    )?;
    if active_obr > 0 {
        return Err(ServiceError::Conflict(
            "Cannot cancel PR that has an active Obligation Request (OBR)".to_string(),
        ));
    }

    conn.execute(
        "UPDATE tblPR SET Status = 'Cancelled', CancelReason = ?1 WHERE PRID = ?2",
        params![reason, pr_id],
    )?;
    log_audit(
        conn,
        username,
        "PR Cancelled",
        "tblPR",
        pr_id,
        Some(&format!(
            "FY {}, PR: {} Reason: {}",
            existing.fiscal_year, existing.pr_number, reason
        )),
        ip,
    );
    get_pr(conn, pr_id)
}

pub fn delete_pr(
    conn: &Connection,
    pr_id: i64,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<()> {
    let existing = get_pr(conn, pr_id)?;
    require_open_fy(conn, existing.fiscal_year)?;
    let obr_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblOBR WHERE PRID = ?1",
        params![pr_id],
        |r| r.get(0),
    )?;
    if obr_count > 0 {
        return Err(ServiceError::Conflict(
            "Cannot delete PR that already has an Obligation Request (OBR)".to_string(),
        ));
    }

    conn.execute("DELETE FROM tblPR WHERE PRID = ?1", params![pr_id])?;
    log_audit(
        conn,
        username,
        "PR Deleted",
        "tblPR",
        pr_id,
        Some(&format!("FY {}, PR: {}", existing.fiscal_year, existing.pr_number)),
        ip,
    );
    Ok(())
}

// ============================================================================
// OBLIGATION REQUESTS (OBR)
// ============================================================================

fn row_to_obr(r: &rusqlite::Row<'_>) -> rusqlite::Result<ObligationRequest> {
    let amount_cents: i64 = r.get(9)?;
    Ok(ObligationRequest {
        obr_id: r.get(0)?,
        fiscal_year: r.get(1)?,
        obr_number: r.get(2)?,
        obr_date: r.get(3)?,
        pr_id: r.get(4)?,
        pr_number: r.get(5)?,
        account_code: r.get(6)?,
        payee: r.get(7)?,
        purpose: r.get(8)?,
        amount: cents_to_pesos(amount_cents),
        status: r.get(10)?,
        created_by: r.get(11)?,
        created_date: r.get(12)?,
        cancel_reason: r.get(13)?,
    })
}

pub fn list_obrs(conn: &Connection, fiscal_year: i32) -> ServiceResult<Vec<ObligationRequest>> {
    let mut stmt = conn.prepare(
        "SELECT OBRID, FiscalYear, OBRNumber, OBRDate, PRID, PRNumber, AccountCode,
                Payee, Purpose, Amount, Status, CreatedBy, CreatedDate, CancelReason
         FROM tblOBR WHERE FiscalYear = ?1 ORDER BY OBRID DESC",
    )?;
    let rows = stmt.query_map(params![fiscal_year], row_to_obr)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn get_obr(conn: &Connection, obr_id: i64) -> ServiceResult<ObligationRequest> {
    conn.query_row(
        "SELECT OBRID, FiscalYear, OBRNumber, OBRDate, PRID, PRNumber, AccountCode,
                Payee, Purpose, Amount, Status, CreatedBy, CreatedDate, CancelReason
         FROM tblOBR WHERE OBRID = ?1",
        params![obr_id],
        row_to_obr,
    )
    .optional()?
    .ok_or_else(|| ServiceError::NotFound("Obligation Request not found".to_string()))
}

pub fn convert_pr_to_obr(
    conn: &mut Connection,
    req: &ConvertPRToOBRRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<ConvertPRToOBRResponse> {
    if !req.amount.is_finite() || req.amount <= 0.0 {
        return Err(ServiceError::Validation(
            "OBR amount must be greater than zero".to_string(),
        ));
    }

    let pr = get_pr(conn, req.pr_id)?;
    let fy = pr.fiscal_year;
    require_open_fy(conn, fy)?;
    if pr.status == "Served" || pr.status == "Cancelled" {
        return Err(ServiceError::Conflict(format!(
            "Cannot convert PR '{}' to OBR because its status is '{}'",
            pr.pr_number, pr.status
        )));
    }

    let active_obr_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblOBR WHERE PRID = ?1 AND Status != 'Cancelled'",
        params![pr.pr_id],
        |r| r.get(0),
    )?;
    if active_obr_count > 0 {
        return Err(ServiceError::Conflict(format!(
            "PR '{}' already has an active Obligation Request",
            pr.pr_number
        )));
    }

    let amount_cents = pesos_to_cents(req.amount);

    let available_cents: i64 = conn
        .query_row(
            "SELECT Available FROM tblAccounts WHERE FiscalYear = ?1 AND AccountCode = ?2",
            params![fy, pr.account_code],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| {
            ServiceError::NotFound(format!(
                "Budget account '{}' not found in FY {}",
                pr.account_code, fy
            ))
        })?;

    if amount_cents > available_cents && !req.force_over_budget {
        return Ok(ConvertPRToOBRResponse::BudgetWarning {
            requested: cents_to_pesos(amount_cents),
            available: cents_to_pesos(available_cents),
            message: format!(
                "Insufficient budget! Requested: {}, Available: {}. Continue anyway?",
                format_currency(amount_cents),
                format_currency(available_cents)
            ),
        });
    }

    let tx = conn.transaction()?;
    let obr_number = next_sequence_number(&tx, "OBR", fy)?;
    let obr_date = req
        .obr_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(today_date);
    let created_date = now_timestamp();

    tx.execute(
        "INSERT INTO tblOBR (
            FiscalYear, OBRNumber, OBRDate, PRID, PRNumber, AccountCode,
            Payee, Purpose, Amount, Status, CreatedBy, CreatedDate
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'Approved', ?10, ?11)",
        params![
            fy,
            obr_number,
            obr_date,
            pr.pr_id,
            pr.pr_number,
            pr.account_code,
            pr.payee,
            pr.purpose,
            amount_cents,
            username,
            created_date
        ],
    )?;
    let obr_id = tx.last_insert_rowid();

    tx.execute(
        "UPDATE tblPR SET Status = 'Served' WHERE PRID = ?1",
        params![pr.pr_id],
    )?;
    recompute_account_available(&tx, fy, &pr.account_code)?;

    log_audit(
        &tx,
        username,
        "OBR Created",
        "tblOBR",
        obr_id,
        Some(&format!(
            "FY {}, PR: {} Amount: {}",
            fy,
            pr.pr_number,
            format_currency(amount_cents)
        )),
        ip,
    );

    tx.commit()?;

    let obr = get_obr(conn, obr_id)?;
    Ok(ConvertPRToOBRResponse::Created { obr })
}

pub fn create_direct_obr(
    conn: &mut Connection,
    fiscal_year: i32,
    req: &CreateDirectOBRRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<ConvertPRToOBRResponse> {
    require_open_fy(conn, fiscal_year)?;
    let code = req.account_code.trim();
    let payee = req.payee.trim();
    let purpose = req.purpose.trim();

    if code.is_empty() || payee.is_empty() || purpose.is_empty() {
        return Err(ServiceError::Validation(
            "Account Code, Payee, and Purpose are required".to_string(),
        ));
    }
    if !req.amount.is_finite() || req.amount <= 0.0 {
        return Err(ServiceError::Validation(
            "OBR amount must be greater than zero".to_string(),
        ));
    }

    let available_cents: i64 = conn
        .query_row(
            "SELECT Available FROM tblAccounts WHERE FiscalYear = ?1 AND AccountCode = ?2",
            params![fiscal_year, code],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| {
            ServiceError::NotFound(format!(
                "Budget account '{}' not found in FY {}",
                code, fiscal_year
            ))
        })?;

    let amount_cents = pesos_to_cents(req.amount);
    if amount_cents > available_cents && !req.force_over_budget {
        return Ok(ConvertPRToOBRResponse::BudgetWarning {
            requested: cents_to_pesos(amount_cents),
            available: cents_to_pesos(available_cents),
            message: format!(
                "Insufficient budget! Requested: {}, Available: {}. Continue anyway?",
                format_currency(amount_cents),
                format_currency(available_cents)
            ),
        });
    }

    let tx = conn.transaction()?;
    let obr_number = next_sequence_number(&tx, "OBR", fiscal_year)?;
    let obr_date = req
        .obr_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(today_date);
    let created_date = now_timestamp();

    tx.execute(
        "INSERT INTO tblOBR (
            FiscalYear, OBRNumber, OBRDate, PRID, PRNumber, AccountCode,
            Payee, Purpose, Amount, Status, CreatedBy, CreatedDate
         ) VALUES (?1, ?2, ?3, NULL, NULL, ?4, ?5, ?6, ?7, 'Approved', ?8, ?9)",
        params![
            fiscal_year,
            obr_number,
            obr_date,
            code,
            payee,
            purpose,
            amount_cents,
            username,
            created_date
        ],
    )?;
    let obr_id = tx.last_insert_rowid();

    recompute_account_available(&tx, fiscal_year, code)?;

    log_audit(
        &tx,
        username,
        "OBR Created",
        "tblOBR",
        obr_id,
        Some(&format!(
            "FY {}, Direct OBR {} ({}) Amount: {}",
            fiscal_year,
            obr_number,
            code,
            format_currency(amount_cents)
        )),
        ip,
    );

    tx.commit()?;
    let obr = get_obr(conn, obr_id)?;
    Ok(ConvertPRToOBRResponse::Created { obr })
}

pub fn cancel_obr(
    conn: &mut Connection,
    obr_id: i64,
    req: &CancelVoucherRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<ObligationRequest> {
    let reason = req.reason.trim();
    if reason.is_empty() {
        return Err(ServiceError::Validation(
            "Cancellation reason is required".to_string(),
        ));
    }

    let obr = get_obr(conn, obr_id)?;
    require_open_fy(conn, obr.fiscal_year)?;
    if obr.status == "Cancelled" {
        return Err(ServiceError::Conflict(format!(
            "OBR '{}' is already cancelled",
            obr.obr_number
        )));
    }
    if obr.status == "Paid" {
        return Err(ServiceError::Conflict(
            "Cannot cancel a Paid OBR. Cancel its Disbursement Voucher first.".to_string(),
        ));
    }
    let active_dv: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblDV WHERE OBRID = ?1 AND Status != 'Cancelled'",
        params![obr_id],
        |r| r.get(0),
    )?;
    if active_dv > 0 {
        return Err(ServiceError::Conflict(
            "Cannot cancel OBR with an active Disbursement Voucher. Cancel the DV first.".to_string(),
        ));
    }

    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE tblOBR SET Status = 'Cancelled', CancelReason = ?1 WHERE OBRID = ?2",
        params![reason, obr_id],
    )?;
    recompute_account_available(&tx, obr.fiscal_year, &obr.account_code)?;

    let reopen = req.reopen_pr.unwrap_or(true);
    if reopen {
        if let Some(pr_id) = obr.pr_id {
            tx.execute(
                "UPDATE tblPR SET Status = 'Approved' WHERE PRID = ?1 AND Status = 'Served'",
                params![pr_id],
            )?;
        }
    }

    log_audit(
        &tx,
        username,
        "OBR Cancelled",
        "tblOBR",
        obr_id,
        Some(&format!(
            "FY {}, OBR: {} Amount restored: {} Reason: {}",
            obr.fiscal_year,
            obr.obr_number,
            format_currency(pesos_to_cents(obr.amount)),
            reason
        )),
        ip,
    );
    tx.commit()?;

    get_obr(conn, obr_id)
}

// ============================================================================
// BUDGET AUGMENTATIONS (TRANSFERS)
// ============================================================================

fn load_augmentation_lines(
    conn: &Connection,
    aug_id: i64,
    fiscal_year: i32,
    fallback_src: &str,
    fallback_dst: &str,
    fallback_amount: f64,
) -> ServiceResult<(Vec<AugmentationLine>, Vec<AugmentationLine>)> {
    let mut stmt = conn.prepare(
        "SELECT LineID, Direction, AccountCode, AccountName, Amount
         FROM tblAugmentationLines
         WHERE AugmentationID = ?1
         ORDER BY LineID ASC",
    )?;
    let rows = stmt.query_map(params![aug_id], |r| {
        let amt_cents: i64 = r.get(4)?;
        Ok(AugmentationLine {
            line_id: r.get(0)?,
            direction: r.get(1)?,
            account_code: r.get(2)?,
            account_name: r.get(3)?,
            amount: cents_to_pesos(amt_cents),
        })
    })?;

    let mut sources = Vec::new();
    let mut destinations = Vec::new();
    for r in rows {
        let line = r?;
        if line.direction == "FROM" {
            sources.push(line);
        } else {
            destinations.push(line);
        }
    }

    // Legacy 1-to-1 fallback if no child lines were saved
    if sources.is_empty() && destinations.is_empty() {
        let lookup_name = |code: &str| -> String {
            conn.query_row(
                "SELECT AccountName FROM tblAccounts WHERE FiscalYear = ?1 AND AccountCode = ?2",
                params![fiscal_year, code],
                |r| r.get::<_, String>(0),
            )
            .or_else(|_| {
                conn.query_row(
                    "SELECT AccountName FROM tblChartOfAccounts WHERE AccountCode = ?1",
                    params![code],
                    |r| r.get::<_, String>(0),
                )
            })
            .unwrap_or_else(|_| code.to_string())
        };
        sources.push(AugmentationLine {
            line_id: 0,
            direction: "FROM".to_string(),
            account_code: fallback_src.to_string(),
            account_name: lookup_name(fallback_src),
            amount: fallback_amount,
        });
        destinations.push(AugmentationLine {
            line_id: 0,
            direction: "TO".to_string(),
            account_code: fallback_dst.to_string(),
            account_name: lookup_name(fallback_dst),
            amount: fallback_amount,
        });
    }

    Ok((sources, destinations))
}

fn hydrate_augmentation(
    conn: &Connection,
    mut aug: Augmentation,
) -> ServiceResult<Augmentation> {
    let (sources, destinations) = load_augmentation_lines(
        conn,
        aug.augmentation_id,
        aug.fiscal_year,
        &aug.source_account_code,
        &aug.destination_account_code,
        aug.amount,
    )?;
    aug.sources = sources;
    aug.destinations = destinations;
    Ok(aug)
}

fn row_to_augmentation(r: &rusqlite::Row<'_>) -> rusqlite::Result<Augmentation> {
    let amount_cents: i64 = r.get(4)?;
    Ok(Augmentation {
        augmentation_id: r.get(0)?,
        fiscal_year: r.get(1)?,
        source_account_code: r.get(2)?,
        destination_account_code: r.get(3)?,
        amount: cents_to_pesos(amount_cents),
        justification: r.get(5)?,
        prepared_by: r.get(6)?,
        augmentation_date: r.get(7)?,
        created_date: r.get(8)?,
        office_name: r.get(9)?,
        allotment_class: r.get(10)?,
        aro_number: r.get(11)?,
        fund_reason: r.get::<_, Option<i64>>(12)?.unwrap_or(1),
        signatory_name: r.get(13)?,
        signatory_title: r.get(14)?,
        sources: Vec::new(),
        destinations: Vec::new(),
    })
}

pub fn list_augmentations(conn: &Connection, fiscal_year: i32) -> ServiceResult<Vec<Augmentation>> {
    let mut stmt = conn.prepare(
        "SELECT AugmentationID, FiscalYear, SourceAccountCode, DestinationAccountCode, Amount,
                Justification, PreparedBy, AugmentationDate, CreatedDate,
                OfficeName, AllotmentClass, AroNumber, FundReason, SignatoryName, SignatoryTitle
         FROM tblAugmentations
         WHERE FiscalYear = ?1
         ORDER BY AugmentationID DESC",
    )?;
    let raw: Vec<Augmentation> = stmt
        .query_map(params![fiscal_year], row_to_augmentation)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);

    let mut out = Vec::with_capacity(raw.len());
    for aug in raw {
        out.push(hydrate_augmentation(conn, aug)?);
    }
    Ok(out)
}

pub fn get_augmentation(conn: &Connection, aug_id: i64) -> ServiceResult<Augmentation> {
    let aug = conn
        .query_row(
            "SELECT AugmentationID, FiscalYear, SourceAccountCode, DestinationAccountCode, Amount,
                    Justification, PreparedBy, AugmentationDate, CreatedDate,
                    OfficeName, AllotmentClass, AroNumber, FundReason, SignatoryName, SignatoryTitle
             FROM tblAugmentations
             WHERE AugmentationID = ?1",
            params![aug_id],
            row_to_augmentation,
        )
        .optional()?
        .ok_or_else(|| ServiceError::NotFound("Augmentation request not found".to_string()))?;
    hydrate_augmentation(conn, aug)
}

pub fn create_augmentation(
    conn: &mut Connection,
    fiscal_year: i32,
    req: &CreateAugmentationRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<Augmentation> {
    require_open_fy(conn, fiscal_year)?;
    let justification = req.justification.trim();
    if justification.is_empty() {
        return Err(ServiceError::Validation(
            "Justification is required for budget augmentation".to_string(),
        ));
    }

    // Build normalized FROM and TO line lists (supporting both multi-line and legacy 1-to-1)
    let raw_sources: Vec<AugmentationLineInput> = if !req.sources.is_empty() {
        req.sources.clone()
    } else if !req.source_account_code.trim().is_empty() {
        vec![AugmentationLineInput {
            account_code: req.source_account_code.trim().to_string(),
            amount: req.amount,
        }]
    } else {
        Vec::new()
    };

    let raw_destinations: Vec<AugmentationLineInput> = if !req.destinations.is_empty() {
        req.destinations.clone()
    } else if !req.destination_account_code.trim().is_empty() {
        vec![AugmentationLineInput {
            account_code: req.destination_account_code.trim().to_string(),
            amount: req.amount,
        }]
    } else {
        Vec::new()
    };

    if raw_sources.is_empty() || raw_destinations.is_empty() {
        return Err(ServiceError::Validation(
            "At least one Source (FROM) and one Destination (TO) account are required".to_string(),
        ));
    }

    let mut src_seen = HashSet::new();
    let mut dst_seen = HashSet::new();
    let mut validated_sources: Vec<(String, String, i64, i64)> = Vec::new(); // (code, name, amt_cents, new_budget)
    let mut validated_dests: Vec<(String, String, i64, i64)> = Vec::new();
    let mut total_from_cents: i64 = 0;
    let mut total_to_cents: i64 = 0;

    for s in &raw_sources {
        let code = s.account_code.trim();
        if code.is_empty() {
            return Err(ServiceError::Validation(
                "Source account code cannot be empty".to_string(),
            ));
        }
        if !src_seen.insert(code.to_string()) {
            return Err(ServiceError::Validation(format!(
                "Duplicate source account '{}'",
                code
            )));
        }
        if !s.amount.is_finite() || s.amount <= 0.0 {
            return Err(ServiceError::Validation(
                "Transfer amount must be greater than zero".to_string(),
            ));
        }
        let amt_cents = pesos_to_cents(s.amount);
        let (acc_name, src_budget, src_cont, src_avail): (String, i64, bool, i64) = conn
            .query_row(
                "SELECT AccountName, Budget, Contingency, Available FROM tblAccounts
                 WHERE FiscalYear = ?1 AND AccountCode = ?2",
                params![fiscal_year, code],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?)),
            )
            .optional()?
            .ok_or_else(|| {
                ServiceError::NotFound(format!(
                    "Source account '{}' not found in FY {}",
                    code, fiscal_year
                ))
            })?;

        if amt_cents > src_avail {
            return Err(ServiceError::Validation(format!(
                "Insufficient balance in source account '{}': available {}, requested {}",
                code,
                format_currency(src_avail),
                format_currency(amt_cents)
            )));
        }
        if src_budget - amt_cents <= 0 {
            return Err(ServiceError::Validation(format!(
                "Cannot transfer entire budget ({}) from source account '{}'; remaining budget must be greater than zero",
                format_currency(src_budget),
                code
            )));
        }
        let src_obr_sum: i64 = conn.query_row(
            "SELECT COALESCE(SUM(Amount), 0) FROM tblOBR
             WHERE FiscalYear = ?1 AND AccountCode = ?2 AND Status != 'Cancelled'",
            params![fiscal_year, code],
            |r| r.get(0),
        )?;
        let new_src_budget = src_budget - amt_cents;
        let projected_avail = compute_base_available(new_src_budget, src_cont) - src_obr_sum;
        if projected_avail < 0 {
            return Err(ServiceError::Validation(format!(
                "Transfer would make source account '{}' available balance negative ({})",
                code,
                format_currency(projected_avail)
            )));
        }
        total_from_cents += amt_cents;
        validated_sources.push((code.to_string(), acc_name, amt_cents, new_src_budget));
    }

    for d in &raw_destinations {
        let code = d.account_code.trim();
        if code.is_empty() {
            return Err(ServiceError::Validation(
                "Destination account code cannot be empty".to_string(),
            ));
        }
        if src_seen.contains(code) {
            return Err(ServiceError::Validation(format!(
                "Account '{}' cannot be both a source and destination in the same augmentation",
                code
            )));
        }
        if !dst_seen.insert(code.to_string()) {
            return Err(ServiceError::Validation(format!(
                "Duplicate destination account '{}'",
                code
            )));
        }
        if !d.amount.is_finite() || d.amount <= 0.0 {
            return Err(ServiceError::Validation(
                "Transfer amount must be greater than zero".to_string(),
            ));
        }
        let amt_cents = pesos_to_cents(d.amount);
        let (acc_name, dst_budget): (String, i64) = conn
            .query_row(
                "SELECT AccountName, Budget FROM tblAccounts WHERE FiscalYear = ?1 AND AccountCode = ?2",
                params![fiscal_year, code],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| {
                ServiceError::NotFound(format!(
                    "Destination account '{}' not found in FY {}",
                    code, fiscal_year
                ))
            })?;
        total_to_cents += amt_cents;
        validated_dests.push((code.to_string(), acc_name, amt_cents, dst_budget + amt_cents));
    }

    if total_from_cents != total_to_cents {
        return Err(ServiceError::Validation(format!(
            "Total FROM ({}) must equal Total TO ({})",
            format_currency(total_from_cents),
            format_currency(total_to_cents)
        )));
    }

    let fund_reason = req.fund_reason.unwrap_or(1).clamp(1, 3);
    let primary_src = validated_sources[0].0.clone();
    let primary_dst = validated_dests[0].0.clone();
    let inferred_class: Option<String> = conn
        .query_row(
            "SELECT Category FROM tblChartOfAccounts WHERE AccountCode = ?1",
            params![primary_src],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let allotment_class = req
        .allotment_class
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or(inferred_class)
        .unwrap_or_else(|| "MOOE".to_string());
    let office_name = req
        .office_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let aro_number = req
        .aro_number
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let signatory_name = req
        .signatory_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let signatory_title = req
        .signatory_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let aug_date = req
        .date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(today_date);
    let created_date = now_timestamp();

    let tx = conn.transaction()?;
    for (code, _, _, new_budget) in &validated_sources {
        tx.execute(
            "UPDATE tblAccounts SET Budget = ?1 WHERE FiscalYear = ?2 AND AccountCode = ?3",
            params![new_budget, fiscal_year, code],
        )?;
        recompute_account_available(&tx, fiscal_year, code)?;
    }
    for (code, _, _, new_budget) in &validated_dests {
        tx.execute(
            "UPDATE tblAccounts SET Budget = ?1 WHERE FiscalYear = ?2 AND AccountCode = ?3",
            params![new_budget, fiscal_year, code],
        )?;
        recompute_account_available(&tx, fiscal_year, code)?;
    }

    tx.execute(
        "INSERT INTO tblAugmentations (
            FiscalYear, SourceAccountCode, DestinationAccountCode, Amount,
            Justification, PreparedBy, AugmentationDate, CreatedDate,
            OfficeName, AllotmentClass, AroNumber, FundReason, SignatoryName, SignatoryTitle
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            fiscal_year,
            primary_src,
            primary_dst,
            total_from_cents,
            justification,
            username,
            aug_date,
            created_date,
            office_name,
            allotment_class,
            aro_number,
            fund_reason,
            signatory_name,
            signatory_title,
        ],
    )?;
    let aug_id = tx.last_insert_rowid();

    for (code, name, amt_cents, _) in &validated_sources {
        tx.execute(
            "INSERT INTO tblAugmentationLines (AugmentationID, Direction, AccountCode, AccountName, Amount)
             VALUES (?1, 'FROM', ?2, ?3, ?4)",
            params![aug_id, code, name, amt_cents],
        )?;
    }
    for (code, name, amt_cents, _) in &validated_dests {
        tx.execute(
            "INSERT INTO tblAugmentationLines (AugmentationID, Direction, AccountCode, AccountName, Amount)
             VALUES (?1, 'TO', ?2, ?3, ?4)",
            params![aug_id, code, name, amt_cents],
        )?;
    }

    let src_summary = validated_sources
        .iter()
        .map(|(c, _, _, _)| c.as_str())
        .collect::<Vec<_>>()
        .join("+");
    let dst_summary = validated_dests
        .iter()
        .map(|(c, _, _, _)| c.as_str())
        .collect::<Vec<_>>()
        .join("+");

    log_audit(
        &tx,
        username,
        "Augmentation Created",
        "tblAugmentations",
        aug_id,
        Some(&format!(
            "FY {}, {} -> {}: {} ({})",
            fiscal_year,
            src_summary,
            dst_summary,
            format_currency(total_from_cents),
            justification
        )),
        ip,
    );
    tx.commit()?;

    get_augmentation(conn, aug_id)
}

pub fn update_augmentation_signatory(
    conn: &Connection,
    aug_id: i64,
    req: &UpdateAugmentationSignatoryRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<Augmentation> {
    let existing = get_augmentation(conn, aug_id)?;
    let office = req
        .office_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or(existing.office_name);
    let allot = req
        .allotment_class
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or(existing.allotment_class);
    let aro = req
        .aro_number
        .as_deref()
        .map(str::trim)
        .map(|s| if s.is_empty() { None } else { Some(s.to_string()) })
        .unwrap_or(existing.aro_number);
    let reason = req.fund_reason.unwrap_or(existing.fund_reason).clamp(1, 3);
    let sig_name = req
        .signatory_name
        .as_deref()
        .map(str::trim)
        .map(|s| if s.is_empty() { None } else { Some(s.to_string()) })
        .unwrap_or(existing.signatory_name);
    let sig_title = req
        .signatory_title
        .as_deref()
        .map(str::trim)
        .map(|s| if s.is_empty() { None } else { Some(s.to_string()) })
        .unwrap_or(existing.signatory_title);

    conn.execute(
        "UPDATE tblAugmentations
         SET OfficeName = ?1, AllotmentClass = ?2, AroNumber = ?3, FundReason = ?4,
             SignatoryName = ?5, SignatoryTitle = ?6
         WHERE AugmentationID = ?7",
        params![office, allot, aro, reason, sig_name, sig_title, aug_id],
    )?;

    log_audit(
        conn,
        username,
        "Augmentation Signatory Updated",
        "tblAugmentations",
        aug_id,
        Some(&format!(
            "Signatory: {} / {}",
            sig_name.as_deref().unwrap_or("—"),
            sig_title.as_deref().unwrap_or("—")
        )),
        ip,
    );

    get_augmentation(conn, aug_id)
}

// ============================================================================
// DISBURSEMENT VOUCHERS (DV)
// ============================================================================

fn row_to_dv(r: &rusqlite::Row<'_>) -> rusqlite::Result<DisbursementVoucher> {
    let amount_cents: i64 = r.get(7)?;
    Ok(DisbursementVoucher {
        dv_id: r.get(0)?,
        fiscal_year: r.get(1)?,
        dv_number: r.get(2)?,
        dv_date: r.get(3)?,
        obr_id: r.get(4)?,
        obr_number: r.get(5)?,
        payee: r.get(6)?,
        amount: cents_to_pesos(amount_cents),
        check_no: r.get(8)?,
        check_date: r.get(9)?,
        status: r.get(10)?,
        created_by: r.get(11)?,
        created_date: r.get(12)?,
        cancel_reason: r.get(13)?,
    })
}

pub fn list_dvs(conn: &Connection, fiscal_year: i32) -> ServiceResult<Vec<DisbursementVoucher>> {
    let mut stmt = conn.prepare(
        "SELECT DVID, FiscalYear, DVNumber, DVDate, OBRID, OBRNumber, Payee,
                Amount, CheckNo, CheckDate, Status, CreatedBy, CreatedDate, CancelReason
         FROM tblDV WHERE FiscalYear = ?1 ORDER BY DVID DESC",
    )?;
    let rows = stmt.query_map(params![fiscal_year], row_to_dv)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn get_dv(conn: &Connection, dv_id: i64) -> ServiceResult<DisbursementVoucher> {
    conn.query_row(
        "SELECT DVID, FiscalYear, DVNumber, DVDate, OBRID, OBRNumber, Payee,
                Amount, CheckNo, CheckDate, Status, CreatedBy, CreatedDate, CancelReason
         FROM tblDV WHERE DVID = ?1",
        params![dv_id],
        row_to_dv,
    )
    .optional()?
    .ok_or_else(|| ServiceError::NotFound("Disbursement Voucher not found".to_string()))
}

pub fn create_dv(
    conn: &mut Connection,
    req: &CreateDVRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<DisbursementVoucher> {
    let obr = get_obr(conn, req.obr_id)?;
    let fy = obr.fiscal_year;
    require_open_fy(conn, fy)?;
    if obr.status == "Paid" || obr.status == "Cancelled" {
        return Err(ServiceError::Conflict(format!(
            "Cannot create DV for OBR '{}' because its status is '{}'",
            obr.obr_number, obr.status
        )));
    }
    let active_dv: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblDV WHERE OBRID = ?1 AND Status != 'Cancelled'",
        params![obr.obr_id],
        |r| r.get(0),
    )?;
    if active_dv > 0 {
        return Err(ServiceError::Conflict(format!(
            "OBR '{}' already has an active Disbursement Voucher",
            obr.obr_number
        )));
    }

    let amount_cents = pesos_to_cents(obr.amount);
    if amount_cents <= 0 {
        return Err(ServiceError::Validation("Invalid OBR amount!".to_string()));
    }

    let tx = conn.transaction()?;
    let dv_number = next_sequence_number(&tx, "DV", fy)?;
    let dv_date = req
        .dv_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(today_date);
    let created_date = now_timestamp();

    tx.execute(
        "INSERT INTO tblDV (
            FiscalYear, DVNumber, DVDate, OBRID, OBRNumber, Payee,
            Amount, CheckNo, CheckDate, Status, CreatedBy, CreatedDate
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'Approved', ?10, ?11)",
        params![
            fy,
            dv_number,
            dv_date,
            obr.obr_id,
            obr.obr_number,
            obr.payee,
            amount_cents,
            req.check_no.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            req.check_date.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            username,
            created_date
        ],
    )?;
    let dv_id = tx.last_insert_rowid();

    tx.execute(
        "UPDATE tblOBR SET Status = 'Paid' WHERE OBRID = ?1",
        params![obr.obr_id],
    )?;

    log_audit(
        &tx,
        username,
        "DV Created",
        "tblDV",
        dv_id,
        Some(&format!(
            "FY {}, OBR: {} Amount: {}",
            fy,
            obr.obr_number,
            format_currency(amount_cents)
        )),
        ip,
    );

    tx.commit()?;
    get_dv(conn, dv_id)
}

pub fn update_dv(
    conn: &Connection,
    dv_id: i64,
    req: &UpdateDVRequest,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<DisbursementVoucher> {
    let existing = get_dv(conn, dv_id)?;
    require_open_fy(conn, existing.fiscal_year)?;
    if existing.status == "Cancelled" {
        return Err(ServiceError::Conflict(format!(
            "Cannot edit cancelled DV '{}'",
            existing.dv_number
        )));
    }
    let dv_date = req
        .dv_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.dv_date);
    let check_no = req
        .check_no
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let check_date = req
        .check_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    conn.execute(
        "UPDATE tblDV SET DVDate = ?1, CheckNo = ?2, CheckDate = ?3 WHERE DVID = ?4",
        params![dv_date, check_no, check_date, dv_id],
    )?;
    log_audit(
        conn,
        username,
        "DV Updated",
        "tblDV",
        dv_id,
        Some(&format!(
            "FY {}, DV: {} CheckNo: {} CheckDate: {}",
            existing.fiscal_year,
            existing.dv_number,
            check_no.unwrap_or("—"),
            check_date.unwrap_or("—")
        )),
        ip,
    );
    get_dv(conn, dv_id)
}

pub fn cancel_dv(
    conn: &mut Connection,
    dv_id: i64,
    reason: &str,
    username: &str,
    ip: Option<&str>,
) -> ServiceResult<DisbursementVoucher> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(ServiceError::Validation(
            "Cancellation reason is required".to_string(),
        ));
    }
    let existing = get_dv(conn, dv_id)?;
    require_open_fy(conn, existing.fiscal_year)?;
    if existing.status == "Cancelled" {
        return Err(ServiceError::Conflict(format!(
            "DV '{}' is already cancelled",
            existing.dv_number
        )));
    }

    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE tblDV SET Status = 'Cancelled', CancelReason = ?1 WHERE DVID = ?2",
        params![reason, dv_id],
    )?;
    tx.execute(
        "UPDATE tblOBR SET Status = 'Approved' WHERE OBRID = ?1 AND Status = 'Paid'",
        params![existing.obr_id],
    )?;
    log_audit(
        &tx,
        username,
        "DV Cancelled",
        "tblDV",
        dv_id,
        Some(&format!(
            "FY {}, DV: {} OBR: {} Reason: {}",
            existing.fiscal_year, existing.dv_number, existing.obr_number, reason
        )),
        ip,
    );
    tx.commit()?;
    get_dv(conn, dv_id)
}

// ============================================================================
// DASHBOARD & AUDIT TRAIL
// ============================================================================

pub fn get_dashboard_summary(
    conn: &Connection,
    fiscal_year: i32,
) -> ServiceResult<DashboardSummary> {
    let fy_status = get_fiscal_year_status(conn, fiscal_year)?;
    let accounts = list_accounts(conn, fiscal_year)?;
    let (total_budget_cents, total_available_cents): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(Budget), 0), COALESCE(SUM(Available), 0)
         FROM tblAccounts WHERE FiscalYear = ?1",
        params![fiscal_year],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let total_unobligated_cents: i64 = conn.query_row(
        "SELECT COALESCE(SUM(TotalAmount), 0) FROM tblPR
         WHERE FiscalYear = ?1 AND Status NOT IN ('Served', 'Cancelled')",
        params![fiscal_year],
        |r| r.get(0),
    )?;
    let total_obligated_cents: i64 = conn.query_row(
        "SELECT COALESCE(SUM(Amount), 0) FROM tblOBR
         WHERE FiscalYear = ?1 AND Status != 'Cancelled'",
        params![fiscal_year],
        |r| r.get(0),
    )?;
    let active_accounts: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblAccounts WHERE FiscalYear = ?1 AND Status = 'Active'",
        params![fiscal_year],
        |r| r.get(0),
    )?;
    let exhausted_accounts: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblAccounts WHERE FiscalYear = ?1 AND Status = 'Exhausted'",
        params![fiscal_year],
        |r| r.get(0),
    )?;
    let pr_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblPR WHERE FiscalYear = ?1 AND Status != 'Cancelled'",
        params![fiscal_year],
        |r| r.get(0),
    )?;
    let obr_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblOBR WHERE FiscalYear = ?1 AND Status != 'Cancelled'",
        params![fiscal_year],
        |r| r.get(0),
    )?;
    let dv_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblDV WHERE FiscalYear = ?1 AND Status != 'Cancelled'",
        params![fiscal_year],
        |r| r.get(0),
    )?;

    let recent_activities = list_audit_trail(conn, &AuditFilter::default(), Some(8))?;

    Ok(DashboardSummary {
        fiscal_year,
        fiscal_year_status: fy_status,
        total_budget: cents_to_pesos(total_budget_cents),
        total_available: cents_to_pesos(total_available_cents),
        total_unobligated: cents_to_pesos(total_unobligated_cents),
        total_obligated: cents_to_pesos(total_obligated_cents),
        active_accounts,
        exhausted_accounts,
        pr_count,
        obr_count,
        dv_count,
        updated_at: now_timestamp(),
        accounts,
        recent_activities,
    })
}

pub fn list_audit_trail(
    conn: &Connection,
    filter: &AuditFilter,
    limit: Option<usize>,
) -> ServiceResult<Vec<AuditEntry>> {
    let mut sql = String::from(
        "SELECT AuditID, Timestamp, Username, Action, TableName, RecordID, Details, IPAddress
         FROM tblAuditTrail WHERE 1=1",
    );
    let mut bound: Vec<Value> = Vec::new();

    if let Some(ref u) = filter.username {
        let u = u.trim();
        if !u.is_empty() {
            sql.push_str(" AND Username = ?");
            bound.push(Value::Text(u.to_string()));
        }
    }
    if let Some(ref a) = filter.action {
        let a = a.trim();
        if !a.is_empty() {
            sql.push_str(" AND Action = ?");
            bound.push(Value::Text(a.to_string()));
        }
    }
    if let Some(ref t) = filter.table_name {
        let t = t.trim();
        if !t.is_empty() {
            sql.push_str(" AND TableName = ?");
            bound.push(Value::Text(t.to_string()));
        }
    }
    if let Some(ref df) = filter.date_from {
        let df = df.trim();
        if !df.is_empty() {
            sql.push_str(" AND Timestamp >= ?");
            bound.push(Value::Text(format!("{} 00:00:00", df)));
        }
    }
    if let Some(ref dt) = filter.date_to {
        let dt = dt.trim();
        if !dt.is_empty() {
            sql.push_str(" AND Timestamp <= ?");
            bound.push(Value::Text(format!("{} 23:59:59", dt)));
        }
    }

    sql.push_str(" ORDER BY Timestamp DESC, AuditID DESC");
    if let Some(lim) = limit {
        sql.push_str(&format!(" LIMIT {}", lim));
    }

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(bound.iter()), |r| {
        Ok(AuditEntry {
            audit_id: r.get(0)?,
            timestamp: r.get(1)?,
            username: r.get(2)?,
            action: r.get(3)?,
            table_name: r.get(4)?,
            record_id: r.get(5)?,
            details: r.get(6)?,
            ip_address: r.get(7)?,
        })
    })?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

// ============================================================================
// MONTHLY REPORT OF OBLIGATIONS (MRO - BUDGET OFFICE FORMAT)
// ============================================================================

fn last_day_of_month(year: i32, month: u32) -> u32 {
    let (next_y, next_m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(next_y, next_m, 1)
        .and_then(|d| d.pred_opt())
        .map(|d| d.format("%d").to_string().parse().unwrap_or(30))
        .unwrap_or(30)
}

fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "Unknown",
    }
}

pub fn get_monthly_obligations_report(
    conn: &Connection,
    fiscal_year: i32,
    month: u32,
) -> ServiceResult<MonthlyObligationReport> {
    if !(1..=12).contains(&month) {
        return Err(ServiceError::Validation(
            "Month must be between 1 and 12".to_string(),
        ));
    }
    let _ = get_fiscal_year_status(conn, fiscal_year)?;

    let last_day = last_day_of_month(fiscal_year, month);
    let month_start = format!("{:04}-{:02}-01", fiscal_year, month);
    let month_end = format!("{:04}-{:02}-{:02}", fiscal_year, month, last_day);
    let as_of_label = format!("As of {} {}, {}", month_name(month), last_day, fiscal_year);

    // Only include accounts with Budget > 0
    let mut stmt = conn.prepare(
        "SELECT a.AccountCode, a.AccountName, c.Category, a.Budget, a.Contingency
         FROM tblAccounts a
         LEFT JOIN tblChartOfAccounts c ON c.AccountCode = a.AccountCode
         WHERE a.FiscalYear = ?1 AND a.Budget > 0
         ORDER BY a.AccountCode ASC",
    )?;
    let accounts: Vec<(String, String, Option<String>, i64, bool)> = stmt
        .query_map(params![fiscal_year], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get::<_, i64>(4)? != 0,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);

    let mut buckets: [Vec<MonthlyObligationRow>; 4] =
        [Vec::new(), Vec::new(), Vec::new(), Vec::new()];

    for (code, name, cat, budget_cents, contingency) in accounts {
        let allotment_released_cents = compute_base_available(budget_cents, contingency);
        if allotment_released_cents <= 0 {
            continue;
        }

        let previous_month_cents: i64 = conn.query_row(
            "SELECT COALESCE(SUM(Amount), 0) FROM tblOBR
             WHERE FiscalYear = ?1 AND AccountCode = ?2 AND Status != 'Cancelled'
               AND OBRDate < ?3",
            params![fiscal_year, code, month_start],
            |r| r.get(0),
        )?;

        let this_month_cents: i64 = conn.query_row(
            "SELECT COALESCE(SUM(Amount), 0) FROM tblOBR
             WHERE FiscalYear = ?1 AND AccountCode = ?2 AND Status != 'Cancelled'
               AND OBRDate >= ?3 AND OBRDate <= ?4",
            params![fiscal_year, code, month_start, month_end],
            |r| r.get(0),
        )?;

        let total_to_date_cents = previous_month_cents + this_month_cents;
        let balance_of_allotment_cents = allotment_released_cents - total_to_date_cents;

        // Historically accurate earmarked PRs as of month_end
        let earmarked_pr_cents: i64 = conn.query_row(
            "SELECT COALESCE(SUM(p.TotalAmount), 0) FROM tblPR p
             WHERE p.FiscalYear = ?1 AND p.AccountCode = ?2
               AND p.Status != 'Cancelled'
               AND p.PRDate <= ?3
               AND NOT EXISTS (
                   SELECT 1 FROM tblOBR o
                   WHERE o.PRID = p.PRID
                     AND o.Status != 'Cancelled'
                     AND o.OBRDate <= ?3
               )",
            params![fiscal_year, code, month_end],
            |r| r.get(0),
        )?;

        let balance_net_of_pr_cents = balance_of_allotment_cents - earmarked_pr_cents;

        let row = MonthlyObligationRow {
            account_code: code,
            account_name: name,
            allotment_released_cents,
            previous_month_cents,
            this_month_cents,
            total_to_date_cents,
            balance_of_allotment_cents,
            earmarked_pr_cents,
            balance_net_of_pr_cents,
        };

        let bucket_idx = match cat.as_deref() {
            Some("PS") => 0,
            Some("MOOE") => 1,
            Some("Capital Outlay") => 2,
            _ => 3,
        };
        buckets[bucket_idx].push(row);
    }

    let section_meta = [
        ("A. PERSONAL SERVICES:", "TOTAL PERSONAL SERVICES"),
        (
            "B. MAINTENANCE AND OTHER OPERATING EXPENSES:",
            "TOTAL MAINT. & OTHER OPERATING EXP.",
        ),
        ("C. CAPITAL OUTLAY", "TOTAL CAPITAL OUTLAY"),
        ("D. OTHER EXPENDITURES:", "TOTAL OTHER EXPENDITURES"),
    ];

    let mut sections = Vec::new();
    let mut grand_allot = 0i64;
    let mut grand_prev = 0i64;
    let mut grand_this = 0i64;
    let mut grand_to_date = 0i64;
    let mut grand_bal = 0i64;
    let mut grand_pr = 0i64;
    let mut grand_net = 0i64;

    for (idx, rows) in buckets.into_iter().enumerate() {
        if rows.is_empty() {
            continue;
        }
        let mut s_allot = 0i64;
        let mut s_prev = 0i64;
        let mut s_this = 0i64;
        let mut s_to_date = 0i64;
        let mut s_bal = 0i64;
        let mut s_pr = 0i64;
        let mut s_net = 0i64;
        for r in &rows {
            s_allot += r.allotment_released_cents;
            s_prev += r.previous_month_cents;
            s_this += r.this_month_cents;
            s_to_date += r.total_to_date_cents;
            s_bal += r.balance_of_allotment_cents;
            s_pr += r.earmarked_pr_cents;
            s_net += r.balance_net_of_pr_cents;
        }
        grand_allot += s_allot;
        grand_prev += s_prev;
        grand_this += s_this;
        grand_to_date += s_to_date;
        grand_bal += s_bal;
        grand_pr += s_pr;
        grand_net += s_net;

        sections.push(MonthlyObligationSection {
            section_heading: section_meta[idx].0.to_string(),
            total_label: section_meta[idx].1.to_string(),
            rows,
            allotment_released_cents: s_allot,
            previous_month_cents: s_prev,
            this_month_cents: s_this,
            total_to_date_cents: s_to_date,
            balance_of_allotment_cents: s_bal,
            earmarked_pr_cents: s_pr,
            balance_net_of_pr_cents: s_net,
        });
    }

    Ok(MonthlyObligationReport {
        fiscal_year,
        month,
        as_of_label,
        sections,
        grand_allotment_released_cents: grand_allot,
        grand_previous_month_cents: grand_prev,
        grand_this_month_cents: grand_this,
        grand_total_to_date_cents: grand_to_date,
        grand_balance_of_allotment_cents: grand_bal,
        grand_earmarked_pr_cents: grand_pr,
        grand_balance_net_of_pr_cents: grand_net,
    })
}
