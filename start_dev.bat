@echo off
title Budget Monitoring System (DEV MODE)
cls
if exist "%~dp0banner.ps1" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0banner.ps1" -Subtitle "DEV MODE (SAMPLE ACCOUNTS)"
) else (
    echo ==============================================================
    echo   Budget Monitoring System - DEV MODE (Sample Accounts)
    echo ==============================================================
    echo.
)
echo   Starting dev server (with sample accounts if DB is empty)...
echo.
start "" cmd /c "timeout /t 2 /nobreak >nul && start http://localhost:8080"
budget_monitor.exe --dev --bind 127.0.0.1:8080
if %ERRORLEVEL% NEQ 0 (
    echo.
    echo Server stopped with error.
    pause
)
