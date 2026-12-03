@echo off
title Budget Monitoring System - Provincial Government of Cagayan
echo ==============================================================
echo   Budget Monitoring System (Provincial Government of Cagayan)
echo ==============================================================
echo.
echo Starting web server at http://localhost:8080 ...
start "" cmd /c "timeout /t 2 /nobreak >nul && start http://localhost:8080"
budget_monitor.exe --bind 127.0.0.1:8080
if %ERRORLEVEL% NEQ 0 (
    echo.
    echo Server stopped with error.
    pause
)
