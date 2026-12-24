@echo off
cd /d "%~dp0"
where pythonw >nul 2>nul
if %errorlevel%==0 (
    start "" pythonw "src\app_gui.py"
    exit /b 0
)
where python >nul 2>nul
if %errorlevel%==0 (
    python "src\app_gui.py"
    if errorlevel 1 pause
    exit /b 0
)
where pyw >nul 2>nul
if %errorlevel%==0 (
    start "" pyw "src\app_gui.py"
    exit /b 0
)
chcp 65001 >nul
echo [ERROR] Python not found. Download CTW-ZH-Studio.exe from GitHub Releases.
pause
