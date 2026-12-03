mod db;
mod handlers;
mod models;
mod reports;
mod services;

use axum::{
    response::Html,
    routing::{get, post, put},
    Router,
};
use handlers::AppState;
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};

const INDEX_HTML: &str = include_str!("../static/index.html");

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/public/info", get(handlers::public_info))
        // Fiscal Years & Rollover
        .route(
            "/api/fiscal-years",
            get(handlers::list_fiscal_years).post(handlers::create_fiscal_year),
        )
        .route(
            "/api/fiscal-years/rollover",
            post(handlers::execute_rollover),
        )
        .route(
            "/api/fiscal-years/:year/rollover-preview",
            get(handlers::rollover_preview),
        )
        .route(
            "/api/fiscal-years/:year/close",
            post(handlers::close_fiscal_year),
        )
        .route(
            "/api/fiscal-years/:year/reopen",
            post(handlers::reopen_fiscal_year),
        )
        .route(
            "/api/fiscal-years/:year/set-default",
            post(handlers::set_default_fiscal_year),
        )
        // Auth & Users
        .route("/api/auth/login", post(handlers::login))
        .route("/api/auth/logout", post(handlers::logout))
        .route("/api/auth/me", get(handlers::me))
        .route("/api/auth/change-password", post(handlers::change_password))
        .route(
            "/api/users",
            get(handlers::list_users).post(handlers::create_user),
        )
        .route("/api/users/:id", put(handlers::update_user))
        // Settings & Backup
        .route(
            "/api/settings",
            get(handlers::get_settings).put(handlers::update_settings),
        )
        .route("/api/admin/backup", get(handlers::download_backup))
        // Dashboard, COA & Budget Accounts
        .route("/api/dashboard", get(handlers::dashboard))
        .route("/api/coa", get(handlers::list_coa).post(handlers::create_coa))
        .route(
            "/api/accounts",
            get(handlers::list_accounts).post(handlers::create_account),
        )
        .route(
            "/api/accounts/:id",
            put(handlers::update_account).delete(handlers::delete_account),
        )
        .route("/api/accounts/:id/ledger", get(handlers::account_ledger))
        .route(
            "/api/accounts/recalculate",
            post(handlers::recalculate_budgets),
        )
        // PRs
        .route("/api/prs", get(handlers::list_prs).post(handlers::create_pr))
        .route(
            "/api/prs/:id",
            get(handlers::get_pr)
                .put(handlers::update_pr)
                .delete(handlers::delete_pr),
        )
        .route("/api/prs/:id/cancel", post(handlers::cancel_pr))
        // OBRs
        .route("/api/obrs", get(handlers::list_obrs))
        .route("/api/obrs/convert", post(handlers::convert_pr_to_obr))
        .route("/api/obrs/direct", post(handlers::create_direct_obr))
        .route("/api/obrs/:id/cancel", post(handlers::cancel_obr))
        // Augmentations
        .route(
            "/api/augmentations",
            get(handlers::list_augmentations).post(handlers::create_augmentation),
        )
        .route(
            "/api/augmentations/:id/signatory",
            put(handlers::update_augmentation_signatory),
        )
        // DVs
        .route("/api/dvs", get(handlers::list_dvs).post(handlers::create_dv))
        .route("/api/dvs/:id", put(handlers::update_dv))
        .route("/api/dvs/:id/cancel", post(handlers::cancel_dv))
        // Audit & Exports
        .route("/api/audit", get(handlers::list_audit))
        .route("/api/audit/export", get(handlers::export_audit_csv))
        .route(
            "/api/exports/budget-summary",
            get(handlers::export_budget_summary_csv),
        )
        .route(
            "/api/exports/monthly-obligations",
            get(handlers::export_monthly_obligations_csv),
        )
        .route("/api/exports/prs", get(handlers::export_prs_csv))
        .route("/api/exports/obrs", get(handlers::export_obrs_csv))
        .route("/api/exports/dvs", get(handlers::export_dvs_csv))
        // Printable HTML Reports
        .route("/api/reports/pr/:id", get(handlers::report_pr))
        .route("/api/reports/obr/:id", get(handlers::report_obr))
        .route("/api/reports/dv/:id", get(handlers::report_dv))
        .route(
            "/api/reports/budget-summary",
            get(handlers::report_budget_summary),
        )
        .route(
            "/api/reports/monthly-obligations",
            get(handlers::report_monthly_obligations),
        )
        .route(
            "/api/reports/augmentation/:id",
            get(handlers::report_augmentation),
        )
        .with_state(state)
}

#[tokio::main]
async fn main() {
    let mut bind_addr = String::from("127.0.0.1:8080");
    let mut db_path = PathBuf::from("budget_monitor.db");
    let mut exports_dir = if std::path::Path::new("../Exports/Reports").exists() {
        PathBuf::from("../Exports/Reports")
    } else {
        PathBuf::from("exports/reports")
    };
    let mut dev_mode = false;

    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" if i + 1 < args.len() => {
                bind_addr = args[i + 1].clone();
                i += 2;
            }
            "--db" if i + 1 < args.len() => {
                db_path = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--exports" if i + 1 < args.len() => {
                exports_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--dev" => {
                dev_mode = true;
                i += 1;
            }
            _ => i += 1,
        }
    }

    let resolved_db = std::env::current_dir()
        .map(|cwd| cwd.join(&db_path))
        .unwrap_or_else(|_| db_path.clone());
    if resolved_db
        .to_string_lossy()
        .to_ascii_lowercase()
        .contains("onedrive")
    {
        eprintln!("WARNING: Database path appears to be inside OneDrive:");
        eprintln!("  {}", resolved_db.display());
        eprintln!("  Running SQLite WAL files inside OneDrive can cause sync conflicts.");
        eprintln!("  For production, pass a local path: --db C:\\BudgetMonitorData\\budget_monitor.db");
    }

    let conn = db::open_database(&db_path).expect("Failed to open SQLite database");
    if dev_mode {
        db::seed_dev_data(&conn).expect("Failed to seed dev data");
        println!("Dev mode enabled: sample budget accounts seeded if empty");
    }
    let state = AppState {
        db: Arc::new(Mutex::new(conn)),
        sessions: Arc::new(RwLock::new(HashMap::new())),
        exports_dir,
    };

    let app = build_router(state);
    let addr: SocketAddr = bind_addr.parse().expect("Invalid bind address");
    println!("Budget Monitoring System running at http://{}", addr);
    println!("Database: {}", db_path.display());

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Failed to bind TCP listener");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .expect("Server error");
}

#[cfg(test)]
mod tests {
    use super::*;
    use models::*;

    #[test]
    fn end_to_end_budget_workflow() {
        let mut conn = db::open_in_memory().expect("in-memory db");
        let fy = services::get_default_fiscal_year(&conn).unwrap();

        let admin = services::authenticate_user(&conn, "admin", "admin123").unwrap();
        assert_eq!(admin.role, UserRole::Admin);
        let encoder = services::authenticate_user(&conn, "encoder", "encoder123").unwrap();
        assert_eq!(encoder.role, UserRole::Encoder);
        assert!(services::authenticate_user(&conn, "admin", "wrong").is_err());

        let acc = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-010".to_string(),
                account_name: None,
                budget: 100_000.0,
                contingency: true,
            },
            &admin.username,
            None,
        )
        .unwrap();
        assert_eq!(acc.base_available, 90_000.0);
        assert_eq!(acc.available, 90_000.0);
        assert_eq!(acc.status, "Active");
        assert_eq!(acc.category.as_deref(), Some("MOOE"));

        let pr = services::create_pr(
            &mut conn,
            fy,
            &SavePRRequest {
                pr_date: None,
                department: "PESO".to_string(),
                fund_source: "General Fund".to_string(),
                aip_code: Some("AIP-2026-01".to_string()),
                account_code: "5-02-03-010".to_string(),
                payee: "ABC Supplies".to_string(),
                purpose: "Office supplies for Q4".to_string(),
                status: Some("Approved".to_string()),
                remarks: None,
                items: vec![
                    PRItemInput {
                        unit: "ream".to_string(),
                        description: "A4 Bond Paper".to_string(),
                        quantity: 50.0,
                        unit_cost: 250.0,
                    },
                    PRItemInput {
                        unit: "box".to_string(),
                        description: "Ballpen".to_string(),
                        quantity: 10.0,
                        unit_cost: 150.0,
                    },
                ],
            },
            &encoder.username,
            None,
        )
        .unwrap();
        assert!(pr.pr_number.starts_with("1011-"));
        assert_eq!(pr.total_amount, 14_000.0);
        assert_eq!(pr.item_count, 2);

        let dash_before_obr = services::get_dashboard_summary(&conn, fy).unwrap();
        assert_eq!(dash_before_obr.total_unobligated, 14_000.0);
        assert_eq!(dash_before_obr.total_obligated, 0.0);
        assert_eq!(dash_before_obr.total_available, 90_000.0);

        let warn = services::convert_pr_to_obr(
            &mut conn,
            &ConvertPRToOBRRequest {
                pr_id: pr.pr_id,
                amount: 95_000.0,
                obr_date: None,
                force_over_budget: false,
            },
            &encoder.username,
            None,
        )
        .unwrap();
        assert!(matches!(warn, ConvertPRToOBRResponse::BudgetWarning { .. }));

        let obr = match services::convert_pr_to_obr(
            &mut conn,
            &ConvertPRToOBRRequest {
                pr_id: pr.pr_id,
                amount: 14_000.0,
                obr_date: None,
                force_over_budget: false,
            },
            &encoder.username,
            None,
        )
        .unwrap()
        {
            ConvertPRToOBRResponse::Created { obr } => obr,
            _ => panic!("Expected OBR to be created"),
        };
        assert!(obr.obr_number.starts_with("OBR-"));
        assert_eq!(obr.amount, 14_000.0);

        assert!(matches!(
            services::convert_pr_to_obr(
                &mut conn,
                &ConvertPRToOBRRequest {
                    pr_id: pr.pr_id,
                    amount: 14_000.0,
                    obr_date: None,
                    force_over_budget: false,
                },
                &encoder.username,
                None,
            ),
            Err(services::ServiceError::Conflict(_))
        ));

        let pr_after = services::get_pr(&conn, pr.pr_id).unwrap();
        assert_eq!(pr_after.status, "Served");

        let acc_after = services::get_account(&conn, acc.account_id).unwrap();
        assert_eq!(acc_after.available, 76_000.0);

        let dv = services::create_dv(
            &mut conn,
            &CreateDVRequest {
                obr_id: obr.obr_id,
                dv_date: None,
                check_no: Some("CHK-0001".to_string()),
                check_date: Some("2026-11-17".to_string()),
            },
            &encoder.username,
            None,
        )
        .unwrap();
        assert!(dv.dv_number.starts_with("DV-"));
        assert_eq!(services::get_obr(&conn, obr.obr_id).unwrap().status, "Paid");

        assert!(matches!(
            services::create_dv(
                &mut conn,
                &CreateDVRequest {
                    obr_id: obr.obr_id,
                    dv_date: None,
                    check_no: None,
                    check_date: None,
                },
                &encoder.username,
                None,
            ),
            Err(services::ServiceError::Conflict(_))
        ));

        let recalc = services::recalculate_all_available(&conn, fy, &admin.username, None).unwrap();
        assert_eq!(recalc, 1);

        let dash = services::get_dashboard_summary(&conn, fy).unwrap();
        assert_eq!(dash.total_budget, 100_000.0);
        assert_eq!(dash.total_unobligated, 0.0);
        assert_eq!(dash.total_available, 76_000.0);
        assert_eq!(dash.total_obligated, 14_000.0);
        assert_eq!(dash.pr_count, 1);
        assert_eq!(dash.obr_count, 1);
        assert_eq!(dash.dv_count, 1);

        let settings = services::get_settings(&conn).unwrap();
        let summary_html = reports::render_budget_summary_report(&dash, &settings);
        assert!(summary_html.contains("Budget Summary Report"));
        assert!(summary_html.contains("5-02-03-010"));
    }

    #[test]
    fn dev_seeding_is_idempotent() {
        let conn = db::open_in_memory().expect("in-memory db");
        let fy = services::get_default_fiscal_year(&conn).unwrap();
        db::seed_dev_data(&conn).unwrap();
        db::seed_dev_data(&conn).unwrap();
        let accounts = services::list_accounts(&conn, fy).unwrap();
        assert_eq!(accounts.len(), 3);
    }

    #[test]
    fn delete_account_respects_references() {
        let mut conn = db::open_in_memory().expect("in-memory db");
        let fy = services::get_default_fiscal_year(&conn).unwrap();
        let unused = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-220".to_string(),
                account_name: None,
                budget: 50_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();
        services::delete_account(&conn, unused.account_id, "admin", None).unwrap();
        assert!(services::get_account(&conn, unused.account_id).is_err());

        let used = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-010".to_string(),
                account_name: None,
                budget: 50_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();
        services::create_pr(
            &mut conn,
            fy,
            &SavePRRequest {
                pr_date: None,
                department: "PESO".to_string(),
                fund_source: "General Fund".to_string(),
                aip_code: None,
                account_code: "5-02-03-010".to_string(),
                payee: "Vendor".to_string(),
                purpose: "Test".to_string(),
                status: None,
                remarks: None,
                items: vec![PRItemInput {
                    unit: "pcs".to_string(),
                    description: "Item".to_string(),
                    quantity: 1.0,
                    unit_cost: 100.0,
                }],
            },
            "admin",
            None,
        )
        .unwrap();
        assert!(matches!(
            services::delete_account(&conn, used.account_id, "admin", None),
            Err(services::ServiceError::Conflict(_))
        ));

        assert!(matches!(
            services::update_account(
                &conn,
                used.account_id,
                &UpdateAccountRequest {
                    account_code: "5-02-03-220".to_string(),
                    account_name: "Renamed".to_string(),
                    budget: 50_000.0,
                    contingency: false,
                    status: None,
                    adjustment_reason: None,
                },
                "admin",
                None,
            ),
            Err(services::ServiceError::Conflict(_))
        ));
    }

    #[test]
    fn direct_obr_and_augmentation_contingency_consistency() {
        let mut conn = db::open_in_memory().expect("in-memory db");
        let fy = services::get_default_fiscal_year(&conn).unwrap();
        let src = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-010".to_string(),
                account_name: None,
                budget: 100_000.0,
                contingency: true,
            },
            "admin",
            None,
        )
        .unwrap();
        assert_eq!(src.available, 90_000.0);

        let dst = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-210".to_string(),
                account_name: None,
                budget: 50_000.0,
                contingency: true,
            },
            "admin",
            None,
        )
        .unwrap();

        let aug = services::create_augmentation(
            &mut conn,
            fy,
            &CreateAugmentationRequest {
                source_account_code: "5-02-03-010".to_string(),
                destination_account_code: "5-02-03-210".to_string(),
                amount: 20_000.0,
                sources: vec![],
                destinations: vec![],
                justification: "Additional travel budget".to_string(),
                date: None,
                office_name: None,
                allotment_class: None,
                aro_number: None,
                fund_reason: None,
                signatory_name: None,
                signatory_title: None,
            },
            "admin",
            None,
        )
        .unwrap();
        assert_eq!(aug.amount, 20_000.0);

        assert_eq!(services::get_account(&conn, src.account_id).unwrap().available, 72_000.0);
        assert_eq!(services::get_account(&conn, dst.account_id).unwrap().available, 63_000.0);

        services::recalculate_all_available(&conn, fy, "admin", None).unwrap();
        assert_eq!(services::get_account(&conn, src.account_id).unwrap().available, 72_000.0);
        assert_eq!(services::get_account(&conn, dst.account_id).unwrap().available, 63_000.0);

        let obr = match services::create_direct_obr(
            &mut conn,
            fy,
            &CreateDirectOBRRequest {
                account_code: "5-02-03-210".to_string(),
                payee: "Airline Co.".to_string(),
                purpose: "Official travel".to_string(),
                amount: 10_000.0,
                obr_date: Some("2026-12-01".to_string()),
                force_over_budget: false,
            },
            "encoder",
            None,
        )
        .unwrap()
        {
            ConvertPRToOBRResponse::Created { obr } => obr,
            _ => panic!("Expected direct OBR"),
        };
        assert_eq!(obr.obr_date, "2026-12-01");
        assert_eq!(services::get_account(&conn, dst.account_id).unwrap().available, 53_000.0);
    }

    #[test]
    fn cancel_and_edit_voucher_workflows() {
        let mut conn = db::open_in_memory().expect("in-memory db");
        let fy = services::get_default_fiscal_year(&conn).unwrap();
        let acc = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-010".to_string(),
                account_name: None,
                budget: 50_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();

        let pr = services::create_pr(
            &mut conn,
            fy,
            &SavePRRequest {
                pr_date: Some("2026-11-30".to_string()),
                department: "PESO".to_string(),
                fund_source: "General Fund".to_string(),
                aip_code: None,
                account_code: "5-02-03-010".to_string(),
                payee: "Supplier X".to_string(),
                purpose: "Test reversal".to_string(),
                status: Some("Approved".to_string()),
                remarks: None,
                items: vec![PRItemInput {
                    unit: "lot".to_string(),
                    description: "Equipment".to_string(),
                    quantity: 1.0,
                    unit_cost: 50_000.0,
                }],
            },
            "encoder",
            None,
        )
        .unwrap();

        let obr = match services::convert_pr_to_obr(
            &mut conn,
            &ConvertPRToOBRRequest {
                pr_id: pr.pr_id,
                amount: 50_000.0,
                obr_date: None,
                force_over_budget: false,
            },
            "encoder",
            None,
        )
        .unwrap()
        {
            ConvertPRToOBRResponse::Created { obr } => obr,
            _ => panic!("expected OBR"),
        };
        assert_eq!(services::get_account(&conn, acc.account_id).unwrap().status, "Exhausted");

        let dv = services::create_dv(
            &mut conn,
            &CreateDVRequest {
                obr_id: obr.obr_id,
                dv_date: None,
                check_no: None,
                check_date: None,
            },
            "encoder",
            None,
        )
        .unwrap();
        let dv_updated = services::update_dv(
            &conn,
            dv.dv_id,
            &UpdateDVRequest {
                dv_date: None,
                check_no: Some("CHK-9999".to_string()),
                check_date: Some("2026-12-02".to_string()),
            },
            "encoder",
            None,
        )
        .unwrap();
        assert_eq!(dv_updated.check_no.as_deref(), Some("CHK-9999"));

        assert!(matches!(
            services::cancel_obr(
                &mut conn,
                obr.obr_id,
                &CancelVoucherRequest {
                    reason: "Mistake".to_string(),
                    reopen_pr: Some(true),
                },
                "admin",
                None,
            ),
            Err(services::ServiceError::Conflict(_))
        ));

        services::cancel_dv(&mut conn, dv.dv_id, "Stale check", "admin", None).unwrap();
        assert_eq!(services::get_obr(&conn, obr.obr_id).unwrap().status, "Approved");

        services::cancel_obr(
            &mut conn,
            obr.obr_id,
            &CancelVoucherRequest {
                reason: "Wrong amount".to_string(),
                reopen_pr: Some(true),
            },
            "admin",
            None,
        )
        .unwrap();
        let acc_restored = services::get_account(&conn, acc.account_id).unwrap();
        assert_eq!(acc_restored.available, 50_000.0);
        assert_eq!(acc_restored.status, "Active");
        assert_eq!(services::get_pr(&conn, pr.pr_id).unwrap().status, "Approved");

        services::cancel_pr(&conn, pr.pr_id, "Postponed", "encoder", None).unwrap();
        let dash = services::get_dashboard_summary(&conn, fy).unwrap();
        assert_eq!(dash.total_unobligated, 0.0);
        assert_eq!(dash.pr_count, 0);
    }

    #[test]
    fn user_management_and_password_security() {
        let conn = db::open_in_memory().expect("in-memory db");

        let viewer = services::create_user(
            &conn,
            &CreateUserRequest {
                username: "auditor1".to_string(),
                password: "secret123".to_string(),
                role: "Viewer".to_string(),
                full_name: "COA Auditor".to_string(),
            },
            "admin",
            None,
        )
        .unwrap();
        assert_eq!(viewer.role, UserRole::Viewer);
        assert!(!viewer.role.can_write());

        services::change_password(
            &conn,
            viewer.user_id,
            &ChangePasswordRequest {
                current_password: "secret123".to_string(),
                new_password: "newpassword99".to_string(),
            },
            "auditor1",
            None,
        )
        .unwrap();
        assert!(services::authenticate_user(&conn, "auditor1", "secret123").is_err());
        assert!(services::authenticate_user(&conn, "auditor1", "newpassword99").is_ok());

        let admin = services::authenticate_user(&conn, "admin", "admin123").unwrap();
        assert!(matches!(
            services::update_user(
                &conn,
                admin.user_id,
                &UpdateUserRequest {
                    full_name: "System Administrator".to_string(),
                    role: "Admin".to_string(),
                    is_active: false,
                    new_password: None,
                },
                "admin",
                None,
            ),
            Err(services::ServiceError::Conflict(_))
        ));
    }

    #[test]
    fn fiscal_year_rollover_with_budget_adjustments_and_closed_year_guard() {
        let mut conn = db::open_in_memory().expect("in-memory db");
        let fy2026 = services::get_default_fiscal_year(&conn).unwrap();
        let fy2027 = fy2026 + 1;

        // Populate FY 2026 accounts and obligate part of one
        services::create_account(
            &conn,
            fy2026,
            &CreateAccountRequest {
                account_code: "5-02-03-010".to_string(),
                account_name: None,
                budget: 500_000.0,
                contingency: true,
            },
            "admin",
            None,
        )
        .unwrap();
        services::create_account(
            &conn,
            fy2026,
            &CreateAccountRequest {
                account_code: "5-02-01-010".to_string(),
                account_name: None,
                budget: 200_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();
        let _ = services::create_direct_obr(
            &mut conn,
            fy2026,
            &CreateDirectOBRRequest {
                account_code: "5-02-03-010".to_string(),
                payee: "Supplies Store".to_string(),
                purpose: "2026 supplies".to_string(),
                amount: 100_000.0,
                obr_date: None,
                force_over_budget: false,
            },
            "encoder",
            None,
        )
        .unwrap();

        // Rollover Preview for FY 2026
        let preview = services::get_rollover_preview(&conn, fy2026).unwrap();
        assert_eq!(preview.accounts.len(), 2);
        assert_eq!(preview.suggested_target_year, fy2027);

        // Execute Rollover FY 2026 -> FY 2027 with adjusted budgets & closing FY 2026
        let res = services::execute_rollover(
            &mut conn,
            &RolloverRequest {
                source_year: fy2026,
                target_year: fy2027,
                notes: Some("Annual Appropriation Ordinance 2027 (+10% supplies)".to_string()),
                close_source_year: true,
                set_as_default: true,
                accounts: vec![
                    RolloverAccountInput {
                        account_code: "5-02-03-010".to_string(),
                        account_name: None,
                        new_budget: 550_000.0, // Adjusted +10%
                        contingency: true,
                    },
                    RolloverAccountInput {
                        account_code: "5-02-01-010".to_string(),
                        account_name: None,
                        new_budget: 180_000.0, // Adjusted -10%
                        contingency: false,
                    },
                ],
            },
            "admin",
            Some("127.0.0.1"),
        )
        .unwrap();
        assert_eq!(res.accounts_created, 2);
        assert_eq!(res.total_budget, 730_000.0);
        assert!(res.source_closed);
        assert_eq!(services::get_default_fiscal_year(&conn).unwrap(), fy2027);

        // FY 2026 is now Closed -> writing to FY 2026 must be rejected with 409 Conflict
        assert!(matches!(
            services::create_direct_obr(
                &mut conn,
                fy2026,
                &CreateDirectOBRRequest {
                    account_code: "5-02-01-010".to_string(),
                    payee: "Late Payee".to_string(),
                    purpose: "Blocked".to_string(),
                    amount: 1_000.0,
                    obr_date: None,
                    force_over_budget: false,
                },
                "encoder",
                None,
            ),
            Err(services::ServiceError::Conflict(_))
        ));

        // FY 2026 historical totals remain untouched
        let dash26 = services::get_dashboard_summary(&conn, fy2026).unwrap();
        assert_eq!(dash26.fiscal_year_status, "Closed");
        assert_eq!(dash26.total_budget, 700_000.0);
        assert_eq!(dash26.total_obligated, 100_000.0);

        // FY 2027 has clean fresh balances (0 obligated) and fresh sequence starting at 001!
        let dash27 = services::get_dashboard_summary(&conn, fy2027).unwrap();
        assert_eq!(dash27.fiscal_year_status, "Open");
        assert_eq!(dash27.total_budget, 730_000.0);
        assert_eq!(dash27.total_obligated, 0.0);
        assert_eq!(dash27.total_available, 495_000.0 + 180_000.0);

        let obr27 = match services::create_direct_obr(
            &mut conn,
            fy2027,
            &CreateDirectOBRRequest {
                account_code: "5-02-03-010".to_string(),
                payee: "2027 Vendor".to_string(),
                purpose: "First 2027 obligation".to_string(),
                amount: 10_000.0,
                obr_date: None,
                force_over_budget: false,
            },
            "encoder",
            None,
        )
        .unwrap()
        {
            ConvertPRToOBRResponse::Created { obr } => obr,
            _ => panic!("expected FY 2027 OBR"),
        };
        let expected_prefix = format!("OBR-{:02}-", fy2027 % 100);
        assert!(obr27.obr_number.starts_with(&expected_prefix));
        assert!(obr27.obr_number.ends_with("-001"));

        // Reopening FY 2026 allows audit adjustments again
        services::set_fiscal_year_status(&conn, fy2026, "Open", "admin", None).unwrap();
        assert!(services::create_direct_obr(
            &mut conn,
            fy2026,
            &CreateDirectOBRRequest {
                account_code: "5-02-01-010".to_string(),
                payee: "Audit Adjustment".to_string(),
                purpose: "Reopened adjustment".to_string(),
                amount: 1_000.0,
                obr_date: None,
                force_over_budget: false,
            },
            "admin",
            None,
        )
        .is_ok());
    }

    #[test]
    fn chart_of_accounts_seeded_from_coc_csv() {
        let conn = db::open_in_memory().expect("in-memory db");
        let coa = services::list_chart_of_accounts(&conn).unwrap();
        assert!(coa.len() >= 500);
        let cash_in_bank = coa.iter().find(|c| c.account_code == "1-01-02-010").unwrap();
        assert_eq!(
            cash_in_bank.account_name,
            "Cash in Bank - Local Currency, Current Account"
        );
        assert_eq!(cash_in_bank.category.as_deref(), Some("Assets"));
    }

    #[test]
    fn legacy_database_migrates_to_multi_fiscal_year_and_hashes_passwords() {
        let tmp = std::env::temp_dir().join(format!(
            "bm_legacy_fy_test_{}.db",
            uuid::Uuid::new_v4().simple()
        ));
        // Create a pre-v1.2 single-year schema (no FiscalYear column, plaintext password, old role CHECK)
        {
            let raw = rusqlite::Connection::open(&tmp).unwrap();
            raw.execute_batch(
                "
                CREATE TABLE tblUsers (
                    UserID INTEGER PRIMARY KEY AUTOINCREMENT,
                    Username TEXT NOT NULL UNIQUE,
                    Password TEXT NOT NULL,
                    Role TEXT NOT NULL CHECK (Role IN ('Admin', 'Encoder')),
                    FullName TEXT NOT NULL,
                    IsActive INTEGER NOT NULL DEFAULT 1,
                    CreatedDate TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
                );
                INSERT INTO tblUsers (Username, Password, Role, FullName)
                VALUES ('admin', 'oldplainpass', 'Admin', 'Legacy Admin');

                CREATE TABLE tblChartOfAccounts (
                    COAID INTEGER PRIMARY KEY AUTOINCREMENT,
                    AccountCode TEXT NOT NULL UNIQUE,
                    AccountName TEXT NOT NULL,
                    Category TEXT
                );
                INSERT INTO tblChartOfAccounts (AccountCode, AccountName, Category)
                VALUES ('5-02-03-010', 'Office Supplies Expenses', 'MOOE');

                CREATE TABLE tblAccounts (
                    AccountID INTEGER PRIMARY KEY AUTOINCREMENT,
                    AccountCode TEXT NOT NULL UNIQUE,
                    AccountName TEXT NOT NULL,
                    Budget INTEGER NOT NULL CHECK (Budget > 0),
                    Contingency INTEGER NOT NULL DEFAULT 0,
                    Available INTEGER NOT NULL,
                    Status TEXT NOT NULL DEFAULT 'Active' CHECK (Status IN ('Active', 'Exhausted')),
                    FOREIGN KEY (AccountCode) REFERENCES tblChartOfAccounts(AccountCode)
                );
                INSERT INTO tblAccounts (AccountCode, AccountName, Budget, Contingency, Available, Status)
                VALUES ('5-02-03-010', 'Office Supplies Expenses', 2500000, 0, 2500000, 'Active');

                CREATE TABLE tblAugmentations (
                    AugmentationID INTEGER PRIMARY KEY AUTOINCREMENT,
                    SourceAccountCode TEXT NOT NULL,
                    DestinationAccountCode TEXT NOT NULL,
                    Amount INTEGER NOT NULL CHECK (Amount > 0),
                    Justification TEXT NOT NULL,
                    PreparedBy TEXT NOT NULL,
                    AugmentationDate TEXT NOT NULL,
                    CreatedDate TEXT NOT NULL
                );
                ",
            )
            .unwrap();
        }

        let mut conn = db::open_database(&tmp).expect("legacy db migration failed");
        let stored_pwd: String = conn
            .query_row(
                "SELECT Password FROM tblUsers WHERE Username = 'admin'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(db::is_hashed_password(&stored_pwd));
        assert!(services::authenticate_user(&conn, "admin", "oldplainpass").is_ok());

        let fy = services::get_default_fiscal_year(&conn).unwrap();
        let accs = services::list_accounts(&conn, fy).unwrap();
        assert_eq!(accs.len(), 1);
        assert_eq!(accs[0].budget, 25_000.0);
        assert_eq!(accs[0].fiscal_year, fy);

        let _ = services::create_direct_obr(
            &mut conn,
            fy,
            &CreateDirectOBRRequest {
                account_code: "5-02-03-010".to_string(),
                payee: "Print Shop".to_string(),
                purpose: "Tarpaulin".to_string(),
                amount: 2_500.0,
                obr_date: None,
                force_over_budget: false,
            },
            "admin",
            Some("127.0.0.1"),
        )
        .unwrap();

        let ledger = services::get_account_ledger(&conn, accs[0].account_id).unwrap();
        assert_eq!(ledger.entries.len(), 1);
        assert_eq!(ledger.entries[0].kind, "OBR");

        drop(conn);
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(tmp.with_extension("db-wal"));
        let _ = std::fs::remove_file(tmp.with_extension("db-shm"));
    }

    #[test]
    fn monthly_obligations_report_matches_budget_office_math() {
        let mut conn = db::open_in_memory().expect("in-memory db");
        let fy = 2026;
        // Ensure FY 2026 exists if calendar year differs
        if services::get_fiscal_year_status(&conn, fy).is_err() {
            services::create_fiscal_year(
                &conn,
                &CreateFiscalYearRequest {
                    fiscal_year: fy,
                    notes: None,
                    set_as_default: true,
                },
                "admin",
                None,
            )
            .unwrap();
        }

        // 335,000 budget with 10% contingency => 301,500.00 Allotment Released (exact sample row 1!)
        services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-01-010".to_string(),
                account_name: Some("Traveling Expenses - Local".to_string()),
                budget: 335_000.0,
                contingency: true,
            },
            "admin",
            None,
        )
        .unwrap();

        // 50,000 budget without contingency => 50,000.00 Allotment Released
        services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-210".to_string(),
                account_name: Some("Semi-expendable Machinery and Eqpt.".to_string()),
                budget: 50_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();

        // Previous month OBR (August): 76,680.00
        let _ = services::create_direct_obr(
            &mut conn,
            fy,
            &CreateDirectOBRRequest {
                account_code: "5-02-01-010".to_string(),
                payee: "Staff Travel Aug".to_string(),
                purpose: "August travel".to_string(),
                amount: 76_680.0,
                obr_date: Some("2026-08-18".to_string()),
                force_over_budget: false,
            },
            "encoder",
            None,
        )
        .unwrap();

        // This month OBR (September): 21,870.00
        let _ = services::create_direct_obr(
            &mut conn,
            fy,
            &CreateDirectOBRRequest {
                account_code: "5-02-01-010".to_string(),
                payee: "Staff Travel Sep".to_string(),
                purpose: "September travel".to_string(),
                amount: 21_870.0,
                obr_date: Some("2026-09-12".to_string()),
                force_over_budget: false,
            },
            "encoder",
            None,
        )
        .unwrap();

        // September PR (50,000.00) converted to OBR in October -> must STILL appear as earmarked in September!
        let pr = services::create_pr(
            &mut conn,
            fy,
            &SavePRRequest {
                pr_date: Some("2026-09-20".to_string()),
                department: "PESO".to_string(),
                fund_source: "General Fund".to_string(),
                aip_code: None,
                account_code: "5-02-03-210".to_string(),
                payee: "Equipment Vendor".to_string(),
                purpose: "Machinery purchase".to_string(),
                status: Some("Approved".to_string()),
                remarks: None,
                items: vec![PRItemInput {
                    unit: "lot".to_string(),
                    description: "Machinery".to_string(),
                    quantity: 1.0,
                    unit_cost: 50_000.0,
                }],
            },
            "encoder",
            None,
        )
        .unwrap();
        let _ = services::convert_pr_to_obr(
            &mut conn,
            &ConvertPRToOBRRequest {
                pr_id: pr.pr_id,
                amount: 50_000.0,
                obr_date: Some("2026-10-05".to_string()),
                force_over_budget: false,
            },
            "encoder",
            None,
        )
        .unwrap();

        // Check September MRO
        let sep = services::get_monthly_obligations_report(&conn, fy, 9).unwrap();
        assert_eq!(sep.as_of_label, "As of September 30, 2026");
        assert_eq!(sep.sections.len(), 1);
        let mooe = &sep.sections[0];
        assert_eq!(
            mooe.section_heading,
            "B. MAINTENANCE AND OTHER OPERATING EXPENSES:"
        );
        assert_eq!(mooe.rows.len(), 2);

        let travel = &mooe.rows[0];
        assert_eq!(travel.allotment_released_cents, 301_500_00);
        assert_eq!(travel.previous_month_cents, 76_680_00);
        assert_eq!(travel.this_month_cents, 21_870_00);
        assert_eq!(travel.total_to_date_cents, 98_550_00);
        assert_eq!(travel.balance_of_allotment_cents, 202_950_00);
        assert_eq!(travel.earmarked_pr_cents, 0);
        assert_eq!(travel.balance_net_of_pr_cents, 202_950_00);

        let semi = &mooe.rows[1];
        assert_eq!(semi.allotment_released_cents, 50_000_00);
        assert_eq!(semi.total_to_date_cents, 0);
        assert_eq!(semi.earmarked_pr_cents, 50_000_00);
        assert_eq!(semi.balance_net_of_pr_cents, 0);

        // Check October MRO: September PR has now moved out of Earmarked PR into This Month Obligations!
        let oct = services::get_monthly_obligations_report(&conn, fy, 10).unwrap();
        assert_eq!(oct.as_of_label, "As of October 31, 2026");
        let semi_oct = &oct.sections[0].rows[1];
        assert_eq!(semi_oct.earmarked_pr_cents, 0);
        assert_eq!(semi_oct.this_month_cents, 50_000_00);
        assert_eq!(semi_oct.balance_of_allotment_cents, 0);

        // Verify plain HTML & CSV rendering
        let html = reports::render_monthly_obligations_html(&sep);
        assert!(html.contains("MONTHLY REPORT OF OBLIGATIONS"));
        assert!(html.contains("As of September 30, 2026"));
        assert!(html.contains("301,500.00"));
        assert!(html.contains("TOTAL MAINT. &amp; OTHER OPERATING EXP."));
        assert!(!html.contains("PHP ")); // plain format without currency prefix

        let csv = reports::render_monthly_obligations_csv(&sep);
        assert!(csv.contains("MONTHLY REPORT OF OBLIGATIONS"));
        assert!(csv.contains("301500.00,76680.00,21870.00,98550.00,202950.00,,202950.00"));
    }

    #[test]
    fn multi_line_augmentation_request_and_pdf_signatory() {
        let mut conn = db::open_in_memory().expect("in-memory db");
        let fy = services::get_default_fiscal_year(&conn).unwrap();

        // Create 3 sources & 2 destinations (mirrors Sheet 2 of augmentation request sample.xlsx)
        let s1 = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-010".to_string(),
                account_name: Some("Prizes".to_string()),
                budget: 20_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();
        let s2 = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-090".to_string(),
                account_name: Some("Other General Services".to_string()),
                budget: 20_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();
        let s3 = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-99-030".to_string(),
                account_name: Some("Representation Expense".to_string()),
                budget: 100_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();
        let d1 = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-13-070".to_string(),
                account_name: Some("R/M - Furniture and Fixtures".to_string()),
                budget: 10_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();
        let d2 = services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-99-990".to_string(),
                account_name: Some("Other MOE".to_string()),
                budget: 10_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();

        // Unbalanced FROM != TO must fail validation
        assert!(services::create_augmentation(
            &mut conn,
            fy,
            &CreateAugmentationRequest {
                source_account_code: String::new(),
                destination_account_code: String::new(),
                amount: 0.0,
                sources: vec![AugmentationLineInput {
                    account_code: s1.account_code.clone(),
                    amount: 5_000.0,
                }],
                destinations: vec![AugmentationLineInput {
                    account_code: d1.account_code.clone(),
                    amount: 6_000.0,
                }],
                justification: "Unbalanced test".to_string(),
                date: Some("2025-11-20".to_string()),
                office_name: None,
                allotment_class: None,
                aro_number: None,
                fund_reason: Some(1),
                signatory_name: None,
                signatory_title: None,
            },
            "admin",
            None,
        )
        .is_err());

        // Balanced 3-to-2 transfer totaling 100,000.00
        let aug = services::create_augmentation(
            &mut conn,
            fy,
            &CreateAugmentationRequest {
                source_account_code: String::new(),
                destination_account_code: String::new(),
                amount: 0.0,
                sources: vec![
                    AugmentationLineInput { account_code: s1.account_code.clone(), amount: 5_000.0 },
                    AugmentationLineInput { account_code: s2.account_code.clone(), amount: 9_000.0 },
                    AugmentationLineInput { account_code: s3.account_code.clone(), amount: 86_000.0 },
                ],
                destinations: vec![
                    AugmentationLineInput { account_code: d1.account_code.clone(), amount: 80_000.0 },
                    AugmentationLineInput { account_code: d2.account_code.clone(), amount: 20_000.0 },
                ],
                justification: "Repair of steel racks and office activities.".to_string(),
                date: Some("2025-11-20".to_string()),
                office_name: Some("PROVINCIAL BUDGET OFFICE".to_string()),
                allotment_class: Some("MOOE".to_string()),
                aro_number: Some("ARO-2025-11".to_string()),
                fund_reason: Some(1),
                signatory_name: Some("Raynald Raul B. Ramirez".to_string()),
                signatory_title: Some("Provincial Budget Officer".to_string()),
            },
            "admin",
            None,
        )
        .unwrap();

        assert_eq!(aug.amount, 100_000.0);
        assert_eq!(aug.sources.len(), 3);
        assert_eq!(aug.destinations.len(), 2);
        assert_eq!(services::get_account(&conn, s1.account_id).unwrap().available, 15_000.0);
        assert_eq!(services::get_account(&conn, s2.account_id).unwrap().available, 11_000.0);
        assert_eq!(services::get_account(&conn, s3.account_id).unwrap().available, 14_000.0);
        assert_eq!(services::get_account(&conn, d1.account_id).unwrap().available, 90_000.0);
        assert_eq!(services::get_account(&conn, d2.account_id).unwrap().available, 30_000.0);

        // Update signatory before printing
        let updated = services::update_augmentation_signatory(
            &conn,
            aug.augmentation_id,
            &UpdateAugmentationSignatoryRequest {
                office_name: Some("PUBLIC EMPLOYMENT SERVICE OFFICE (PESO)".to_string()),
                allotment_class: None,
                aro_number: None,
                fund_reason: Some(2),
                signatory_name: Some("Juan Dela Cruz".to_string()),
                signatory_title: Some("Provincial PESO Manager".to_string()),
            },
            "admin",
            None,
        )
        .unwrap();

        let settings = services::get_settings(&conn).unwrap();
        let html = reports::render_augmentation_report(&updated, &settings);
        assert!(html.contains("REQUEST FOR AUGMENTATION"));
        assert!(html.contains("November 20, 2025"));
        assert!(html.contains("PUBLIC EMPLOYMENT SERVICE OFFICE (PESO)"));
        assert!(html.contains("JUAN DELA CRUZ"));
        assert!(html.contains("Provincial PESO Manager"));
        assert!(html.contains("100,000.00"));
        assert!(html.contains("86,000.00"));
        assert!(html.contains("80,000.00"));
    }

    #[test]
    fn department_neutral_pr_prefix_and_office_settings() {
        let mut conn = db::open_in_memory().expect("in-memory db");
        let fy = services::get_default_fiscal_year(&conn).unwrap();

        // Reconfigure as another PGC office (e.g. Provincial Budget Office, code 1071)
        let saved = services::update_settings(
            &conn,
            &AppSettings {
                office_name: "Provincial Government of Cagayan — Provincial Budget Office"
                    .to_string(),
                department_short: "PBO".to_string(),
                pr_prefix: "1071".to_string(), // without trailing dash -> auto-normalized to "1071-"
                pr_approver: "Raynald Raul B. Ramirez".to_string(),
                obr_certifier: "Budget Officer".to_string(),
                dv_approver: "Provincial Treasurer".to_string(),
                fiscal_year: fy.to_string(),
            },
            "admin",
            None,
        )
        .unwrap();
        assert_eq!(saved.pr_prefix, "1071-");
        assert_eq!(saved.department_short, "PBO");

        services::create_account(
            &conn,
            fy,
            &CreateAccountRequest {
                account_code: "5-02-03-010".to_string(),
                account_name: None,
                budget: 50_000.0,
                contingency: false,
            },
            "admin",
            None,
        )
        .unwrap();

        let pr = services::create_pr(
            &mut conn,
            fy,
            &SavePRRequest {
                pr_date: None,
                department: "PBO".to_string(),
                fund_source: "General Fund".to_string(),
                aip_code: None,
                account_code: "5-02-03-010".to_string(),
                payee: "Office Mart".to_string(),
                purpose: "Supplies".to_string(),
                status: Some("Approved".to_string()),
                remarks: None,
                items: vec![PRItemInput {
                    unit: "box".to_string(),
                    description: "Folders".to_string(),
                    quantity: 5.0,
                    unit_cost: 200.0,
                }],
            },
            "encoder",
            None,
        )
        .unwrap();
        assert!(
            pr.pr_number.starts_with("1071-"),
            "Expected PR number to use configured prefix 1071-, got {}",
            pr.pr_number
        );
    }
}
