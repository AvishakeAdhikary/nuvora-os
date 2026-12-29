@echo off
rem Shows the dashboard with sample data. Needs Node.js, but no server. Close this window to stop it.
cd /d "%~dp0dashboard"
where npm >nul 2>nul || (echo Install Node.js first: https://nodejs.org & pause & exit /b 1)
if not exist node_modules call npm ci || (pause & exit /b 1)
call npm run demo -- --open
