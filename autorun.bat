@echo off
cd /d "%~dp0"
title Budget Monitoring System - Background LAN Launcher
cls
if exist "%~dp0banner.ps1" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0banner.ps1"
) else (
    echo ==============================================================
    echo   Budget Monitoring System - BACKGROUND LAN LAUNCHER
    echo ==============================================================
    echo.
)

powershell -NoProfile -Command ^
  "$exe = Join-Path (Get-Location) 'budget_monitor.exe'; if (-not (Test-Path $exe)) { Write-Host '  ERROR: budget_monitor.exe not found in this folder!' -ForegroundColor Red; exit 2 }; $p = Get-Process -Name budget_monitor -ErrorAction SilentlyContinue; if ($p) { Write-Host ('  Status: ALREADY RUNNING in background (PID: ' + ($p.Id -join ', ') + ')') -ForegroundColor Cyan } else { Write-Host '  Starting server in background...' -ForegroundColor Gray; Start-Process -FilePath $exe -ArgumentList '--bind','0.0.0.0:8080' -WorkingDirectory (Get-Location) -WindowStyle Hidden -RedirectStandardOutput 'server.log' -RedirectStandardError 'server_error.log'; $ready = $false; for ($i = 0; $i -lt 40; $i++) { Start-Sleep -Milliseconds 300; $p2 = Get-Process -Name budget_monitor -ErrorAction SilentlyContinue; if (-not $p2) { break }; try { $null = Invoke-RestMethod -Uri 'http://127.0.0.1:8080/api/public/info' -TimeoutSec 1; $ready = $true; break } catch {} }; $p2 = Get-Process -Name budget_monitor -ErrorAction SilentlyContinue; if ($ready -and $p2) { Write-Host ('  Status: STARTED & READY in background (PID: ' + ($p2.Id -join ', ') + ')') -ForegroundColor Green } elseif ($p2) { Write-Host ('  Status: STARTED in background (PID: ' + ($p2.Id -join ', ') + ') - still initializing...') -ForegroundColor Yellow } else { Write-Host '  ERROR: Server failed to start! Check server_error.log:' -ForegroundColor Red; if (Test-Path 'server_error.log') { Get-Content 'server_error.log' }; exit 1 } }"

if %ERRORLEVEL% NEQ 0 (
    echo.
    pause
    exit /b %ERRORLEVEL%
)

echo.
echo   This PC:       http://localhost:8080
echo.
echo   Share this link with other PCs on the office Wi-Fi / LAN:
powershell -NoProfile -Command ^
  "$ips = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' -and $_.InterfaceAlias -notmatch 'vEthernet|WSL|Loopback|VirtualBox|VMware' } | Select-Object -ExpandProperty IPAddress -Unique; if (-not $ips) { $ips = (ipconfig | Select-String 'IPv4 Address' | ForEach-Object { ($_ -split ':')[-1].Trim() } | Where-Object { $_ -notlike '127.*' }) }; if ($ips) { foreach ($ip in $ips) { Write-Host ('     >>>  http://' + $ip + ':8080  <<<') -ForegroundColor Green } } else { Write-Host '     (Could not auto-detect IP. Run ipconfig to check IPv4 Address.)' -ForegroundColor Yellow }"

echo.
echo   SAFE TO CLOSE:
echo   - You can CLOSE this window now, the system will KEEP RUNNING
echo     silently in the background for the whole office.
echo   - Double-click "stoprun.bat" when you want to shut it down.
echo   - First time only: click "Allow access" if Windows Firewall asks.
echo ==============================================================
echo.
start "" http://localhost:8080
pause
