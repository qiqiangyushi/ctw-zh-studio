@echo off
chcp 65001 >nul
cd /d "%~dp0"
where python >nul 2>nul
if %errorlevel%==0 (
    start "" pythonw src\app_gui.py
    exit /b 0
)
where py >nul 2>nul
if %errorlevel%==0 (
    start "" pyw src\app_gui.py
    exit /b 0
)
echo [错误] 未检测到 Python，请前往 GitHub Releases 下载打包好的 CTW-ZH-Studio.exe 直接运行！
pause
