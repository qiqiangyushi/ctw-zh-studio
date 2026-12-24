@echo off
chcp 65001 >nul
cd /d "%~dp0"
python -m pip install --upgrade pyinstaller
python -m PyInstaller --noconfirm --onefile --windowed --name "CTW-ZH-Studio" ^
  --add-data "src\ru_zh_dict.json;src" ^
  --add-data "docs;docs" ^
  --paths "src" ^
  src\app_gui.py
echo.
echo 打包完成！输出文件：dist\CTW-ZH-Studio.exe
pause
