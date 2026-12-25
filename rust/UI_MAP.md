# CTW-ZHRust UI / AI 定位索引 (`@p1`..`@p12`)

> 类比 `ego-browser` 的 `@ref` 定位机制：点软件每页右上角 **`AI 定位`** 即可把 `[CTW-REF ...]` 复制给 AI，一步直达准确文件、函数与选中项，大幅节省探索 Token。

| Ref | 页面枚举 | 中文名 | UI 入口 | 业务模块 | 关联游戏文件 |
| --- | --- | --- | --- | --- | --- |
| `@p1` | `Overview` | 总览与注释 | `rust/src/ui.rs::draw_overview` | `annotator.rs` / `scanner.rs` / `profile.rs` | `data/*.xml`, `data_backup_orig/`, `APPDATA/profile.json` |
| `@p2` | `ExpLevels` | 经验与等级 | `rust/src/ui.rs::draw_exp_levels` | `tweaker.rs` | `data/exp.xml`, `data/char_levels.txt` |
| `@p3` | `TechTree` | 科技树 | `rust/src/ui_extra.rs::draw_tech_tree_page` | `extras.rs` | `data/*techtree.csv`, `lang/tech_locale.csv`, `world.xml`, `freetoplay.xml` |
| `@p4` | `WorkerSkills` | 矮人与技能 | `rust/src/ui.rs::draw_worker_skills` | `tweaker.rs` | `data/creatures.xml`, `lang/Chinese/data/skills.xml` |
| `@p5` | `Multipliers` | 采集/掉落/合成 | `rust/src/ui.rs::draw_multipliers` | `tweaker.rs` | `blocks*.xml`, `creatures*.xml`, `craft_recipes*.xml`, `difficulty.csv` |
| `@p6` | `DropsEditor` | 掉落编辑器 | `rust/src/ui_extra.rs::draw_drops_editor` | `drops.rs` | `data/blocks*.xml`, `data/creatures*.xml` |
| `@p7` | `ItemsMod` | 物品与属性 | `rust/src/ui_extra.rs::draw_items_mod_page` | `items_mod.rs` | `data/craft_resources*.xml`, `data/resource_bind.xml` |
| `@p8` | `BackpackRewards` | 背包与奖励/世界 | `rust/src/ui.rs::draw_backpack_rewards` | `tweaker.rs` | `world.xml`, `items*.xml` (魔法/回蓝), `quest_awards*.xml` |
| `@p9` | `Extras` | 全能 XML/组件/脚本 | `rust/src/ui_extra.rs::draw_extras_page` | `xml_browser.rs` / `extras.rs` | `data/*.xml` (162+), `Components/**/*.xml`, `scripts/*.lua` |
| `@p10` | `SaveEditor` | 存档背包直改 | `rust/src/ui.rs::draw_save_editor` | `save_ed.rs` | `saves/slot1/*.sav` |
| `@p11` | `Dwarves` | 矮人装备面板 | `rust/src/ui.rs::draw_dwarves` | `save_ed.rs` | `saves/slot1/*.sav` |
| `@p12` | `Settings` | 设置 | `rust/src/ui.rs::draw_settings` | `updater.rs` / `i18n.rs` / `bridge.rs` / `mcp_main.rs` | `APPDATA/config.json`, `APPDATA/bridge.json` |

## 通用 MCP 与本地桥接（v2.5.10+）

- **`ctw-mcp.exe`**（`rust/src/mcp_main.rs`，`--no-default-features` 零 GUI 依赖编译）：标准 MCP `stdio`（JSON-RPC 2.0，兼容换行分隔与 `Content-Length` 两种帧），可接入 Antigravity、Claude Desktop / Code、Cursor、Windsurf、Cline、Codex、Gemini CLI 等任意 MCP 客户端。
- **`bridge.rs`**（内置于 `CTW-ZHRust.exe`）：仅绑定 `127.0.0.1`（默认端口 `17865`，占用则自动切换），启动时生成随机 `token` 写入 `%APPDATA%/CTW-ZHRust/bridge.json`；暴露 `GET /health`、`GET /state`、`POST /rpc`（`state` / `navigate` / `focus_item` / `reload` / `notify`），修改后自动热刷新 GUI。
- **共享业务库**：`ctw_core`（`rust/src/lib.rs`）统一承载全部读写与备份逻辑，GUI 与 MCP 共用同一套代码。
