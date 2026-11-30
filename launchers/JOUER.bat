@echo off
setlocal
title vice-runtime
cd /d "%~dp0"
echo vice-runtime - lancement Windows x64
echo.
powershell -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0vice-play.ps1" %*
set "VICE_EXIT=%ERRORLEVEL%"
echo.
if not "%VICE_EXIT%"=="0" echo Le lancement s'est arrete avec le code %VICE_EXIT%.
if not "%VICE_NO_PAUSE%"=="1" pause
exit /b %VICE_EXIT%
