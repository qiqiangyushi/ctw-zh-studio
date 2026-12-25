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
| `@p8` | `BackpackRewards` | 背包与奖励/世界 | `rust/src/ui.rs::draw_backpack_rewards` | `tweaker.rs` | `world.xml`, `items*.xml`, `quest_awards*.xml` |
| `@p9` | `Extras` | 组件与 Lua 脚本 | `rust/src/ui_extra.rs::draw_extras_page` | `extras.rs` | `data/Components/**/*.xml`, `scripts/*.lua` |
| `@p10` | `SaveEditor` | 存档背包直改 | `rust/src/ui.rs::draw_save_editor` | `save_ed.rs` | `saves/slot1/*.sav` |
| `@p11` | `Dwarves` | 矮人装备面板 | `rust/src/ui.rs::draw_dwarves` | `save_ed.rs` | `saves/slot1/*.sav` |
| `@p12` | `Settings` | 设置 | `rust/src/ui.rs::draw_settings` | `updater.rs` / `i18n.rs` | `APPDATA/config.json` |
