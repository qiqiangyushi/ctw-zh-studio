use eframe::egui;

use ctw_core::catalog::CATEGORIES;
use ctw_core::drops::{save_drop_target, DropItem, DropKind};
use ctw_core::items_mod::{
    dlc_label, force_unlock_all_binds, map_label, restore_resource_bind,
    restore_single_item_from_backup, safe_unlock_binds, save_bind_entries, save_item_mod,
    unlock_binds_for_map, DLC_FILTERS, MAP_FILTERS,
};
use ctw_core::extras::{
    component_param_cn, lua_script_hint, parse_component_fields, read_component_raw,
    read_lua_script, restore_lua_script, save_component_fields, save_component_raw,
    save_lua_script, save_tech_params,
};
use ctw_core::xml_browser::{
    is_tech_or_media_param, list_xml_backups, replace_attr_in_place, restore_xml_from_backup,
    save_xml_with_backup_verify, tag_cn, translate_drops_cn, translate_properties_cn,
};
use crate::ui::CtwApp;

impl CtwApp {
    /// Dedicated full-page Tech Tree viewer & acceleration tuner.
    pub(crate) fn draw_tech_tree_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading(ctw_core::i18n::strings(self.cfg.lang).tech_title);
        ui.add_space(6.0);

        let sub_bg = if self.pal.is_dark {
            egui::Color32::from_rgb(0x1C, 0x1C, 0x22)
        } else {
            egui::Color32::from_rgb(0xFA, 0xF4, 0xEC)
        };

        // ---- 1) Top Acceleration Card ----
        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("科技进度加速参数（真实游戏机制）").strong().size(14.5));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(self.primary_btn("保存科技参数")).clicked() {
                        if let Some(ref p) = self.game_dir.clone() {
                            match save_tech_params(p, &self.tech_params) {
                                Ok(()) => {
                                    self.mod_profile.tech_params = Some(self.tech_params.clone());
                                    let _ = ctw_core::profile::save_profile(&self.mod_profile);
                                    self.log("已保存科技树参数（并同步到方案快照）。");
                                }
                                Err(e) => self.log(format!("[错误] {e}")),
                            }
                        }
                    }
                    if ui.add(self.pill_btn("恢复默认数值", false)).clicked() {
                        self.tech_params.v2_base_procent = "0.7".to_string();
                        self.tech_params.diamond_tech_cost = "0.1".to_string();
                        for (_, _, ratio) in self.tech_params.book_ratios.iter_mut() {
                            *ratio = "3".to_string();
                        }
                    }
                    if ui.add(self.pill_btn("一键极速预设", false)).clicked() {
                        self.tech_params.v2_base_procent = "0.1".to_string();
                        self.tech_params.diamond_tech_cost = "0.01".to_string();
                        for (_, _, ratio) in self.tech_params.book_ratios.iter_mut() {
                            *ratio = "20".to_string();
                        }
                        self.log("已填入极速科技预设（门槛0.1 / 钻石0.01 / 科技书x20），点击保存生效。");
                    }
                });
            });
            ui.label(
                egui::RichText::new("说明：《打造世界》数据中没有“单节点经验值”字段；解锁速度由完成门槛比例、钻石系数、科技学习书倍率及玩家等级门控共同决定。")
                    .size(11.5)
                    .color(self.pal.muted),
            );
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("完成门槛 (world.xml → TechTreeV2BaseProcent, 默认0.7):").size(12.0));
                ui.add_sized([66.0, 22.0], egui::TextEdit::singleline(&mut self.tech_params.v2_base_procent));
                ui.add_space(16.0);
                ui.label(egui::RichText::new("钻石1%系数 (freetoplay.xml → tech_cost, 默认0.1):").size(12.0));
                ui.add_sized([66.0, 22.0], egui::TextEdit::singleline(&mut self.tech_params.diamond_tech_cost));
            });

            if !self.tech_params.book_ratios.is_empty() {
                ui.add_space(6.0);
                let book_ids: Vec<String> = self
                    .tech_params
                    .book_ratios
                    .iter()
                    .map(|(_, id, _)| id.clone())
                    .collect();
                let book_tids: Vec<Option<egui::TextureId>> = book_ids
                    .iter()
                    .map(|id| self.get_icon(ctx, id))
                    .collect();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(egui::RichText::new("科技学习书倍率 (默认3):").size(12.0));
                    for (idx, (_, book_id, ratio)) in self.tech_params.book_ratios.iter_mut().enumerate() {
                        let short = book_id.replace("technology_learning_books_", "书#");
                        if let Some(tid) = book_tids.get(idx).and_then(|t| *t) {
                            ui.add(egui::Image::new((tid, egui::vec2(20.0, 20.0))));
                        }
                        ui.label(egui::RichText::new(short).size(11.5));
                        ui.add_sized([34.0, 22.0], egui::TextEdit::singleline(ratio));
                        ui.add_space(3.0);
                    }
                });
            }
        });

        ui.add_space(8.0);

        if self.tech_trees.is_empty() {
            self.card_frame().show(ui, |ui| {
                ui.label("未读取到任何 *techtree.csv 文件，请先确认上方游戏目录。");
            });
            return;
        }

        // Friendly label helper for DLC techtree CSV names
        let friendly_tree_name = |fname: &str| -> String {
            let low = fname.to_lowercase();
            let prefix = if low == "default_techtree.csv" {
                "默认/主线"
            } else if low.contains("temple") {
                "神庙 DLC"
            } else if low.contains("forest") {
                "森林 DLC"
            } else if low.contains("desert") {
                "沙漠 DLC"
            } else if low.contains("underground") || low.contains("under") {
                "地下 DLC"
            } else if low.contains("snow") || low.contains("ice") || low.contains("winter") {
                "雪原 DLC"
            } else if low.contains("water") || low.contains("coast") || low.contains("sea") {
                "海岸 DLC"
            } else if low.contains("lonely") || low.contains("mountain") {
                "孤山 DLC"
            } else {
                fname.trim_end_matches("_techtree.csv").trim_end_matches("techtree.csv")
            };
            prefix.to_string()
        };

        // ---- 2) Tree Tabs + View Toggle + Level Gate Filter + Search ----
        let sel = self.tech_tree_idx.min(self.tech_trees.len() - 1);
        let tab_meta: Vec<(usize, String, String, usize)> = self
            .tech_trees
            .iter()
            .enumerate()
            .map(|(i, t)| (i, friendly_tree_name(&t.file_name), t.file_name.clone(), t.nodes.len()))
            .collect();

        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("科技树分支:").size(12.0).color(self.pal.muted));
                for (i, label, raw_name, count) in &tab_meta {
                    let resp = ui.add(self.pill_btn(&format!("{label} ({count})"), sel == *i));
                    if resp.clicked() {
                        self.tech_tree_idx = *i;
                        self.tech_selected_node = None;
                    }
                    resp.on_hover_text(raw_name);
                }
            });
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("视图:").size(12.0).color(self.pal.muted));
                if ui.add(self.pill_btn("树状连线图", self.tech_tree_view_mode == 0)).clicked() {
                    self.tech_tree_view_mode = 0;
                }
                if ui.add(self.pill_btn("列表视图", self.tech_tree_view_mode == 1)).clicked() {
                    self.tech_tree_view_mode = 1;
                }
                ui.add_space(10.0);
                ui.label(egui::RichText::new("等级门控:").size(12.0).color(self.pal.muted));
                for (idx, lbl) in [
                    (0usize, "全部"),
                    (1, "无门控"),
                    (2, "LV 2~5"),
                    (3, "LV 6~10"),
                    (4, "LV 11+"),
                ] {
                    if ui.add(self.pill_btn(lbl, self.tech_lv_filter == idx)).clicked() {
                        self.tech_lv_filter = idx;
                    }
                }
                ui.add_space(10.0);
                ui.label(egui::RichText::new("搜索:").size(12.0));
                ui.add(egui::TextEdit::singleline(&mut self.tech_search).desired_width(150.0));
                if ui.add(self.pill_btn("清空", false)).clicked() {
                    self.tech_search.clear();
                    self.tech_lv_filter = 0;
                    self.tech_selected_node = None;
                }
            });
        });

        ui.add_space(6.0);

        let q = self.tech_search.trim().to_lowercase();
        let has_filter = !q.is_empty() || self.tech_lv_filter != 0;
        let cur_fname = self.tech_trees[sel].file_name.clone();
        let cur_rows = self.tech_trees[sel].rows.max(1);
        let cur_cols = self.tech_trees[sel].cols.max(4);
        let all_nodes = self.tech_trees[sel].nodes.clone();

        let node_matches = |n: &ctw_core::extras::TechNode| -> bool {
            let lv_ok = match self.tech_lv_filter {
                1 => n.level_gate.is_none(),
                2 => n.level_gate.map(|l| (2..=5).contains(&l)).unwrap_or(false),
                3 => n.level_gate.map(|l| (6..=10).contains(&l)).unwrap_or(false),
                4 => n.level_gate.map(|l| l >= 11).unwrap_or(false),
                _ => true,
            };
            if !lv_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            n.id.to_lowercase().contains(&q)
                || n.display_name.to_lowercase().contains(&q)
                || n.items.iter().any(|id| {
                    id.to_lowercase().contains(&q)
                        || self.item_cn(id).to_lowercase().contains(&q)
                })
        };

        let matched_flags: Vec<bool> = all_nodes.iter().map(|n| node_matches(n)).collect();
        let matched_count = matched_flags.iter().filter(|&&b| b).count();
        let sel_id_opt = self.tech_selected_node.clone();
        let pal = self.pal;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "data/{cur_fname} · {cur_rows}行×{cur_cols}列 · 匹配 {matched_count}/{} 节点",
                    all_nodes.len()
                ))
                .size(11.5)
                .color(self.pal.muted),
            );
            ui.label(
                egui::RichText::new("（提示：点击任意节点查看全部配方详情；金色箭头完全按游戏 CSV 的 < / > / ! 连接规则绘制）")
                    .size(11.0)
                    .color(self.pal.muted),
            );
        });
        ui.add_space(4.0);

        // Selected node detail bar reserve when a node is picked in tree graph mode
        let show_detail = self.tech_tree_view_mode == 0 && self.tech_selected_node.is_some();
        let detail_reserve = if show_detail { 126.0 } else { 0.0 };

        if self.tech_tree_view_mode == 0 {
            // ================= CONNECTED TREE GRAPH (Game-authentic 4-col × N-row!) =================
            let mut pos_map: std::collections::HashMap<(usize, usize), usize> =
                std::collections::HashMap::new();
            for (i, n) in all_nodes.iter().enumerate() {
                pos_map.insert((n.row, n.col), i);
            }

            let scroll_h = (ui.available_height() - detail_reserve - 6.0).max(200.0);
            let arrow_bright = egui::Color32::from_rgb(0xFB, 0xBF, 0x24);
            let arrow_normal = if self.pal.is_dark {
                egui::Color32::from_rgb(0xB4, 0x82, 0x35)
            } else {
                egui::Color32::from_rgb(0xD9, 0x77, 0x06)
            };
            let arrow_dim = if self.pal.is_dark {
                egui::Color32::from_rgb(0x45, 0x45, 0x52)
            } else {
                egui::Color32::from_rgb(0xD6, 0xCC, 0xC2)
            };
            let hdr_bg_active = egui::Color32::from_rgb(0xC2, 0x6D, 0x1F);
            let hdr_bg_normal = if self.pal.is_dark {
                egui::Color32::from_rgb(0x8B, 0x5A, 0x2B)
            } else {
                egui::Color32::from_rgb(0xE6, 0x9F, 0x38)
            };
            let hdr_bg_dim = if self.pal.is_dark {
                egui::Color32::from_rgb(0x36, 0x36, 0x3F)
            } else {
                egui::Color32::from_rgb(0xDF, 0xD5, 0xCA)
            };

            let mut clicked_node: Option<String> = None;

            let tech_sa = egui::ScrollArea::both()
                .id_salt("tech_graph_scroll")
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let avail_w = ui.available_width().max(860.0);
                    let gap_x = 34.0_f32;
                    let gap_y = 30.0_f32;
                    let pad = 14.0_f32;
                    let node_w = (((avail_w - pad * 2.0 - gap_x * (cur_cols.saturating_sub(1) as f32))
                        / (cur_cols as f32))
                        .clamp(196.0, 260.0));
                    let node_h = 98.0_f32;
                    let canvas_w = pad * 2.0 + node_w * cur_cols as f32 + gap_x * (cur_cols.saturating_sub(1) as f32);
                    let canvas_h = pad * 2.0 + node_h * cur_rows as f32 + gap_y * (cur_rows.saturating_sub(1) as f32);

                    let (canvas_rect, _) = ui.allocate_exact_size(
                        egui::vec2(canvas_w, canvas_h),
                        egui::Sense::hover(),
                    );
                    let painter = ui.painter_at(canvas_rect);
                    let origin = canvas_rect.min;

                    // Subtle blueprint background
                    painter.rect_filled(canvas_rect, egui::Rounding::same(10.0), sub_bg);
                    painter.rect_stroke(canvas_rect, egui::Rounding::same(10.0), egui::Stroke::new(1.0_f32, self.pal.border));

                    let node_rect_at = |r: usize, c: usize| -> egui::Rect {
                        let x = origin.x + pad + c as f32 * (node_w + gap_x);
                        let y = origin.y + pad + r as f32 * (node_h + gap_y);
                        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(node_w, node_h))
                    };

                    // Helper to paint an arrow with a crisp filled triangle head
                    let draw_arrow = |p0: egui::Pos2, p1: egui::Pos2, col: egui::Color32, thick: f32| {
                        let dir = (p1 - p0).normalized();
                        let head_len = 9.0_f32;
                        let head_w = 5.5_f32;
                        let shaft_end = p1 - dir * (head_len * 0.65);
                        painter.line_segment([p0, shaft_end], egui::Stroke::new(thick, col));
                        let perp = egui::vec2(-dir.y, dir.x);
                        let tri = vec![
                            p1,
                            p1 - dir * head_len + perp * head_w,
                            p1 - dir * head_len - perp * head_w,
                        ];
                        painter.add(egui::Shape::convex_polygon(tri, col, egui::Stroke::NONE));
                    };

                    let sel_id = sel_id_opt.as_deref();

                    // 1) Draw ALL connecting arrows behind cards!
                    for n in &all_nodes {
                        let to_rect = node_rect_at(n.row, n.col);
                        let n_sel = sel_id == Some(n.id.as_str());

                        // Vertical arrow down from (row-1, col) -> (row, col)
                        if n.row > 0 && n.link_up {
                            if let Some(&pi) = pos_map.get(&(n.row - 1, n.col)) {
                                let parent = &all_nodes[pi];
                                let from_rect = node_rect_at(parent.row, parent.col);
                                let hot = n_sel || sel_id == Some(parent.id.as_str());
                                let col = if sel_id.is_some() {
                                    if hot { arrow_bright } else { arrow_dim }
                                } else {
                                    arrow_normal
                                };
                                let p0 = egui::pos2(from_rect.center().x, from_rect.bottom() + 1.0);
                                let p1 = egui::pos2(to_rect.center().x, to_rect.top() - 1.0);
                                draw_arrow(p0, p1, col, if hot { 3.2 } else { 2.2 });
                            }
                        }

                        // Horizontal arrow LEFT: from (row, col) -> (row, col-1)
                        if n.link_left && n.col > 0 {
                            if let Some(&li) = pos_map.get(&(n.row, n.col - 1)) {
                                let left_n = &all_nodes[li];
                                let target_rect = node_rect_at(left_n.row, left_n.col);
                                let hot = n_sel || sel_id == Some(left_n.id.as_str());
                                let col = if sel_id.is_some() {
                                    if hot { arrow_bright } else { arrow_dim }
                                } else {
                                    arrow_normal
                                };
                                let p0 = egui::pos2(to_rect.left() - 1.0, to_rect.center().y);
                                let p1 = egui::pos2(target_rect.right() + 1.0, target_rect.center().y);
                                draw_arrow(p0, p1, col, if hot { 3.2 } else { 2.2 });
                            }
                        }

                        // Horizontal arrow RIGHT: from (row, col) -> (row, col+1)
                        if n.link_right {
                            if let Some(&ri) = pos_map.get(&(n.row, n.col + 1)) {
                                let right_n = &all_nodes[ri];
                                let target_rect = node_rect_at(right_n.row, right_n.col);
                                let hot = n_sel || sel_id == Some(right_n.id.as_str());
                                let col = if sel_id.is_some() {
                                    if hot { arrow_bright } else { arrow_dim }
                                } else {
                                    arrow_normal
                                };
                                let p0 = egui::pos2(to_rect.right() + 1.0, to_rect.center().y);
                                let p1 = egui::pos2(target_rect.left() - 1.0, target_rect.center().y);
                                draw_arrow(p0, p1, col, if hot { 3.2 } else { 2.2 });
                            }
                        }
                    }

                    // 2) Draw ALL node cards at exact (row, col)
                    let clip_rect = ui.clip_rect();
                    for (idx, n) in all_nodes.iter().enumerate() {
                        let rect = node_rect_at(n.row, n.col);
                        let is_match = matched_flags[idx];
                        let is_sel = sel_id == Some(n.id.as_str());
                        let dimmed = (has_filter && !is_match) && !is_sel;

                        let card_fill = if is_sel {
                            pal.amber_soft
                        } else if pal.is_dark {
                            egui::Color32::from_rgb(0x28, 0x28, 0x30)
                        } else {
                            egui::Color32::WHITE
                        };
                        let border_col = if is_sel {
                            pal.amber
                        } else if has_filter && is_match {
                            egui::Color32::from_rgb(0xF5, 0x9E, 0x0B)
                        } else if dimmed {
                            egui::Color32::from_rgba_unmultiplied(
                                pal.border.r(),
                                pal.border.g(),
                                pal.border.b(),
                                110,
                            )
                        } else {
                            pal.border
                        };
                        let hdr_bg = if is_sel || (has_filter && is_match) {
                            hdr_bg_active
                        } else if dimmed {
                            hdr_bg_dim
                        } else {
                            hdr_bg_normal
                        };

                        // Card body
                        painter.rect_filled(rect, egui::Rounding::same(8.0), card_fill);
                        // Amber header strip (game-authentic!)
                        let hdr_h = 26.0_f32;
                        let hdr_rect = egui::Rect::from_min_max(
                            rect.min,
                            egui::pos2(rect.right(), rect.top() + hdr_h),
                        );
                        painter.rect_filled(
                            hdr_rect,
                            egui::Rounding {
                                nw: 8.0,
                                ne: 8.0,
                                sw: 0.0,
                                se: 0.0,
                            },
                            hdr_bg,
                        );
                        painter.rect_stroke(
                            rect,
                            egui::Rounding::same(8.0),
                            egui::Stroke::new(if is_sel { 2.2 } else { 1.0 }, border_col),
                        );

                        // Header text (localized Chinese name + optional LV badge)
                        let title_col = if dimmed {
                            self.pal.muted
                        } else {
                            egui::Color32::WHITE
                        };
                        let max_title_chars = if n.level_gate.is_some() { 8 } else { 11 };
                        let title_short: String = if n.display_name.chars().count() > max_title_chars {
                            format!("{}…", n.display_name.chars().take(max_title_chars - 1).collect::<String>())
                        } else {
                            n.display_name.clone()
                        };
                        painter.text(
                            egui::pos2(hdr_rect.left() + 8.0, hdr_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            &title_short,
                            egui::FontId::proportional(12.0),
                            title_col,
                        );
                        if let Some(lv) = n.level_gate {
                            let badge_rect = egui::Rect::from_min_max(
                                egui::pos2(hdr_rect.right() - 40.0, hdr_rect.top() + 4.0),
                                egui::pos2(hdr_rect.right() - 5.0, hdr_rect.bottom() - 4.0),
                            );
                            painter.rect_filled(
                                badge_rect,
                                egui::Rounding::same(5.0),
                                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 95),
                            );
                            painter.text(
                                badge_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                format!("L{lv}"),
                                egui::FontId::proportional(10.5),
                                egui::Color32::from_rgb(0xFE, 0xF3, 0xC7),
                            );
                        }

                        // Real item icons inside card body (only decode textures when visible!)
                        let visible = rect.intersects(clip_rect.expand(120.0));
                        let icon_sz = 26.0_f32;
                        let ic_gap = 4.0_f32;
                        let body_left = rect.left() + 7.0;
                        let body_top = hdr_rect.bottom() + 6.0;
                        let per_row = (((node_w - 14.0) / (icon_sz + ic_gap)).floor() as usize).max(4);
                        let max_icons = per_row * 2;
                        let show_cnt = n.items.len().min(max_icons);

                        if visible {
                            for (k, item_id) in n.items.iter().take(show_cnt).enumerate() {
                                let rr = k / per_row;
                                let cc = k % per_row;
                                let ix = body_left + cc as f32 * (icon_sz + ic_gap);
                                let iy = body_top + rr as f32 * (icon_sz + ic_gap);
                                let ir = egui::Rect::from_min_size(
                                    egui::pos2(ix, iy),
                                    egui::vec2(icon_sz, icon_sz),
                                );
                                // Subtle slot behind icon
                                painter.rect_filled(
                                    ir.expand(1.0),
                                    egui::Rounding::same(4.0),
                                    egui::Color32::from_rgba_unmultiplied(0, 0, 0, if self.pal.is_dark { 55 } else { 18 }),
                                );
                                if let Some(tid) = self.get_icon(ctx, item_id) {
                                    let tint = if dimmed {
                                        egui::Color32::from_white_alpha(105)
                                    } else {
                                        egui::Color32::WHITE
                                    };
                                    painter.image(
                                        tid,
                                        ir,
                                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                        tint,
                                    );
                                }
                            }
                            if n.items.len() > max_icons {
                                painter.text(
                                    egui::pos2(rect.right() - 7.0, rect.bottom() - 9.0),
                                    egui::Align2::RIGHT_CENTER,
                                    format!("+{}", n.items.len() - max_icons),
                                    egui::FontId::proportional(10.0),
                                    self.pal.muted,
                                );
                            }
                        }

                        // Click & hover interaction
                        let resp = ui.interact(
                            rect,
                            ui.make_persistent_id(("tech_node_rect", &cur_fname, &n.id)),
                            egui::Sense::click(),
                        );
                        if resp.clicked() {
                            clicked_node = Some(n.id.clone());
                        }
                        if resp.hovered() {
                            let preview_names: Vec<String> = n
                                .items
                                .iter()
                                .take(8)
                                .map(|id| self.item_cn(id).to_string())
                                .collect();
                            let more = if n.items.len() > 8 {
                                format!(" 等 {} 项", n.items.len())
                            } else {
                                String::new()
                            };
                            let lv_txt = n
                                .level_gate
                                .map(|l| format!("等级门控: LV {l}"))
                                .unwrap_or_else(|| "无等级门控".to_string());
                            let links = format!(
                                "上:{} 左:{} 右:{}",
                                if n.link_up { "连" } else { "断(!)" },
                                if n.link_left { "←" } else { "-" },
                                if n.link_right { "→" } else { "-" }
                            );
                            resp.on_hover_text(format!(
                                "{} ({})\n第 {} 行 · 第 {} 列 | {lv_txt}\n连接: {links}\n配方: {}{more}",
                                n.display_name,
                                n.id,
                                n.row + 1,
                                n.col + 1,
                                preview_names.join("、")
                            ));
                        }
                    }
                });
            self.reg_ref("@s_tech", "scroll", "科技树画布", tech_sa.inner_rect);

            if let Some(nid) = clicked_node {
                if self.tech_selected_node.as_deref() == Some(nid.as_str()) {
                    self.tech_selected_node = None;
                } else {
                    self.tech_selected_node = Some(nid);
                }
            }

            // Bottom detail drawer for the selected node (shows ALL recipes with 32×32 icons!)
            if let Some(sel_id) = self.tech_selected_node.clone() {
                if let Some(node) = all_nodes.iter().find(|n| n.id == sel_id) {
                    let chip_data: Vec<(String, String, Option<egui::TextureId>)> = node
                        .items
                        .iter()
                        .map(|id| {
                            let cn = self.item_cn(id).to_string();
                            let tid = self.get_icon(ctx, id);
                            (id.clone(), cn, tid)
                        })
                        .collect();
                    ui.add_space(6.0);
                    self.card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                if let Some(lv) = node.level_gate {
                                    egui::Frame::none()
                                        .fill(self.pal.amber_soft)
                                        .rounding(egui::Rounding::same(6.0))
                                        .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                                        .show(ui, |ui| {
                                            ui.label(egui::RichText::new(format!("LV {lv}")).size(11.0).strong().color(self.pal.amber_text));
                                        });
                                }
                                ui.label(egui::RichText::new(format!("{}  ({})", node.display_name, node.id)).strong().size(13.5));
                                ui.label(
                                    egui::RichText::new(format!("· 第{}行第{}列 · 共 {} 项配方", node.row + 1, node.col + 1, node.items.len()))
                                        .size(11.5)
                                        .color(self.pal.muted),
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.add(self.pill_btn("关闭详情", false)).clicked() {
                                        self.tech_selected_node = None;
                                    }
                                });
                            });
                            ui.add_space(4.0);
                            egui::ScrollArea::vertical()
                                .id_salt("tech_detail_chips")
                                .max_height(72.0)
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                                        for (item_id, cn, tid) in &chip_data {
                                            let fr = egui::Frame::none()
                                                .fill(sub_bg)
                                                .stroke(egui::Stroke::new(1.0_f32, self.pal.border))
                                                .rounding(egui::Rounding::same(6.0))
                                                .inner_margin(egui::Margin::symmetric(5.0, 2.0))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 4.0;
                                                        if let Some(t) = tid {
                                                            ui.add(egui::Image::new((*t, egui::vec2(26.0, 26.0))));
                                                        }
                                                        ui.label(egui::RichText::new(cn).size(11.5));
                                                    });
                                                });
                                            fr.response.on_hover_text(format!("{cn}\nID: {item_id}"));
                                        }
                                    });
                                });
                        });
                    });
                }
            }
        } else {
            // ================= LIST VIEW =================
            let mut nodes_filtered: Vec<ctw_core::extras::TechNode> = all_nodes
                .into_iter()
                .enumerate()
                .filter(|(i, _)| matched_flags[*i])
                .map(|(_, n)| n)
                .collect();
            nodes_filtered.sort_by_key(|n| (n.level_gate.unwrap_or(0), n.row, n.col));

            egui::ScrollArea::vertical()
                .id_salt("tech_page_nodes_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if nodes_filtered.is_empty() {
                        self.card_frame().show(ui, |ui| {
                            ui.label(egui::RichText::new("没有匹配的科技节点，请尝试清空搜索或切换等级门控。").color(self.pal.muted));
                        });
                        return;
                    }
                    for n in &nodes_filtered {
                        let chip_data: Vec<(String, String, Option<egui::TextureId>)> = n
                            .items
                            .iter()
                            .map(|id| {
                                let cn = self.item_cn(id).to_string();
                                let tid = self.get_icon(ctx, id);
                                (id.clone(), cn, tid)
                            })
                            .collect();

                        self.card_frame().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    if let Some(lv) = n.level_gate {
                                        egui::Frame::none()
                                            .fill(self.pal.amber_soft)
                                            .rounding(egui::Rounding::same(6.0))
                                            .inner_margin(egui::Margin::symmetric(7.0, 2.0))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    egui::RichText::new(format!("LV {lv}"))
                                                        .size(11.5)
                                                        .strong()
                                                        .color(self.pal.amber_text),
                                                );
                                            });
                                    } else {
                                        egui::Frame::none()
                                            .fill(self.pal.pill_bg)
                                            .rounding(egui::Rounding::same(6.0))
                                            .inner_margin(egui::Margin::symmetric(7.0, 2.0))
                                            .show(ui, |ui| {
                                                ui.label(egui::RichText::new("无门控").size(11.0).color(self.pal.muted));
                                            });
                                    }
                                    ui.label(egui::RichText::new(&n.display_name).strong().size(13.5));
                                    ui.label(egui::RichText::new(format!("({})", n.id)).size(11.5).color(self.pal.muted));
                                    ui.label(egui::RichText::new(format!("· {} 项配方", n.items.len())).size(11.5).color(self.pal.muted));
                                });
                                ui.add_space(5.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                                    for (item_id, cn, tid) in &chip_data {
                                        let fr = egui::Frame::none()
                                            .fill(sub_bg)
                                            .stroke(egui::Stroke::new(1.0_f32, self.pal.border))
                                            .rounding(egui::Rounding::same(7.0))
                                            .inner_margin(egui::Margin::symmetric(6.0, 3.0))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 4.0;
                                                    if let Some(t) = tid {
                                                        ui.add(egui::Image::new((*t, egui::vec2(26.0, 26.0))));
                                                    }
                                                    ui.label(egui::RichText::new(cn).size(12.0));
                                                });
                                            });
                                        fr.response.on_hover_text(format!("{cn}\nID: {item_id}"));
                                    }
                                });
                            });
                        });
                        ui.add_space(6.0);
                    }
                });
        }
    }

    /// Redesigned Visual Drop Editor:
    /// TOP full-width bar = active target settings & drop list + Save
    /// LEFT icon grid = Blocks / Creatures (with real block & beastiary icons!)
    /// RIGHT icon grid = Item backpack picker (click or double-click to add)
    pub(crate) fn draw_drops_editor(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("可视化掉落编辑器");
            ui.add_space(10.0);
            if ui.add(self.pill_btn("方块 / 矿石 / 树木 (blocks*.xml)", self.drop_kind == DropKind::Block)).clicked() {
                self.drop_kind = DropKind::Block;
                self.drop_tgt_page = 0;
                self.reload_drops();
            }
            if ui.add(self.pill_btn("怪物 / 动物 (creatures*.xml)", self.drop_kind == DropKind::Creature)).clicked() {
                self.drop_kind = DropKind::Creature;
                self.drop_tgt_page = 0;
                self.reload_drops();
            }
            if ui.add(self.pill_btn("重新读取", false)).clicked() {
                self.reload_drops_mode(true);
            }
        });
        ui.add_space(6.0);

        // ---------- TOP: Current Target Drop Settings & Save Bar ----------
        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.drop_targets.is_empty() {
                ui.label("未读取到任何掉落目标，请先在顶部确认游戏目录。");
                return;
            }
            let idx = self.drop_selected.min(self.drop_targets.len() - 1);
            let kind = self.drop_targets[idx].kind;
            let raw_disp = self.drop_targets[idx].display_name.clone();
            let tname = self.drop_targets[idx].name.clone();
            let disp = if raw_disp == tname {
                let cn = self.item_cn(&tname).to_string();
                if !cn.is_empty() && cn != tname { cn } else { raw_disp }
            } else {
                raw_disp
            };
            let fname = self.drop_targets[idx].file_name.clone();
            let tgt_icon_path = self.drop_targets[idx].icon_path.clone();
            let tgt_tid = tgt_icon_path.as_deref().and_then(|p| self.get_path_icon(ctx, p));

            ui.horizontal_wrapped(|ui| {
                if let Some(tid) = tgt_tid {
                    ui.image((tid, egui::vec2(32.0, 32.0)));
                }
                ui.label(egui::RichText::new(format!("{disp} ({tname})")).strong().size(15.0));
                ui.label(egui::RichText::new(format!("· data/{fname}")).size(12.0).color(self.pal.muted));
                if kind == DropKind::Block {
                    ui.add_space(10.0);
                    ui.label("挖掘耗时 (extract，改 1 秒挖):");
                    ui.add(egui::TextEdit::singleline(&mut self.drop_targets[idx].extract).desired_width(64.0));
                }
                ui.add_space(12.0);
                if ui.add(self.primary_btn("保存当前掉落到 XML")).clicked() {
                    if let Some(ref gdir) = self.game_dir.clone() {
                        let tgt = self.drop_targets[idx].clone();
                        match save_drop_target(gdir, &tgt) {
                            Ok(()) => self.log(format!(
                                "已保存 {} ({}) 到 data/{}！",
                                tgt.display_name, tgt.name, tgt.file_name
                            )),
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
                if ui.add(self.pill_btn("清空此项掉落", false)).clicked() {
                    self.drop_targets[idx].items.clear();
                }
            });

            ui.add_space(6.0);
            let item_ids: Vec<String> = self.drop_targets[idx].items.iter().map(|d| d.item.clone()).collect();
            let textures: Vec<Option<egui::TextureId>> = item_ids.iter().map(|id| self.get_icon(ctx, id)).collect();
            let cn_names: Vec<String> = item_ids.iter().map(|id| self.item_cn(id).to_string()).collect();

            let mut remove_at: Option<usize> = None;
            let avail_w = ui.available_width();
            let chip_w = 228.0_f32;
            let gap_x = 6.0_f32;
            let per_row = ((avail_w - 14.0) / (chip_w + gap_x)).floor().max(1.0) as usize;

            egui::ScrollArea::both()
                .id_salt("drop_top_items_scroll")
                .max_height(112.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if self.drop_targets[idx].items.is_empty() {
                        ui.label(
                            egui::RichText::new("（当前无掉落——在下方右侧点击物品图标即可添加）")
                                .color(self.pal.muted),
                        );
                    } else {
                        let total_items = self.drop_targets[idx].items.len();
                        let row_starts: Vec<usize> = (0..total_items).step_by(per_row).collect();
                        for r0 in row_starts {
                            let r1 = (r0 + per_row).min(total_items);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap_x;
                                for i in r0..r1 {
                                    egui::Frame::none()
                                        .fill(self.pal.pill_bg)
                                        .stroke(egui::Stroke::new(1.0_f32, self.pal.border))
                                        .rounding(egui::Rounding::same(8.0))
                                        .inner_margin(egui::Margin::symmetric(6.0, 4.0))
                                        .show(ui, |ui| {
                                            ui.set_width(chip_w - 12.0);
                                            ui.set_max_width(chip_w - 12.0);
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                if let Some(tid) = textures[i] {
                                                    ui.image((tid, egui::vec2(22.0, 22.0)));
                                                }
                                                let short_nm: String = cn_names[i].chars().take(5).collect();
                                                let lbl_r = ui.add_sized(
                                                    [62.0, 20.0],
                                                    egui::Label::new(egui::RichText::new(short_nm).size(11.5)).truncate(),
                                                );
                                                lbl_r.on_hover_text(format!("{} ({})", cn_names[i], item_ids[i]));
                                                ui.label(egui::RichText::new("量").size(10.5).color(self.pal.muted));
                                                let mut cs = self.drop_targets[idx].items[i].count.to_string();
                                                if ui
                                                    .add_sized([34.0, 20.0], egui::TextEdit::singleline(&mut cs))
                                                    .changed()
                                                {
                                                    if let Ok(v) = cs.trim().parse::<u32>() {
                                                        self.drop_targets[idx].items[i].count = v.max(1);
                                                    }
                                                }
                                                ui.label(egui::RichText::new("%").size(10.5).color(self.pal.muted));
                                                let mut ps = self.drop_targets[idx].items[i].prob.to_string();
                                                if ui
                                                    .add_sized([32.0, 20.0], egui::TextEdit::singleline(&mut ps))
                                                    .changed()
                                                {
                                                    if let Ok(v) = ps.trim().parse::<u32>() {
                                                        self.drop_targets[idx].items[i].prob = v.clamp(1, 100);
                                                    }
                                                }
                                                if ui.add_sized([20.0, 20.0], egui::Button::new("×").small()).clicked() {
                                                    remove_at = Some(i);
                                                }
                                            });
                                        });
                                }
                            });
                            ui.add_space(4.0);
                        }
                    }
                });
            if let Some(ri) = remove_at {
                self.drop_targets[idx].items.remove(ri);
            }
        });

        ui.add_space(8.0);

        // ---------- BOTTOM: Dual Visual Icon Grids ----------
        ui.columns(2, |cols| {
            // LEFT GRID: Blocks / Creatures with real local icons!
            self.card_frame().show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                let kind_title = match self.drop_kind {
                    DropKind::Block => "左窗：点选方块 / 矿石 / 树木",
                    DropKind::Creature => "左窗：点选怪物 / 动物",
                };
                ui.label(egui::RichText::new(kind_title).strong());
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("筛选:");
                    if ui.add(egui::TextEdit::singleline(&mut self.drop_search).desired_width(140.0)).changed() {
                        self.drop_tgt_page = 0;
                    }
                    if ui.add(self.pill_btn("清空", false)).clicked() {
                        self.drop_search.clear();
                        self.drop_tgt_page = 0;
                    }
                    if ui.checkbox(&mut self.drop_show_subparts, "显示子部件").changed() {
                        self.drop_tgt_page = 0;
                    }
                    if ui.checkbox(&mut self.drop_only_with_items, "仅看有掉落").changed() {
                        self.drop_tgt_page = 0;
                    }
                });
                ui.add_space(4.0);

                let q = self.drop_search.trim().to_lowercase();
                let filtered: Vec<usize> = self
                    .drop_targets
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| {
                        if !self.drop_show_subparts && t.is_subpart {
                            return false;
                        }
                        if self.drop_only_with_items && t.items.is_empty() {
                            return false;
                        }
                        q.is_empty()
                            || t.name.to_lowercase().contains(&q)
                            || t.display_name.to_lowercase().contains(&q)
                            || t.parent_name.to_lowercase().contains(&q)
                            || t.file_name.to_lowercase().contains(&q)
                    })
                    .map(|(i, _)| i)
                    .collect();

                let per_page = 36usize;
                let total_pages = ((filtered.len() + per_page - 1) / per_page).max(1);
                if self.drop_tgt_page >= total_pages {
                    self.drop_tgt_page = total_pages - 1;
                }
                let start = self.drop_tgt_page * per_page;
                let page_indices: Vec<usize> = filtered.iter().skip(start).take(per_page).copied().collect();

                // Snapshot metadata to avoid borrow conflict with get_path_icon / get_icon
                let cards: Vec<(usize, String, String, String, String, Option<std::path::PathBuf>, Option<String>)> = page_indices
                    .iter()
                    .map(|&i| {
                        let t = &self.drop_targets[i];
                        let fallback_item = t.items.first().map(|d| d.item.clone());
                        (
                            i,
                            t.display_name.clone(),
                            t.name.clone(),
                            t.parent_name.clone(),
                            t.file_name.clone(),
                            t.icon_path.clone(),
                            fallback_item,
                        )
                    })
                    .collect();

                let mut pick: Option<usize> = None;
                let drop_tgt_h = (ui.available_height() - 48.0).max(160.0);
                let sa_drop_tgt = egui::ScrollArea::vertical()
                    .id_salt("drop_tgt_grid_scroll")
                    .max_height(drop_tgt_h)
                    .show(ui, |ui| {
                        let tile_w = 72.0_f32;
                        let gap_x = 4.0_f32;
                        let cols_n = ((ui.available_width() - 8.0) / (tile_w + gap_x)).floor().max(4.0) as usize;
                        for chunk in cards.chunks(cols_n) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap_x;
                                for (idx, disp, name, parent, fname, ipath, fallback_item) in chunk {
                                    let is_sel = self.drop_selected == *idx;
                                    let bg = if is_sel { self.pal.amber_soft } else { self.pal.pill_bg };
                                    let bd = if is_sel { self.pal.amber } else { self.pal.border };
                                    let tid = ipath
                                        .as_deref()
                                        .and_then(|p| self.get_path_icon(ctx, p))
                                        .or_else(|| fallback_item.as_deref().and_then(|id| self.get_icon(ctx, id)));
                                    let short: String = disp.chars().take(6).collect();
                                    let fr = egui::Frame::none()
                                        .fill(bg)
                                        .stroke(egui::Stroke::new(if is_sel { 1.5_f32 } else { 1.0_f32 }, bd))
                                        .rounding(egui::Rounding::same(6.0))
                                        .inner_margin(egui::Margin::same(3.0))
                                        .show(ui, |ui| {
                                            ui.set_min_size(egui::vec2(tile_w - 6.0, 62.0));
                                            ui.set_max_width(tile_w - 6.0);
                                            ui.vertical_centered(|ui| {
                                                if let Some(t) = tid {
                                                    ui.image((t, egui::vec2(44.0, 44.0)));
                                                } else {
                                                    ui.add_sized([44.0, 44.0], egui::Label::new(egui::RichText::new("?").size(22.0)));
                                                }
                                                ui.label(egui::RichText::new(short).size(10.0));
                                            });
                                        });
                                    let cr = ui.interact(
                                        fr.response.rect,
                                        ui.make_persistent_id(("drop_tgt_it", *idx)),
                                        egui::Sense::click(),
                                    );
                                    if cr.clicked() {
                                        pick = Some(*idx);
                                    }
                                    let tip = if parent.is_empty() {
                                        format!("{disp} ({name})\n{fname}")
                                    } else {
                                        format!("{disp} ({parent} -> {name})\n{fname}")
                                    };
                                    cr.on_hover_text(tip);
                                }
                            });
                            ui.add_space(4.0);
                        }
                    });
                self.reg_ref("@s_drop_tgt", "scroll", "掉落目标网格", sa_drop_tgt.inner_rect);
                if let Some(pi) = pick {
                    self.drop_selected = pi;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(self.pill_btn("◀ 上一页", false)).clicked() && self.drop_tgt_page > 0 {
                        self.drop_tgt_page -= 1;
                    }
                    ui.label(format!("第 {}/{} 页（共 {} 项）", self.drop_tgt_page + 1, total_pages, filtered.len()));
                    if ui.add(self.pill_btn("下一页 ▶", false)).clicked() && self.drop_tgt_page + 1 < total_pages {
                        self.drop_tgt_page += 1;
                    }
                });
            });

            // RIGHT GRID: Reusable visual icon backpack picker
            self.card_frame().show(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("右窗：点选掉落物品图标（双击直接添加）").strong());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("搜索:");
                    if ui.add(egui::TextEdit::singleline(&mut self.drop_bp_search).desired_width(180.0)).changed() {
                        self.drop_bp_page = 0;
                    }
                    if ui.add(self.pill_btn("清空", false)).clicked() {
                        self.drop_bp_search.clear();
                        self.drop_bp_page = 0;
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for &(ck, cl) in CATEGORIES {
                        if ui.add(self.pill_btn(cl, self.drop_bp_cat == ck)).clicked() {
                            self.drop_bp_cat = ck;
                            self.drop_bp_page = 0;
                        }
                    }
                });
                ui.add_space(4.0);

                let q = self.drop_bp_search.trim().to_lowercase();
                let filtered: Vec<String> = self
                    .catalog
                    .iter()
                    .filter(|it| {
                        (self.drop_bp_cat == "all" || it.category == self.drop_bp_cat)
                            && (q.is_empty()
                                || it.item_id.to_lowercase().contains(&q)
                                || it.cn_name.to_lowercase().contains(&q))
                    })
                    .map(|it| it.item_id.clone())
                    .collect();

                let per_page = 36usize;
                let total_pages = ((filtered.len() + per_page - 1) / per_page).max(1);
                if self.drop_bp_page >= total_pages {
                    self.drop_bp_page = total_pages - 1;
                }
                let start = self.drop_bp_page * per_page;
                let page_ids: Vec<String> = filtered.iter().skip(start).take(per_page).cloned().collect();

                let mut clicked_id: Option<String> = None;
                let mut dbl_id: Option<String> = None;

                let drop_bp_h = (ui.available_height() - 86.0).max(160.0);
                let sa_drop_bp = egui::ScrollArea::vertical()
                    .id_salt("drop_bp_grid_scroll")
                    .max_height(drop_bp_h)
                    .show(ui, |ui| {
                        let tile_w = 70.0_f32;
                        let gap_x = 4.0_f32;
                        let cols_n = ((ui.available_width() - 8.0) / (tile_w + gap_x)).floor().max(4.0) as usize;
                        for chunk in page_ids.chunks(cols_n) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap_x;
                                for id in chunk {
                                    let is_sel = self.drop_bp_selected.as_deref() == Some(id.as_str());
                                    let bg = if is_sel { self.pal.amber_soft } else { self.pal.pill_bg };
                                    let bd = if is_sel { self.pal.amber } else { self.pal.border };
                                    let tid = self.get_icon(ctx, id);
                                    let cn = self.item_cn(id).to_string();
                                    let short: String = cn.chars().take(5).collect();
                                    let fr = egui::Frame::none()
                                        .fill(bg)
                                        .stroke(egui::Stroke::new(if is_sel { 1.5_f32 } else { 1.0_f32 }, bd))
                                        .rounding(egui::Rounding::same(6.0))
                                        .inner_margin(egui::Margin::same(3.0))
                                        .show(ui, |ui| {
                                            ui.set_min_size(egui::vec2(tile_w - 6.0, 62.0));
                                            ui.set_max_width(tile_w - 6.0);
                                            ui.vertical_centered(|ui| {
                                                if let Some(t) = tid {
                                                    ui.image((t, egui::vec2(44.0, 44.0)));
                                                } else {
                                                    ui.add_sized([44.0, 44.0], egui::Label::new(egui::RichText::new("?").size(22.0)));
                                                }
                                                ui.label(egui::RichText::new(short).size(10.5));
                                            });
                                        });
                                    let click_r = ui.interact(
                                        fr.response.rect,
                                        ui.make_persistent_id(("drop_bp_it", id)),
                                        egui::Sense::click(),
                                    );
                                    if click_r.double_clicked() {
                                        dbl_id = Some(id.clone());
                                    } else if click_r.clicked() {
                                        clicked_id = Some(id.clone());
                                    }
                                    click_r.on_hover_text(format!("{cn} ({id})"));
                                }
                            });
                            ui.add_space(4.0);
                        }
                    });
                self.reg_ref("@s_drop_bp", "scroll", "掉落物品背包", sa_drop_bp.inner_rect);

                if let Some(id) = clicked_id {
                    self.drop_bp_selected = Some(id);
                }
                if let Some(id) = dbl_id {
                    self.drop_bp_selected = Some(id.clone());
                    self.add_item_to_current_drop(&id);
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(self.pill_btn("◀ 上一页", false)).clicked() && self.drop_bp_page > 0 {
                        self.drop_bp_page -= 1;
                    }
                    ui.label(format!("第 {}/{} 页（共 {} 件）", self.drop_bp_page + 1, total_pages, filtered.len()));
                    if ui.add(self.pill_btn("下一页 ▶", false)).clicked() && self.drop_bp_page + 1 < total_pages {
                        self.drop_bp_page += 1;
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("数量:");
                    ui.add(egui::TextEdit::singleline(&mut self.drop_add_qty).desired_width(50.0));
                    ui.label("概率%:");
                    ui.add(egui::TextEdit::singleline(&mut self.drop_add_prob).desired_width(50.0));
                    if ui.add(self.primary_btn("添加到当前掉落")).clicked() {
                        if let Some(id) = self.drop_bp_selected.clone() {
                            self.add_item_to_current_drop(&id);
                        }
                    }
                });
            });
        });
    }

    fn add_item_to_current_drop(&mut self, item_id: &str) {
        if self.drop_targets.is_empty() {
            return;
        }
        let idx = self.drop_selected.min(self.drop_targets.len() - 1);
        let cnt = self.drop_add_qty.trim().parse::<u32>().unwrap_or(1).max(1);
        let prb = self.drop_add_prob.trim().parse::<u32>().unwrap_or(100).clamp(1, 100);
        if let Some(existing) = self.drop_targets[idx]
            .items
            .iter_mut()
            .find(|d| d.item == item_id)
        {
            existing.count = cnt;
            existing.prob = prb;
            self.log(format!("已更新掉落：{} ×{cnt} ({prb}%)", self.item_cn(item_id)));
        } else {
            self.drop_targets[idx].items.push(DropItem {
                item: item_id.to_string(),
                count: cnt,
                prob: prb,
            });
            self.log(format!("已添加掉落：{} ×{cnt} ({prb}%)", self.item_cn(item_id)));
        }
    }

    /// Beginner-friendly All-XML Browser (162+ top-level + 150+ Components) + Components + Lua editor.
    pub(crate) fn draw_extras_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("全能 XML / 组件与脚本");
            ui.add_space(10.0);
            if ui
                .add(self.pill_btn(
                    &format!("全部 XML 浏览器 ({})", self.xml_files.len()),
                    self.extra_tab == 0,
                ))
                .clicked()
            {
                self.extra_tab = 0;
                if self.xml_files.is_empty() {
                    self.reload_xml_browser();
                }
            }
            if ui
                .add(self.pill_btn(
                    &format!("高级组件 ({})", self.comp_files.len()),
                    self.extra_tab == 1,
                ))
                .clicked()
            {
                self.extra_tab = 1;
            }
            if ui
                .add(self.pill_btn(
                    &format!("Lua 脚本 ({})", self.lua_files.len()),
                    self.extra_tab == 2,
                ))
                .clicked()
            {
                self.extra_tab = 2;
            }
            if ui.add(self.pill_btn("刷新列表", false)).clicked() {
                self.reload_extras();
            }
        });
        ui.add_space(4.0);

        match self.extra_tab {
            0 => self.draw_xml_browser_tab(ui, ctx),
            1 => self.draw_components_tab(ui),
            _ => self.draw_lua_tab(ui),
        }
    }

    fn draw_xml_browser_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Lazy load on first visit
        if self.xml_files.is_empty() && self.game_dir.is_some() {
            self.reload_xml_browser();
        }

        // Beginner step bar + Undo/Redo/Save/Backup toolbar
        let dirty_mark = if self.xml_dirty { " ● 未保存" } else { "" };
        let cur_rel = self
            .xml_doc
            .as_ref()
            .map(|d| d.rel_path.clone())
            .unwrap_or_default();

        // Handle Ctrl+Z / Ctrl+Y shortcuts while on this tab
        let (do_undo_key, do_redo_key) = ui.input(|i| {
            let ctrl = i.modifiers.ctrl || i.modifiers.command;
            let z = ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::Z);
            let y = ctrl && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z)));
            (z, y)
        });

        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new("小白三步改：① 左栏按中文用途选文件  →  ② 中栏点条目  →  ③ 右栏直接改数字，点「保存并校验」")
                        .size(11.5)
                        .color(self.pal.muted),
                );
                if !dirty_mark.is_empty() {
                    ui.label(
                        egui::RichText::new(dirty_mark)
                            .size(12.0)
                            .strong()
                            .color(self.pal.amber),
                    );
                }
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let can_undo = !self.xml_undo_stack.is_empty();
                let can_redo = !self.xml_redo_stack.is_empty();
                let clicked_undo = ui
                    .add_enabled(can_undo, self.pill_btn(&format!("撤销 ({})", self.xml_undo_stack.len()), false))
                    .clicked();
                let clicked_redo = ui
                    .add_enabled(can_redo, self.pill_btn(&format!("重做 ({})", self.xml_redo_stack.len()), false))
                    .clicked();

                if (clicked_undo || do_undo_key) && can_undo {
                    if let Some(prev_raw) = self.xml_undo_stack.pop() {
                        if let Some(ref d) = self.xml_doc {
                            self.xml_redo_stack.push(d.raw.clone());
                        }
                        if !cur_rel.is_empty() {
                            self.reparse_xml_raw(&cur_rel, prev_raw);
                            self.xml_dirty = true;
                            self.log("已撤销上一步 XML 修改（记得点「保存并校验」写入磁盘）。");
                        }
                    }
                }
                if (clicked_redo || do_redo_key) && can_redo {
                    if let Some(next_raw) = self.xml_redo_stack.pop() {
                        if let Some(ref d) = self.xml_doc {
                            self.xml_undo_stack.push(d.raw.clone());
                        }
                        if !cur_rel.is_empty() {
                            self.reparse_xml_raw(&cur_rel, next_raw);
                            self.xml_dirty = true;
                            self.log("已重做 XML 修改。");
                        }
                    }
                }

                if ui.add_enabled(!cur_rel.is_empty(), self.primary_btn("保存并校验")).clicked() {
                    if let (Some(ref gdir), Some(ref doc)) = (self.game_dir.clone(), self.xml_doc.clone()) {
                        match save_xml_with_backup_verify(gdir, &doc.rel_path, &doc.raw) {
                            Ok(msg) => {
                                self.xml_dirty = false;
                                self.log(format!("data/{}：{msg}", doc.rel_path));
                            }
                            Err(e) => self.log(format!("[保存校验失败] {e}")),
                        }
                    }
                }

                if ui.add_enabled(!cur_rel.is_empty(), self.pill_btn("历史备份还原", false)).clicked() {
                    self.xml_backups = list_xml_backups(&cur_rel);
                    self.xml_backup_modal = true;
                }

                if ui.checkbox(&mut self.xml_include_subdirs, "含子目录 (Components 等)").changed() {
                    self.reload_xml_browser();
                }
                ui.checkbox(&mut self.xml_show_cn_labels, "中文标签");
                ui.checkbox(&mut self.xml_only_common, "隐藏动画/音效/内部代号");
            });
        });

        // Backup restore modal
        if self.xml_backup_modal {
            let mut open = self.xml_backup_modal;
            let mut restore_path: Option<std::path::PathBuf> = None;
            egui::Window::new(format!("历史备份还原 · {cur_rel}"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(420.0)
                .show(ui.ctx(), |ui| {
                    ui.label(
                        egui::RichText::new("备份保存在 %APPDATA%/CTW-ZHRust/_xml_backup/，不会弄乱游戏目录。")
                            .size(11.5)
                            .color(self.pal.muted),
                    );
                    ui.add_space(6.0);
                    if self.xml_backups.is_empty() {
                        ui.label("暂无该文件的历史时间戳备份（保存一次后自动生成；整份原版仍在 data_backup_orig/）。");
                    } else {
                        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                            for b in &self.xml_backups {
                                ui.horizontal(|ui| {
                                    ui.label(format!("{}  ({:.1} KB)", b.label, b.size_bytes as f64 / 1024.0));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.add(self.primary_btn("还原此份")).clicked() {
                                            restore_path = Some(b.path.clone());
                                        }
                                    });
                                });
                            }
                        });
                    }
                });
            self.xml_backup_modal = open;
            if let Some(bp) = restore_path {
                if let Some(ref gdir) = self.game_dir.clone() {
                    match restore_xml_from_backup(gdir, &cur_rel, &bp) {
                        Ok(raw) => {
                            self.reparse_xml_raw(&cur_rel, raw);
                            self.xml_dirty = false;
                            self.xml_undo_stack.clear();
                            self.xml_redo_stack.clear();
                            self.xml_backup_modal = false;
                            self.log(format!("已从历史备份还原 data/{cur_rel}！"));
                        }
                        Err(e) => self.log(format!("[还原失败] {e}")),
                    }
                }
            }
        }

        ui.add_space(6.0);

        let total_w = ui.available_width();
        let col1_w = (total_w * 0.21).clamp(192.0, 224.0);
        let col2_w = (total_w * 0.215).clamp(196.0, 238.0);
        let col3_w = (total_w - col1_w - col2_w - 16.0).max(360.0);
        let pane_h = (ui.available_height() - 6.0).max(360.0);
        let inner_h = (pane_h - 24.0).max(330.0);

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            // Pane 1: XML files with Chinese purpose labels (strict left-aligned, full height)
            ui.allocate_ui_with_layout(
                egui::vec2(col1_w, pane_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.card_frame().show(ui, |ui| {
                        ui.set_width(col1_w - 24.0);
                        ui.set_min_height(inner_h);
                        ui.set_max_height(inner_h);
                        ui.label(egui::RichText::new("① XML 文件（中文用途）").strong().size(12.5));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.xml_file_search)
                                    .hint_text("搜中文/文件名...")
                                    .desired_width((col1_w - 76.0).max(90.0)),
                            );
                            if ui.small_button("清").clicked() {
                                self.xml_file_search.clear();
                            }
                        });
                        ui.add_space(4.0);
                        let q = self.xml_file_search.trim().to_lowercase();
                        let list: Vec<(usize, String, String, u64)> = self
                            .xml_files
                            .iter()
                            .enumerate()
                            .filter(|(_, f)| {
                                q.is_empty()
                                    || f.rel_path.to_lowercase().contains(&q)
                                    || f.cn_label.to_lowercase().contains(&q)
                            })
                            .map(|(i, f)| (i, f.rel_path.clone(), f.cn_label.clone(), f.size_kb))
                            .collect();
                        let mut pick: Option<usize> = None;
                        let scroll_h = (inner_h - 76.0).max(160.0);
                        let sa_files_out = egui::ScrollArea::vertical()
                            .id_salt("xml_file_list")
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (i, rp, cn, kb) in &list {
                                    let active = self.xml_selected_file == *i;
                                    let fill = if active { self.pal.amber_soft } else { egui::Color32::TRANSPARENT };
                                    let fg = if active { self.pal.amber_text } else { self.pal.ink };
                                    let resp = egui::Frame::none()
                                        .fill(fill)
                                        .rounding(egui::Rounding::same(6.0))
                                        .inner_margin(egui::Margin::symmetric(6.0, 3.5))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing.y = 1.0;
                                                ui.add(
                                                    egui::Label::new(egui::RichText::new(rp).size(11.5).strong().color(fg))
                                                        .truncate(),
                                                );
                                                if self.xml_show_cn_labels {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(format!("{cn} · {kb}KB"))
                                                                .size(10.0)
                                                                .color(self.pal.muted),
                                                        )
                                                        .truncate(),
                                                    );
                                                }
                                            });
                                        })
                                        .response
                                        .interact(egui::Sense::click());
                                    if resp.clicked() {
                                        pick = Some(*i);
                                    }
                                    resp.on_hover_text(format!("{rp}\n{cn} · {kb}KB"));
                                    ui.add_space(1.5);
                                }
                            });
                        self.reg_ref("@s_xml_files", "scroll", "XML文件列表", sa_files_out.inner_rect);
                        ui.label(egui::RichText::new(format!("共 {} 个文件", list.len())).size(10.5).color(self.pal.muted));
                        if let Some(i) = pick {
                            self.xml_selected_file = i;
                            self.xml_entry_search.clear();
                            self.load_selected_xml_doc();
                        }
                    });
                },
            );

            // Pane 2: Entries inside selected XML (strict left-aligned, full height)
            ui.allocate_ui_with_layout(
                egui::vec2(col2_w, pane_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.card_frame().show(ui, |ui| {
                        ui.set_width(col2_w - 24.0);
                        ui.set_min_height(inner_h);
                        ui.set_max_height(inner_h);
                        ui.label(egui::RichText::new("② 选择条目（中文名）").strong().size(12.5));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.xml_entry_search)
                                    .hint_text("搜中文/ID...")
                                    .desired_width((col2_w - 76.0).max(76.0)),
                            );
                            if ui.small_button("清").clicked() {
                                self.xml_entry_search.clear();
                            }
                        });
                        ui.add_space(4.0);
                        let q = self.xml_entry_search.trim().to_lowercase();
                        let entries_snap: Vec<(usize, String, String, String, Option<std::path::PathBuf>)> = self
                            .xml_doc
                            .as_ref()
                            .map(|d| {
                                d.entries
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, e)| {
                                        q.is_empty()
                                            || e.name_attr.to_lowercase().contains(&q)
                                            || e.cn_name.to_lowercase().contains(&q)
                                            || e.tag.to_lowercase().contains(&q)
                                    })
                                    .map(|(i, e)| {
                                        let id = if e.name_attr.is_empty() { e.tag.as_str() } else { e.name_attr.as_str() };
                                        let icon = self.resolve_xml_entry_icon(id, &e.attrs);
                                        (i, e.tag.clone(), e.name_attr.clone(), e.cn_name.clone(), icon)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let mut pick_ent: Option<usize> = None;
                        let scroll_h = (inner_h - 76.0).max(160.0);
                        let sa_ent_out = egui::ScrollArea::vertical()
                            .id_salt("xml_entry_list")
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if entries_snap.is_empty() {
                                    ui.label(egui::RichText::new("未解析到条目，可切「高级组件」。").size(11.0).color(self.pal.muted));
                                }
                                for (i, tg, nm, cn, icon_path_opt) in &entries_snap {
                                    let active = self.xml_selected_entry == *i;
                                    let fill = if active { self.pal.amber_soft } else { egui::Color32::TRANSPARENT };
                                    let fg = if active { self.pal.amber_text } else { self.pal.ink };
                                    let id_show = if nm.is_empty() { tg.as_str() } else { nm.as_str() };
                                    let line1 = if self.xml_show_cn_labels && !cn.is_empty() {
                                        cn.as_str()
                                    } else {
                                        id_show
                                    };
                                    let line2 = if self.xml_show_cn_labels && !cn.is_empty() {
                                        format!("{id_show} · {}", tag_cn(tg))
                                    } else if self.xml_show_cn_labels {
                                        tag_cn(tg).to_string()
                                    } else {
                                        tg.clone()
                                    };
                                    let tex_opt = icon_path_opt
                                        .as_deref()
                                        .and_then(|p| self.get_path_icon(ctx, p));
                                    let badge_ch: String = tag_cn(tg).chars().next().unwrap_or('项').to_string();
                                    let resp = egui::Frame::none()
                                        .fill(fill)
                                        .rounding(egui::Rounding::same(6.0))
                                        .inner_margin(egui::Margin::symmetric(6.0, 3.5))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 7.0;
                                                egui::Frame::none()
                                                    .fill(self.pal.slot_bg)
                                                    .rounding(egui::Rounding::same(6.0))
                                                    .inner_margin(egui::Margin::same(2.0))
                                                    .show(ui, |ui| {
                                                        if let Some(tid) = tex_opt {
                                                            ui.add(egui::Image::new((tid, egui::vec2(28.0, 28.0))));
                                                        } else {
                                                            ui.allocate_ui_with_layout(
                                                                egui::vec2(28.0, 28.0),
                                                                egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                                                                |ui| {
                                                                    ui.label(
                                                                        egui::RichText::new(&badge_ch)
                                                                            .size(12.5)
                                                                            .strong()
                                                                            .color(self.pal.muted),
                                                                    );
                                                                },
                                                            );
                                                        }
                                                    });
                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 1.0;
                                                    ui.add(
                                                        egui::Label::new(egui::RichText::new(line1).size(11.5).strong().color(fg))
                                                            .truncate(),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(egui::RichText::new(&line2).size(10.0).color(self.pal.muted))
                                                            .truncate(),
                                                    );
                                                });
                                            });
                                        })
                                        .response
                                        .interact(egui::Sense::click());
                                    if resp.clicked() {
                                        pick_ent = Some(*i);
                                    }
                                    resp.on_hover_text(format!("{line1}\n{line2}"));
                                    ui.add_space(1.5);
                                }
                            });
                        self.reg_ref("@s_xml_entries", "scroll", "XML条目列表", sa_ent_out.inner_rect);
                        ui.label(egui::RichText::new(format!("共 {} 条目", entries_snap.len())).size(10.5).color(self.pal.muted));
                        if let Some(i) = pick_ent {
                            self.xml_selected_entry = i;
                            self.xml_selected_attr = 0;
                        }
                    });
                },
            );

            // Pane 3: Visual attribute editor (zero clipping! fixed param/val cols + wrapping desc col)
            ui.allocate_ui_with_layout(
                egui::vec2(col3_w, pane_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.card_frame().show(ui, |ui| {
                        let content_w = col3_w - 24.0;
                        ui.set_width(content_w);
                        ui.set_min_height(inner_h);
                        ui.set_max_height(inner_h);
                        let doc_opt = self.xml_doc.clone();
                        let Some(doc) = doc_opt else {
                            ui.label("请先在左边选择一个 XML 文件。");
                            return;
                        };
                        if doc.entries.is_empty() {
                            ui.label(format!("data/{} 中暂无标准二级条目（说明注释 {} 条 / 停用旧配置 {} 条）。", doc.rel_path, doc.comment_count, doc.disabled_comment_count));
                            return;
                        }
                        let eidx = self.xml_selected_entry.min(doc.entries.len() - 1);
                        let ent = &doc.entries[eidx];
                        let id_disp = if ent.name_attr.is_empty() { ent.tag.as_str() } else { ent.name_attr.as_str() };
                        let title = if !ent.cn_name.is_empty() {
                            format!("{}  ({} · {})", ent.cn_name, id_disp, tag_cn(&ent.tag))
                        } else {
                            format!("{id_disp}  ({})", tag_cn(&ent.tag))
                        };
                        let hdr_icon = self
                            .resolve_xml_entry_icon(id_disp, &ent.attrs)
                            .and_then(|p| self.get_path_icon(ctx, &p));
                        let hdr_badge: String = tag_cn(&ent.tag).chars().next().unwrap_or('项').to_string();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            egui::Frame::none()
                                .fill(self.pal.slot_bg)
                                .rounding(egui::Rounding::same(8.0))
                                .inner_margin(egui::Margin::same(3.0))
                                .show(ui, |ui| {
                                    if let Some(tid) = hdr_icon {
                                        ui.add(egui::Image::new((tid, egui::vec2(38.0, 38.0))));
                                    } else {
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(38.0, 38.0),
                                            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                                            |ui| {
                                                ui.label(
                                                    egui::RichText::new(&hdr_badge)
                                                        .size(16.0)
                                                        .strong()
                                                        .color(self.pal.muted),
                                                );
                                            },
                                        );
                                    }
                                });
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(egui::RichText::new(title).strong().size(14.0));
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "来源：{}  |  说明注释 {} 条（已过滤旧配置 {} 条）",
                                            ent.cn_source, doc.comment_count, doc.disabled_comment_count
                                        ))
                                        .size(10.5)
                                        .color(self.pal.muted),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                        if !ent.comment_above.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!("原文注释：{}", ent.comment_above))
                                        .size(11.0)
                                        .color(self.pal.amber_text),
                                )
                                .wrap(),
                            );
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("过滤参数:");
                            ui.add(egui::TextEdit::singleline(&mut self.xml_attr_search).desired_width(140.0));
                            if ui.small_button("清").clicked() {
                                self.xml_attr_search.clear();
                            }
                        });
                        ui.add_space(4.0);

                        let aq = self.xml_attr_search.trim().to_lowercase();
                        let visible_attrs: Vec<usize> = ent
                            .attrs
                            .iter()
                            .enumerate()
                            .filter(|(idx, a)| {
                                // Hide duplicate `param · name` key rows when the paired `value` row already displays the key + Chinese label
                                let is_paired_name = self.xml_show_cn_labels
                                    && a.attr_name == "name"
                                    && ent
                                        .attrs
                                        .get(*idx + 1)
                                        .map(|next| {
                                            next.node_tag == a.node_tag
                                                && next.attr_name == "value"
                                                && !next.param_key.is_empty()
                                                && next.param_key == a.value
                                        })
                                        .unwrap_or(false);
                                !is_paired_name
                                    && (!self.xml_only_common
                                        || !is_tech_or_media_param(
                                            &a.node_tag,
                                            &a.attr_name,
                                            &a.param_key,
                                        ))
                                    && (aq.is_empty()
                                        || a.attr_name.to_lowercase().contains(&aq)
                                        || a.param_key.to_lowercase().contains(&aq)
                                        || a.node_tag.to_lowercase().contains(&aq)
                                        || a.cn_label.to_lowercase().contains(&aq)
                                        || a.value.to_lowercase().contains(&aq)
                                        || a.desc.to_lowercase().contains(&aq))
                            })
                            .map(|(i, _)| i)
                            .collect();

                        let mut pending_edit: Option<(usize, usize, String)> = None;
                        let mut live_props_text: Option<String> = None;
                        let mut live_drops_text: Option<String> = None;

                        // Explicit column widths so description NEVER gets clipped and header aligns 1:1 with rows!
                        let p_col_w = (content_w * 0.29).clamp(138.0, 185.0);
                        let v_col_w = 140.0_f32;
                        let d_col_w = (content_w - p_col_w - v_col_w - 30.0).max(110.0);

                        // Header bar (strict fixed pixel widths so columns align 1:1 with data rows!)
                        egui::Frame::none()
                            .inner_margin(egui::Margin::symmetric(4.0, 2.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(p_col_w - 4.0, 18.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.set_min_width(p_col_w - 4.0);
                                            ui.label(egui::RichText::new("参数").strong().size(11.5));
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(v_col_w, 18.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.set_min_width(v_col_w);
                                            ui.label(egui::RichText::new("值").strong().size(11.5));
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(d_col_w - 6.0, 18.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.set_min_width(d_col_w - 6.0);
                                            ui.label(egui::RichText::new("新手说明").strong().size(11.5));
                                        },
                                    );
                                });
                            });
                        ui.separator();

                        let list_h = (inner_h - 195.0).max(140.0);
                        let sa_xml_out = egui::ScrollArea::vertical()
                            .id_salt("xml_attr_scroll")
                            .max_height(list_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (row_i, aidx) in visible_attrs.iter().enumerate() {
                                    let a = &ent.attrs[*aidx];
                                    if a.attr_name == "properties" {
                                        live_props_text = Some(a.value.clone());
                                    }
                                    if a.node_tag == "resources" || a.attr_name == "resources" {
                                        live_drops_text = Some(a.value.clone());
                                    }
                                    let sel = self.xml_selected_attr == *aidx;
                                    let row_bg = if sel {
                                        self.pal.amber_soft
                                    } else if row_i % 2 == 1 {
                                        if self.pal.is_dark {
                                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 7)
                                        } else {
                                            egui::Color32::from_rgba_unmultiplied(61, 44, 30, 6)
                                        }
                                    } else {
                                        egui::Color32::TRANSPARENT
                                    };
                                    let key_txt = if self.xml_show_cn_labels {
                                        if !a.param_key.is_empty() {
                                            if a.cn_label != "参数值" {
                                                format!("{}（{}）", a.cn_label, a.param_key)
                                            } else {
                                                a.param_key.clone()
                                            }
                                        } else if a.node_tag != ent.tag {
                                            if a.attr_name == "value" {
                                                format!("{}（{}）", a.node_tag, a.cn_label)
                                            } else {
                                                format!("{} · {}（{}）", a.node_tag, a.attr_name, a.cn_label)
                                            }
                                        } else {
                                            format!("{}（{}）", a.attr_name, a.cn_label)
                                        }
                                    } else if !a.param_key.is_empty() {
                                        a.param_key.clone()
                                    } else if a.node_tag != ent.tag {
                                        format!("{} · {}", a.node_tag, a.attr_name)
                                    } else {
                                        a.attr_name.clone()
                                    };
                                    let row_h = if !a.param_key.is_empty() && self.xml_show_cn_labels {
                                        30.0
                                    } else {
                                        22.0
                                    };

                                    egui::Frame::none()
                                        .fill(row_bg)
                                        .rounding(egui::Rounding::same(4.0))
                                        .inner_margin(egui::Margin::symmetric(4.0, 2.5))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                let kresp = ui
                                                    .allocate_ui_with_layout(
                                                        egui::vec2(p_col_w - 4.0, row_h),
                                                        egui::Layout::left_to_right(egui::Align::Center),
                                                        |ui| {
                                                            ui.set_min_width(p_col_w - 4.0);
                                                            ui.set_max_width(p_col_w - 4.0);
                                                            if !a.param_key.is_empty() && self.xml_show_cn_labels {
                                                                ui.vertical(|ui| {
                                                                    ui.spacing_mut().item_spacing.y = 0.0;
                                                                    let title_lbl = if a.cn_label != "参数值" {
                                                                        a.cn_label.as_str()
                                                                    } else {
                                                                        a.param_key.as_str()
                                                                    };
                                                                    let r1 = ui.add(
                                                                        egui::Label::new(
                                                                            egui::RichText::new(title_lbl)
                                                                                .size(11.5)
                                                                                .strong()
                                                                                .color(if sel { self.pal.amber_text } else { self.pal.ink }),
                                                                        )
                                                                        .truncate(),
                                                                    );
                                                                    let r2 = ui.add(
                                                                        egui::Label::new(
                                                                            egui::RichText::new(&a.param_key)
                                                                                .size(9.5)
                                                                                .color(self.pal.muted),
                                                                        )
                                                                        .truncate(),
                                                                    );
                                                                    r1.union(r2)
                                                                })
                                                                .inner
                                                            } else {
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        egui::RichText::new(&key_txt)
                                                                            .size(11.0)
                                                                            .color(if sel { self.pal.amber_text } else { self.pal.ink }),
                                                                    )
                                                                    .truncate(),
                                                                )
                                                            }
                                                        },
                                                    )
                                                    .inner
                                                    .interact(egui::Sense::click());
                                                if kresp.clicked() {
                                                    self.xml_selected_attr = *aidx;
                                                }
                                                kresp.on_hover_text(&key_txt);

                                                let mut buf = a.value.clone();
                                                let te = ui.add_sized(
                                                    [v_col_w, 22.0],
                                                    egui::TextEdit::singleline(&mut buf),
                                                );
                                                if te.gained_focus() {
                                                    self.xml_selected_attr = *aidx;
                                                }
                                                if te.changed() && buf != a.value {
                                                    pending_edit = Some((a.val_start, a.val_end, buf));
                                                }

                                                let dresp = ui
                                                    .allocate_ui_with_layout(
                                                        egui::vec2(d_col_w - 6.0, row_h),
                                                        egui::Layout::left_to_right(egui::Align::Center),
                                                        |ui| {
                                                            ui.set_min_width(d_col_w - 6.0);
                                                            ui.set_max_width(d_col_w - 6.0);
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(&a.desc)
                                                                        .size(10.5)
                                                                        .color(self.pal.muted),
                                                                )
                                                                .wrap(),
                                                            )
                                                        },
                                                    )
                                                    .inner
                                                    .interact(egui::Sense::click());
                                                if dresp.clicked() {
                                                    self.xml_selected_attr = *aidx;
                                                }
                                                dresp.on_hover_text(&a.desc);
                                            });
                                        });
                                }
                            });
                        self.reg_ref("@s_xml_attrs", "scroll", "XML属性列表", sa_xml_out.inner_rect);

                        if let Some((vs, ve, nv)) = pending_edit {
                            match replace_attr_in_place(&doc.raw, vs, ve, &nv) {
                                Ok(new_raw) => {
                                    self.xml_undo_stack.push(doc.raw.clone());
                                    if self.xml_undo_stack.len() > 200 {
                                        self.xml_undo_stack.remove(0);
                                    }
                                    self.xml_redo_stack.clear();
                                    let rel = doc.rel_path.clone();
                                    let saved_ent = self.xml_selected_entry;
                                    let saved_attr = self.xml_selected_attr;
                                    self.reparse_xml_raw(&rel, new_raw);
                                    self.xml_selected_entry = saved_ent;
                                    self.xml_selected_attr = saved_attr;
                                    self.xml_dirty = true;
                                }
                                Err(e) => self.log(format!("[替换失败] {e}")),
                            }
                        }

                        // Live drops CN breakdown inside @p9 if present
                        if let Some(dtxt) = live_drops_text {
                            let pairs = translate_drops_cn(&dtxt, &self.catalog);
                            if !pairs.is_empty() {
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new("掉落串中文翻译（resources）：").strong().size(11.0));
                                egui::ScrollArea::vertical()
                                    .id_salt("xml_drops_cn_scroll")
                                    .max_height(56.0)
                                    .show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = egui::vec2(5.0, 3.0);
                                            for (tok, dsc) in pairs {
                                                egui::Frame::none()
                                                    .fill(self.pal.amber_soft)
                                                    .rounding(egui::Rounding::same(5.0))
                                                    .inner_margin(egui::Margin::symmetric(5.0, 2.0))
                                                    .show(ui, |ui| {
                                                        ui.label(
                                                            egui::RichText::new(format!("{tok} → {dsc}"))
                                                                .size(10.5)
                                                                .color(self.pal.amber_text),
                                                        );
                                                    });
                                            }
                                        });
                                    });
                            }
                        }

                        // Live properties CN breakdown inside @p9 if present
                        if let Some(ptxt) = live_props_text {
                            let pairs = translate_properties_cn(&ptxt);
                            if !pairs.is_empty() {
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new("properties 逐项中文解释：").strong().size(11.0));
                                let cell_w = ((content_w - 22.0) * 0.5).max(160.0);
                                egui::ScrollArea::vertical()
                                    .id_salt("xml_props_cn_scroll")
                                    .max_height(72.0)
                                    .show(ui, |ui| {
                                        egui::Grid::new("xml_props_cn_grid")
                                            .num_columns(2)
                                            .spacing([6.0, 3.0])
                                            .show(ui, |ui| {
                                                for (idx, (tok, dsc)) in pairs.iter().enumerate() {
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(cell_w, 0.0),
                                                        egui::Layout::left_to_right(egui::Align::Center),
                                                        |ui| {
                                                            egui::Frame::none()
                                                                .fill(self.pal.pill_bg)
                                                                .rounding(egui::Rounding::same(5.0))
                                                                .inner_margin(egui::Margin::symmetric(6.0, 2.5))
                                                                .show(ui, |ui| {
                                                                    ui.set_max_width(cell_w - 12.0);
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            egui::RichText::new(format!("{tok}：{dsc}"))
                                                                                .size(10.5)
                                                                                .color(self.pal.pill_fg),
                                                                        )
                                                                        .wrap(),
                                                                    );
                                                                });
                                                        },
                                                    );
                                                    if idx % 2 == 1 {
                                                        ui.end_row();
                                                    }
                                                }
                                            });
                                    });
                            }
                        }

                        // Bottom full explanation box for currently selected attribute
                        ui.add_space(4.0);
                        ui.separator();
                        if let Some(sel_a) = ent.attrs.get(self.xml_selected_attr) {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "当前选中：{} · {}（{}） = {}",
                                        sel_a.node_tag, sel_a.attr_name, sel_a.cn_label, sel_a.value
                                    ))
                                    .size(11.5)
                                    .strong(),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!("说明：{}", sel_a.desc))
                                        .size(11.0)
                                        .color(self.pal.muted),
                                )
                                .wrap(),
                            );
                        }
                    });
                },
            );
        });
    }

    fn draw_components_tab(&mut self, ui: &mut egui::Ui) {
        // Fit left file list width to longest filename instead of hogging 50% of screen!
        let max_chars = self
            .comp_files
            .iter()
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(24);
        let left_w = ((max_chars as f32 * 7.2) + 46.0).clamp(230.0, 340.0);

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.card_frame().show(ui, |ui| {
                        ui.set_width(left_w - 28.0);
                        ui.horizontal(|ui| {
                            ui.label("筛选:");
                            ui.add(egui::TextEdit::singleline(&mut self.comp_search).desired_width((left_w - 140.0).max(90.0)));
                            if ui.add(self.pill_btn("清空", false)).clicked() {
                                self.comp_search.clear();
                            }
                        });
                        ui.add_space(4.0);
                        let q = self.comp_search.trim().to_lowercase();
                        let list: Vec<(usize, String)> = self
                            .comp_files
                            .iter()
                            .enumerate()
                            .filter(|(_, f)| q.is_empty() || f.to_lowercase().contains(&q))
                            .map(|(i, f)| (i, f.clone()))
                            .collect();

                        let mut pick: Option<usize> = None;
                        egui::ScrollArea::vertical()
                            .id_salt("comp_file_list")
                            .max_height(520.0)
                            .show(ui, |ui| {
                                for (i, nm) in list {
                                    if ui.selectable_label(self.comp_selected == i, &nm).clicked() {
                                        pick = Some(i);
                                    }
                                }
                            });
                        if let Some(i) = pick {
                            self.comp_selected = i;
                            self.load_selected_component();
                        }
                    });
                },
            );

            ui.add_space(8.0);

            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical(|ui| {
                if self.comp_files.is_empty() {
                    ui.label("未在 data/Components/ 下找到 XML 文件。");
                    return;
                }
                let rel = self.comp_files[self.comp_selected.min(self.comp_files.len() - 1)].clone();
                // Clean 2-row header: path on line 1, buttons on line 2 (forced vertical!)
                ui.label(egui::RichText::new(format!("data/Components/{rel}")).strong().size(14.0));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(self.pill_btn("可视化表单", !self.comp_raw_mode)).clicked() {
                        self.comp_fields = parse_component_fields(&self.comp_raw);
                        self.comp_raw_mode = false;
                    }
                    if ui.add(self.pill_btn("XML 原文", self.comp_raw_mode)).clicked() {
                        self.comp_raw_mode = true;
                    }
                    ui.add_space(6.0);
                    if ui.add(self.primary_btn("保存修改")).clicked() {
                        if let Some(ref gdir) = self.game_dir.clone() {
                            if self.comp_raw_mode {
                                match save_component_raw(gdir, &rel, &self.comp_raw) {
                                    Ok(()) => {
                                        self.comp_fields = parse_component_fields(&self.comp_raw);
                                        self.log(format!("已保存 Components/{rel}（原文模式）。"));
                                    }
                                    Err(e) => self.log(format!("[错误] {e}")),
                                }
                            } else {
                                match save_component_fields(gdir, &rel, &self.comp_raw, &self.comp_fields) {
                                    Ok(new_raw) => {
                                        self.comp_raw = new_raw;
                                        self.comp_fields = parse_component_fields(&self.comp_raw);
                                        self.log(format!("已保存 Components/{rel}。"));
                                    }
                                    Err(e) => self.log(format!("[错误] {e}")),
                                }
                            }
                        }
                    }
                });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                if self.comp_raw_mode {
                    egui::ScrollArea::vertical()
                        .id_salt("comp_raw_scroll")
                        .max_height(470.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut self.comp_raw)
                                    .code_editor()
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(25),
                            );
                        });
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("comp_form_scroll")
                        .max_height(470.0)
                        .show(ui, |ui| {
                            if self.comp_fields.is_empty() {
                                ui.label(
                                    egui::RichText::new("此文件未提取到标准 value/属性参数，可切换上方「XML 原文」直接编辑。")
                                        .color(self.pal.muted),
                                );
                            }
                            for f in self.comp_fields.iter_mut() {
                                let hint = component_param_cn(&f.label);
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        [190.0, 22.0],
                                        egui::Label::new(egui::RichText::new(&f.label).monospace().size(12.5)),
                                    );
                                    ui.add(egui::TextEdit::singleline(&mut f.value).desired_width(220.0));
                                });
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("    └ {hint}"))
                                            .size(11.5)
                                            .color(self.pal.muted),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(5.0);
                            }
                        });
                }
                });
            });
        });
    }

    fn draw_lua_tab(&mut self, ui: &mut egui::Ui) {
        let max_chars = self
            .lua_files
            .iter()
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(20);
        let left_w = ((max_chars as f32 * 7.5) + 48.0).clamp(210.0, 290.0);

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.card_frame().show(ui, |ui| {
                        ui.set_width(left_w - 28.0);
                        ui.label(egui::RichText::new("scripts/ Lua 脚本").strong());
                        ui.add_space(6.0);
                        let mut pick: Option<usize> = None;
                        for (i, nm) in self.lua_files.iter().enumerate() {
                            if ui.selectable_label(self.lua_selected == i, nm).clicked() {
                                pick = Some(i);
                            }
                        }
                        if let Some(i) = pick {
                            self.lua_selected = i;
                            self.load_selected_lua();
                        }
                    });
                },
            );

            ui.add_space(8.0);

            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical(|ui| {
                if self.lua_files.is_empty() {
                    ui.label("未在 scripts/ 下找到 .lua 脚本。");
                    return;
                }
                let nm = self.lua_files[self.lua_selected.min(self.lua_files.len() - 1)].clone();
                ui.label(egui::RichText::new(format!("scripts/{nm}")).strong().size(14.0));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(self.primary_btn("保存 Lua 脚本")).clicked() {
                        if let Some(ref gdir) = self.game_dir.clone() {
                            match save_lua_script(gdir, &nm, &self.lua_content) {
                                Ok(()) => self.log(format!("已保存 scripts/{nm}（原版已备份至 extras_backup_orig/scripts/）。")),
                                Err(e) => self.log(format!("[错误] {e}")),
                            }
                        }
                    }
                    if ui.add(self.pill_btn("还原原版备份", false)).clicked() {
                        if let Some(ref gdir) = self.game_dir.clone() {
                            match restore_lua_script(gdir, &nm) {
                                Ok(raw) => {
                                    self.lua_content = raw;
                                    self.log(format!("已从原版备份还原 scripts/{nm}。"));
                                }
                                Err(e) => self.log(format!("[错误] {e}")),
                            }
                        }
                    }
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(lua_script_hint(&nm))
                            .size(11.5)
                            .color(self.pal.amber_text),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .id_salt("lua_editor_scroll")
                    .max_height(460.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.lua_content)
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .desired_rows(25),
                        );
                    });
                });
            });
        });
    }

    pub(crate) fn load_selected_component(&mut self) {
        let Some(ref gdir) = self.game_dir else {
            return;
        };
        if self.comp_files.is_empty() {
            self.comp_raw.clear();
            self.comp_fields.clear();
            return;
        }
        let rel = &self.comp_files[self.comp_selected.min(self.comp_files.len() - 1)];
        match read_component_raw(gdir, rel) {
            Ok(raw) => {
                self.comp_fields = parse_component_fields(&raw);
                self.comp_raw = raw;
            }
            Err(e) => self.log(format!("[组件读取失败] {e}")),
        }
    }

    pub(crate) fn load_selected_lua(&mut self) {
        let Some(ref gdir) = self.game_dir else {
            return;
        };
        if self.lua_files.is_empty() {
            self.lua_content.clear();
            return;
        }
        let nm = &self.lua_files[self.lua_selected.min(self.lua_files.len() - 1)];
        match read_lua_script(gdir, nm) {
            Ok(raw) => self.lua_content = raw,
            Err(e) => self.log(format!("[Lua读取失败] {e}")),
        }
    }

    // ==================== ITEMS / WEAPONS / SHOP / SAFE RESOURCE_BIND ====================

    pub(crate) fn draw_items_mod_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            ui.heading(ctw_core::i18n::strings(self.cfg.lang).items_mod_title);
            ui.add_space(10.0);
            if ui
                .add(self.pill_btn(
                    &format!("武器 / 装备 / 商店 ({})", self.imod_items.len()),
                    self.imod_tab == 0,
                ))
                .clicked()
            {
                self.imod_tab = 0;
            }
            if ui
                .add(self.pill_btn(
                    &format!("跨图解锁 resource_bind ({})", self.bind_entries.len()),
                    self.imod_tab == 1,
                ))
                .clicked()
            {
                self.imod_tab = 1;
            }
            if ui.add(self.pill_btn("重新读取", false)).clicked() {
                self.reload_items_mod();
            }
        });
        ui.add_space(6.0);

        if self.imod_tab == 0 {
            self.draw_items_mod_props_tab(ui, ctx);
        } else {
            self.draw_items_mod_bind_tab(ui, ctx);
        }
    }

    fn draw_items_mod_props_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.columns(2, |cols| {
            // Left: visual item selector
            self.card_frame().show(&mut cols[0], |ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label("搜索:");
                        if ui
                            .add(egui::TextEdit::singleline(&mut self.imod_search).desired_width(180.0))
                            .changed()
                        {
                            self.imod_page = 0;
                        }
                        if ui.add(self.pill_btn("清空", false)).clicked() {
                            self.imod_search.clear();
                            self.imod_page = 0;
                        }
                    });
                    ui.add_space(4.0);
                    // Per-DLC & Per-Map filters (compact dropdowns so icon grid stays spacious)
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new("DLC:").size(12.0));
                        egui::ComboBox::from_id_salt("imod_dlc_combo")
                            .width(165.0)
                            .selected_text(dlc_label(self.imod_dlc_filter))
                            .show_ui(ui, |ui| {
                                for &(k, lbl) in DLC_FILTERS {
                                    let cnt = self.imod_items.iter().filter(|x| x.matches_dlc(k)).count();
                                    if ui
                                        .selectable_label(self.imod_dlc_filter == k, format!("{lbl} ({cnt})"))
                                        .clicked()
                                    {
                                        self.imod_dlc_filter = k;
                                        self.imod_page = 0;
                                    }
                                }
                            });
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("地图:").size(12.0));
                        egui::ComboBox::from_id_salt("imod_map_combo")
                            .width(155.0)
                            .selected_text(map_label(self.imod_map_filter))
                            .show_ui(ui, |ui| {
                                for &(k, lbl) in MAP_FILTERS {
                                    let cnt = self.imod_items.iter().filter(|x| x.matches_map(k)).count();
                                    if ui
                                        .selectable_label(self.imod_map_filter == k, format!("{lbl} ({cnt})"))
                                        .clicked()
                                    {
                                        self.imod_map_filter = k;
                                        self.imod_page = 0;
                                    }
                                }
                            });
                    });
                    ui.add_space(4.0);
                    let cats = [
                        ("all", "全部"),
                        ("weapon", "武器/工具"),
                        ("armor", "护甲/饰品"),
                        ("food", "食物/药水"),
                        ("build", "建筑/家具"),
                        ("no_shop", "商店隐藏"),
                    ];
                    ui.horizontal_wrapped(|ui| {
                        for (k, lbl) in cats {
                            if ui.add(self.pill_btn(lbl, self.imod_cat == k)).clicked() {
                                self.imod_cat = k;
                                self.imod_page = 0;
                            }
                        }
                    });
                    ui.add_space(4.0);

                    let q = self.imod_search.trim().to_lowercase();
                    let filtered: Vec<usize> = self
                        .imod_items
                        .iter()
                        .enumerate()
                        .filter(|(_, it)| {
                            let cat_ok = match self.imod_cat {
                                "all" => true,
                                "no_shop" => it.is_no_shop(),
                                c => it.category_key() == c,
                            };
                            cat_ok
                                && it.matches_dlc(self.imod_dlc_filter)
                                && it.matches_map(self.imod_map_filter)
                                && (q.is_empty()
                                    || it.name.to_lowercase().contains(&q)
                                    || it.cn_name.to_lowercase().contains(&q)
                                    || it.file_name.to_lowercase().contains(&q))
                        })
                        .map(|(i, _)| i)
                        .collect();

                    let per_page = 36usize;
                    let total_pages = ((filtered.len() + per_page - 1) / per_page).max(1);
                    if self.imod_page >= total_pages {
                        self.imod_page = total_pages - 1;
                    }
                    let start = self.imod_page * per_page;
                    let cards: Vec<(usize, String, String, String, Option<std::path::PathBuf>, bool)> = filtered
                        .iter()
                        .skip(start)
                        .take(per_page)
                        .map(|&i| {
                            let it = &self.imod_items[i];
                            (
                                i,
                                it.cn_name.clone(),
                                it.name.clone(),
                                it.file_name.clone(),
                                it.icon_path.clone(),
                                it.is_no_shop(),
                            )
                        })
                        .collect();

                    let mut pick: Option<usize> = None;
                    let imod_h = (ui.available_height() - 48.0).max(160.0);
                    let sa_imod = egui::ScrollArea::vertical()
                        .id_salt("imod_grid_scroll")
                        .max_height(imod_h)
                        .show(ui, |ui| {
                            let tile_w = 72.0_f32;
                            let gap_x = 4.0_f32;
                            let cols_n = ((ui.available_width() - 8.0) / (tile_w + gap_x))
                                .floor()
                                .max(4.0) as usize;
                            for chunk in cards.chunks(cols_n) {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap_x;
                                    for (idx, cn, name, fname, ipath, no_shop) in chunk {
                                        let is_sel = self.imod_selected == *idx;
                                        let bg = if is_sel { self.pal.amber_soft } else { self.pal.pill_bg };
                                        let bd = if is_sel { self.pal.amber } else { self.pal.border };
                                        let tid = ipath.as_deref().and_then(|p| self.get_path_icon(ctx, p));
                                        let short: String = cn.chars().take(6).collect();
                                        let fr = egui::Frame::none()
                                            .fill(bg)
                                            .stroke(egui::Stroke::new(if is_sel { 1.5_f32 } else { 1.0_f32 }, bd))
                                            .rounding(egui::Rounding::same(6.0))
                                            .inner_margin(egui::Margin::same(3.0))
                                            .show(ui, |ui| {
                                                ui.set_min_size(egui::vec2(tile_w - 6.0, 62.0));
                                                ui.set_max_width(tile_w - 6.0);
                                                ui.vertical_centered(|ui| {
                                                    if let Some(t) = tid {
                                                        ui.image((t, egui::vec2(44.0, 44.0)));
                                                    } else {
                                                        ui.add_sized(
                                                            [44.0, 44.0],
                                                            egui::Label::new(egui::RichText::new("?").size(22.0)),
                                                        );
                                                    }
                                                    let fg = if *no_shop { self.pal.muted } else { self.pal.ink };
                                                    ui.label(egui::RichText::new(short).size(10.0).color(fg));
                                                });
                                            });
                                        let cr = ui.interact(
                                            fr.response.rect,
                                            ui.make_persistent_id(("imod_it", *idx)),
                                            egui::Sense::click(),
                                        );
                                        if cr.clicked() {
                                            pick = Some(*idx);
                                        }
                                        let tag = if *no_shop { " [商店隐藏]" } else { "" };
                                        cr.on_hover_text(format!("{cn} ({name}){tag}\ndata/{fname}"));
                                    }
                                });
                                ui.add_space(4.0);
                            }
                        });
                    self.reg_ref("@s_imod", "scroll", "物品属性网格", sa_imod.inner_rect);
                    if let Some(pi) = pick {
                        self.imod_selected = pi;
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.add(self.pill_btn("◀ 上一页", false)).clicked() && self.imod_page > 0 {
                            self.imod_page -= 1;
                        }
                        ui.label(format!(
                            "第 {}/{} 页（共 {} 件）",
                            self.imod_page + 1,
                            total_pages,
                            filtered.len()
                        ));
                        if ui.add(self.pill_btn("下一页 ▶", false)).clicked()
                            && self.imod_page + 1 < total_pages
                        {
                            self.imod_page += 1;
                        }
                    });
                });
            });

            // Right: properties / lifesteal / shop inspector
            self.card_frame().show(&mut cols[1], |ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    if self.imod_items.is_empty() {
                        ui.label("未读取到任何 craft_resources*.xml 物品，请先确认游戏目录。");
                        return;
                    }
                    let idx = self.imod_selected.min(self.imod_items.len() - 1);
                    let icon_path = self.imod_items[idx].icon_path.clone();
                    let tid = icon_path.as_deref().and_then(|p| self.get_path_icon(ctx, p));
                    let cn = self.imod_items[idx].cn_name.clone();
                    let nm = self.imod_items[idx].name.clone();
                    let fname = self.imod_items[idx].file_name.clone();

                    let dlc_txt = if self.imod_items[idx].dlc.is_empty() {
                        "本体 / 免费更新"
                    } else {
                        dlc_label(&self.imod_items[idx].dlc)
                    };
                    let map_txt = if !self.imod_items[idx].in_bind_file {
                        "无地图限制（全图通用）".to_string()
                    } else if self.imod_items[idx].map_tags.is_empty() {
                        "已在 resource_bind 中全部禁用".to_string()
                    } else {
                        self.imod_items[idx]
                            .map_tags
                            .iter()
                            .map(|k| map_label(k))
                            .collect::<Vec<_>>()
                            .join(" / ")
                    };

                    ui.horizontal(|ui| {
                        if let Some(t) = tid {
                            ui.image((t, egui::vec2(44.0, 44.0)));
                        }
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(format!("{cn} ({nm})")).strong().size(15.0));
                            ui.label(
                                egui::RichText::new(format!("来源: data/{fname}  ·  DLC: {dlc_txt}"))
                                    .size(11.5)
                                    .color(self.pal.muted),
                            );
                            ui.label(
                                egui::RichText::new(format!("可用地图: {map_txt}"))
                                    .size(11.0)
                                    .color(self.pal.amber_text),
                            );
                        });
                    });
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Pinned action row (ALWAYS visible at top — never pushed off-screen!)
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        if ui.add(self.primary_btn("保存当前物品修改到 XML")).clicked() {
                            if let Some(ref gdir) = self.game_dir.clone() {
                                let entry = self.imod_items[idx].clone();
                                match save_item_mod(gdir, &entry) {
                                    Ok(()) => self.log(format!(
                                        "已保存 {} ({}) 到 data/{}！",
                                        entry.cn_name, entry.name, entry.file_name
                                    )),
                                    Err(e) => self.log(format!("[保存失败] {e}")),
                                }
                            }
                        }
                        if ui.add(self.pill_btn("强力 3x + 吸血15%", false)).clicked() {
                            let it = &mut self.imod_items[idx];
                            it.set_prop_kv("attack", "x3");
                            it.set_prop_kv("speed", "x2.5");
                            it.set_prop_kv("build", "x3");
                            it.set_prop_kv("get_healt", "15%");
                        }
                        if ui.add(self.pill_btn("爽玩 99x + 吸血20%", false)).clicked() {
                            let it = &mut self.imod_items[idx];
                            it.set_prop_kv("attack", "x99");
                            it.set_prop_kv("speed", "x99");
                            it.set_prop_kv("build", "x99");
                            it.set_prop_kv("get_healt", "20%");
                        }
                        if ui.add(self.pill_btn("激光增强 (穿透9 / 18x)", false)).clicked() {
                            let it = &mut self.imod_items[idx];
                            it.set_prop_kv("attack", "x18");
                            it.set_prop_kv("missile_targets", "9");
                            it.set_prop_kv("missile_downgrade", "0");
                            it.set_prop_flag("missile_through", true);
                            it.set_prop_flag("infinity_count", true);
                            it.set_prop_flag("missile_unstuck", true);
                        }
                        if ui.add(self.pill_btn("恢复此项原版", false)).clicked() {
                            if let Some(ref gdir) = self.game_dir.clone() {
                                let cur = self.imod_items[idx].clone();
                                match restore_single_item_from_backup(gdir, &cur) {
                                    Ok(restored) => {
                                        self.imod_items[idx] = restored;
                                        self.log(format!("已将 {cn} ({nm}) 恢复为原版属性。"));
                                    }
                                    Err(e) => self.log(format!("[恢复失败] {e}")),
                                }
                            }
                        }
                    });
                    ui.add_space(6.0);

                    let detail_h = (ui.available_height() - 4.0).max(180.0);
                    let sa_imod_detail = egui::ScrollArea::vertical()
                        .id_salt("imod_detail_scroll")
                        .max_height(detail_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                    let mut v_atk = self.imod_items[idx].prop_get("attack").unwrap_or_default();
                    let mut v_spd = self.imod_items[idx].prop_get("speed").unwrap_or_default();
                    let mut v_bld = self.imod_items[idx].prop_get("build").unwrap_or_default();
                    let mut v_gh = self.imod_items[idx].prop_get("get_healt").unwrap_or_default();
                    let mut v_rh = self.imod_items[idx].prop_get("regen_healt").unwrap_or_default();
                    let mut v_gm = self.imod_items[idx].prop_get("generate_mana").unwrap_or_default();
                    let mut v_mn = self.imod_items[idx].prop_get("mana").unwrap_or_default();
                    let mut v_arm = self.imod_items[idx].prop_get("armor").unwrap_or_default();
                    let mut v_mtgt = self.imod_items[idx].prop_get("missile_targets").unwrap_or_default();
                    let mut v_mdown = self.imod_items[idx].prop_get("missile_downgrade").unwrap_or_default();
                    let mut v_dist = self.imod_items[idx].prop_get("distance").unwrap_or_default();
                    let mut v_acc = self.imod_items[idx].prop_get("accuracy").unwrap_or_default();
                    let mut v_mspd = self.imod_items[idx].prop_get("missile_speed").unwrap_or_default();
                    let mut v_mgrav = self.imod_items[idx].prop_get("missile_gravity").unwrap_or_default();
                    let mut fl_inf = self.imod_items[idx].prop_has_flag("infinity_count");
                    let mut fl_thr = self.imod_items[idx].prop_has_flag("missile_through");
                    let mut fl_uns = self.imod_items[idx].prop_has_flag("missile_unstuck");
                    let mut in_shop = !self.imod_items[idx].is_no_shop();

                    egui::Grid::new("imod_props_grid")
                        .num_columns(3)
                        .spacing([10.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("attack (攻击力)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_atk)).changed() {
                                self.imod_items[idx].set_prop_kv("attack", &v_atk);
                            }
                            ui.label(egui::RichText::new("例: x3.5 / x99").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("speed (攻速 / 挖矿速度)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_spd)).changed() {
                                self.imod_items[idx].set_prop_kv("speed", &v_spd);
                            }
                            ui.label(egui::RichText::new("例: x1.5 / x15(秘银镐) / x99").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("build (建造速度 / 少量道具)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_bld)).changed() {
                                self.imod_items[idx].set_prop_kv("build", &v_bld);
                            }
                            ui.label(egui::RichText::new("工具挖矿请改上方 speed").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("get_healt (攻击吸血%)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_gh)).changed() {
                                self.imod_items[idx].set_prop_kv("get_healt", &v_gh);
                            }
                            ui.label(egui::RichText::new("真实属性，例: 20%").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("regen_healt (回血%)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_rh)).changed() {
                                self.imod_items[idx].set_prop_kv("regen_healt", &v_rh);
                            }
                            ui.label(egui::RichText::new("饰品回血，例: 15%").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("armor (护甲加成)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_arm)).changed() {
                                self.imod_items[idx].set_prop_kv("armor", &v_arm);
                            }
                            ui.label(egui::RichText::new("留空则移除该字段").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("generate_mana (回蓝速率)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_gm)).changed() {
                                self.imod_items[idx].set_prop_kv("generate_mana", &v_gm);
                            }
                            ui.label(egui::RichText::new("法师装备/护符，例: 0.004 / 0.05").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("mana (药水回蓝量)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_mn)).changed() {
                                self.imod_items[idx].set_prop_kv("mana", &v_mn);
                            }
                            ui.label(egui::RichText::new("法力药水，例: 5 / 30 / 99").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("missile_targets (穿透目标数)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_mtgt)).changed() {
                                self.imod_items[idx].set_prop_kv("missile_targets", &v_mtgt);
                            }
                            ui.label(egui::RichText::new("弹药穿透上限，例: 3 / 9").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("missile_downgrade (穿透衰减)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_mdown)).changed() {
                                self.imod_items[idx].set_prop_kv("missile_downgrade", &v_mdown);
                            }
                            ui.label(egui::RichText::new("原版 0.25，填 0 无衰减").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("distance (射程/格)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_dist)).changed() {
                                self.imod_items[idx].set_prop_kv("distance", &v_dist);
                            }
                            ui.label(egui::RichText::new("远程武器射程，例: 8 / 15").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("accuracy (命中率)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_acc)).changed() {
                                self.imod_items[idx].set_prop_kv("accuracy", &v_acc);
                            }
                            ui.label(egui::RichText::new("0~1，例: 0.9 / 1(必中)").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("missile_speed (弹道速度)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_mspd)).changed() {
                                self.imod_items[idx].set_prop_kv("missile_speed", &v_mspd);
                            }
                            ui.label(egui::RichText::new("激光弹默认 700").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("missile_gravity (弹道重力)");
                            if ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut v_mgrav)).changed() {
                                self.imod_items[idx].set_prop_kv("missile_gravity", &v_mgrav);
                            }
                            ui.label(egui::RichText::new("原版 5，填 0 纯直线").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("商店数量 (shop_count)");
                            ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut self.imod_items[idx].shop_count));
                            ui.label(egui::RichText::new("单次购买获得数量").size(11.0).color(self.pal.muted));
                            ui.end_row();

                            ui.label("商店价格 (shop_cost)");
                            ui.add_sized([120.0, 22.0], egui::TextEdit::singleline(&mut self.imod_items[idx].shop_cost));
                            ui.label(egui::RichText::new("金币消耗（可改 1）").size(11.0).color(self.pal.muted));
                            ui.end_row();
                        });

                    ui.add_space(6.0);
                    if ui.checkbox(&mut in_shop, "允许在商店出售（自动移除 no_shop 限制）").changed() {
                        self.imod_items[idx].set_no_shop(!in_shop);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.checkbox(&mut fl_inf, "无限弹药 (infinity_count)").changed() {
                            self.imod_items[idx].set_prop_flag("infinity_count", fl_inf);
                        }
                        if ui.checkbox(&mut fl_thr, "穿透目标 (missile_through)").changed() {
                            self.imod_items[idx].set_prop_flag("missile_through", fl_thr);
                        }
                        if ui.checkbox(&mut fl_uns, "不卡地形 (missile_unstuck)").changed() {
                            self.imod_items[idx].set_prop_flag("missile_unstuck", fl_uns);
                        }
                    });

                    ui.add_space(8.0);
                    // Split remaining properties into clean per-row numeric/value editors (no more vertical text overflow!)
                    const KNOWN_KEYS: &[&str] = &[
                        "attack", "speed", "build", "get_healt", "regen_healt", "armor",
                        "generate_mana", "mana", "no_shop", "missile_targets", "missile_downgrade",
                        "distance", "accuracy", "missile_speed", "missile_gravity",
                    ];
                    const KNOWN_FLAGS: &[&str] = &[
                        "no_shop", "infinity_count", "missile_through", "missile_unstuck",
                    ];
                    let prop_pairs = translate_properties_cn(&self.imod_items[idx].properties);
                    let mut extra_kvs: Vec<(String, String, String)> = Vec::new();
                    let mut extra_flags: Vec<(String, String)> = Vec::new();
                    for (tok, dsc) in prop_pairs {
                        if let Some((k, v)) = tok.split_once('=') {
                            let kl = k.trim().to_lowercase();
                            if !KNOWN_KEYS.contains(&kl.as_str()) {
                                extra_kvs.push((k.trim().to_string(), v.trim().to_string(), dsc));
                            }
                        } else {
                            let fl = tok.trim().to_lowercase();
                            if !KNOWN_FLAGS.contains(&fl.as_str()) && !fl.is_empty() {
                                extra_flags.push((tok.trim().to_string(), dsc));
                            }
                        }
                    }

                    if !extra_kvs.is_empty() {
                        ui.label(egui::RichText::new("其它数值参数（直接填数字/值，改完点顶部「保存」）:").size(12.0).strong());
                        ui.add_space(4.0);
                        let mut edit_kv: Option<(String, String)> = None;
                        let mut del_key: Option<String> = None;
                        egui::Grid::new("imod_extra_kv_grid")
                            .num_columns(4)
                            .spacing([8.0, 5.0])
                            .show(ui, |ui| {
                                for (k, mut v, dsc) in extra_kvs {
                                    ui.label(egui::RichText::new(&k).monospace().size(11.5).strong().color(self.pal.amber_text));
                                    if ui.add_sized([110.0, 22.0], egui::TextEdit::singleline(&mut v)).changed() {
                                        edit_kv = Some((k.clone(), v));
                                    }
                                    if ui.small_button("×").on_hover_text("移除此参数").clicked() {
                                        del_key = Some(k.clone());
                                    }
                                    ui.label(egui::RichText::new(dsc).size(11.0).color(self.pal.muted));
                                    ui.end_row();
                                }
                            });
                        if let Some((ek, ev)) = edit_kv {
                            self.imod_items[idx].set_prop_kv(&ek, &ev);
                        }
                        if let Some(dk) = del_key {
                            self.imod_items[idx].set_prop_kv(&dk, "");
                        }
                        ui.add_space(4.0);
                    }

                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new("+ 添加参数：").size(11.5).strong());
                        ui.add(
                            egui::TextEdit::singleline(&mut self.imod_new_key)
                                .hint_text("键名 如 distance")
                                .desired_width(110.0),
                        );
                        ui.label("=");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.imod_new_val)
                                .hint_text("数值 如 5")
                                .desired_width(84.0),
                        );
                        if ui.add(self.pill_btn("添加", false)).clicked() {
                            let k = self.imod_new_key.trim().to_string();
                            let v = self.imod_new_val.trim().to_string();
                            if !k.is_empty() && !v.is_empty() {
                                self.imod_items[idx].set_prop_kv(&k, &v);
                                self.imod_new_key.clear();
                                self.imod_new_val.clear();
                            }
                        }
                    });
                    ui.add_space(6.0);

                    if !extra_flags.is_empty() {
                        ui.label(egui::RichText::new("物品内置标记（一般保留即可）:").size(11.5).color(self.pal.muted));
                        ui.add_space(2.0);
                        egui::Grid::new("imod_extra_flags_grid")
                            .num_columns(2)
                            .spacing([10.0, 3.0])
                            .show(ui, |ui| {
                                for (fl, dsc) in extra_flags {
                                    ui.label(
                                        egui::RichText::new(fl)
                                            .monospace()
                                            .size(11.0)
                                            .color(self.pal.amber_text),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(dsc)
                                                .size(11.0)
                                                .color(self.pal.muted),
                                        )
                                        .wrap(),
                                    );
                                    ui.end_row();
                                }
                            });
                        ui.add_space(6.0);
                    }

                    egui::CollapsingHeader::new("高级：查看 / 精修原始 properties 字符串")
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut self.imod_items[idx].properties)
                                    .desired_rows(2)
                                    .desired_width(ui.available_width()),
                            );
                        });
                    });
                    self.reg_ref("@s_imod_detail", "scroll", "物品属性详情", sa_imod_detail.inner_rect);
                });
            });
        });
    }

    fn draw_items_mod_bind_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.card_frame().show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    egui::RichText::new(
                        "原理：直接修改当前新版 data/resource_bind.xml 的限制开关（false→true），不覆盖任何旧文件，完整保留全部新版本绑定。",
                    )
                    .size(12.0)
                    .color(self.pal.muted),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(self.pill_btn("安全解锁（跳过冲突项）", false)).clicked() {
                        let (rows, skipped) = safe_unlock_binds(&mut self.bind_entries);
                        self.log(format!(
                            "已安全解锁 {rows} 条跨图绑定，自动跳过 {skipped} 条互斥冲突项（点击保存生效）。"
                        ));
                    }
                    if ui.add(self.pill_btn("一键全改 true（含新版 DLC）", false)).clicked() {
                        let rows = force_unlock_all_binds(&mut self.bind_entries);
                        self.log(format!(
                            "已将当前新版 resource_bind.xml 中 {rows} 条记录的所有开关改为 true（点击保存生效，可随时还原）。"
                        ));
                    }
                    if ui.add(self.primary_btn("保存 resource_bind.xml")).clicked() {
                        if let Some(ref gdir) = self.game_dir.clone() {
                            match save_bind_entries(gdir, &self.bind_entries) {
                                Ok(()) => self.log(format!(
                                    "已保存 {} 条跨图绑定到 data/resource_bind.xml（保留全部原版条目）。",
                                    self.bind_entries.len()
                                )),
                                Err(e) => self.log(format!("[保存失败] {e}")),
                            }
                        }
                    }
                    if ui.add(self.pill_btn("恢复原版 resource_bind.xml", false)).clicked() {
                        if let Some(ref gdir) = self.game_dir.clone() {
                            match restore_resource_bind(gdir) {
                                Ok(()) => {
                                    self.bind_entries = ctw_core::items_mod::load_bind_entries(gdir, &self.catalog);
                                    self.log("已从 data_backup_orig 恢复原版 resource_bind.xml。");
                                }
                                Err(e) => self.log(format!("[恢复失败] {e}")),
                            }
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("筛选:");
                    ui.add(egui::TextEdit::singleline(&mut self.bind_search).desired_width(160.0));
                    for (fi, lbl) in [(0, "全部"), (1, "仅互斥冲突提醒"), (2, "仅含 false 限制")] {
                        if ui.add(self.pill_btn(lbl, self.bind_filter == fi)).clicked() {
                            self.bind_filter = fi;
                        }
                    }
                    ui.add_space(6.0);
                    ui.label("按地图:");
                    egui::ComboBox::from_id_salt("bind_map_combo")
                        .width(145.0)
                        .selected_text(map_label(self.bind_map_filter))
                        .show_ui(ui, |ui| {
                            for &(k, lbl) in MAP_FILTERS {
                                if k == "unbound" {
                                    continue;
                                }
                                if ui.selectable_label(self.bind_map_filter == k, lbl).clicked() {
                                    self.bind_map_filter = k;
                                }
                            }
                        });
                    if self.bind_map_filter != "all_map" && self.bind_map_filter != "all" {
                        if ui.add(self.pill_btn("解锁到当前地图", false)).clicked() {
                            let (n, sk) = unlock_binds_for_map(&mut self.bind_entries, self.bind_map_filter);
                            self.log(format!(
                                "已将 {n} 条绑定解锁到 {}，跳过 {sk} 条互斥冲突项（点击保存生效）。",
                                map_label(self.bind_map_filter)
                            ));
                        }
                    }
                });
            });
        });

        ui.add_space(8.0);
        let q = self.bind_search.trim().to_lowercase();
        let indices: Vec<usize> = self
            .bind_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                let f_ok = match self.bind_filter {
                    1 => !e.conflict_note.is_empty(),
                    2 => e.attrs.iter().any(|(_, v)| !*v),
                    _ => true,
                };
                let m_ok = if self.bind_map_filter == "all_map" {
                    true
                } else {
                    e.attrs.iter().any(|(k, _)| k == self.bind_map_filter)
                };
                f_ok && m_ok
                    && (q.is_empty()
                        || e.res.to_lowercase().contains(&q)
                        || e.cn_name.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();

        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("bind_list_scroll")
                .max_height(460.0)
                .show(ui, |ui| {
                    for idx in indices {
                        let ipath = self.bind_entries[idx].icon_path.clone();
                        let tid = ipath.as_deref().and_then(|p| self.get_path_icon(ctx, p));
                        let e = &mut self.bind_entries[idx];
                        egui::Frame::none()
                            .fill(self.pal.pill_bg)
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                if !e.conflict_note.is_empty() {
                                    self.pal.amber
                                } else {
                                    self.pal.border
                                },
                            ))
                            .rounding(egui::Rounding::same(6.0))
                            .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let is_dark = self.pal.is_dark;
                                let true_fg = if is_dark {
                                    egui::Color32::from_rgb(0x4A, 0xDE, 0x80)
                                } else {
                                    egui::Color32::from_rgb(0x15, 0x80, 0x3D)
                                };
                                let true_bg = if is_dark {
                                    egui::Color32::from_rgba_unmultiplied(0x4A, 0xDE, 0x80, 26)
                                } else {
                                    egui::Color32::from_rgb(0xDC, 0xFC, 0xE7)
                                };
                                ui.horizontal(|ui| {
                                    if let Some(t) = tid {
                                        ui.image((t, egui::vec2(22.0, 22.0)));
                                    }
                                    ui.add_sized(
                                        [220.0, 20.0],
                                        egui::Label::new(
                                            egui::RichText::new(format!("{} ({})", e.cn_name, e.res))
                                                .size(12.0)
                                                .strong(),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(if e.conflict_note.is_empty() {
                                        format!("{} ({})", e.cn_name, e.res)
                                    } else {
                                        format!("{} ({})\n[!] {}", e.cn_name, e.res, e.conflict_note)
                                    });
                                    if !e.conflict_note.is_empty() {
                                        ui.label(
                                            egui::RichText::new("[!] 冲突项")
                                                .size(10.5)
                                                .color(self.pal.amber_text),
                                        )
                                        .on_hover_text(e.conflict_note);
                                    }
                                    egui::ScrollArea::horizontal()
                                        .id_salt(("bind_tags_h", idx))
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                for (k, v) in &mut e.attrs {
                                                    let lbl = format!("{k}={}", if *v { "true" } else { "false" });
                                                    let (fg, bg) = if *v {
                                                        (true_fg, true_bg)
                                                    } else {
                                                        (self.pal.muted, egui::Color32::TRANSPARENT)
                                                    };
                                                    if ui
                                                        .add(
                                                            egui::Button::new(egui::RichText::new(lbl).size(10.5).color(fg))
                                                                .rounding(egui::Rounding::same(99.0))
                                                                .fill(bg)
                                                                .stroke(egui::Stroke::new(1.0_f32, self.pal.border)),
                                                        )
                                                        .clicked()
                                                    {
                                                        *v = !*v;
                                                    }
                                                }
                                            });
                                        });
                                });
                            });
                        ui.add_space(3.0);
                    }
                });
        });
    }
}
