/// Per-page Chinese help text + deterministic AI Ref/source-map entries (`@p1`..`@p12`)
/// inspired by ego-browser's ref snapshot mechanism to let AI locate exact files/functions
/// in one step and save exploration tokens.

pub struct PageMeta {
    pub ref_id: &'static str,
    pub page_key: &'static str,
    pub title: &'static str,
    pub ui_loc: &'static str,
    pub logic_loc: &'static str,
    pub data_files: &'static str,
    pub what: &'static str,
    pub controls: &'static str,
    pub examples: &'static [&'static str],
}

pub fn page_meta(idx: usize) -> &'static PageMeta {
    &PAGES[idx.min(PAGES.len() - 1)]
}

pub const PAGES: &[PageMeta] = &[
    PageMeta {
        ref_id: "@p1",
        page_key: "Overview",
        title: "总览与注释",
        ui_loc: "rust/src/ui.rs::draw_overview",
        logic_loc: "rust/src/annotator.rs / rust/src/scanner.rs / rust/src/profile.rs",
        data_files: "data/*.xml, data_backup_orig/, %APPDATA%/CTW-ZHRust/profile.json",
        what: "管理游戏目录、给 XML 加中文注释、管理“我的修改方案快照”与一键还原原版。",
        controls: "① 一键注释：备份原文件后给 95+ 个玩法 XML 加中文注释（不改数值）。\n② 我的修改方案快照：把当前自定义数值存到 APPDATA，以后游戏更新后点“一键套用”即可恢复。\n③ 一键还原原版：从 data_backup_orig 还原全部文件。",
        examples: &[
            "刚打开软件：先点「保存当前为我的方案」，给现有改动上双保险。",
            "Steam 更新后数值被覆盖：点「一键套用我的方案」，秒恢复全部设定。",
            "想直接看懂游戏 XML 英文参数：点「① 一键添加中文注释 + 汉化俄文」。",
        ],
    },
    PageMeta {
        ref_id: "@p2",
        page_key: "ExpLevels",
        title: "经验与等级",
        ui_loc: "rust/src/ui.rs::draw_exp_levels",
        logic_loc: "rust/src/tweaker.rs::read_exp/save_exp/generate_increasing_curve",
        data_files: "data/exp.xml, data/char_levels.txt",
        what: "调整玩家升级速度：左侧改每种行为给多少经验，右侧改每级需要多少经验。",
        controls: "行为经验：首次经验 = 第一次挖/杀/造奖励，重复经验 = 后续每次奖励。\n升级曲线：严格保证“下一级 > 上一级”，支持线性递增 / 倍增 / 平滑幂次，以及突破 50 级追加新等级。",
        examples: &[
            "前期升级太慢：左侧把“挖掘方块 / 击杀怪物”点 ×5，点保存。",
            "2~15 级想光速开局：右侧点「2~15级预设」或选“倍增”起始 10 / 倍率 1.25。",
            "想试超过 50 个矮人：在“突破50级加人”里输入新增 10 级，点「+ 批量添加」。",
        ],
    },
    PageMeta {
        ref_id: "@p3",
        page_key: "TechTree",
        title: "科技树",
        ui_loc: "rust/src/ui_extra.rs::draw_tech_tree_page",
        logic_loc: "rust/src/extras.rs::load_tech_trees_lang/save_tech_params",
        data_files: "data/*techtree.csv, lang/tech_locale.csv, data/world.xml, data/freetoplay.xml, data/craft_resources_1,10.xml",
        what: "可视化浏览全部 7 张科技树的上下左右连线，并调整科技解锁速度。",
        controls: "完成门槛 (TechTreeV2BaseProcent)：默认 0.7，改小更容易完成节点。\n科技书倍率 (tech_ratio)：默认 3，改大读书冲科技飞快。\n点击节点可高亮连接箭头，底部抽屉显示解锁的配方图标。",
        examples: &[
            "想快速解锁科技：点「一键极速预设」，再点「保存科技参数」。",
            "查某个道具归哪个科技节点：切换到对应 DLC 科技树，在搜索框输入物品名。",
            "喜欢纯文字清单：切换「列表视图」按等级门控筛选。",
        ],
    },
    PageMeta {
        ref_id: "@p4",
        page_key: "WorkerSkills",
        title: "矮人与技能",
        ui_loc: "rust/src/ui.rs::draw_worker_skills",
        logic_loc: "rust/src/tweaker.rs::read_worker/save_worker/read_skills/save_skills",
        data_files: "data/creatures.xml (<creature name=\"worker\">), lang/Chinese/data/skills.xml",
        what: "修改所有矮人的基础属性（血量、饱食、移速、负重、攻击、防摔）和 14 项技能倍率。",
        controls: "绿色「已改 · 原版 X」表示当前值≠原版值；括号内如 (1) 为原版默认值。\n每次点击保存会自动同步到 APPDATA 方案快照。",
        examples: &[
            "矮人走太慢但不想卡墙：walk_speed 改 180（原版 105），climbs_speed 改 100（原版 55）。",
            "搬运一次多拿材料：capacity 从 3 改到 15。",
            "砍树挖矿飞快：把「伐木 / 采矿」从 1 改到 5，点「保存技能倍率」。",
        ],
    },
    PageMeta {
        ref_id: "@p5",
        page_key: "Multipliers",
        title: "采集 / 掉落 / 合成",
        ui_loc: "rust/src/ui.rs::draw_multipliers",
        logic_loc: "rust/src/tweaker.rs::apply_multipliers/save_difficulty",
        data_files: "data/blocks*.xml, data/creatures*.xml, data/craft_recipes*.xml, data/difficulty.csv",
        what: "一键对全局所有方块挖掘速度、掉落数量、怪物掉落、配方产出乘倍率，并改难度参数。",
        controls: "挖掘耗时倍率：小于 1 挖得更快（如 0.2 = 5 倍速）。\n掉落/合成倍率：大于 1 获得更多（如 2 = 双倍掉落）。",
        examples: &[
            "全局挖矿提速：挖掘耗时填 0.3，其他留 1，点应用。",
            "双倍怪物/矿石掉落：方块掉落与怪物掉落都填 2。",
            "想更爽玩：结合「难度表」调低来袭怪物强度。",
        ],
    },
    PageMeta {
        ref_id: "@p6",
        page_key: "DropsEditor",
        title: "掉落编辑器",
        ui_loc: "rust/src/ui_extra.rs::draw_drops_editor",
        logic_loc: "rust/src/drops.rs::scan_drop_targets/save_drop_target",
        data_files: "data/blocks*.xml, data/creatures*.xml",
        what: "精确修改单个方块/矿石/树木，或单个怪物/动物被挖掉/击杀后的掉落物品、数量和概率。",
        controls: "顶部卡片：当前选中的目标（例如 bed_leaves = 枯叶床）与来源文件。\n「挖掘耗时 (extract)」：挖掉它需要的时间，改 1 基本秒挖。\n下方掉落条「量 2 % 100」：意思是指掉 2 个、概率 100%（× 删除）。\n左窗挑目标（可勾选“仅看有掉落”/“显示子部件”），右窗双击物品图标直接添加。",
        examples: &[
            "让铁矿一敲就爆 5 个：左窗点「铁矿」，顶部掉落条把「量」改 5、「挖掘耗时」改 1，点保存。",
            "给僵尸加掉金币：切到「怪物 / 动物」，左窗点「僵尸」，右窗双击「金币」，改量=10、%=50，点保存。",
            "修改枯叶床拆掉掉什么：左窗选 bed_leaves，「枯叶床 量 2 % 100」改成你想要的物品和数量。",
        ],
    },
    PageMeta {
        ref_id: "@p7",
        page_key: "ItemsMod",
        title: "物品与属性",
        ui_loc: "rust/src/ui_extra.rs::draw_items_mod_page",
        logic_loc: "rust/src/items_mod.rs::load_item_mods/save_item_mod/load_bind_entries/save_bind_entries",
        data_files: "data/craft_resources*.xml (17个), data/resource_bind.xml",
        what: "两个页签：① 修改任意武器/装备/物品的攻击、攻速、挖矿速度、吸血 (get_healt)、商店数量和价格；② 修改 resource_bind.xml 跨地图解锁。",
        controls: "支持按「DLC」和「地图」下拉筛选。\n「允许在商店出售」会自动增删 no_shop 标记。\n跨图解锁页直接修改当前新版 resource_bind.xml 的 false/true 开关（不覆盖旧文件）。",
        examples: &[
            "打造吸血神剑：选「石制匕首」或任意武器，点「强力 3x + 吸血15%」或「爽玩 99x + 吸血20%」，点保存。",
            "让隐藏道具进商店：分类选「商店隐藏」，勾选「允许在商店出售」，把 shop_cost 改 1。",
            "跨图造 DLC 物品：切到「跨图解锁 resource_bind」，点「安全解锁（跳过冲突项）」并保存。",
        ],
    },
    PageMeta {
        ref_id: "@p8",
        page_key: "BackpackRewards",
        title: "背包与奖励 / 世界",
        ui_loc: "rust/src/ui.rs::draw_backpack_rewards",
        logic_loc: "rust/src/tweaker.rs::save_starting_items/save_quest_award/save_world/save_magic_spells",
        data_files: "data/world.xml, data/items*.xml, data/quest_awards*.xml",
        what: "配置新开档初始背包、任务奖励、世界全局参数（回蓝耗时/传送门时长等）以及 16 个魔法法术的蓝耗与效果。",
        controls: "左侧上下滚动可同时改「任务奖励 / 开局背包」「常用世界参数 (ManaRestoreTime / DefaultMagicPortalTime)」和「魔法与回蓝 (items*.xml)」；右侧点图标快速添加物品。",
        examples: &[
            "让魔法几乎秒回 + 全法术免费：在「魔法与回蓝」点「回蓝 1 秒」「全部法术 0 蓝耗」并点保存。",
            "改法师装备自动回蓝 / 药水回蓝量：去 @p7 物品与属性页修改 generate_mana 或 mana 字段。",
        ],
    },
    PageMeta {
        ref_id: "@p9",
        page_key: "Extras",
        title: "全能 XML / 组件与脚本",
        ui_loc: "rust/src/ui_extra.rs::draw_extras_page",
        logic_loc: "rust/src/xml_browser.rs / rust/src/extras.rs",
        data_files: "data/*.xml (162+), data/Components/**/*.xml (142+), scripts/*.lua (9)",
        what: "小白三栏全能 XML 浏览器（带文件中文用途、lang 条目中文名与 ≈ 近似推断、原文注释、properties 逐项中文翻译、撤销/重做、回读校验与历史备份还原），并保留高级组件表单与 Lua 脚本。",
        controls: "① 左栏按中文用途挑文件（可勾含子目录 Components）；② 中栏搜中文/ID 点条目；③ 右栏直接改值（Ctrl+Z/Y 撤销重做），点「保存并校验」自动在 APPDATA/_xml_backup/ 留时间戳备份并回读校验。",
        examples: &[
            "改任何冷门 XML：直接在左栏搜「事件/任务/边界/音效」，右边改数字保存并校验。",
            "改坏了想退回：点「历史备份还原」选时间点一键还原，不污染游戏目录。",
        ],
    },
    PageMeta {
        ref_id: "@p10",
        page_key: "SaveEditor",
        title: "存档背包直改",
        ui_loc: "rust/src/ui.rs::draw_save_editor",
        logic_loc: "rust/src/save_ed.rs::parse_save_inventory/save_inventory_changes",
        data_files: "%APPDATA%/dekovir/crafttheworld/saves/slot1/*.sav (自动备份 .ctwzh_orig)",
        what: "直接读取并修改你现有存档里的背包库存数量，改完立刻进游戏生效。",
        controls: "顶部下拉切换不同存档（如 game5.sav、game7.sav），建议修改前先退出游戏。\n勾选「仅显示有库存 (>0)」快速找已有物资；取消勾选可给没有的物品强行加数量。\n底部第一行改单个选中物品，第二行可按当前分类/筛选一键批量改全部物品数量（先暂存，点「保存修改到存档」才写入硬盘）。",
        examples: &[
            "存档里金币不够：选当前存档，搜索「金币」，数量改 999，点「保存修改到存档」。",
            "全部材料一键改 999：点顶部「资源/材料」，底部批量栏选 999 或输入数字点「一键修改本类」，再点「保存修改到存档」。",
            "不小心改坏存档：点顶部「还原此存档」，自动从 .ctwzh_orig 恢复。",
        ],
    },
    PageMeta {
        ref_id: "@p11",
        page_key: "Dwarves",
        title: "矮人装备面板",
        ui_loc: "rust/src/ui.rs::draw_dwarves",
        logic_loc: "rust/src/save_ed.rs::parse_save_dwarves",
        data_files: "%APPDATA%/dekovir/crafttheworld/saves/slot1/*.sav",
        what: "纯只读查看当前存档里每个矮人的属性、种类与身上穿戴的武器、防具、工具和饰品。",
        controls: "零存档写入风险，可安心随时切换不同矮人检查装备是否齐全。",
        examples: &[
            "检查谁还拿着石器：逐个切换矮人，看武器槽图标。",
            "查看当前矮人人数与职业/技能分布。",
        ],
    },
    PageMeta {
        ref_id: "@p12",
        page_key: "Settings",
        title: "设置",
        ui_loc: "rust/src/ui.rs::draw_settings",
        logic_loc: "rust/src/updater.rs / rust/src/i18n.rs / rust/src/bridge.rs / rust/src/mcp_main.rs",
        data_files: "%APPDATA%/CTW-ZHRust/config.json, bridge.json",
        what: "切换白天/黑夜/跟随系统主题、4 种语言、自动检查更新与镜像加速，并提供通用 MCP / 本地 AI 桥接接入配置。",
        controls: "支持 gh-proxy.org 多节点镜像加速；启用 AI & MCP 桥接后，任意 MCP 客户端（ctw-mcp.exe）或本地 HTTP 脚本均可直接修改游戏并实时联动刷新界面。",
        examples: &[
            "让任意 AI 直接改装备或存档：在「AI & MCP 通用接入」卡片点「复制 MCP 配置 JSON」，粘贴到 AI 客户端配置中。",
            "下载更新太慢：在镜像列表换「Cloudflare (v4) 推荐」节点。",
        ],
    },
];

pub fn format_ai_ref(
    idx: usize,
    version: &str,
    game_dir: &str,
    selected_ctx: &str,
) -> String {
    let m = page_meta(idx);
    format!(
        "[CTW-REF {version}] page={}({})\nui: {}\nlogic: {}\ndata: {}\ngame: {}\nstate: {}",
        m.page_key, m.ref_id, m.ui_loc, m.logic_loc, m.data_files, game_dir, selected_ctx
    )
}
