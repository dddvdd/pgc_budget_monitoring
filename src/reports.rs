use chrono::NaiveDate;
use std::collections::BTreeMap;

use crate::models::{
    format_currency, format_plain_amount, pesos_to_cents, AppSettings, AuditEntry, Augmentation,
    DashboardSummary, DisbursementVoucher, MonthlyObligationReport, ObligationRequest,
    PurchaseRequest,
};

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn report_shell(title: &str, body: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title}</title>
<style>
  @page {{ size: A4 portrait; margin: 0.5in; }}
  body {{ font-family: "Segoe UI", Arial, sans-serif; color: #111; margin: 0; padding: 24px; font-size: 13px; }}
  .sheet {{ max-width: 780px; margin: 0 auto; border: 1.5px solid #222; padding: 24px; }}
  .header {{ text-align: center; border-bottom: 2px solid #222; padding-bottom: 10px; margin-bottom: 16px; }}
  .header h1 {{ margin: 0; font-size: 18px; letter-spacing: 0.5px; text-transform: uppercase; }}
  .header p {{ margin: 4px 0 0; font-size: 12px; color: #444; }}
  .cancel-banner {{ background: #fee2e2; border: 2px solid #b91c1c; color: #991b1b; padding: 10px 14px; margin-bottom: 14px; font-weight: 700; text-align: center; }}
  .meta-grid {{ display: grid; grid-template-columns: 1fr 1fr; gap: 8px 16px; margin-bottom: 14px; }}
  .meta-item {{ border: 1px solid #ccc; padding: 6px 10px; }}
  .meta-label {{ font-size: 11px; color: #555; text-transform: uppercase; }}
  .meta-val {{ font-weight: 600; margin-top: 2px; }}
  .box {{ border: 1px solid #ccc; padding: 10px; margin-bottom: 14px; }}
  table {{ width: 100%; border-collapse: collapse; margin-bottom: 14px; }}
  th, td {{ border: 1px solid #333; padding: 6px 8px; text-align: left; }}
  th {{ background: #f3f4f6; font-size: 12px; }}
  .cat-row td {{ background: #f1f5f9; font-weight: 700; font-size: 12px; text-transform: uppercase; }}
  .sub-row td {{ background: #f8fafc; font-weight: 600; }}
  .num {{ text-align: right; font-variant-numeric: tabular-nums; }}
  .sig-grid {{ display: grid; grid-template-columns: 1fr 1fr; gap: 24px; margin-top: 24px; }}
  .sig-box {{ text-align: center; padding-top: 28px; }}
  .sig-line {{ border-top: 1px solid #222; padding-top: 4px; font-weight: 600; }}
  .toolbar {{ max-width: 780px; margin: 0 auto 12px; text-align: right; }}
  .btn {{ background: #1d4ed8; color: #fff; border: none; padding: 8px 14px; border-radius: 4px; cursor: pointer; font-size: 13px; }}
  @media print {{ .toolbar {{ display: none; }} body {{ padding: 0; }} .sheet {{ border: none; }} }}
</style>
</head>
<body>
<div class="toolbar"><button class="btn" onclick="window.print()">Print / Save as PDF</button></div>
<div class="sheet">
{body}
</div>
</body>
</html>"#,
        title = escape_html(title),
        body = body
    )
}

fn cancel_banner(status: &str, reason: Option<&str>) -> String {
    if status.eq_ignore_ascii_case("Cancelled") {
        let r = reason.unwrap_or("No reason recorded");
        format!(
            "<div class=\"cancel-banner\">CANCELLED / VOIDED — Reason: {}</div>",
            escape_html(r)
        )
    } else {
        String::new()
    }
}

pub fn render_pr_report(pr: &PurchaseRequest, settings: &AppSettings) -> String {
    let items_rows = pr
        .items
        .as_ref()
        .map(|items| {
            items
                .iter()
                .map(|it| {
                    format!(
                        "<tr><td class=\"num\">{}</td><td>{}</td><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
                        it.line_number,
                        escape_html(&it.unit),
                        escape_html(&it.description),
                        it.quantity,
                        format_currency(pesos_to_cents(it.unit_cost)),
                        format_currency(pesos_to_cents(it.total_cost)),
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();

    let banner = cancel_banner(&pr.status, pr.cancel_reason.as_deref());
    let body = format!(
        r#"<div class="header">
  <h1>Purchase Request</h1>
  <p>{office_name}</p>
</div>
{banner}
<div class="meta-grid">
  <div class="meta-item"><div class="meta-label">PR Number</div><div class="meta-val">{pr_number}</div></div>
  <div class="meta-item"><div class="meta-label">Date</div><div class="meta-val">{pr_date}</div></div>
  <div class="meta-item"><div class="meta-label">Department / Office</div><div class="meta-val">{department}</div></div>
  <div class="meta-item"><div class="meta-label">Fund Source</div><div class="meta-val">{fund_source}</div></div>
  <div class="meta-item"><div class="meta-label">Account Code</div><div class="meta-val">{account_code}</div></div>
  <div class="meta-item"><div class="meta-label">AIP Code</div><div class="meta-val">{aip_code}</div></div>
  <div class="meta-item"><div class="meta-label">Payee</div><div class="meta-val">{payee}</div></div>
  <div class="meta-item"><div class="meta-label">Status</div><div class="meta-val">{status}</div></div>
</div>
<table>
  <thead>
    <tr><th class="num">#</th><th>Unit</th><th>Item Description</th><th class="num">Qty</th><th class="num">Unit Cost</th><th class="num">Total Cost</th></tr>
  </thead>
  <tbody>
    {items_rows}
    <tr>
      <td colspan="5" class="num"><strong>TOTAL AMOUNT</strong></td>
      <td class="num"><strong>{total_amount}</strong></td>
    </tr>
  </tbody>
</table>
<div class="box"><div class="meta-label">Purpose</div><div>{purpose}</div></div>
<div class="sig-grid">
  <div class="sig-box"><div class="sig-line">{created_by}</div><div>Requested By / Prepared By</div></div>
  <div class="sig-box"><div class="sig-line">{pr_approver}</div><div>Approved By</div></div>
</div>"#,
        office_name = escape_html(&settings.office_name),
        banner = banner,
        pr_number = escape_html(&pr.pr_number),
        pr_date = escape_html(&pr.pr_date),
        department = escape_html(&pr.department),
        fund_source = escape_html(&pr.fund_source),
        account_code = escape_html(&pr.account_code),
        aip_code = escape_html(pr.aip_code.as_deref().unwrap_or("—")),
        payee = escape_html(&pr.payee),
        status = escape_html(&pr.status),
        items_rows = items_rows,
        total_amount = format_currency(pesos_to_cents(pr.total_amount)),
        purpose = escape_html(&pr.purpose),
        created_by = escape_html(&pr.created_by),
        pr_approver = escape_html(&settings.pr_approver),
    );

    report_shell(&format!("PR {}", pr.pr_number), &body)
}

pub fn render_obr_report(obr: &ObligationRequest, settings: &AppSettings) -> String {
    let banner = cancel_banner(&obr.status, obr.cancel_reason.as_deref());
    let body = format!(
        r#"<div class="header">
  <h1>Obligation Request</h1>
  <p>{office_name}</p>
</div>
{banner}
<div class="meta-grid">
  <div class="meta-item"><div class="meta-label">OBR No.</div><div class="meta-val">{obr_number}</div></div>
  <div class="meta-item"><div class="meta-label">Date</div><div class="meta-val">{obr_date}</div></div>
  <div class="meta-item"><div class="meta-label">PR Reference</div><div class="meta-val">{pr_number}</div></div>
  <div class="meta-item"><div class="meta-label">Account Code</div><div class="meta-val">{account_code}</div></div>
  <div class="meta-item"><div class="meta-label">Payee</div><div class="meta-val">{payee}</div></div>
  <div class="meta-item"><div class="meta-label">Status</div><div class="meta-val">{status}</div></div>
</div>
<div class="box"><div class="meta-label">Purpose / Particulars</div><div style="margin-top:4px">{purpose}</div></div>
<div class="box"><div class="meta-label">Obligated Amount</div><div class="meta-val" style="font-size:16px">{amount}</div></div>
<div class="box">
  <div class="meta-label">Certification</div>
  <p style="margin:6px 0 0">I certify that the above obligation is correct, lawful, and supported by valid allotment.</p>
  <div class="sig-grid">
    <div class="sig-box"><div class="sig-line">{created_by}</div><div>Requested By</div></div>
    <div class="sig-box"><div class="sig-line">{obr_certifier}</div><div>Certified By</div></div>
  </div>
</div>"#,
        office_name = escape_html(&settings.office_name),
        banner = banner,
        obr_number = escape_html(&obr.obr_number),
        obr_date = escape_html(&obr.obr_date),
        pr_number = escape_html(obr.pr_number.as_deref().unwrap_or("Direct (No PR)")),
        account_code = escape_html(&obr.account_code),
        payee = escape_html(&obr.payee),
        status = escape_html(&obr.status),
        purpose = escape_html(&obr.purpose),
        amount = format_currency(pesos_to_cents(obr.amount)),
        created_by = escape_html(&obr.created_by),
        obr_certifier = escape_html(&settings.obr_certifier),
    );

    report_shell(&format!("OBR {}", obr.obr_number), &body)
}

pub fn render_dv_report(
    dv: &DisbursementVoucher,
    account_code: &str,
    settings: &AppSettings,
) -> String {
    let amount_str = format_currency(pesos_to_cents(dv.amount));
    let banner = cancel_banner(&dv.status, dv.cancel_reason.as_deref());
    let body = format!(
        r#"<div class="header">
  <h1>Disbursement Voucher</h1>
  <p>{office_name}</p>
</div>
{banner}
<div class="meta-grid">
  <div class="meta-item"><div class="meta-label">DV No.</div><div class="meta-val">{dv_number}</div></div>
  <div class="meta-item"><div class="meta-label">Date</div><div class="meta-val">{dv_date}</div></div>
  <div class="meta-item"><div class="meta-label">OBR Reference</div><div class="meta-val">{obr_number}</div></div>
  <div class="meta-item"><div class="meta-label">Payee</div><div class="meta-val">{payee}</div></div>
  <div class="meta-item"><div class="meta-label">Check No.</div><div class="meta-val">{check_no}</div></div>
  <div class="meta-item"><div class="meta-label">Check Date</div><div class="meta-val">{check_date}</div></div>
</div>
<table>
  <thead>
    <tr><th>Account Code</th><th class="num">Debit</th><th class="num">Credit</th></tr>
  </thead>
  <tbody>
    <tr><td>{account_code}</td><td class="num">{amount}</td><td class="num"></td></tr>
    <tr><td>Cash in Bank</td><td class="num"></td><td class="num">{amount}</td></tr>
    <tr><td><strong>Total</strong></td><td class="num"><strong>{amount}</strong></td><td class="num"><strong>{amount}</strong></td></tr>
  </tbody>
</table>
<div class="box">
  <div class="meta-label">Certification</div>
  <p style="margin:6px 0 0">I certify that the above disbursement is correct, lawful, and properly supported.</p>
  <div class="sig-grid">
    <div class="sig-box"><div class="sig-line">{created_by}</div><div>Prepared By</div></div>
    <div class="sig-box"><div class="sig-line">{dv_approver}</div><div>Approved for Payment</div></div>
  </div>
</div>"#,
        office_name = escape_html(&settings.office_name),
        banner = banner,
        dv_number = escape_html(&dv.dv_number),
        dv_date = escape_html(&dv.dv_date),
        obr_number = escape_html(&dv.obr_number),
        payee = escape_html(&dv.payee),
        check_no = escape_html(dv.check_no.as_deref().unwrap_or("—")),
        check_date = escape_html(dv.check_date.as_deref().unwrap_or("—")),
        account_code = escape_html(account_code),
        amount = amount_str,
        created_by = escape_html(&dv.created_by),
        dv_approver = escape_html(&settings.dv_approver),
    );

    report_shell(&format!("DV {}", dv.dv_number), &body)
}

pub fn render_budget_summary_report(summary: &DashboardSummary, settings: &AppSettings) -> String {
    // Group accounts by COA category (PS, MOOE, Capital Outlay, etc.)
    let mut grouped: BTreeMap<String, Vec<&crate::models::Account>> = BTreeMap::new();
    for acc in &summary.accounts {
        let cat = acc
            .category
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Uncategorized".to_string());
        grouped.entry(cat).or_default().push(acc);
    }

    let mut rows_html = String::new();
    for (cat, accs) in &grouped {
        rows_html.push_str(&format!(
            "<tr class=\"cat-row\"><td colspan=\"6\">{}</td></tr>\n",
            escape_html(cat)
        ));
        let mut sub_budget: i64 = 0;
        let mut sub_unob: i64 = 0;
        let mut sub_ob: i64 = 0;
        let mut sub_avail: i64 = 0;

        for a in accs {
            let b_c = pesos_to_cents(a.budget);
            let u_c = pesos_to_cents(a.unobligated);
            let o_c = pesos_to_cents(a.obligated);
            let av_c = pesos_to_cents(a.available);
            sub_budget += b_c;
            sub_unob += u_c;
            sub_ob += o_c;
            sub_avail += av_c;

            let row_style = if a.contingency {
                " style=\"background:#e0f2fe\""
            } else {
                ""
            };
            rows_html.push_str(&format!(
                "<tr{}><td>{} <small style=\"color:#555\">({})</small></td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\"><strong>{}</strong></td><td>{}</td></tr>\n",
                row_style,
                escape_html(&a.account_name),
                escape_html(&a.account_code),
                format_currency(b_c),
                format_currency(u_c),
                format_currency(o_c),
                format_currency(av_c),
                escape_html(&a.status),
            ));
        }

        if grouped.len() > 1 {
            rows_html.push_str(&format!(
                "<tr class=\"sub-row\"><td class=\"num\">Subtotal — {}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td></td></tr>\n",
                escape_html(cat),
                format_currency(sub_budget),
                format_currency(sub_unob),
                format_currency(sub_ob),
                format_currency(sub_avail),
            ));
        }
    }

    let body = format!(
        r#"<div class="header">
  <h1>Budget Summary Report (FY {fiscal_year})</h1>
  <p>{office_name}</p>
  <p style="font-size:11px;color:#555">Generated: {updated_at} · Status: {fy_status} · Light blue rows have 10% Contingency</p>
</div>
<div class="meta-grid">
  <div class="meta-item"><div class="meta-label">Total Budget</div><div class="meta-val">{total_budget}</div></div>
  <div class="meta-item"><div class="meta-label">Total Available</div><div class="meta-val">{total_available}</div></div>
  <div class="meta-item"><div class="meta-label">Budgetary Reservation – Unobligated (PR)</div><div class="meta-val">{total_unobligated}</div></div>
  <div class="meta-item"><div class="meta-label">Total Obligated (OBR/DV)</div><div class="meta-val">{total_obligated}</div></div>
</div>
<table>
  <thead>
    <tr>
      <th>Account Name</th><th class="num">Budget</th><th class="num">Unobligated</th>
      <th class="num">Obligated</th><th class="num">Available</th><th>Status</th>
    </tr>
  </thead>
  <tbody>
    {rows}
    <tr>
      <td class="num"><strong>GRAND TOTAL</strong></td>
      <td class="num"><strong>{total_budget}</strong></td>
      <td class="num"><strong>{total_unobligated}</strong></td>
      <td class="num"><strong>{total_obligated}</strong></td>
      <td class="num"><strong>{total_available}</strong></td>
      <td></td>
    </tr>
  </tbody>
</table>
<div class="sig-grid">
  <div class="sig-box"><div class="sig-line">{obr_certifier}</div><div>Certified Correct</div></div>
  <div class="sig-box"><div class="sig-line">{pr_approver}</div><div>Noted / Approved By</div></div>
</div>"#,
        fiscal_year = summary.fiscal_year,
        fy_status = escape_html(&summary.fiscal_year_status),
        office_name = escape_html(&settings.office_name),
        updated_at = escape_html(&summary.updated_at),
        total_budget = format_currency(pesos_to_cents(summary.total_budget)),
        total_available = format_currency(pesos_to_cents(summary.total_available)),
        total_unobligated = format_currency(pesos_to_cents(summary.total_unobligated)),
        total_obligated = format_currency(pesos_to_cents(summary.total_obligated)),
        rows = rows_html,
        obr_certifier = escape_html(&settings.obr_certifier),
        pr_approver = escape_html(&settings.pr_approver),
    );

    report_shell("Budget Summary Report", &body)
}

fn csv_cell(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub fn render_audit_csv(entries: &[AuditEntry]) -> String {
    let mut out = String::from("AuditID,Timestamp,Username,Action,TableName,RecordID,Details,IPAddress\n");
    for e in entries {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{}\n",
            e.audit_id,
            csv_cell(&e.timestamp),
            csv_cell(&e.username),
            csv_cell(&e.action),
            csv_cell(&e.table_name),
            e.record_id,
            csv_cell(e.details.as_deref().unwrap_or("")),
            csv_cell(e.ip_address.as_deref().unwrap_or("")),
        ));
    }
    out
}

pub fn render_budget_summary_csv(summary: &DashboardSummary) -> String {
    let mut out = String::from(
        "AccountCode,AccountName,Category,Budget,Contingency,BaseAvailable,Unobligated,Obligated,Available,Status\n",
    );
    for a in &summary.accounts {
        out.push_str(&format!(
            "{},{},{},{:.2},{},{:.2},{:.2},{:.2},{:.2},{}\n",
            csv_cell(&a.account_code),
            csv_cell(&a.account_name),
            csv_cell(a.category.as_deref().unwrap_or("")),
            a.budget,
            if a.contingency { "Yes (10%)" } else { "No" },
            a.base_available,
            a.unobligated,
            a.obligated,
            a.available,
            csv_cell(&a.status),
        ));
    }
    out
}

pub fn render_prs_csv(prs: &[PurchaseRequest]) -> String {
    let mut out = String::from(
        "PRNumber,PRDate,Department,FundSource,AIPCode,AccountCode,Payee,Purpose,ItemCount,TotalAmount,Status,CreatedBy,CancelReason\n",
    );
    for p in prs {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{:.2},{},{},{}\n",
            csv_cell(&p.pr_number),
            csv_cell(&p.pr_date),
            csv_cell(&p.department),
            csv_cell(&p.fund_source),
            csv_cell(p.aip_code.as_deref().unwrap_or("")),
            csv_cell(&p.account_code),
            csv_cell(&p.payee),
            csv_cell(&p.purpose),
            p.item_count,
            p.total_amount,
            csv_cell(&p.status),
            csv_cell(&p.created_by),
            csv_cell(p.cancel_reason.as_deref().unwrap_or("")),
        ));
    }
    out
}

pub fn render_obrs_csv(obrs: &[ObligationRequest]) -> String {
    let mut out = String::from(
        "OBRNumber,OBRDate,PRNumber,AccountCode,Payee,Purpose,Amount,Status,CreatedBy,CancelReason\n",
    );
    for o in obrs {
        out.push_str(&format!(
            "{},{},{},{},{},{},{:.2},{},{},{}\n",
            csv_cell(&o.obr_number),
            csv_cell(&o.obr_date),
            csv_cell(o.pr_number.as_deref().unwrap_or("Direct")),
            csv_cell(&o.account_code),
            csv_cell(&o.payee),
            csv_cell(&o.purpose),
            o.amount,
            csv_cell(&o.status),
            csv_cell(&o.created_by),
            csv_cell(o.cancel_reason.as_deref().unwrap_or("")),
        ));
    }
    out
}

pub fn render_dvs_csv(dvs: &[DisbursementVoucher]) -> String {
    let mut out = String::from(
        "DVNumber,DVDate,OBRNumber,Payee,Amount,CheckNo,CheckDate,Status,CreatedBy,CancelReason\n",
    );
    for d in dvs {
        out.push_str(&format!(
            "{},{},{},{},{:.2},{},{},{},{},{}\n",
            csv_cell(&d.dv_number),
            csv_cell(&d.dv_date),
            csv_cell(&d.obr_number),
            csv_cell(&d.payee),
            d.amount,
            csv_cell(d.check_no.as_deref().unwrap_or("")),
            csv_cell(d.check_date.as_deref().unwrap_or("")),
            csv_cell(&d.status),
            csv_cell(&d.created_by),
            csv_cell(d.cancel_reason.as_deref().unwrap_or("")),
        ));
    }
    out
}

/// Plain landscape HTML report matching the Budget Office's official
/// "MONTHLY REPORT OF OBLIGATIONS" format (Print / Save as PDF).
pub fn render_monthly_obligations_html(report: &MonthlyObligationReport) -> String {
    let mut tbody = String::new();

    if report.sections.is_empty() {
        tbody.push_str(
            "<tr><td colspan=\"8\" style=\"text-align:center; padding:16px;\">No active budget accounts with allotment &gt; 0 for this fiscal year.</td></tr>",
        );
    } else {
        for sec in &report.sections {
            tbody.push_str(&format!(
                "<tr class=\"sec-row\"><td colspan=\"8\">{}</td></tr>\n",
                escape_html(&sec.section_heading)
            ));
            for (idx, r) in sec.rows.iter().enumerate() {
                let pr_cell = if r.earmarked_pr_cents == 0 {
                    String::new()
                } else {
                    format_plain_amount(r.earmarked_pr_cents)
                };
                tbody.push_str(&format!(
                    "<tr><td>{}.&nbsp;&nbsp;{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>\n",
                    idx + 1,
                    escape_html(&r.account_name),
                    format_plain_amount(r.allotment_released_cents),
                    format_plain_amount(r.previous_month_cents),
                    format_plain_amount(r.this_month_cents),
                    format_plain_amount(r.total_to_date_cents),
                    format_plain_amount(r.balance_of_allotment_cents),
                    pr_cell,
                    format_plain_amount(r.balance_net_of_pr_cents),
                ));
            }
            tbody.push_str(&format!(
                "<tr class=\"tot-row\"><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>\n",
                escape_html(&sec.total_label),
                format_plain_amount(sec.allotment_released_cents),
                format_plain_amount(sec.previous_month_cents),
                format_plain_amount(sec.this_month_cents),
                format_plain_amount(sec.total_to_date_cents),
                format_plain_amount(sec.balance_of_allotment_cents),
                format_plain_amount(sec.earmarked_pr_cents),
                format_plain_amount(sec.balance_net_of_pr_cents),
            ));
        }

        if report.sections.len() > 1 {
            tbody.push_str(&format!(
                "<tr class=\"grand-row\"><td>GRAND TOTAL</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>\n",
                format_plain_amount(report.grand_allotment_released_cents),
                format_plain_amount(report.grand_previous_month_cents),
                format_plain_amount(report.grand_this_month_cents),
                format_plain_amount(report.grand_total_to_date_cents),
                format_plain_amount(report.grand_balance_of_allotment_cents),
                format_plain_amount(report.grand_earmarked_pr_cents),
                format_plain_amount(report.grand_balance_net_of_pr_cents),
            ));
        }
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Monthly Report of Obligations - {as_of}</title>
<style>
  @page {{ size: A4 landscape; margin: 0.45in; }}
  body {{ font-family: Arial, "Segoe UI", sans-serif; color: #000; background: #fff; margin: 0; padding: 20px; font-size: 11px; }}
  .toolbar {{ max-width: 1050px; margin: 0 auto 12px; text-align: right; }}
  .btn {{ background: #1d4ed8; color: #fff; border: none; padding: 7px 14px; border-radius: 4px; cursor: pointer; font-size: 12px; font-weight: 600; }}
  .wrap {{ max-width: 1050px; margin: 0 auto; }}
  .title-block {{ text-align: center; margin-bottom: 14px; }}
  .title-block h1 {{ margin: 0; font-size: 15px; font-weight: 700; letter-spacing: 0.3px; }}
  .title-block p {{ margin: 3px 0 0; font-size: 14px; font-weight: 700; }}
  table {{ width: 100%; border-collapse: collapse; border: 2px solid #000; }}
  th, td {{ border: 1px solid #000; padding: 4px 7px; vertical-align: middle; }}
  thead th {{ text-align: center; font-weight: 700; font-size: 10.5px; line-height: 1.25; background: #fff; }}
  thead tr:last-child th {{ border-bottom: 2px solid #000; }}
  td {{ font-size: 11px; }}
  .num {{ text-align: right; font-variant-numeric: tabular-nums; white-space: nowrap; }}
  .col-obj {{ width: 31%; }}
  .col-num {{ width: 9.85%; }}
  .sec-row td {{ font-weight: 700; border-top: 1.5px solid #000; border-bottom: 1.5px solid #000; }}
  .tot-row td {{ font-weight: 700; border-top: 1.5px solid #000; border-bottom: 1.5px solid #000; }}
  .grand-row td {{ font-weight: 700; border-top: 2px solid #000; border-bottom: 2px solid #000; }}
  @media print {{
    .toolbar {{ display: none; }}
    body {{ padding: 0; }}
    .wrap {{ max-width: none; }}
  }}
</style>
</head>
<body>
<div class="toolbar"><button class="btn" onclick="window.print()">Print / Save as PDF</button></div>
<div class="wrap">
  <div class="title-block">
    <h1>MONTHLY REPORT OF OBLIGATIONS</h1>
    <p>{as_of}</p>
  </div>
  <table>
    <thead>
      <tr>
        <th rowspan="2" class="col-obj">OBJECT OF EXPENDITURES</th>
        <th rowspan="2" class="col-num">ALLOTMENT<br>RELEASED</th>
        <th colspan="3">OBLIGATIONS INCURRED</th>
        <th rowspan="2" class="col-num">BALANCE OF<br>ALLOTMENT</th>
        <th rowspan="2" class="col-num">PURCHASE<br>REQUEST<br>(EARMARKED<br>EXPENDITURES)</th>
        <th rowspan="2" class="col-num">BALANCE (NET<br>OF PR)</th>
      </tr>
      <tr>
        <th class="col-num">PREVIOUS<br>MONTH</th>
        <th class="col-num">THIS MONTH</th>
        <th class="col-num">TOTAL TO DATE</th>
      </tr>
    </thead>
    <tbody>
      {tbody}
    </tbody>
  </table>
</div>
</body>
</html>"#,
        as_of = escape_html(&report.as_of_label),
        tbody = tbody,
    )
}

/// CSV export matching the exact Budget Office Monthly Report of Obligations layout.
pub fn render_monthly_obligations_csv(report: &MonthlyObligationReport) -> String {
    let mut out = String::new();
    out.push_str("MONTHLY REPORT OF OBLIGATIONS\n");
    out.push_str(&format!("{}\n", csv_cell(&report.as_of_label)));
    out.push_str(
        "OBJECT OF EXPENDITURES,ALLOTMENT RELEASED,OBLIGATIONS - PREVIOUS MONTH,OBLIGATIONS - THIS MONTH,OBLIGATIONS - TOTAL TO DATE,BALANCE OF ALLOTMENT,PURCHASE REQUEST (EARMARKED EXPENDITURES),BALANCE (NET OF PR)\n",
    );

    let plain = |cents: i64| format!("{:.2}", (cents as f64) / 100.0);

    for sec in &report.sections {
        out.push_str(&format!("{},,,,,,,\n", csv_cell(&sec.section_heading)));
        for (idx, r) in sec.rows.iter().enumerate() {
            let pr_str = if r.earmarked_pr_cents == 0 {
                String::new()
            } else {
                plain(r.earmarked_pr_cents)
            };
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{}\n",
                csv_cell(&format!("{}. {}", idx + 1, r.account_name)),
                plain(r.allotment_released_cents),
                plain(r.previous_month_cents),
                plain(r.this_month_cents),
                plain(r.total_to_date_cents),
                plain(r.balance_of_allotment_cents),
                pr_str,
                plain(r.balance_net_of_pr_cents),
            ));
        }
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{}\n",
            csv_cell(&sec.total_label),
            plain(sec.allotment_released_cents),
            plain(sec.previous_month_cents),
            plain(sec.this_month_cents),
            plain(sec.total_to_date_cents),
            plain(sec.balance_of_allotment_cents),
            plain(sec.earmarked_pr_cents),
            plain(sec.balance_net_of_pr_cents),
        ));
    }

    if report.sections.len() > 1 {
        out.push_str(&format!(
            "GRAND TOTAL,{},{},{},{},{},{},{}\n",
            plain(report.grand_allotment_released_cents),
            plain(report.grand_previous_month_cents),
            plain(report.grand_this_month_cents),
            plain(report.grand_total_to_date_cents),
            plain(report.grand_balance_of_allotment_cents),
            plain(report.grand_earmarked_pr_cents),
            plain(report.grand_balance_net_of_pr_cents),
        ));
    }

    out
}

fn format_long_date(iso: &str) -> String {
    NaiveDate::parse_from_str(iso.trim(), "%Y-%m-%d")
        .map(|d| d.format("%B %d, %Y").to_string())
        .unwrap_or_else(|_| iso.to_string())
}

/// Official Province of Cagayan "REQUEST FOR AUGMENTATION" printable PDF report
/// matching `augmentation request sample.xlsx`.
pub fn render_augmentation_report(aug: &Augmentation, settings: &AppSettings) -> String {
    let office = aug
        .office_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&settings.office_name);
    let allot_class = aug
        .allotment_class
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("MOOE");
    let aro_no = aug.aro_number.as_deref().unwrap_or("").trim();
    let sig_name = aug.signatory_name.as_deref().unwrap_or("").trim();
    let sig_title = aug
        .signatory_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Head of the Requesting Office");
    let date_label = format_long_date(&aug.augmentation_date);

    let total_cents = pesos_to_cents(aug.amount);

    // Pad FROM rows to at least 9 rows so the left pane aligns cleanly with the 3 reasons
    let from_target_rows = aug.sources.len().max(9);
    let mut from_rows_html = String::new();
    for i in 0..from_target_rows {
        if let Some(line) = aug.sources.get(i) {
            from_rows_html.push_str(&format!(
                "<tr><td class=\"item-name\">{}</td><td class=\"num\">{}</td></tr>\n",
                escape_html(&line.account_name),
                format_plain_amount(pesos_to_cents(line.amount)),
            ));
        } else {
            from_rows_html.push_str("<tr><td class=\"item-name\">&nbsp;</td><td class=\"num\"></td></tr>\n");
        }
    }

    // Pad TO rows to at least 7 rows so the justification box has comfortable height
    let to_target_rows = aug.destinations.len().max(7);
    let mut to_rows_html = String::new();
    for i in 0..to_target_rows {
        if let Some(line) = aug.destinations.get(i) {
            to_rows_html.push_str(&format!(
                "<tr><td class=\"item-name\">{}</td><td class=\"num\">{}</td></tr>\n",
                escape_html(&line.account_name),
                format_plain_amount(pesos_to_cents(line.amount)),
            ));
        } else {
            to_rows_html.push_str("<tr><td class=\"item-name\">&nbsp;</td><td class=\"num\"></td></tr>\n");
        }
    }

    let dot = |n: i64| -> &'static str {
        if aug.fund_reason == n {
            "<span class=\"radio radio-filled\"></span>"
        } else {
            "<span class=\"radio\"></span>"
        }
    };

    let sig_name_html = if sig_name.is_empty() {
        "<div class=\"sig-name sig-blank\">&nbsp;</div>".to_string()
    } else {
        format!(
            "<div class=\"sig-name\">{}</div>",
            escape_html(&sig_name.to_uppercase())
        )
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Request for Augmentation - AUG-{aug_id:03}</title>
<style>
  @page {{ size: A4 portrait; margin: 0.45in; }}
  body {{ font-family: Arial, "Segoe UI", sans-serif; color: #000; background: #fff; margin: 0; padding: 18px; font-size: 11.5px; }}
  .toolbar {{ max-width: 760px; margin: 0 auto 12px; text-align: right; }}
  .btn {{ background: #1d4ed8; color: #fff; border: none; padding: 7px 14px; border-radius: 4px; cursor: pointer; font-size: 12px; font-weight: 600; }}
  .sheet {{ max-width: 760px; margin: 0 auto; }}
  .hdr {{ text-align: center; line-height: 1.35; }}
  .hdr .rep {{ font-size: 12px; }}
  .hdr .prov {{ font-size: 12.5px; font-weight: 700; }}
  .hdr .city {{ font-size: 12px; margin-bottom: 10px; }}
  .hdr .office {{ font-size: 12.5px; font-weight: 700; text-transform: uppercase; margin-bottom: 10px; }}
  .hdr .title {{ font-size: 15px; font-weight: 700; letter-spacing: 0.6px; margin-bottom: 10px; }}
  .date-row {{ text-align: right; margin-bottom: 8px; font-size: 12px; }}
  .date-val {{ display: inline-block; min-width: 170px; border-bottom: 1px solid #000; text-align: center; font-weight: 600; padding: 0 6px; }}

  .form-box {{ border: 2px solid #000; }}
  .band {{ font-weight: 700; font-size: 12.5px; letter-spacing: 3px; padding: 4px 8px; border-bottom: 1.5px solid #000; background: #fff; }}
  .band-top {{ border-top: 2px solid #000; }}
  .meta-bar {{ display: flex; border-bottom: 1.5px solid #000; font-size: 11.5px; }}
  .meta-cell {{ flex: 1; padding: 5px 8px; display: flex; gap: 6px; align-items: center; }}
  .meta-cell:first-child {{ border-right: 1px solid #000; }}
  .meta-lbl {{ font-weight: 600; white-space: nowrap; }}
  .meta-val {{ font-weight: 700; }}

  .split {{ display: flex; align-items: stretch; }}
  .pane-left {{ width: 55%; border-right: 1.5px solid #000; display: flex; flex-direction: column; }}
  .pane-right {{ width: 45%; display: flex; flex-direction: column; }}
  .pane-hdr {{ text-align: center; font-weight: 700; padding: 4px 6px; border-bottom: 1px solid #000; font-size: 11.5px; }}

  .lines-tbl {{ width: 100%; border-collapse: collapse; flex: 1; }}
  .lines-tbl th, .lines-tbl td {{ border-bottom: 1px solid #000; padding: 4px 6px; font-size: 11px; }}
  .lines-tbl th {{ text-align: center; font-weight: 700; }}
  .lines-tbl th:first-child, .lines-tbl td:first-child {{ border-right: 1px solid #000; }}
  .lines-tbl td.item-name {{ width: 70%; }}
  .lines-tbl td.num {{ width: 30%; text-align: right; font-variant-numeric: tabular-nums; white-space: nowrap; }}
  .lines-tbl tr.tot-row td {{ font-weight: 700; border-top: 1.5px solid #000; border-bottom: none; font-size: 11.5px; }}

  .reasons-wrap {{ padding: 10px 10px; display: flex; flex-direction: column; gap: 14px; flex: 1; justify-content: space-around; }}
  .reason-item {{ display: flex; align-items: flex-start; gap: 8px; line-height: 1.38; font-size: 11px; text-align: justify; }}
  .radio {{ display: inline-block; width: 11px; height: 11px; min-width: 11px; border: 1.5px solid #000; border-radius: 50%; margin-top: 2px; box-sizing: border-box; }}
  .radio-filled {{ background: #000; }}

  .just-wrap {{ padding: 10px 12px; font-size: 11.5px; line-height: 1.48; text-align: justify; white-space: pre-wrap; flex: 1; }}

  .sig-section {{ margin-top: 26px; text-align: center; }}
  .sig-req {{ text-align: left; padding-left: 16%; font-size: 12px; margin-bottom: 34px; }}
  .sig-name {{ font-size: 12.5px; font-weight: 700; letter-spacing: 0.3px; display: inline-block; min-width: 260px; border-bottom: 1px solid #000; padding: 0 12px 2px; }}
  .sig-blank {{ border-bottom: 1px solid #000; }}
  .sig-title {{ font-size: 11.5px; margin-top: 3px; }}

  @media print {{
    .toolbar {{ display: none; }}
    body {{ padding: 0; }}
    .sheet {{ max-width: none; }}
  }}
</style>
</head>
<body>
<div class="toolbar"><button class="btn" onclick="window.print()">Print / Save as PDF</button></div>
<div class="sheet">
  <div class="hdr">
    <div class="rep">Republic of the Philippines</div>
    <div class="prov">Province of Cagayan</div>
    <div class="city">Tuguegarao City</div>
    <div class="office">OFFICE: {office}</div>
    <div class="title">REQUEST FOR AUGMENTATION</div>
  </div>
  <div class="date-row">Date &nbsp;:&nbsp; <span class="date-val">{date_label}</span></div>

  <div class="form-box">
    <div class="band">F R O M :</div>
    <div class="meta-bar">
      <div class="meta-cell"><span class="meta-lbl">Allotment Class :</span> <span class="meta-val">{allot_class}</span></div>
      <div class="meta-cell"><span class="meta-lbl">Allotment Release Order No. :</span> <span class="meta-val">{aro_no}</span></div>
    </div>

    <div class="split">
      <div class="pane-left">
        <div class="pane-hdr">Sources of Funds</div>
        <table class="lines-tbl">
          <thead>
            <tr><th>Object of Expenditure/s</th><th>Amount</th></tr>
          </thead>
          <tbody>
            {from_rows}
            <tr class="tot-row"><td>TOTAL</td><td class="num">{total_str}</td></tr>
          </tbody>
        </table>
      </div>
      <div class="pane-right">
        <div class="pane-hdr">Reason of Fund Availability</div>
        <div class="reasons-wrap">
          <div class="reason-item">{r1}<span>Savings from programmed or allotted appropriation free from any obligation or encumbrance and still available after satisfactory completion.</span></div>
          <div class="reason-item">{r2}<span>Savings from unavoidable discontinuance or abandonment of the work, activity or purpose for which the appropriation is originally authorized.</span></div>
          <div class="reason-item">{r3}<span>Savings arising from unobligated compensation and related costs pertaining to vacant positions and leaves of absence without pay.</span></div>
        </div>
      </div>
    </div>

    <div class="band band-top">T O :</div>
    <div class="split">
      <div class="pane-left">
        <div class="pane-hdr">Uses of Funds</div>
        <table class="lines-tbl">
          <thead>
            <tr><th>Object of Expenditure/s</th><th>Amount</th></tr>
          </thead>
          <tbody>
            {to_rows}
            <tr class="tot-row"><td>TOTAL</td><td class="num">{total_str}</td></tr>
          </tbody>
        </table>
      </div>
      <div class="pane-right">
        <div class="pane-hdr">Justifications/Reasons for the Augmentation</div>
        <div class="just-wrap">{justification}</div>
      </div>
    </div>
  </div>

  <div class="sig-section">
    <div class="sig-req">Requested by:</div>
    {sig_name_html}
    <div class="sig-title">{sig_title}</div>
  </div>
</div>
</body>
</html>"#,
        aug_id = aug.augmentation_id,
        office = escape_html(office),
        date_label = escape_html(&date_label),
        allot_class = escape_html(allot_class),
        aro_no = escape_html(aro_no),
        from_rows = from_rows_html,
        to_rows = to_rows_html,
        total_str = format_plain_amount(total_cents),
        r1 = dot(1),
        r2 = dot(2),
        r3 = dot(3),
        justification = escape_html(&aug.justification),
        sig_name_html = sig_name_html,
        sig_title = escape_html(sig_title),
    )
}
