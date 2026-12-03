@echo off
title Budget Monitoring System - LAN Multi-User Server (PGC)
echo ==============================================================
echo   Budget Monitoring System - OFFICE LAN SERVER (Multi-User)
echo ==============================================================
echo.
echo   This PC:       http://localhost:8080
echo.
echo   Other PCs on the same office Wi-Fi / LAN can open:
powershell -NoProfile -Command ^
  "$ips = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' -and $_.InterfaceAlias -notmatch 'vEthernet|WSL|Loopback|VirtualBox|VMware' } | Select-Object -ExpandProperty IPAddress -Unique; if (-not $ips) { $ips = (ipconfig | Select-String 'IPv4 Address' | ForEach-Object { ($_ -split ':')[-1].Trim() } | Where-Object { $_ -notlike '127.*' }) }; if ($ips) { foreach ($ip in $ips) { Write-Host ('     >>>  http://' + $ip + ':8080  <<<') -ForegroundColor Green } } else { Write-Host '     (Could not auto-detect IP. Run ipconfig to check IPv4 Address.)' -ForegroundColor Yellow }"
echo.
echo   NOTE:
echo   - Keep this window OPEN while staff are using the system.
echo   - If Windows Firewall pops up, click "Allow access" (Private network).
echo   - Close this window when shutting down for the day.
echo ==============================================================
echo.
start "" cmd /c "timeout /t 2 /nobreak >nul && start http://localhost:8080"
budget_monitor.exe --bind 0.0.0.0:8080
if %ERRORLEVEL% NEQ 0 (
    echo.
    echo Server stopped with error.
    pause
)
