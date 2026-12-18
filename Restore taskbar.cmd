@echo off
rem Brings the normal Windows taskbar and desktop icons back if Panels ever
rem crashes or gets stuck. Double-click this file. It is safe to run any time.

taskkill /IM panels.exe /F >nul 2>&1
taskkill /IM glass-desktop.exe /F >nul 2>&1

set "EXE="
if exist "%LOCALAPPDATA%\Programs\Panels\panels.exe" set "EXE=%LOCALAPPDATA%\Programs\Panels\panels.exe"
if not defined EXE if exist "%~dp0panels.exe" set "EXE=%~dp0panels.exe"
if not defined EXE if exist "%~dp0src-tauri\target\release\panels.exe" set "EXE=%~dp0src-tauri\target\release\panels.exe"
if not defined EXE if exist "%~dp0src-tauri\target\debug\panels.exe" set "EXE=%~dp0src-tauri\target\debug\panels.exe"
if defined EXE "%EXE%" --restore

rem Belt and braces: restarting Explorer always shows the taskbar again.
taskkill /IM explorer.exe /F >nul 2>&1
start explorer.exe
echo Taskbar restored.
timeout /t 2 >nul
