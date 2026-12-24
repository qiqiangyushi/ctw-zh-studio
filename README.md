# CTW-ZHRust / CTW-ZH-Studio｜《打造世界》中文注释、可视化修改器与存档背包

本项目同时提供：
- **`CTW-ZHRust`（推荐，`v2.0.0`+）**：纯原生 **Rust + `egui`**（**零 WebView / 零 Python**，运行内存约 **15~25 MB**，单文件约 **5~7 MB `.exe`**，动态调用系统自带中文字体，毫秒级启动）。
- **Python Tkinter 版（`v1.3.0`，`src/`）**：零第三方依赖源码备用版。

- **自动扫描本机安装目录**：读取 Steam 注册表、`libraryfolders.vdf` 及常见路径；发现多个版本（如 Steam 版 + 独立版）时可自由下拉切换，也支持手动浏览。
- **兼容散装 `data\` 与打包 `main.pak`**：散装目录直接处理；打包版支持先备份再一键解包。
- **无损中文注释 + 俄文注释全汉化**：直接读取玩家本地 `lang\*.csv` 获取官方中文名，为 `data\*.xml`（含全部 DLC 分文件）、`data\Components\**\*.xml`、`lang\Chinese\data\skills.xml`、`scripts\*.lua` 添加中文注释并翻译 423 条俄文注释。
- **可视化分类调参（不用翻 XML）**：
  - **经验与等级**：`exp.xml` 行为经验 + 快捷乘倍；`char_levels.txt` 升级曲线表编辑与 2~15 级平缓预设
  - **矮人与技能**：`worker` 血量/饱食/速度/背包/攻击/摔落高度；`skills.xml` 14 项技能倍率
  - **全局倍率与难度**：挖掘速度、方块掉落、打怪掉落、合成产出（**基于原备份重算，不滚雪球且保留中文注释**）；`difficulty.csv` 6 档难度倍率
  - **开局 / 任务 / 世界参数**：开局金币、首个砍树任务测试奖励、白天夜晚时长、回蓝回血、饥饿衰减、图腾半径等
- **双重安全保障**：首次操作自动创建 `data_backup_orig` / `extras_backup_orig`，每次写入都执行 XML 严格解析校验，失败自动回滚，随时可**一键还原原版**。

---

## 下载与使用

### 方式一：普通玩家（推荐，无需安装 Python）
1. 前往本仓库右侧 **Releases** 页面下载 `CTW-ZH-Studio.exe`。
2. 双击运行，程序会自动扫描你电脑里的《打造世界》目录（如有多个可在顶部下拉框选择）。
3. 建议先在「中文注释与备份」页点击 **「① 一键添加中文注释 + 汉化俄文」**，会自动完成备份。
4. 按需在其他标签页直接调整数值并保存，进游戏即可生效。

### 方式二：源码运行（需要 Python 3.10+）
零第三方依赖（仅使用 Python 标准库 `tkinter`）：
```bash
git clone https://github.com/qiqiangyushi/ctw-zh-studio.git
cd ctw-zh-studio
python src/app_gui.py
```
Windows 用户也可直接双击 `启动工具.bat`。

### 自行打包单文件 EXE
双击 `build.bat`（会调用 PyInstaller 生成 `dist\CTW-ZH-Studio.exe`）。

---

## 合规与免责声明
- 本仓库**不包含任何《打造世界》官方游戏文件、资源包或版权内容**，也不包含任何授权解锁工具。
- 全部注释与修改均在玩家本地合法安装目录上完成，并自动保留原始备份。
- 修改前请自行备份个人存档（通常位于 `%APPDATA%\dekovir\crafttheworld\saves`）。
- 本项目与 Dekovir 官方无关，仅供单机学习与个人游戏体验调整使用。

## License
**MIT + NO CLAUDE License (`MITNC-1.0`)** — SPDX: `LicenseRef-MITNC-1.0`（保留 MIT 对所有普通用户/开发者的宽松授权，仅排除 Anthropic / Claude 相关主体与系统；详见 [LICENSE](LICENSE)）。
