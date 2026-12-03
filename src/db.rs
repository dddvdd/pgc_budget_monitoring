use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Algorithm, Argon2, Params, Version,
};
use chrono::Local;
use rusqlite::{params, Connection, OptionalExtension, Result};
use std::path::Path;
use uuid::Uuid;

const COC_CSV: &str = include_str!("../data/coc.csv");

fn make_argon2() -> Argon2<'static> {
    #[cfg(test)]
    {
        let params = Params::new(1024, 1, 1, None).expect("valid test argon2 params");
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    }
    #[cfg(not(test))]
    {
        let params = Params::new(19 * 1024, 2, 1, None).expect("valid argon2 params");
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    }
}

pub fn hash_password(password: &str) -> std::result::Result<String, String> {
    let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())
        .map_err(|e| format!("Failed to generate salt: {}", e))?;
    make_argon2()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("Failed to hash password: {}", e))
}

pub fn is_hashed_password(stored: &str) -> bool {
    stored.starts_with("$argon2")
}

pub fn verify_password(stored: &str, candidate: &str) -> bool {
    if is_hashed_password(stored) {
        if let Ok(parsed) = PasswordHash::new(stored) {
            return make_argon2()
                .verify_password(candidate.as_bytes(), &parsed)
                .is_ok();
        }
        false
    } else {
        stored == candidate
    }
}

pub fn current_calendar_year() -> i32 {
    Local::now().format("%Y").to_string().parse().unwrap_or(2026)
}

/// Initialize a file-backed SQLite database with WAL mode and foreign keys.
pub fn open_database<P: AsRef<Path>>(path: P) -> Result<Connection> {
    let conn = Connection::open(path)?;
    configure_and_migrate(&conn)?;
    Ok(conn)
}

/// Initialize an in-memory SQLite database (primarily for tests).
#[cfg(test)]
pub fn open_in_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    configure_and_migrate(&conn)?;
    Ok(conn)
}

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let pragma = format!("PRAGMA table_info({})", table);
    let mut stmt = conn.prepare(&pragma)?;
    let existing: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    Ok(existing.iter().any(|c| c.eq_ignore_ascii_case(column)))
}

fn ensure_column(conn: &Connection, table: &str, column: &str, col_def: &str) -> Result<()> {
    if !has_column(conn, table, column)? {
        let alter = format!("ALTER TABLE {} ADD COLUMN {} {}", table, column, col_def);
        conn.execute(&alter, [])?;
    }
    Ok(())
}

fn migrate_users_role_constraint(conn: &Connection) -> Result<()> {
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'tblUsers'",
            [],
            |r| r.get(0),
        )
        .ok();
    if let Some(ddl) = sql {
        if !ddl.contains("Viewer") {
            conn.execute_batch(
                "
                BEGIN TRANSACTION;
                CREATE TABLE tblUsers_new (
                    UserID      INTEGER PRIMARY KEY AUTOINCREMENT,
                    Username    TEXT NOT NULL UNIQUE,
                    Password    TEXT NOT NULL,
                    Role        TEXT NOT NULL CHECK (Role IN ('Admin', 'Encoder', 'Viewer')),
                    FullName    TEXT NOT NULL,
                    IsActive    INTEGER NOT NULL DEFAULT 1,
                    CreatedDate TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
                );
                INSERT INTO tblUsers_new (UserID, Username, Password, Role, FullName, IsActive, CreatedDate)
                SELECT UserID, Username, Password, Role, FullName, IsActive, CreatedDate FROM tblUsers;
                DROP TABLE tblUsers;
                ALTER TABLE tblUsers_new RENAME TO tblUsers;
                COMMIT;
                ",
            )?;
        }
    }
    Ok(())
}

fn migrate_plaintext_passwords(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("SELECT UserID, Password FROM tblUsers")?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);

    for (uid, pwd) in rows {
        if !is_hashed_password(&pwd) {
            if let Ok(hashed) = hash_password(&pwd) {
                conn.execute(
                    "UPDATE tblUsers SET Password = ?1 WHERE UserID = ?2",
                    params![hashed, uid],
                )?;
            }
        }
    }
    Ok(())
}

/// Migrate a pre-v1.2 single-year database to multi-FiscalYear schema safely.
fn migrate_to_multi_fiscal_year(conn: &Connection) -> Result<()> {
    if has_column(conn, "tblAccounts", "FiscalYear")? {
        return Ok(());
    }

    let default_fy: i32 = conn
        .query_row(
            "SELECT Value FROM tblSettings WHERE Key = 'fiscal_year'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or_else(current_calendar_year);

    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    let migrate_res = (|| -> Result<()> {
        conn.execute_batch("BEGIN IMMEDIATE TRANSACTION;")?;

        conn.execute(
            "INSERT OR IGNORE INTO tblFiscalYears (FiscalYear, Status, Notes, CreatedDate)
             VALUES (?1, 'Open', 'Migrated initial fiscal year', ?2)",
            params![default_fy, now],
        )?;

        // Rebuild tblAccounts with FiscalYear + UNIQUE(FiscalYear, AccountCode)
        conn.execute_batch(&format!(
            "
            CREATE TABLE tblAccounts_new (
                AccountID   INTEGER PRIMARY KEY AUTOINCREMENT,
                FiscalYear  INTEGER NOT NULL,
                AccountCode TEXT NOT NULL,
                AccountName TEXT NOT NULL,
                Budget      INTEGER NOT NULL CHECK (Budget > 0),
                Contingency INTEGER NOT NULL DEFAULT 0,
                Available   INTEGER NOT NULL,
                Status      TEXT NOT NULL DEFAULT 'Active' CHECK (Status IN ('Active', 'Exhausted')),
                UNIQUE (FiscalYear, AccountCode),
                FOREIGN KEY (FiscalYear) REFERENCES tblFiscalYears(FiscalYear) ON DELETE RESTRICT,
                FOREIGN KEY (AccountCode) REFERENCES tblChartOfAccounts(AccountCode)
                    ON UPDATE CASCADE ON DELETE RESTRICT
            );
            INSERT INTO tblAccounts_new (AccountID, FiscalYear, AccountCode, AccountName, Budget, Contingency, Available, Status)
            SELECT AccountID, {fy}, AccountCode, AccountName, Budget, Contingency, Available, Status FROM tblAccounts;
            DROP TABLE tblAccounts;
            ALTER TABLE tblAccounts_new RENAME TO tblAccounts;

            CREATE TABLE tblAugmentations_new (
                AugmentationID         INTEGER PRIMARY KEY AUTOINCREMENT,
                FiscalYear             INTEGER NOT NULL,
                SourceAccountCode      TEXT NOT NULL,
                DestinationAccountCode TEXT NOT NULL,
                Amount                 INTEGER NOT NULL CHECK (Amount > 0),
                Justification          TEXT NOT NULL,
                PreparedBy             TEXT NOT NULL,
                AugmentationDate       TEXT NOT NULL,
                CreatedDate            TEXT NOT NULL,
                FOREIGN KEY (FiscalYear) REFERENCES tblFiscalYears(FiscalYear) ON DELETE RESTRICT,
                FOREIGN KEY (FiscalYear, SourceAccountCode) REFERENCES tblAccounts(FiscalYear, AccountCode) ON UPDATE CASCADE ON DELETE RESTRICT,
                FOREIGN KEY (FiscalYear, DestinationAccountCode) REFERENCES tblAccounts(FiscalYear, AccountCode) ON UPDATE CASCADE ON DELETE RESTRICT
            );
            INSERT INTO tblAugmentations_new (
                AugmentationID, FiscalYear, SourceAccountCode, DestinationAccountCode,
                Amount, Justification, PreparedBy, AugmentationDate, CreatedDate
            )
            SELECT AugmentationID, {fy}, SourceAccountCode, DestinationAccountCode,
                   Amount, Justification, PreparedBy, AugmentationDate, CreatedDate
            FROM tblAugmentations;
            DROP TABLE tblAugmentations;
            ALTER TABLE tblAugmentations_new RENAME TO tblAugmentations;
            ",
            fy = default_fy
        ))?;

        ensure_column(
            conn,
            "tblPR",
            "FiscalYear",
            &format!("INTEGER NOT NULL DEFAULT {}", default_fy),
        )?;
        ensure_column(
            conn,
            "tblOBR",
            "FiscalYear",
            &format!("INTEGER NOT NULL DEFAULT {}", default_fy),
        )?;
        ensure_column(
            conn,
            "tblDV",
            "FiscalYear",
            &format!("INTEGER NOT NULL DEFAULT {}", default_fy),
        )?;

        // Migrate legacy per-type sequence counters to per-FiscalYear keys
        for (base, prefix) in [("PR", "1011-"), ("OBR", "OBR-"), ("DV", "DV-")] {
            let existing_val: i64 = conn
                .query_row(
                    "SELECT CurrentValue FROM tblSequence WHERE SeqName = ?1",
                    params![base],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(0);
            let fy_seq = format!("{}-{}", base, default_fy);
            conn.execute(
                "INSERT OR IGNORE INTO tblSequence (SeqName, Prefix, CurrentValue, LastUpdated)
                 VALUES (?1, ?2, ?3, ?4)",
                params![fy_seq, prefix, existing_val, now],
            )?;
        }

        conn.execute_batch("COMMIT;")?;
        Ok(())
    })();

    if migrate_res.is_err() {
        let _ = conn.execute_batch("ROLLBACK;");
    }
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    migrate_res
}

fn configure_and_migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA foreign_keys = ON;
        PRAGMA busy_timeout = 5000;
        ",
    )?;

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS tblUsers (
            UserID      INTEGER PRIMARY KEY AUTOINCREMENT,
            Username    TEXT NOT NULL UNIQUE,
            Password    TEXT NOT NULL,
            Role        TEXT NOT NULL CHECK (Role IN ('Admin', 'Encoder', 'Viewer')),
            FullName    TEXT NOT NULL,
            IsActive    INTEGER NOT NULL DEFAULT 1,
            CreatedDate TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        CREATE TABLE IF NOT EXISTS tblSettings (
            Key   TEXT PRIMARY KEY,
            Value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS tblFiscalYears (
            FiscalYear  INTEGER PRIMARY KEY,
            Status      TEXT NOT NULL DEFAULT 'Open' CHECK (Status IN ('Open', 'Closed')),
            Notes       TEXT,
            CreatedDate TEXT NOT NULL,
            ClosedDate  TEXT
        );

        CREATE TABLE IF NOT EXISTS tblChartOfAccounts (
            COAID       INTEGER PRIMARY KEY AUTOINCREMENT,
            AccountCode TEXT NOT NULL UNIQUE,
            AccountName TEXT NOT NULL,
            Category    TEXT
        );

        CREATE TABLE IF NOT EXISTS tblAccounts (
            AccountID   INTEGER PRIMARY KEY AUTOINCREMENT,
            FiscalYear  INTEGER NOT NULL,
            AccountCode TEXT NOT NULL,
            AccountName TEXT NOT NULL,
            Budget      INTEGER NOT NULL CHECK (Budget > 0),
            Contingency INTEGER NOT NULL DEFAULT 0,
            Available   INTEGER NOT NULL,
            Status      TEXT NOT NULL DEFAULT 'Active' CHECK (Status IN ('Active', 'Exhausted')),
            UNIQUE (FiscalYear, AccountCode),
            FOREIGN KEY (FiscalYear) REFERENCES tblFiscalYears(FiscalYear) ON DELETE RESTRICT,
            FOREIGN KEY (AccountCode) REFERENCES tblChartOfAccounts(AccountCode)
                ON UPDATE CASCADE ON DELETE RESTRICT
        );

        CREATE TABLE IF NOT EXISTS tblPR (
            PRID         INTEGER PRIMARY KEY AUTOINCREMENT,
            FiscalYear   INTEGER NOT NULL,
            PRNumber     TEXT NOT NULL UNIQUE,
            PRDate       TEXT NOT NULL,
            Department   TEXT NOT NULL,
            FundSource   TEXT NOT NULL,
            AIPCode      TEXT,
            AccountCode  TEXT NOT NULL,
            Payee        TEXT NOT NULL,
            Purpose      TEXT NOT NULL,
            TotalAmount  INTEGER NOT NULL,
            Status       TEXT NOT NULL DEFAULT 'Draft',
            CreatedBy    TEXT NOT NULL,
            CreatedDate  TEXT NOT NULL,
            Remarks      TEXT,
            CancelReason TEXT
        );

        CREATE TABLE IF NOT EXISTS tblPRItems (
            ItemID      INTEGER PRIMARY KEY AUTOINCREMENT,
            PRID        INTEGER NOT NULL,
            LineNumber  INTEGER NOT NULL,
            Unit        TEXT NOT NULL,
            Description TEXT NOT NULL,
            Quantity    REAL NOT NULL CHECK (Quantity > 0),
            UnitCost    INTEGER NOT NULL CHECK (UnitCost > 0),
            TotalCost   INTEGER NOT NULL,
            FOREIGN KEY (PRID) REFERENCES tblPR(PRID) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS tblOBR (
            OBRID        INTEGER PRIMARY KEY AUTOINCREMENT,
            FiscalYear   INTEGER NOT NULL,
            OBRNumber    TEXT NOT NULL UNIQUE,
            OBRDate      TEXT NOT NULL,
            PRID         INTEGER NULL,
            PRNumber     TEXT NULL,
            AccountCode  TEXT NOT NULL,
            Payee        TEXT NOT NULL,
            Purpose      TEXT NOT NULL,
            Amount       INTEGER NOT NULL CHECK (Amount > 0),
            Status       TEXT NOT NULL DEFAULT 'Approved',
            CreatedBy    TEXT NOT NULL,
            CreatedDate  TEXT NOT NULL,
            CancelReason TEXT,
            FOREIGN KEY (PRID) REFERENCES tblPR(PRID) ON DELETE RESTRICT
        );

        CREATE TABLE IF NOT EXISTS tblAugmentations (
            AugmentationID         INTEGER PRIMARY KEY AUTOINCREMENT,
            FiscalYear             INTEGER NOT NULL,
            SourceAccountCode      TEXT NOT NULL,
            DestinationAccountCode TEXT NOT NULL,
            Amount                 INTEGER NOT NULL CHECK (Amount > 0),
            Justification          TEXT NOT NULL,
            PreparedBy             TEXT NOT NULL,
            AugmentationDate       TEXT NOT NULL,
            CreatedDate            TEXT NOT NULL,
            OfficeName             TEXT,
            AllotmentClass         TEXT,
            AroNumber              TEXT,
            FundReason             INTEGER NOT NULL DEFAULT 1,
            SignatoryName          TEXT,
            SignatoryTitle         TEXT,
            FOREIGN KEY (FiscalYear) REFERENCES tblFiscalYears(FiscalYear) ON DELETE RESTRICT,
            FOREIGN KEY (FiscalYear, SourceAccountCode) REFERENCES tblAccounts(FiscalYear, AccountCode) ON UPDATE CASCADE ON DELETE RESTRICT,
            FOREIGN KEY (FiscalYear, DestinationAccountCode) REFERENCES tblAccounts(FiscalYear, AccountCode) ON UPDATE CASCADE ON DELETE RESTRICT
        );

        CREATE TABLE IF NOT EXISTS tblAugmentationLines (
            LineID         INTEGER PRIMARY KEY AUTOINCREMENT,
            AugmentationID INTEGER NOT NULL,
            Direction      TEXT NOT NULL CHECK (Direction IN ('FROM', 'TO')),
            AccountCode    TEXT NOT NULL,
            AccountName    TEXT NOT NULL,
            Amount         INTEGER NOT NULL CHECK (Amount > 0),
            FOREIGN KEY (AugmentationID) REFERENCES tblAugmentations(AugmentationID) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS tblDV (
            DVID         INTEGER PRIMARY KEY AUTOINCREMENT,
            FiscalYear   INTEGER NOT NULL,
            DVNumber     TEXT NOT NULL UNIQUE,
            DVDate       TEXT NOT NULL,
            OBRID        INTEGER NOT NULL,
            OBRNumber    TEXT NOT NULL,
            Payee        TEXT NOT NULL,
            Amount       INTEGER NOT NULL CHECK (Amount > 0),
            CheckNo      TEXT,
            CheckDate    TEXT,
            Status       TEXT NOT NULL DEFAULT 'Approved',
            CreatedBy    TEXT NOT NULL,
            CreatedDate  TEXT NOT NULL,
            CancelReason TEXT,
            FOREIGN KEY (OBRID) REFERENCES tblOBR(OBRID) ON DELETE RESTRICT
        );

        CREATE TABLE IF NOT EXISTS tblAuditTrail (
            AuditID     INTEGER PRIMARY KEY AUTOINCREMENT,
            Timestamp   TEXT NOT NULL,
            Username    TEXT NOT NULL,
            Action      TEXT NOT NULL,
            TableName   TEXT NOT NULL,
            RecordID    INTEGER NOT NULL,
            Details     TEXT,
            IPAddress   TEXT
        );

        CREATE TABLE IF NOT EXISTS tblSequence (
            SeqName      TEXT PRIMARY KEY,
            Prefix       TEXT NOT NULL,
            CurrentValue INTEGER NOT NULL DEFAULT 0,
            LastUpdated  TEXT NOT NULL
        );
        ",
    )?;

    // Safe forward migrations for existing databases
    migrate_users_role_constraint(conn)?;
    ensure_column(conn, "tblPR", "CancelReason", "TEXT")?;
    ensure_column(conn, "tblOBR", "CancelReason", "TEXT")?;
    ensure_column(conn, "tblDV", "CancelReason", "TEXT")?;
    migrate_to_multi_fiscal_year(conn)?;
    ensure_column(conn, "tblAugmentations", "OfficeName", "TEXT")?;
    ensure_column(conn, "tblAugmentations", "AllotmentClass", "TEXT")?;
    ensure_column(conn, "tblAugmentations", "AroNumber", "TEXT")?;
    ensure_column(conn, "tblAugmentations", "FundReason", "INTEGER NOT NULL DEFAULT 1")?;
    ensure_column(conn, "tblAugmentations", "SignatoryName", "TEXT")?;
    ensure_column(conn, "tblAugmentations", "SignatoryTitle", "TEXT")?;

    conn.execute_batch(
        "
        CREATE INDEX IF NOT EXISTS idx_tblAccounts_FY_Code ON tblAccounts(FiscalYear, AccountCode);
        CREATE INDEX IF NOT EXISTS idx_tblPR_FY_AccountCode ON tblPR(FiscalYear, AccountCode);
        CREATE INDEX IF NOT EXISTS idx_tblPR_Status ON tblPR(Status);
        CREATE INDEX IF NOT EXISTS idx_tblPRItems_PRID ON tblPRItems(PRID);
        CREATE INDEX IF NOT EXISTS idx_tblOBR_PRID ON tblOBR(PRID);
        CREATE INDEX IF NOT EXISTS idx_tblOBR_FY_AccountCode ON tblOBR(FiscalYear, AccountCode);
        CREATE INDEX IF NOT EXISTS idx_tblOBR_Status ON tblOBR(Status);
        CREATE INDEX IF NOT EXISTS idx_tblDV_OBRID ON tblDV(OBRID);
        CREATE INDEX IF NOT EXISTS idx_tblDV_FY ON tblDV(FiscalYear);
        CREATE INDEX IF NOT EXISTS idx_tblAugmentations_FY ON tblAugmentations(FiscalYear);
        CREATE INDEX IF NOT EXISTS idx_tblAuditTrail_Timestamp ON tblAuditTrail(Timestamp DESC);
        ",
    )?;

    seed_initial_data(conn)?;
    migrate_plaintext_passwords(conn)?;
    Ok(())
}

pub fn get_configured_pr_prefix(conn: &Connection) -> String {
    let raw = conn
        .query_row(
            "SELECT Value FROM tblSettings WHERE Key = 'pr_prefix'",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_else(|_| "1011-".to_string());
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "1011-".to_string()
    } else if trimmed.ends_with('-') {
        trimmed.to_string()
    } else {
        format!("{}-", trimmed)
    }
}

pub fn ensure_fy_sequences(conn: &Connection, fiscal_year: i32) -> Result<()> {
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let pr_prefix = get_configured_pr_prefix(conn);
    for (base, prefix) in [
        ("PR", pr_prefix.as_str()),
        ("OBR", "OBR-"),
        ("DV", "DV-"),
    ] {
        let key = format!("{}-{}", base, fiscal_year);
        conn.execute(
            "INSERT OR IGNORE INTO tblSequence (SeqName, Prefix, CurrentValue, LastUpdated)
             VALUES (?1, ?2, 0, ?3)",
            params![key, prefix, now],
        )?;
    }
    Ok(())
}

fn seed_initial_data(conn: &Connection) -> Result<()> {
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let current_year = current_calendar_year();
    let current_year_str = current_year.to_string();

    // Seed default users only if they don't exist yet (hashed with Argon2id)
    let admin_exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblUsers WHERE Username = 'admin'",
        [],
        |r| r.get(0),
    )?;
    if admin_exists == 0 {
        let admin_hash = hash_password("admin123").expect("hash admin");
        conn.execute(
            "INSERT INTO tblUsers (Username, Password, Role, FullName, IsActive, CreatedDate)
             VALUES (?1, ?2, ?3, ?4, 1, ?5)",
            params!["admin", admin_hash, "Admin", "System Administrator", now],
        )?;
    }
    let enc_exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tblUsers WHERE Username = 'encoder'",
        [],
        |r| r.get(0),
    )?;
    if enc_exists == 0 {
        let enc_hash = hash_password("encoder123").expect("hash encoder");
        conn.execute(
            "INSERT INTO tblUsers (Username, Password, Role, FullName, IsActive, CreatedDate)
             VALUES (?1, ?2, ?3, ?4, 1, ?5)",
            params!["encoder", enc_hash, "Encoder", "Data Encoder", now],
        )?;
    }

    // Seed default settings / signatories (department-neutral for any PGC office)
    let default_settings = [
        ("office_name", "Provincial Government of Cagayan"),
        ("department_short", "PGC Office"),
        ("pr_prefix", "1011-"),
        ("pr_approver", "Approving Officer"),
        ("obr_certifier", "Budget Officer / Approving Officer"),
        ("dv_approver", "Provincial Treasurer / Approving Officer"),
        ("fiscal_year", current_year_str.as_str()),
    ];
    for (k, v) in default_settings {
        conn.execute(
            "INSERT OR IGNORE INTO tblSettings (Key, Value) VALUES (?1, ?2)",
            params![k, v],
        )?;
    }

    // Ensure at least one Fiscal Year exists
    let fy_count: i64 =
        conn.query_row("SELECT COUNT(*) FROM tblFiscalYears", [], |r| r.get(0))?;
    if fy_count == 0 {
        let active_fy: i32 = conn
            .query_row(
                "SELECT Value FROM tblSettings WHERE Key = 'fiscal_year'",
                [],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(current_year);
        conn.execute(
            "INSERT OR IGNORE INTO tblFiscalYears (FiscalYear, Status, Notes, CreatedDate)
             VALUES (?1, 'Open', 'Initial fiscal year', ?2)",
            params![active_fy, now],
        )?;
        ensure_fy_sequences(conn, active_fy)?;
    } else {
        let active_fy: i32 = conn
            .query_row(
                "SELECT Value FROM tblSettings WHERE Key = 'fiscal_year'",
                [],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(current_year);
        ensure_fy_sequences(conn, active_fy)?;
    }

    // Seed Chart of Accounts from coc.csv on disk if present, else embedded data/coc.csv
    let disk_csv = ["coc.csv", "data/coc.csv", "../coc.csv"]
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok());
    let csv_source = disk_csv.as_deref().unwrap_or(COC_CSV);
    seed_coa_from_csv(conn, csv_source)?;

    Ok(())
}

/// Parse a single CSV line respecting RFC-4180 double-quoted fields.
fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                if in_quotes && chars.peek() == Some(&'"') {
                    current.push('"');
                    chars.next();
                } else {
                    in_quotes = !in_quotes;
                }
            }
            ',' if !in_quotes => {
                fields.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    fields.push(current.trim().to_string());
    fields
}

fn infer_coa_category(code: &str) -> &'static str {
    if code.starts_with("5-01") {
        "PS"
    } else if code.starts_with("5-02") {
        "MOOE"
    } else if code.starts_with("5-03") {
        "Financial Expenses"
    } else if code.starts_with("5-04") {
        "Non-Cash Expenses"
    } else if code.starts_with("1-07") || code.starts_with("1-08") || code.starts_with("1-09") {
        "Capital Outlay"
    } else if code.starts_with("1-") {
        "Assets"
    } else if code.starts_with("2-") {
        "Liabilities"
    } else if code.starts_with("3-") {
        "Equity"
    } else if code.starts_with("4-") {
        "Income"
    } else {
        "Other"
    }
}

pub fn seed_coa_from_csv(conn: &Connection, csv_content: &str) -> Result<usize> {
    let mut stmt = conn.prepare(
        "INSERT INTO tblChartOfAccounts (AccountCode, AccountName, Category)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(AccountCode) DO UPDATE SET
             AccountName = excluded.AccountName,
             Category = excluded.Category",
    )?;
    let mut inserted = 0usize;
    for (idx, raw_line) in csv_content.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let cols = parse_csv_line(line);
        if cols.len() < 2 {
            continue;
        }
        let name = cols[0].trim();
        let code = cols[1].trim();
        if idx == 0 && name.eq_ignore_ascii_case("Account Name") {
            continue;
        }
        if name.is_empty() || code.is_empty() {
            continue;
        }
        let category = infer_coa_category(code);
        inserted += stmt.execute(params![code, name, category])?;
    }
    Ok(inserted)
}

/// Seed sample budget accounts for local development (`--dev`).
/// Idempotent: does nothing if `tblAccounts` already has rows.
pub fn seed_dev_data(conn: &Connection) -> Result<()> {
    let acc_count: i64 = conn.query_row("SELECT COUNT(*) FROM tblAccounts", [], |r| r.get(0))?;
    if acc_count > 0 {
        return Ok(());
    }

    let fy: i32 = conn
        .query_row(
            "SELECT Value FROM tblSettings WHERE Key = 'fiscal_year'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or_else(current_calendar_year);

    let dev_accounts = [
        ("5-02-03-010", "Office Supplies Expenses", 500_000_00i64, 1i64, 450_000_00i64),
        ("5-02-01-010", "Traveling Expenses - Local", 200_000_00i64, 0i64, 200_000_00i64),
        ("5-02-02-010", "Training Expenses", 350_000_00i64, 1i64, 315_000_00i64),
    ];

    for (code, name, budget, cont, avail) in dev_accounts {
        conn.execute(
            "INSERT INTO tblAccounts (FiscalYear, AccountCode, AccountName, Budget, Contingency, Available, Status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'Active')",
            params![fy, code, name, budget, cont, avail],
        )?;
    }

    Ok(())
}

/// Generate a collision-resistant sequence number per Fiscal Year in format `{Prefix}{YY}-{MM}-{NNN}`.
/// Resets cleanly to 001 for each new Fiscal Year.
pub fn next_sequence_number(conn: &Connection, seq_name: &str, fiscal_year: i32) -> Result<String> {
    ensure_fy_sequences(conn, fiscal_year)?;
    let now = Local::now();
    let yy = format!("{:02}", fiscal_year.rem_euclid(100));
    let mm = now.format("%m").to_string();
    let ts = now.format("%Y-%m-%d %H:%M:%S").to_string();
    let seq_key = format!("{}-{}", seq_name, fiscal_year);

    let (prefix, mut current_val): (String, i64) = conn.query_row(
        "SELECT Prefix, CurrentValue FROM tblSequence WHERE SeqName = ?1",
        params![seq_key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;

    let (table, col) = match seq_name {
        "PR" => ("tblPR", "PRNumber"),
        "OBR" => ("tblOBR", "OBRNumber"),
        "DV" => ("tblDV", "DVNumber"),
        _ => return Err(rusqlite::Error::InvalidQuery),
    };

    let mut candidate;
    let mut retries = 0;
    loop {
        current_val += 1;
        candidate = format!("{}{}-{}-{:03}", prefix, yy, mm, current_val);

        let check_sql = format!("SELECT COUNT(*) FROM {} WHERE {} = ?1", table, col);
        let exists: i64 = conn.query_row(&check_sql, params![candidate], |r| r.get(0))?;
        if exists == 0 {
            break;
        }
        retries += 1;
        if retries > 100 {
            candidate = format!("ERR-{}", now.format("%y%m%d-%H%M%S"));
            break;
        }
    }

    conn.execute(
        "UPDATE tblSequence SET CurrentValue = ?1, LastUpdated = ?2 WHERE SeqName = ?3",
        params![current_val, ts, seq_key],
    )?;

    Ok(candidate)
}
