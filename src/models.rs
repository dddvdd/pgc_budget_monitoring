use serde::{Deserialize, Serialize};

/// Convert centavos (i64) to pesos (f64) for API responses.
pub fn cents_to_pesos(cents: i64) -> f64 {
    (cents as f64) / 100.0
}

/// Convert pesos (f64) to centavos (i64) for exact storage and arithmetic.
pub fn pesos_to_cents(pesos: f64) -> i64 {
    (pesos * 100.0).round() as i64
}

/// Format centavos as plain comma-separated decimal string without currency prefix, e.g. "301,500.00".
pub fn format_plain_amount(cents: i64) -> String {
    let negative = cents < 0;
    let abs = cents.unsigned_abs();
    let whole = abs / 100;
    let frac = abs % 100;
    let whole_str = whole.to_string();
    let mut with_commas = String::with_capacity(whole_str.len() + whole_str.len() / 3);
    for (idx, ch) in whole_str.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            with_commas.push(',');
        }
        with_commas.push(ch);
    }
    let formatted_whole: String = with_commas.chars().rev().collect();
    if negative {
        format!("-{}.{:02}", formatted_whole, frac)
    } else {
        format!("{}.{:02}", formatted_whole, frac)
    }
}

/// Format centavos as Philippine Peso currency string, e.g. "PHP 1,234.56".
pub fn format_currency(cents: i64) -> String {
    if cents < 0 {
        format!("-PHP {}", format_plain_amount(cents.abs()))
    } else {
        format!("PHP {}", format_plain_amount(cents))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum UserRole {
    Admin,
    Encoder,
    Viewer,
}

impl UserRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            UserRole::Admin => "Admin",
            UserRole::Encoder => "Encoder",
            UserRole::Viewer => "Viewer",
        }
    }

    pub fn from_str(s: &str) -> Self {
        if s.eq_ignore_ascii_case("Admin") {
            UserRole::Admin
        } else if s.eq_ignore_ascii_case("Viewer") {
            UserRole::Viewer
        } else {
            UserRole::Encoder
        }
    }

    pub fn parse_strict(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("Admin") {
            Some(UserRole::Admin)
        } else if s.eq_ignore_ascii_case("Encoder") {
            Some(UserRole::Encoder)
        } else if s.eq_ignore_ascii_case("Viewer") {
            Some(UserRole::Viewer)
        } else {
            None
        }
    }

    pub fn can_write(&self) -> bool {
        matches!(self, UserRole::Admin | UserRole::Encoder)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub user_id: i64,
    pub username: String,
    pub role: UserRole,
    pub full_name: String,
    pub is_active: bool,
    pub created_date: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct LoginResponse {
    pub token: String,
    pub user: User,
}

#[derive(Debug, Deserialize)]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    pub role: String,
    pub full_name: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateUserRequest {
    pub full_name: String,
    pub role: String,
    pub is_active: bool,
    #[serde(default)]
    pub new_password: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub office_name: String,
    #[serde(default)]
    pub department_short: String,
    #[serde(default)]
    pub pr_prefix: String,
    pub pr_approver: String,
    pub obr_certifier: String,
    pub dv_approver: String,
    pub fiscal_year: String,
}

#[derive(Debug, Serialize)]
pub struct PublicOfficeInfo {
    pub office_name: String,
    pub department_short: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FiscalYearInfo {
    pub fiscal_year: i32,
    pub status: String,
    pub notes: Option<String>,
    pub created_date: String,
    pub closed_date: Option<String>,
    pub account_count: i64,
    pub total_budget: f64,
    pub total_obligated: f64,
    pub total_available: f64,
    pub is_default: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateFiscalYearRequest {
    pub fiscal_year: i32,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub set_as_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RolloverAccountInput {
    pub account_code: String,
    #[serde(default)]
    pub account_name: Option<String>,
    pub new_budget: f64,
    pub contingency: bool,
}

#[derive(Debug, Deserialize)]
pub struct RolloverRequest {
    pub source_year: i32,
    pub target_year: i32,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default = "default_true")]
    pub close_source_year: bool,
    #[serde(default = "default_true")]
    pub set_as_default: bool,
    pub accounts: Vec<RolloverAccountInput>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize)]
pub struct RolloverPreviewResponse {
    pub source_year: i32,
    pub suggested_target_year: i32,
    pub open_pr_count: i64,
    pub accounts: Vec<Account>,
}

#[derive(Debug, Serialize)]
pub struct RolloverResult {
    pub target_year: i32,
    pub accounts_created: usize,
    pub total_budget: f64,
    pub source_closed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartOfAccount {
    pub coa_id: i64,
    pub account_code: String,
    pub account_name: String,
    pub category: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateChartOfAccountRequest {
    pub account_code: String,
    pub account_name: String,
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub account_id: i64,
    pub fiscal_year: i32,
    pub account_code: String,
    pub account_name: String,
    pub category: Option<String>,
    pub budget: f64,
    pub contingency: bool,
    pub base_available: f64,
    pub unobligated: f64,
    pub obligated: f64,
    pub available: f64,
    pub status: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateAccountRequest {
    pub account_code: String,
    pub account_name: Option<String>,
    pub budget: f64,
    pub contingency: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateAccountRequest {
    pub account_code: String,
    pub account_name: String,
    pub budget: f64,
    pub contingency: bool,
    pub status: Option<String>,
    #[serde(default)]
    pub adjustment_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PRItemInput {
    pub unit: String,
    pub description: String,
    pub quantity: f64,
    pub unit_cost: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PRItem {
    pub item_id: i64,
    pub pr_id: i64,
    pub line_number: i64,
    pub unit: String,
    pub description: String,
    pub quantity: f64,
    pub unit_cost: f64,
    pub total_cost: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PurchaseRequest {
    pub pr_id: i64,
    pub fiscal_year: i32,
    pub pr_number: String,
    pub pr_date: String,
    pub department: String,
    pub fund_source: String,
    pub aip_code: Option<String>,
    pub account_code: String,
    pub payee: String,
    pub purpose: String,
    pub total_amount: f64,
    pub status: String,
    pub created_by: String,
    pub created_date: String,
    pub remarks: Option<String>,
    pub cancel_reason: Option<String>,
    pub item_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<PRItem>>,
}

#[derive(Debug, Deserialize)]
pub struct SavePRRequest {
    pub pr_date: Option<String>,
    pub department: String,
    pub fund_source: String,
    pub aip_code: Option<String>,
    pub account_code: String,
    pub payee: String,
    pub purpose: String,
    pub status: Option<String>,
    pub remarks: Option<String>,
    pub items: Vec<PRItemInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObligationRequest {
    pub obr_id: i64,
    pub fiscal_year: i32,
    pub obr_number: String,
    pub obr_date: String,
    pub pr_id: Option<i64>,
    pub pr_number: Option<String>,
    pub account_code: String,
    pub payee: String,
    pub purpose: String,
    pub amount: f64,
    pub status: String,
    pub created_by: String,
    pub created_date: String,
    pub cancel_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ConvertPRToOBRRequest {
    pub pr_id: i64,
    pub amount: f64,
    #[serde(default)]
    pub obr_date: Option<String>,
    #[serde(default)]
    pub force_over_budget: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateDirectOBRRequest {
    pub account_code: String,
    pub payee: String,
    pub purpose: String,
    pub amount: f64,
    #[serde(default)]
    pub obr_date: Option<String>,
    #[serde(default)]
    pub force_over_budget: bool,
}

#[derive(Debug, Deserialize)]
pub struct CancelVoucherRequest {
    pub reason: String,
    #[serde(default)]
    pub reopen_pr: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AugmentationLineInput {
    pub account_code: String,
    pub amount: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AugmentationLine {
    pub line_id: i64,
    pub direction: String,
    pub account_code: String,
    pub account_name: String,
    pub amount: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Augmentation {
    pub augmentation_id: i64,
    pub fiscal_year: i32,
    pub source_account_code: String,
    pub destination_account_code: String,
    pub amount: f64,
    pub justification: String,
    pub prepared_by: String,
    pub augmentation_date: String,
    pub created_date: String,
    pub office_name: Option<String>,
    pub allotment_class: Option<String>,
    pub aro_number: Option<String>,
    pub fund_reason: i64,
    pub signatory_name: Option<String>,
    pub signatory_title: Option<String>,
    pub sources: Vec<AugmentationLine>,
    pub destinations: Vec<AugmentationLine>,
}

#[derive(Debug, Deserialize)]
pub struct CreateAugmentationRequest {
    #[serde(default)]
    pub source_account_code: String,
    #[serde(default)]
    pub destination_account_code: String,
    #[serde(default)]
    pub amount: f64,
    #[serde(default)]
    pub sources: Vec<AugmentationLineInput>,
    #[serde(default)]
    pub destinations: Vec<AugmentationLineInput>,
    pub justification: String,
    pub date: Option<String>,
    #[serde(default)]
    pub office_name: Option<String>,
    #[serde(default)]
    pub allotment_class: Option<String>,
    #[serde(default)]
    pub aro_number: Option<String>,
    #[serde(default)]
    pub fund_reason: Option<i64>,
    #[serde(default)]
    pub signatory_name: Option<String>,
    #[serde(default)]
    pub signatory_title: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateAugmentationSignatoryRequest {
    #[serde(default)]
    pub office_name: Option<String>,
    #[serde(default)]
    pub allotment_class: Option<String>,
    #[serde(default)]
    pub aro_number: Option<String>,
    #[serde(default)]
    pub fund_reason: Option<i64>,
    #[serde(default)]
    pub signatory_name: Option<String>,
    #[serde(default)]
    pub signatory_title: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "outcome")]
pub enum ConvertPRToOBRResponse {
    Created {
        obr: ObligationRequest,
    },
    BudgetWarning {
        requested: f64,
        available: f64,
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisbursementVoucher {
    pub dv_id: i64,
    pub fiscal_year: i32,
    pub dv_number: String,
    pub dv_date: String,
    pub obr_id: i64,
    pub obr_number: String,
    pub payee: String,
    pub amount: f64,
    pub check_no: Option<String>,
    pub check_date: Option<String>,
    pub status: String,
    pub created_by: String,
    pub created_date: String,
    pub cancel_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateDVRequest {
    pub obr_id: i64,
    #[serde(default)]
    pub dv_date: Option<String>,
    pub check_no: Option<String>,
    pub check_date: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateDVRequest {
    #[serde(default)]
    pub dv_date: Option<String>,
    pub check_no: Option<String>,
    pub check_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountLedgerEntry {
    pub date: String,
    pub kind: String,
    pub reference: String,
    pub particulars: String,
    pub amount: f64,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct AccountLedgerResponse {
    pub account: Account,
    pub entries: Vec<AccountLedgerEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub audit_id: i64,
    pub timestamp: String,
    pub username: String,
    pub action: String,
    pub table_name: String,
    pub record_id: i64,
    pub details: Option<String>,
    pub ip_address: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct AuditFilter {
    pub username: Option<String>,
    pub action: Option<String>,
    pub table_name: Option<String>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DashboardSummary {
    pub fiscal_year: i32,
    pub fiscal_year_status: String,
    pub total_budget: f64,
    pub total_available: f64,
    pub total_unobligated: f64,
    pub total_obligated: f64,
    pub active_accounts: i64,
    pub exhausted_accounts: i64,
    pub pr_count: i64,
    pub obr_count: i64,
    pub dv_count: i64,
    pub updated_at: String,
    pub accounts: Vec<Account>,
    pub recent_activities: Vec<AuditEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonthlyObligationRow {
    pub account_code: String,
    pub account_name: String,
    pub allotment_released_cents: i64,
    pub previous_month_cents: i64,
    pub this_month_cents: i64,
    pub total_to_date_cents: i64,
    pub balance_of_allotment_cents: i64,
    pub earmarked_pr_cents: i64,
    pub balance_net_of_pr_cents: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonthlyObligationSection {
    pub section_heading: String,
    pub total_label: String,
    pub rows: Vec<MonthlyObligationRow>,
    pub allotment_released_cents: i64,
    pub previous_month_cents: i64,
    pub this_month_cents: i64,
    pub total_to_date_cents: i64,
    pub balance_of_allotment_cents: i64,
    pub earmarked_pr_cents: i64,
    pub balance_net_of_pr_cents: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonthlyObligationReport {
    pub fiscal_year: i32,
    pub month: u32,
    pub as_of_label: String,
    pub sections: Vec<MonthlyObligationSection>,
    pub grand_allotment_released_cents: i64,
    pub grand_previous_month_cents: i64,
    pub grand_this_month_cents: i64,
    pub grand_total_to_date_cents: i64,
    pub grand_balance_of_allotment_cents: i64,
    pub grand_earmarked_pr_cents: i64,
    pub grand_balance_net_of_pr_cents: i64,
}
