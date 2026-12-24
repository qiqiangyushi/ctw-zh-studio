@echo off
cd /d "%~dp0"
python -m pip install --upgrade pyinstaller pillow
python -m PyInstaller --noconfirm --onefile --windowed --name "CTW-ZH-Studio" --add-data "src\ru_zh_dict.json;src" --add-data "docs;docs" --paths "src" src\app_gui.py
echo.
echo Done: dist\CTW-ZH-Studio.exe
pause
