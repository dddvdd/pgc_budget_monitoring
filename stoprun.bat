@echo off
cd /d "%~dp0"
title Stop Budget Monitoring System
echo ==============================================================
echo   Stopping Budget Monitoring System...
echo ==============================================================
echo.

powershell -NoProfile -Command ^
  "$p = Get-Process -Name budget_monitor -ErrorAction SilentlyContinue; if (-not $p) { Write-Host '  Status: Budget Monitoring System is NOT currently running.' -ForegroundColor Yellow } else { Stop-Process -Name budget_monitor -Force; Start-Sleep -Milliseconds 500; $still = Get-Process -Name budget_monitor -ErrorAction SilentlyContinue; if ($still) { Write-Host '  WARNING: Could not stop budget_monitor.exe. Try running as Administrator.' -ForegroundColor Red } else { Write-Host '  Status: STOPPED cleanly. The system is now offline.' -ForegroundColor Green } }"

echo.
echo ==============================================================
pause
