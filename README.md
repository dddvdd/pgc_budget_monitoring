# Budget Monitoring

A simple, fast, all-in-one budget tracker built for offices of the **Provincial Government of Cagayan (PGC)**.

It tracks your **Budget Accounts**, **Purchase Requests (PR)**, **Obligation Requests (OBR)**, **Disbursement Vouchers (DV)**, and **Augmentations** — and generates **Budget Report in .pdf and .csv** form with **no internet, and no installation required**.

---

## 📦 What is in the package?

This app has **these files**:

1. `budget_monitor.exe`
2. `autorun.bat` _(Recommended — starts silently in the background for the whole office LAN and shows the link)_
3. `stoprun.bat` _(Stops the background server cleanly)_
4. `start.bat` _(Optional — simple 1-PC mode where closing the window stops the app)_
5. `README.md` _(setup guide)_

> ⚠️ **Important:** Paste them into a **local folder/drives** like `C:\BudgetMonitor\` — **do NOT run the live database inside OneDrive** (OneDrive sync can cause file conflicts).

---

## ⚡ First-Time Setup (5 Minutes)

Follow these steps in order — check them off as you go:

- [ ] **1. Start the app**
      Double-click **`start.bat`**. Your browser will open automatically to **`http://localhost:8080`**.
      _(Keep the black terminal window open while using the app. Close it when you're done.)_

- [ ] **2. Sign in as Admin**
  - **Username:** `admin`
  - **Password:** `admin123`

- [ ] **3. Change your password right away**
      Click **Change Password** at the bottom-left of the sidebar.

- [ ] **4. Set up your office**
      Go to **Settings & Backup** (left menu) and fill in:
  - **Office / Agency Full Name** _(shows on login screen & printed reports)_
  - **Department Short Name** _(e.g. `PESO`, `PBO`, `PEO`, `PHO` — auto-fills new PRs)_
  - **PR Number Prefix** _(your office's Responsibility Center code, e.g. `1011-`, `1071-`, `8751-`)_
  - **Signatories** _(Approving Officer, Budget Officer, Provincial Treasurer)_
  - Click **Save Settings**.

- [ ] **5. Add your staff (optional)**
      Go to **Users → + Add User**:
  - **Admin** — Full control (Accounts, Augmentations, Void/Cancel, Rollover, Backups)
  - **Encoder** — Daily work (PRs, OBRs, DVs, Printing)
  - **Viewer** — Read-only (Supervisors & Auditors)

- [ ] **6. Add your Budget Accounts**
      Go to **Budget Accounts → + Add Budget Account**:
  - Type an account code or name to search the built-in **511 official COA accounts**.
  - Enter your **Budget Amount**.
  - Check **Reserve 10% Contingency** if applicable _(highlighted in light blue on Dashboard)_.

---

## 🧭 Daily Workflow (At a Glance)

Think of the flow in **3 simple steps**:

```text
1. Purchase Request (PR)   ──► Reserves budget as "Unobligated" (does NOT reduce Available)
          │
          ▼  (Click "To OBR")
2. Obligation Request (OBR) ──► Moves to "Obligated" and deducts from Available balance
          │
          ▼  (Click "Create DV")
3. Disbursement Voucher (DV) ──► Records Check No. & Check Date (can be edited later!)
```

### Quick Shortcuts

- **No PR needed?** Click **+ Direct OBR** on the Dashboard or OBR tab.
- **Need to transfer funds?** Go to **Augmentations → + New Augmentation** (supports single or multiple source/destination accounts).
- **Made a mistake?**
  - **PR:** Click **Edit**, **Cancel**, or **Del**.
  - **OBR / DV:** Admins can click **Void** (with reason) to safely restore balances.
  - **Check issued later?** Click **Edit Check** on any DV.
- **Check an account's full history:** Click any **Account Name** on the Dashboard to open its **Account Ledger**.

---

## 📄 Official Reports (2 Clicks)

| Report                                  | Where to Find It                                                | Format                                         |
| --------------------------------------- | --------------------------------------------------------------- | ---------------------------------------------- |
| **Monthly Report of Obligations (MRO)** | Dashboard → **Monthly Report (MRO)** → Pick Month               | Plain Budget Office **PDF** or **CSV (Excel)** |
| **Request for Augmentation**            | Augmentations → **Print / PDF** _(edit Signatory Name anytime)_ | Official PGC **PDF**                           |
| **Budget Summary Report**               | Dashboard → **Print Summary** / **Export CSV**                  | **PDF** or **CSV**                             |
| **PR / OBR / DV Vouchers**              | Click **Print** on any row                                      | **PDF**                                        |
| **Audit Trail**                         | Audit Trail → **Export Full CSV**                               | **CSV**                                        |

_(Tip: When a printable report opens, click **Print / Save as PDF** and choose **Save as PDF** as the printer.)_

---

## 📅 Year-End Rollover (Next January)

No need to create new `.exe` copies or delete old data:

1. Go to **Fiscal Years & Rollover → ↻ Year-End Rollover Wizard**.
2. Adjust next year's budgets (**Bulk %** or edit each account manually, plus optional **+ Carryover**).
3. Click **Execute Year-End Rollover** — the old year becomes a **Closed (Read-Only) Archive** and the new year starts fresh at sequence `001`.
4. Switch between years anytime using the **Fiscal Year dropdown** in the sidebar.

---

## 💾 Backups & Office LAN Sharing

### Backup Your Data (Do This Weekly!)

Go to **Settings & Backup → Download Database Backup (.db)** and save the copy to a USB drive or OneDrive.

### Share on Office Wi-Fi / LAN (Background Mode — Recommended!)

1. On the **Host PC** (any main desktop PC that stays on during office hours), double-click **`autorun.bat`**.
2. Wait ~2 seconds until it says **`STARTED & READY in background`** and shows your office link in green, for example:
   **`http://192.168.1.25:8080`**
3. **You can close the terminal window** — the system keeps running silently in the background so nobody accidentally shuts it down!
4. Other staff PCs on the same office Wi-Fi / LAN open Chrome or Edge and go to that link.
5. Whenever you need to shut down the server (e.g., for updates), double-click **`stoprun.bat`**.
   _(Tips: Click **Allow access** on Windows Firewall the first time; ask IT for a Static IP so the link never changes; drop a shortcut to `autorun.bat` in `shell:startup` if you want it to start automatically when Windows boots.)_

### Multiple Offices on the Same Network

Each copy of the app stores its own separate `budget_monitor.db` file. If multiple offices share the same Wi-Fi / LAN:
- Run **1 Host PC per office** — each office gets its own unique IP link (e.g., `http://192.168.1.10:8080`, `http://192.168.1.20:8080`) with completely separate data.
- Make sure every office **changes the default `admin` password** and sets its **Office / Agency Full Name** in **Settings & Backup** (shown on the login page).

---

## 🧯 Troubleshooting & Common Fixes

| Problem                                                                  | Quick Fix                                                                                                                                                                                                                                                                                                                          |
| ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Other PCs can't open `http://<IP>:8080`**                              | 1. Make sure both PCs are on the **same office Wi-Fi / LAN**.<br>2. On the Host PC, double-click **`autorun.bat`** to confirm it is running and check if the IP changed.<br>3. Check **Windows Firewall**: allow `budget_monitor.exe` (or inbound TCP port `8080`) on **Private networks**.                                        |
| **App stopped working after PC restart or Sleep**                        | Background apps close when the Host PC shuts down/restarts and pause when it sleeps.<br>• Double-click **`autorun.bat`** again.<br>• Set the Host PC's Windows power plan to **Sleep: Never** (when plugged in).<br>• _Auto-start on boot:_ Press `Win + R` → type `shell:startup` → paste a shortcut to **`autorun.bat`** inside. |
| **The IP link changed after a router reboot**                            | Double-click **`autorun.bat`** on the Host PC — it will safely display the new green `http://<IP>:8080` link without restarting the app.<br>• _Permanent fix:_ Ask IT/MISD to assign a **Static IP** (DHCP reservation) to the Host PC so staff can bookmark one link forever.                                                     |
| **"File in use" when updating `.exe` or copying `.db`**                  | The server is still running silently in the background.<br>• Double-click **`stoprun.bat`** first, then copy/replace the file, then run **`autorun.bat`** again.<br>• _For backups:_ You don't need to stop the server — just use **Settings & Backup → Download Database Backup (.db)** inside the app.                           |
| **Windows shows "Windows protected your PC" (SmartScreen)**              | Normal for internal unsigned `.exe` files.<br>• Click **More info** → **Run anyway**.                                                                                                                                                                                                                                              |
| **"Windows cannot access the specified device, path, or file" (Smart App Control)** | Windows 11 **Smart App Control** blocks unsigned `.exe` files.<br>• **Recommended (no settings changed):** Run **`autorun.bat`** on another office PC (Windows 10 or Windows 11 without Smart App Control) and open the `http://<Host-IP>:8080` link in Chrome/Edge on this PC.<br>• _Alternative:_ Turn off Smart App Control in **Windows Security → App & browser control → Smart App Control settings**. |
| **Server fails to start / Port `8080` already in use**                   | 1. Double-click **`stoprun.bat`** in case an old copy is running.<br>2. Open **`server_error.log`** in Notepad to see the exact error.<br>3. If another app uses port `8080`, run on another port (e.g. `.\budget_monitor.exe --bind 0.0.0.0:8081`).                                                                               |
| **Can't add/edit PRs, OBRs, or Accounts (Read-Only banner)**             | Check the **Fiscal Year dropdown** at the top-left of the sidebar.<br>• **Closed** years are read-only archives. Switch to the **Open** year (or ask Admin to click **Reopen** in **Fiscal Years & Rollover**).                                                                                                                    |
| **Database conflict copies (`budget_monitor.db-wal` / OneDrive errors)** | The folder was placed inside OneDrive.<br>• Double-click **`stoprun.bat`**, move the entire folder to a local drive like **`C:\BudgetMonitor\`**, then run **`autorun.bat`**.                                                                                                                                                      |
| **Staff forgot their password**                                          | Ask your office **Admin** to go to **Users → Edit** and enter a new password under **Reset Password**.                                                                                                                                                                                                                             |
| **Browser shows "Session expired" or kicks back to login**               | Sessions automatically expire after **8 hours of inactivity** (or after the Host PC restarts). Simply sign in again — no saved data is lost.                                                                                                                                                                                       |
| **Need to see background logs / errors**                                 | Open **`server_error.log`** or **`server.log`** in the app folder using Notepad.                                                                                                                                                                                                                                                   |

---

## 🛠️ For Developers

```powershell
# Run automated test suite (12 tests)
cargo test

# Run locally with sample accounts seeded (if DB is empty)
cargo run -- --dev --bind 127.0.0.1:8080

# Build fresh standalone release executable
cargo build --release
```

---

## 🔒 Privacy & Offline Operation

This application runs **100% locally / on your office LAN**. It does **not** connect to external servers, does **not** transmit data outside your network, and collects **zero telemetry or analytics**. All budget records remain strictly inside your local `budget_monitor.db` file.

## 🔐 Code Signing

Free code signing provided by [SignPath.io](https://signpath.io/), using a certificate by [SignPath Foundation](https://signpath.org/).

---

## 📜 Disclaimer & Terms of Use ("AS IS")

This software is provided **free of charge** as an independent utility tool, **"AS IS"**, without warranty of any kind, express or implied, including but not limited to accuracy, fitness for a particular purpose, or uninterrupted availability.

- **No Liability:** In no event shall the author (**dddvdd3**) be held liable for any claim, damages, data loss, hardware failure, misconfiguration, accounting discrepancy, or operational disruption arising from the use or inability to use this software.
- **User & Office Responsibility:** Each office using this tool is solely responsible for:
  1. Verifying all generated figures, balances, and printed reports against official accounting and budget records prior to official submission.
  2. Managing user accounts, passwords, and network access on its Host PC.
  3. Maintaining regular offline backups of `budget_monitor.db`.
- **No Support Obligation:** Sharing this tool freely does not create any formal support, maintenance, or service-level obligation.

---

Budget Monitoring System · Developed by [**dddvdd3**](https://github.com/dddvdd)
