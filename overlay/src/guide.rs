//! 攻略速查：状态、文件读取与解析（纯标准库，独立于 hudhook / ImGui）。
//! 唯一数据文件：<游戏目录>/mods/ctw_zh_overlay/guide/guide.txt
//! 本文件可单独测试：rustc --edition=2021 --test overlay/src/guide.rs

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// 六类固定标题（顺序即页签顺序），行内容必须逐字一致。
pub const SECTION_TITLES: [&str; 6] = [
    "新手必看",
    "森林",
    "冰雪",
    "沙漠",
    "地下",
    "物品配方与本机数据速查",
];

/// 文件大小上限：256 KiB。
pub const MAX_BYTES: usize = 256 * 1024;
/// 单行字节上限，防止超长行拖慢渲染。
pub const MAX_LINE_BYTES: usize = 4096;

/// 相对游戏目录的数据文件路径（正斜杠，供界面显示）。
pub const GUIDE_REL_PATH: &str = "mods/ctw_zh_overlay/guide/guide.txt";

/// 一次成功解析的全部六节正文（第 i 项对应 SECTION_TITLES[i]）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GuideData {
    pub sections: Vec<String>,
}

/// 读取/解析失败原因（只用简短中文描述，不携带外部文本）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideError {
    NoGameDir,
    Missing,
    TooLarge,
    TooLongLine,
    NotUtf8,
    HasNul,
    MissingSection(usize),
    DuplicateSection(usize),
    BadTitle(usize),
    EmptySection(usize),
    ReadFailed,
}

impl GuideError {
    /// 界面与日志用的简短中文消息。
    pub fn message(self) -> String {
        match self {
            GuideError::NoGameDir => "读取出错：找不到游戏目录".to_string(),
            GuideError::Missing => "找不到攻略文件".to_string(),
            GuideError::TooLarge => "攻略文件超过 256KiB 上限".to_string(),
            GuideError::TooLongLine => "攻略文件含超长行（超过 4096 字节）".to_string(),
            GuideError::NotUtf8 => "攻略文件不是有效的 UTF-8 文本".to_string(),
            GuideError::HasNul => "攻略文件含非法空字符".to_string(),
            GuideError::MissingSection(i) => format!("缺少章节 [{}]", SECTION_TITLES[i]),
            GuideError::DuplicateSection(i) => format!("章节重复 [{}]", SECTION_TITLES[i]),
            GuideError::BadTitle(i) => format!("章节格式不符：应为单独一行 [{}]", SECTION_TITLES[i]),
            GuideError::EmptySection(i) => format!("章节 [{}] 没有正文", SECTION_TITLES[i]),
            GuideError::ReadFailed => "读取攻略文件失败".to_string(),
        }
    }
}

/// 由游戏可执行文件路径推出数据文件路径：<exe 所在目录>/mods/.../guide.txt。
pub fn guide_path_for_exe(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let mut p = dir.to_path_buf();
    for part in GUIDE_REL_PATH.split('/') {
        p.push(part);
    }
    Some(p)
}

/// 由 current_exe 定位数据文件；取不到时返回 None（显示为"NoGameDir"）。
pub fn default_guide_path() -> Option<PathBuf> {
    std::env::current_exe().ok().as_deref().and_then(guide_path_for_exe)
}

/// 有界读取：最多读到 MAX_BYTES+1 字节，超限立即报 TooLarge，不把超大文件整体读入内存。
fn read_bounded(path: &Path) -> Result<Vec<u8>, GuideError> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(GuideError::Missing),
        Err(_) => return Err(GuideError::ReadFailed),
    };
    if meta.is_dir() {
        return Err(GuideError::ReadFailed);
    }
    if meta.len() > MAX_BYTES as u64 {
        return Err(GuideError::TooLarge);
    }
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(GuideError::Missing),
        Err(_) => return Err(GuideError::ReadFailed),
    };
    let mut buf = Vec::new();
    // 额外 1 字节：即使元数据长度不可信（如特殊文件），也能在读取阶段发现超限。
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| GuideError::ReadFailed)?;
    if buf.len() > MAX_BYTES {
        return Err(GuideError::TooLarge);
    }
    Ok(buf)
}

/// 解析 guide.txt 字节内容。
/// 顺序：先整份校验 UTF-8（坏编码不会被其它错误遮蔽）→ 含 NUL 拒绝 → 逐行识别标题。
pub fn parse_guide(bytes: &[u8]) -> Result<GuideData, GuideError> {
    if bytes.len() > MAX_BYTES {
        return Err(GuideError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| GuideError::NotUtf8)?;
    let src = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    if src.contains('\0') {
        return Err(GuideError::HasNul);
    }
    let mut sections: Vec<Option<Vec<String>>> = vec![None; SECTION_TITLES.len()];
    let mut seen = [false; SECTION_TITLES.len()];
    // 下一个应当出现的节编号；只有标题行能推进它。
    let mut expect = 0usize;

    for raw in src.lines() {
        if raw.len() > MAX_LINE_BYTES {
            return Err(GuideError::TooLongLine);
        }
        let trimmed = raw.trim();
        // 只有“完整的 ASCII 方括号行”才按标题处理，且必须整行恰好是 "[标题]"：
        // 形如 "[不是标题] 森林内容" 的正文行、或全角括号【森林】，都按普通正文原样显示。
        let bracketed = trimmed.len() >= 2
            && trimmed.starts_with('[')
            && trimmed.ends_with(']')
            && trimmed[1..trimmed.len() - 1].find(|c| c == '[' || c == ']').is_none();
        if bracketed {
            // 1) 行首缩进：原样不等于去掉首尾空白的结果 → 格式错
            if !raw.trim_end().eq(trimmed) {
                return Err(GuideError::BadTitle(expect_for_hint(trimmed, expect)));
            }
            let inner = &trimmed[1..trimmed.len() - 1];
            match SECTION_TITLES.iter().position(|t| *t == inner) {
                Some(idx) => {
                    if seen[idx] {
                        return Err(GuideError::DuplicateSection(idx));
                    }
                    // 2) 六节必须依次出现：下一个必须正好是 expect。
                    if idx != expect {
                        return Err(GuideError::MissingSection(expect));
                    }
                    seen[idx] = true;
                    sections[idx] = Some(Vec::new());
                    expect += 1;
                }
                None => {
                    // 3) 方括号行但标题拼错（如 "[森 林]"）：指出对应节或当前预期节。
                    return Err(GuideError::BadTitle(expect_for_hint(trimmed, expect)));
                }
            }
            continue;
        }
        // 以已知标题 "[标题]" 开头但行尾带附加内容（如 "[森林] 说明"）→ 格式错；
        // 普通正文（如 "[不是标题] 森林内容"）不受影响。
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                let maybe_title = &rest[..end];
                if let Some(idx) = SECTION_TITLES.iter().position(|t| *t == maybe_title) {
                    return Err(GuideError::BadTitle(idx));
                }
            }
        }
        if expect == 0 {
            // 首节标题前的空行允许忽略；非空内容早于首节标题报 BadTitle(0)。
            if trimmed.is_empty() {
                continue;
            }
            return Err(GuideError::BadTitle(0));
        }
        let cur = expect - 1;
        let body = sections[cur].get_or_insert_with(Vec::new);
        // 保留段内空行（原样保留该行，仅行尾 \r 已由 lines() 去除）。
        body.push(raw.to_string());
    }

    if expect < SECTION_TITLES.len() {
        return Err(GuideError::MissingSection(expect));
    }
    let mut out = Vec::with_capacity(SECTION_TITLES.len());
    for (i, sec) in sections.into_iter().enumerate() {
        let mut lines = sec.ok_or(GuideError::MissingSection(i))?;
        let nonempty = lines.iter().any(|l| !l.trim().is_empty());
        if !nonempty {
            return Err(GuideError::EmptySection(i));
        }
        // 只去掉节尾的空行/纯空白行，段内空行与行内缩进保持原样。
        while lines.last().map_or(false, |l| l.trim().is_empty()) {
            lines.pop();
        }
        out.push(lines.join("\n"));
    }
    Ok(GuideData { sections: out })
}

/// 拼错标题时用于 BadTitle 的节编号：若去掉方括号并压缩空白后等于某个标题
/// （如 "[森 林]" 仅多了空格），则指出那一节；否则用当前预期节。
fn expect_for_hint(trimmed: &str, expect: usize) -> usize {
    let inner = trimmed
        .strip_prefix('[')
        .unwrap_or(trimmed)
        .trim_end_matches(']')
        .trim();
    let compact = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let key = compact(inner);
    if key.is_empty() {
        return expect;
    }
    SECTION_TITLES
        .iter()
        .position(|t| compact(t) == key)
        .unwrap_or(expect)
}

/// 从磁盘读取并解析。
pub fn load_guide(path: &Path) -> Result<GuideData, GuideError> {
    let bytes = read_bounded(path)?;
    parse_guide(&bytes)
}

/// 界面状态：当前页、缓存的成功内容与最近一次错误。与 hudhook 无关。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Console,
    Guide,
}

pub struct GuideState {
    pub page: Page,
    pub section: usize,
    /// 是否已尝试过首次加载。
    loaded_once: bool,
    /// 上次成功的解析结果（刷新失败时保留）。
    pub cache: Option<GuideData>,
    /// 最近一次加载失败原因；成功后清空。
    pub last_error: Option<GuideError>,
    /// 是否发生了滚动位置的复位请求（切换章节/刷新成功时）。
    pub scroll_reset: bool,
    /// 页签被点击、需要刷新时的标记，交给 UI 处理。
    pub needs_load: bool,
}

impl GuideState {
    pub fn new() -> Self {
        Self {
            page: Page::Console,
            section: 0,
            loaded_once: false,
            cache: None,
            last_error: None,
            scroll_reset: false,
            needs_load: false,
        }
    }

    /// 点击顶部“攻略速查”：切到攻略页；仅首次打开时触发读取。
    pub fn open_guide(&mut self) {
        if self.page != Page::Guide && !self.loaded_once {
            self.needs_load = true;
        }
        self.page = Page::Guide;
    }

    /// 点击“返回控制台”。
    pub fn back_to_console(&mut self) {
        self.page = Page::Console;
    }

    /// 选择章节（六类手选，不猜地图）。
    pub fn select_section(&mut self, idx: usize) {
        let idx = idx.min(SECTION_TITLES.len() - 1);
        if idx != self.section {
            self.section = idx;
            self.scroll_reset = true;
        }
    }

    /// 点击“刷新”或首次错误时点“重试”：触发重新读取。
    pub fn request_refresh(&mut self) {
        self.needs_load = true;
    }

    /// 真正执行一次读取（由调用方传入路径；path=None 表示无法定位游戏目录）。
    /// 成功：替换缓存、清除错误；失败：保留旧缓存与页签，记录简短错误。
    pub fn reload(&mut self, path: Option<&Path>) -> bool {
        self.loaded_once = true;
        self.needs_load = false;
        let res = match path {
            Some(p) => load_guide(p),
            None => Err(GuideError::NoGameDir),
        };
        match res {
            Ok(data) => {
                self.cache = Some(data);
                self.last_error = None;
                self.scroll_reset = true;
                true
            }
            Err(e) => {
                self.last_error = Some(e);
                false
            }
        }
    }

    /// 当前页签对应的正文；无缓存时返回 None。
    pub fn current_text(&self) -> Option<&str> {
        self.cache
            .as_ref()
            .and_then(|d| d.sections.get(self.section))
            .map(|s| s.as_str())
    }

    /// 无缓存时是否应显示“重试”按钮（首次错误可重试）。
    pub fn can_retry(&self) -> bool {
        self.loaded_once && self.cache.is_none() && self.last_error.is_some()
    }

    /// 界面顶部的简短状态消息。
    pub fn status_message(&self) -> Option<String> {
        match &self.last_error {
            Some(e) if self.cache.is_some() => Some(format!("刷新失败：{}，仍显示上次内容", e.message())),
            Some(e) => Some(e.message()),
            None => None,
        }
    }
}

impl Default for GuideState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    /// 在系统临时目录创建唯一测试文件，返回路径；测试结束由 Drop 清理。
    struct TempFile {
        path: PathBuf,
    }

    impl TempFile {
        fn new(tag: &str, bytes: &[u8]) -> Self {
            let n = SEQ.fetch_add(1, Ordering::SeqCst);
            let mut p = std::env::temp_dir();
            p.push(format!("ctw_guide_test_{}_{}_{}.txt", std::process::id(), tag, n));
            std::fs::write(&p, bytes).expect("write temp guide");
            TempFile { path: p }
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    const GOOD: &str = "[新手必看]\n第一行新手提示\n\n第二段\n[森林]\n森林内容\n[冰雪]\n冰雪内容\n[沙漠]\n沙漠内容\n[地下]\n地下内容\n[物品配方与本机数据速查]\n速查内容\n";

    #[test]
    fn valid_text_parses_six_sections() {
        let d = parse_guide(GOOD.as_bytes()).unwrap();
        assert_eq!(d.sections.len(), 6);
        assert_eq!(d.sections[0], "第一行新手提示\n\n第二段");
        assert_eq!(d.sections[1], "森林内容");
        assert_eq!(d.sections[5], "速查内容");
    }

    #[test]
    fn valid_bom_crlf_and_blank_lines() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("[新手必看]\r\n  \r\nA\r\n\r\nB\r\n[森林]\r\nF\r\n[冰雪]\r\nI\r\n[沙漠]\r\nD\r\n[地下]\r\nU\r\n[物品配方与本机数据速查]\r\n\r\nX\r\n\r\n".as_bytes());
        let d = parse_guide(&bytes).unwrap();
        // 段内空行保留（其中纯空白的行原样保留），节尾空行去掉。
        assert_eq!(d.sections[0], "  \nA\n\nB");
        assert_eq!(d.sections[5], "\nX");
    }

    #[test]
    fn body_blank_lines_kept_lead_blank_before_title_ignored() {
        let txt = "\n[新手必看]\nA\n\nB\n\n[森林]\nF\n[冰雪]\nI\n[沙漠]\nD\n[地下]\nU\n[物品配方与本机数据速查]\nX\n";
        let d = parse_guide(txt.as_bytes()).unwrap();
        assert_eq!(d.sections[0], "A\n\nB");
        assert_eq!(d.sections[5], "X");
    }

    #[test]
    fn lines_with_brackets_inside_are_plain_body_text() {
        // 正文中带括号的行不是合法标题行，按正文原样显示，含 % 与花括号也不作格式串。
        let txt = GOOD.replace("森林内容", "物品[木棍]见上 %s %n {} \\n");
        let d = parse_guide(txt.as_bytes()).unwrap();
        assert_eq!(d.sections[1], "物品[木棍]见上 %s %n {} \\n");
        let txt2 = GOOD.replace("第一行新手提示", "50% 概率 {0} 提示");
        assert_eq!(parse_guide(txt2.as_bytes()).unwrap().sections[0], "50% 概率 {0} 提示\n\n第二段");
    }

    #[test]
    fn missing_section_rejected() {
        let txt = "[新手必看]\nA\n[森林]\nF\n[冰雪]\nI\n[沙漠]\nD\n[物品配方与本机数据速查]\nX\n";
        assert_eq!(parse_guide(txt.as_bytes()).unwrap_err(), GuideError::MissingSection(4));
        assert!(parse_guide(b"").is_err());
        assert_eq!(parse_guide("[新手必看]\nA\n".as_bytes()).unwrap_err(), GuideError::MissingSection(1));
    }

    #[test]
    fn duplicate_section_rejected() {
        let txt = format!("{GOOD}[森林]\n又一份\n");
        assert_eq!(parse_guide(txt.as_bytes()).unwrap_err(), GuideError::DuplicateSection(1));
    }

    #[test]
    fn wrong_order_or_typo_rejected() {
        let txt = GOOD.replace("[森林]", "[森 林]");
        assert_eq!(parse_guide(txt.as_bytes()).unwrap_err(), GuideError::BadTitle(1));
        // 长标题内部多空格也指回该节
        let txt_long = GOOD.replace("[物品配方与本机数据速查]", "[物品配方 与 本机数据速查]");
        assert_eq!(parse_guide(txt_long.as_bytes()).unwrap_err(), GuideError::BadTitle(5));
        // 标题带行尾附加内容或行首缩进：一律不合格
        assert_eq!(
            parse_guide(GOOD.replace("[森林]", "[森林] 说明").as_bytes()).unwrap_err(),
            GuideError::BadTitle(1)
        );
        assert_eq!(
            parse_guide(GOOD.replace("[沙漠]", " [沙漠]").as_bytes()).unwrap_err(),
            GuideError::BadTitle(3)
        );
        // 错序：下一节应为“森林”(1)，直接写 [冰雪] 视为缺少森林
        let swapped = "[新手必看]\nA\n[冰雪]\nI\n[森林]\nF\n[沙漠]\nD\n[地下]\nU\n[物品配方与本机数据速查]\nX\n";
        assert_eq!(parse_guide(swapped.as_bytes()).unwrap_err(), GuideError::MissingSection(1));
        let lead = format!("前言\n{GOOD}");
        assert_eq!(parse_guide(lead.as_bytes()).unwrap_err(), GuideError::BadTitle(0));
        // 全角括号不是 ASCII 方括号：按正文显示，不算森林标题，最终报缺森林
        let fullwidth = GOOD.replace("[森林]", "【森林】");
        assert_eq!(parse_guide(fullwidth.as_bytes()).unwrap_err(), GuideError::MissingSection(1));
        // 方括号行内再嵌方括号：不是“[标题]”形式，按正文处理
        let nested = GOOD.replace("森林内容", "见[森林]说明]");
        assert_eq!(parse_guide(nested.as_bytes()).unwrap().sections[1], "见[森林]说明]");
        // 正文行以带括号的词开头、后面还有内容：按正文原样显示（含 % 与花括号）
        let lead_bracket = GOOD.replace("森林内容", "[不是标题] 森林内容 %s {} \\n");
        assert_eq!(
            parse_guide(lead_bracket.as_bytes()).unwrap().sections[1],
            "[不是标题] 森林内容 %s {} \\n"
        );
        // 只在末尾重复已完成的节
        let tail = format!("{GOOD}[新手必看]\n重复\n");
        assert_eq!(parse_guide(tail.as_bytes()).unwrap_err(), GuideError::DuplicateSection(0));
    }

    #[test]
    fn invalid_utf8_not_masked_by_earlier_bad_title() {
        // 首行是坏标题（缺方括号），文末有坏 UTF-8：仍先报 NotUtf8
        let mut bytes = b"hello bad title\n".to_vec();
        bytes.extend_from_slice(GOOD.as_bytes());
        bytes.extend_from_slice(b"\xFF");
        assert_eq!(parse_guide(&bytes).unwrap_err(), GuideError::NotUtf8);
        // 标题后紧跟坏字节，含 NUL：UTF-8 校验优先，不报 HasNul
        let mut bytes2 = "[新手必看]\n".as_bytes().to_vec();
        bytes2.extend_from_slice(b"\xC3\x28\0");
        assert_eq!(parse_guide(&bytes2).unwrap_err(), GuideError::NotUtf8);
    }

    #[test]
    fn nul_in_file_rejected() {
        let mut bytes = GOOD.as_bytes().to_vec();
        bytes.extend_from_slice(b"[x]\0");
        assert_eq!(parse_guide(&bytes).unwrap_err(), GuideError::HasNul);
    }

    #[test]
    fn empty_section_rejected() {
        let txt = GOOD.replace("[森林]\n森林内容\n", "[森林]\n\n   \n");
        assert_eq!(parse_guide(txt.as_bytes()).unwrap_err(), GuideError::EmptySection(1));
        // 只有空行的节报空节
        let blanks_all = "[新手必看]\n\n\n[森林]\nF\n[冰雪]\nI\n[沙漠]\nD\n[地下]\nU\n[物品配方与本机数据速查]\nX\n";
        assert_eq!(parse_guide(blanks_all.as_bytes()).unwrap_err(), GuideError::EmptySection(0));
    }

    #[test]
    fn nul_and_invalid_utf8_rejected() {
        assert_eq!(parse_guide(b"[a]\0").unwrap_err(), GuideError::HasNul);
        let mut bad = GOOD.as_bytes().to_vec();
        let pos = bad.iter().position(|b| *b >= 0x80).unwrap();
        bad[pos] = 0xFF;
        assert_eq!(parse_guide(&bad).unwrap_err(), GuideError::NotUtf8);
        // 截断的多字节序列（首行使用合法标题，避免先命中 BadTitle）
        let mut trunc = "[新手必看]\n".as_bytes().to_vec();
        trunc.extend_from_slice(b"\xE4\xB8");
        assert_eq!(parse_guide(&trunc).unwrap_err(), GuideError::NotUtf8);
    }

    #[test]
    fn overlong_line_rejected() {
        let mut txt = String::from("[新手必看]\n");
        txt.push_str(&"长".repeat(MAX_LINE_BYTES / 3 + 10));
        txt.push('\n');
        txt.push_str(&GOOD["[新手必看]\n".len()..]);
        assert_eq!(parse_guide(txt.as_bytes()).unwrap_err(), GuideError::TooLongLine);
        // 恰好 MAX_LINE_BYTES 的正文行可以接受（超长判断按字节，中文按 3 字节计）
        let cjk_len = (MAX_LINE_BYTES / 3) * 3;
        let cjk_ok = GOOD.replacen("第一行新手提示", &"长".repeat(cjk_len / 3), 1);
        assert!(parse_guide(cjk_ok.as_bytes()).is_ok());
        let pad = "a".repeat(MAX_LINE_BYTES);
        let ok = GOOD.replacen("第一行新手提示", &pad, 1);
        assert!(parse_guide(ok.as_bytes()).is_ok());
    }

    #[test]
    fn oversized_file_rejected_by_parse() {
        let big = vec![b'a'; MAX_BYTES + 1];
        assert_eq!(parse_guide(&big).unwrap_err(), GuideError::TooLarge);
    }

    #[test]
    fn load_bounded_errors() {
        let dir = std::env::temp_dir();
        let missing = dir.join(format!("ctw_guide_missing_{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&missing);
        assert_eq!(load_guide(&missing).unwrap_err(), GuideError::Missing);
        assert_eq!(load_guide(&dir).unwrap_err(), GuideError::ReadFailed);

        let big = TempFile::new("big", &vec![b'\n'; MAX_BYTES + 1]);
        assert_eq!(load_guide(&big.path).unwrap_err(), GuideError::TooLarge);
        let mut edge_buf = Vec::with_capacity(MAX_BYTES);
        while edge_buf.len() < MAX_BYTES {
            let chunk = (MAX_BYTES - edge_buf.len()).min(1024);
            if chunk > 1 {
                edge_buf.extend(std::iter::repeat(b' ').take(chunk - 1));
                edge_buf.push(b'\n');
            } else {
                edge_buf.push(b'\n');
            }
        }
        let edge = TempFile::new("edge", &edge_buf);
        // 不超限时不会报 TooLarge（内容只有空白行且缺少节标题，应报缺节）
        assert_eq!(load_guide(&edge.path).unwrap_err(), GuideError::MissingSection(0));
    }

    #[test]
    fn valid_file_loads() {
        let f = TempFile::new("good", GOOD.as_bytes());
        let d = load_guide(&f.path).unwrap();
        assert_eq!(d.sections[2], "冰雪内容");
    }

    #[test]
    fn guide_path_from_exe() {
        let p = guide_path_for_exe(Path::new("E:/steam/steamapps/common/CraftTheWorld/CraftTheWorld.exe")).unwrap();
        let s = p.to_string_lossy().replace('\\', "/");
        assert!(s.ends_with("CraftTheWorld/mods/ctw_zh_overlay/guide/guide.txt"), "{s}");
        assert!(guide_path_for_exe(Path::new("")).is_none());
    }

    #[test]
    fn state_only_loads_on_first_open_and_refresh() {
        let f = TempFile::new("state", GOOD.as_bytes());
        let mut st = GuideState::new();
        assert_eq!(st.page, Page::Console);
        assert!(!st.needs_load);
        assert!(!st.loaded_once);
        st.open_guide();
        assert_eq!(st.page, Page::Guide);
        assert!(st.needs_load);
        assert!(st.reload(Some(&f.path)));
        assert!(!st.needs_load);
        // 返回、再打开：不重新读取
        st.back_to_console();
        st.open_guide();
        assert!(!st.needs_load);
        // 隐藏再显示不触发读取
        assert!(!st.needs_load);
        st.request_refresh();
        assert!(st.needs_load);
        assert!(st.reload(Some(&f.path)));
    }

    #[test]
    fn refresh_failure_keeps_cache_and_tab() {
        let f = TempFile::new("keep", GOOD.as_bytes());
        let mut st = GuideState::new();
        st.open_guide();
        assert!(st.reload(Some(&f.path)));
        st.select_section(3);
        assert!(st.scroll_reset);
        st.scroll_reset = false;
        // 写坏文件后刷新
        std::fs::write(&f.path, b"\xFF\xFE[bad]").unwrap();
        assert!(!st.reload(Some(&f.path)));
        assert_eq!(st.section, 3);
        assert_eq!(st.current_text(), Some("沙漠内容"));
        assert_eq!(st.last_error, Some(GuideError::NotUtf8));
        assert!(!st.scroll_reset);
        assert!(!st.can_retry());
        let msg = st.status_message().unwrap();
        assert!(msg.contains("上次内容") && msg.contains("UTF-8"), "{msg}");
        // 删除文件也保留缓存
        std::fs::remove_file(&f.path).unwrap();
        assert!(!st.reload(Some(&f.path)));
        assert_eq!(st.cache.as_ref().unwrap().sections.len(), 6);
        assert_eq!(st.last_error, Some(GuideError::Missing));
        assert_eq!(st.status_message().unwrap(), "刷新失败：找不到攻略文件，仍显示上次内容");
    }

    #[test]
    fn first_load_bad_then_retry_recovers() {
        let f = TempFile::new("bad", b"not a guide");
        let mut st = GuideState::new();
        st.open_guide();
        assert!(!st.reload(Some(&f.path)));
        assert!(st.cache.is_none());
        assert_eq!(st.current_text(), None);
        assert!(st.can_retry());
        assert_eq!(st.status_message().unwrap(), "章节格式不符：应为单独一行 [新手必看]");
        // 修复文件后重试成功
        std::fs::write(&f.path, GOOD.as_bytes()).unwrap();
        st.request_refresh();
        assert!(st.reload(Some(&f.path)));
        assert!(st.cache.is_some());
        assert!(!st.can_retry());
        assert!(st.status_message().is_none());
        assert!(st.scroll_reset);
        assert_eq!(st.section, 0);
        assert_eq!(st.current_text(), Some("第一行新手提示\n\n第二段"));
    }

    #[test]
    fn no_game_dir_is_error_not_panic() {
        let mut st = GuideState::new();
        st.open_guide();
        assert!(!st.reload(None));
        assert_eq!(st.last_error, Some(GuideError::NoGameDir));
        assert!(st.can_retry());
        assert!(st.status_message().unwrap().contains("游戏目录"));
    }

    #[test]
    fn select_section_clamped() {
        let mut st = GuideState::new();
        st.select_section(99);
        assert_eq!(st.section, 5);
        st.scroll_reset = false;
        st.select_section(5);
        assert!(!st.scroll_reset);
    }

    #[test]
    fn error_messages_do_not_echo_file_text() {
        let txt = format!("[%n%s{{}}]\n{GOOD}");
        let e = parse_guide(txt.as_bytes()).unwrap_err();
        let m = e.message();
        assert!(!m.contains("%s") && !m.contains("{0}"), "{m}");
        // 所有错误消息都是内置中文短语，不含外部文本
        for e in [
            GuideError::NoGameDir,
            GuideError::Missing,
            GuideError::TooLarge,
            GuideError::TooLongLine,
            GuideError::NotUtf8,
            GuideError::HasNul,
            GuideError::MissingSection(5),
            GuideError::DuplicateSection(5),
            GuideError::BadTitle(5),
            GuideError::EmptySection(5),
            GuideError::ReadFailed,
        ] {
            let s = e.message();
            assert!(!s.is_empty() && !s.contains('%') && !s.contains('{'), "{s}");
        }
    }

    /// 标准样例：与 work/mods/ctw_zh_overlay/guide/guide.txt 同结构（六节标题、段内空行、段尾空行、
    /// 带 % 与方括号的正文），不依赖游戏路径。
    const SAMPLE: &str = "\u{FEFF}[新手必看]\n《打造世界》攻略 v2，50% 提示。\n\n庇护所：屋顶要补齐。\n\n[森林]\n开局：多砍木材。\n搬运[木材]用桌子。\n\n[冰雪]\n保暖：多带火把。\n[沙漠]\n蝎子：先保持距离。\n[地下]\n熔岩：看到就避开。\n[物品配方与本机数据速查]\n木棍（club，武器）：木材×2 = 木棍×2。组1。\n";

    #[test]
    fn standard_sample_parses_like_real_guide() {
        let d = parse_guide(SAMPLE.as_bytes()).unwrap();
        assert_eq!(d.sections.len(), 6);
        assert_eq!(d.sections[0], "《打造世界》攻略 v2，50% 提示。\n\n庇护所：屋顶要补齐。");
        assert_eq!(d.sections[1], "开局：多砍木材。\n搬运[木材]用桌子。");
        assert_eq!(d.sections[5], "木棍（club，武器）：木材×2 = 木棍×2。组1。");
        // 校验真实文件时（如模板基生成），支持通过环境变量指定；未设置则跳过
        if let Ok(p) = std::env::var("CTW_GUIDE_SAMPLE") {
            if !p.trim().is_empty() {
                let d = load_guide(Path::new(&p)).expect("CTW_GUIDE_SAMPLE 应能解析");
                assert_eq!(d.sections.len(), 6);
                assert!(d.sections.iter().all(|s| !s.trim().is_empty()));
                assert!(d.sections[5].contains("木棍"));
            }
        }
    }
}
