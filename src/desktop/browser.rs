use super::*;
use std::collections::{BTreeSet, HashSet};

const SURFACE: Color32 = Color32::from_rgba_premultiplied(14, 14, 14, 14);
const TILE: Color32 = Color32::from_rgba_premultiplied(21, 21, 21, 21);
const CHOSEN: Color32 = Color32::from_rgb(77, 54, 45);
const KINDS: [&str; 5] = ["", "image", "model", "note", "file"];

#[derive(Default)]
pub(super) struct Browser {
    selected: BTreeSet<i64>,
    anchor: Option<i64>,
    collapsed: HashSet<i64>,
    children: HashMap<Option<i64>, Vec<usize>>,
    dialog: Option<Dialog>,
    drop_target: Option<(std::sync::Arc<Assets>, i64)>,
    smart: Option<i64>,
    top: bool,
    zoom: f32,
}

impl Browser {
    pub(super) fn clear_view(&mut self) {
        self.smart = None;
        self.selected.clear();
        self.anchor = None;
        self.top = true;
    }

    pub(super) fn modal_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(super) fn sync(&mut self, entries: &[Entry], nodes: &[Node]) {
        self.selected
            .retain(|id| entries.binary_search_by_key(id, |e| e.card.item.id).is_ok());
        if self.anchor.is_some_and(|id| !self.selected.contains(&id)) {
            self.anchor = None;
        }
        self.children.clear();
        for (i, node) in nodes.iter().enumerate() {
            self.children.entry(node.parent).or_default().push(i);
        }
        self.collapsed
            .retain(|id| self.children.contains_key(&Some(*id)));
        self.smart = self.smart.filter(|&id| nodes.iter().any(|n| n.id == id));
    }
}

struct Assets(Vec<i64>);

struct Dialog {
    page: Page,
    focus: bool,
    error: String,
}

enum Page {
    Edit {
        node: Node,
        send: bool,
    },
    Delete(Node),
    Filter(Filter),
    Organize {
        ids: Vec<i64>,
        counts: HashMap<i64, usize>,
        changes: Changes,
    },
}

impl Page {
    fn new_node(kind: Kind, parent: Option<i64>, filter: Option<Filter>) -> Self {
        Self::Edit {
            node: Node {
                id: 0,
                kind,
                name: String::new(),
                parent,
                color: None,
                filter,
            },
            send: false,
        }
    }
}

fn category(kind: &Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Folder => (glyph::FOLDER, "分类"),
        Kind::Tag => (glyph::TAG, "标签"),
        Kind::Group => (glyph::SWATCHES, "标签组"),
        Kind::Smart => (glyph::SPARKLE, "智能分类"),
        Kind::Board => (glyph::CHALKBOARD, "画布"),
    }
}

fn tint(node: &Node) -> Color32 {
    node.color
        .as_deref()
        .and_then(|s| Color32::from_hex(s).ok())
        .unwrap_or(MUTED)
}

fn primary(text: impl Into<String>) -> Button<'static> {
    Button::new(RichText::new(text.into()).color(INK).strong()).fill(ACCENT)
}

fn clipped(p: &Painter, rect: Rect, text: &str, color: Color32, lines: usize) {
    let mut job = egui::text::LayoutJob::simple(
        text.chars().take(lines * 100).collect(),
        FontId::proportional(13.),
        color,
        rect.width(),
    );
    job.wrap.break_anywhere = true;
    job.wrap.max_rows = lines;
    let g = p.layout_job(job);
    let y = if lines == 1 {
        rect.center().y - g.size().y * 0.5
    } else {
        rect.top()
    };
    p.with_clip_rect(rect.intersect(p.clip_rect()))
        .galley(pos2(rect.left(), y), g, color);
}

fn kind_name(kind: &str) -> &'static str {
    if kind.is_empty() {
        "全部类型"
    } else {
        kind_info(kind).1
    }
}

impl Desktop {
    pub(super) fn browser(&mut self, ctx: &Context) {
        // The inspector owns the primary selection; range and drag state only hold durable IDs.
        match self.selected.map(|i| self.entries[i].card.item.id) {
            None => {
                self.browser.selected.clear();
                self.browser.anchor = None;
            }
            Some(id) if !self.browser.selected.contains(&id) => {
                self.browser.selected.clear();
                self.browser.selected.insert(id);
                self.browser.anchor = Some(id);
                self.browser.top = true;
            }
            _ => {}
        }
        if !self.confirm
            && !self.browser.modal_open()
            && !ctx.wants_keyboard_input()
            && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A))
        {
            self.select_results(ctx);
        }
        TopBottomPanel::top("browser header")
            .exact_height(48.)
            .frame(
                Frame::NONE
                    .fill(frost::TINT)
                    .corner_radius(RADIUS)
                    .stroke(Stroke::new(1.0_f32, frost::RIM))
                    .inner_margin(Margin::symmetric(15, 0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| self.browser_header(ui, ctx))
            });
        if !self.in_library {
            return;
        }
        if !self.folded {
            SidePanel::left("collections")
                .exact_width(if ctx.content_rect().width() < 900. {
                    176.
                } else {
                    194.
                })
                .resizable(false)
                .frame(
                    Frame::NONE
                        .fill(frost::TINT)
                        .corner_radius(RADIUS)
                        .stroke(Stroke::new(1.0_f32, frost::RIM))
                        .inner_margin(10),
                )
                .show(ctx, |ui| {
                    ScrollArea::vertical()
                        .id_salt("tree")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.;
                            self.navigation(ui, ctx);
                        });
                });
        }
        if !self.in_library {
            return;
        }
        // A drop may reload a changed catalog. Finish traversing the old tree first.
        if let Some((items, id)) = self.browser.drop_target.take() {
            let changes = Changes {
                add: vec![id],
                replace_folders: ctx.input(|i| i.modifiers.shift),
                ..Default::default()
            };
            self.apply_changes(ctx, &items.0, &changes);
        }
        CentralPanel::default()
            .frame(Frame::NONE.inner_margin(14))
            .show(ctx, |ui| {
                let mut size = ui.available_size();
                if self.selected.is_some() {
                    size.x -= if self.inspector { INSPECTOR + 34. } else { 54. };
                }
                ui.allocate_ui(size, |ui| {
                    ui.horizontal(|ui| self.browser_filters(ui, ctx));
                    ui.add_space(4.);
                    let height = (ui.available_height() - 44.).max(96.);
                    ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
                        self.asset_grid(ui, ctx)
                    });
                    ui.add_space(2.);
                    ui.horizontal(|ui| self.selection_bar(ui, ctx));
                });
            });
        if !self.in_library {
            return;
        }
        if let Some(payload) = DragAndDrop::payload::<Assets>(ctx)
            && let Some(pos) = ctx.pointer_hover_pos()
        {
            let p = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::new("drag assets")));
            let r = Rect::from_min_size(pos + vec2(15., 12.), vec2(150., 30.));
            p.rect_filled(r, RADIUS, CHOSEN);
            let op = if ctx.input(|i| i.modifiers.shift) {
                "移动"
            } else {
                "添加"
            };
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                format!("{op} {} 个素材到分类", payload.0.len()),
                FontId::proportional(13.),
                ACCENT,
            );
        }
        self.browser_dialog(ctx);
    }

    fn browser_header(&mut self, ui: &mut Ui, ctx: &Context) {
        let wide = ui.available_width() > 830.;
        ui.add(egui::Image::new((self.brand.id(), Vec2::splat(30.))));
        ui.label(RichText::new("Resa").strong().size(19.).color(PAPER));
        if tool(ui, glyph::SIDEBAR_SIMPLE, "展开或收起侧栏", false) {
            self.folded = !self.folded;
        }
        ui.separator();
        if ui.selectable_label(true, "素材库").clicked() {
            self.apply_filter(ctx, Filter::default(), None);
        }
        if ui
            .selectable_label(false, "画布")
            .on_hover_text("打开上次使用的画布")
            .clicked()
        {
            self.switch(ctx, Some(self.board_id));
            return;
        }
        ui.add_space(8.);
        let width = (ui.available_width() - if wide { 408. } else { 354. }).clamp(112., 432.);
        let mut changed = false;
        Frame::NONE
            .fill(Color32::from_black_alpha(66))
            .inner_margin(Margin::symmetric(9, 3))
            .corner_radius(RADIUS)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(glyph::MAGNIFYING_GLASS)
                            .size(17.)
                            .color(MUTED),
                    );
                    let r = ui.add(
                        TextEdit::singleline(&mut self.query)
                            .frame(false)
                            .desired_width(width - 82.)
                            .hint_text("搜索名称、标签、分类和备注"),
                    );
                    if self.focus_search {
                        r.request_focus();
                        self.focus_search = false;
                    }
                    changed = r.changed();
                    if self.query.is_empty() {
                        label(
                            ui,
                            if cfg!(target_os = "macos") {
                                "⌘ K"
                            } else {
                                "Ctrl K"
                            },
                        );
                    } else if ui.small_button(glyph::X).clicked() {
                        self.query.clear();
                        changed = true;
                    }
                });
            });
        if changed {
            self.filter_changed(ctx);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            chrome::controls(ui);
            ui.separator();
            if ui
                .add(primary(if wide {
                    format!("{}  导入素材", glyph::PLUS)
                } else {
                    "导入".into()
                }))
                .on_hover_text("也可以直接拖入文件")
                .clicked()
                && let Some(files) = rfd::FileDialog::new().pick_files()
            {
                self.import(ctx, files, Pos2::ZERO);
            }
            if tool(ui, glyph::NOTE_PENCIL, "新建便签  N", false) {
                self.add_note(ctx, Pos2::ZERO);
            }
            if !self.imports.is_empty() {
                ui.spinner();
            } else if tool(ui, glyph::ARROWS_CLOCKWISE, "刷新素材库", false) {
                self.reload(ctx);
            }
            chrome::drag_space(ui);
        });
    }

    fn current_filter(&self) -> Filter {
        Filter {
            query: self.query.trim().into(),
            kind: self.filter.into(),
            ..self.criteria.clone()
        }
    }

    fn apply_filter(&mut self, ctx: &Context, mut f: Filter, smart: Option<i64>) {
        if !self.select(ctx, None) {
            return;
        }
        self.query = std::mem::take(&mut f.query);
        self.filter = KINDS.into_iter().find(|&k| k == f.kind).unwrap_or("");
        f.kind.clear();
        self.criteria = f;
        self.browser.smart = smart;
        self.browser.selected.clear();
        self.browser.anchor = None;
        self.browser.top = true;
        self.refresh();
    }

    fn filter_changed(&mut self, ctx: &Context) {
        // Keep the search editor focused while narrowing the result set.
        if self.save(ctx) {
            self.selected = None;
            self.browser.selected.clear();
            self.browser.anchor = None;
        }
        self.browser.smart = None;
        self.browser.top = true;
        self.refresh();
    }

    fn browser_filters(&mut self, ui: &mut Ui, ctx: &Context) {
        let wide = ui.available_width() > 440.;
        if wide {
            let id = self
                .browser
                .smart
                .or(self.criteria.folder)
                .or(self.criteria.board);
            let title = id
                .and_then(|id| self.nodes.iter().find(|n| n.id == id))
                .map(|n| n.name.as_str())
                .unwrap_or_else(|| {
                    if !self.criteria.tags.is_empty() {
                        "标签筛选"
                    } else if self.criteria.unfiled {
                        "未分类"
                    } else if self.criteria.favorite {
                        "收藏"
                    } else if self.criteria.days.is_some() {
                        "最近添加"
                    } else {
                        "全部素材"
                    }
                });
            let w = (ui.available_width() - 325.).min(300.);
            ui.add_sized(
                [w, 30.],
                Label::new(RichText::new(title).strong().size(16.).color(PAPER)).truncate(),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if tool(
                ui,
                glyph::BOOKMARK_SIMPLE,
                "将当前条件保存为智能分类",
                false,
            ) {
                self.open_page(Page::new_node(
                    Kind::Smart,
                    None,
                    Some(self.current_filter()),
                ));
            }
            let active = self.criteria != Filter::default()
                || !self.filter.is_empty()
                || !self.query.is_empty();
            if tool(ui, glyph::FUNNEL, "组合筛选", active) {
                self.open_page(Page::Filter(self.current_filter()));
            }
            if active && tool(ui, glyph::X, "清空所有条件", false) {
                self.apply_filter(ctx, Filter::default(), None);
            }
            let previous = self.filter;
            ComboBox::from_id_salt("type")
                .width(92.)
                .selected_text(kind_name(self.filter))
                .show_ui(ui, |ui| {
                    for k in KINDS {
                        ui.selectable_value(&mut self.filter, k, kind_name(k));
                    }
                });
            if self.filter != previous {
                self.filter_changed(ctx);
            }
            if wide {
                label(ui, &format!("{} 个素材", self.results.len()));
            }
        });
    }

    fn navigation(&mut self, ui: &mut Ui, ctx: &Context) {
        for (icon, name, f) in [
            (glyph::SQUARES_FOUR, "全部素材", Filter::default()),
            (
                glyph::CLOCK,
                "最近添加 · 30 天",
                Filter {
                    days: Some(30),
                    ..Default::default()
                },
            ),
            (
                glyph::STAR,
                "收藏",
                Filter {
                    favorite: true,
                    ..Default::default()
                },
            ),
            (
                glyph::TRAY,
                "未分类",
                Filter {
                    unfiled: true,
                    ..Default::default()
                },
            ),
        ] {
            let active = self.browser.smart.is_none() && self.criteria == f;
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 31.), Sense::click());
            if active || r.hovered() {
                ui.painter()
                    .rect_filled(rect, RADIUS, if active { CHOSEN } else { TILE });
            }
            let color = if active { ACCENT } else { PAPER };
            ui.painter().text(
                rect.left_center() + vec2(16., 0.),
                Align2::CENTER_CENTER,
                icon,
                FontId::proportional(18.),
                color,
            );
            ui.painter().text(
                rect.left_center() + vec2(34., 0.),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(14.),
                color,
            );
            if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.apply_filter(ctx, f, None);
            }
        }
        for section in [Kind::Folder, Kind::Tag, Kind::Smart, Kind::Board] {
            ui.add_space(9.);
            ui.separator();
            ui.horizontal(|ui| {
                label(ui, category(&section).1);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button(RichText::new(glyph::PLUS).size(17.))
                        .on_hover_text(format!("新建{}", category(&section).1))
                        .clicked()
                    {
                        let f = (section == Kind::Smart).then(|| self.current_filter());
                        self.open_page(Page::new_node(section.clone(), None, f));
                    }
                    if section == Kind::Tag
                        && ui
                            .small_button(RichText::new(glyph::SWATCHES).size(17.))
                            .on_hover_text("新建标签组")
                            .clicked()
                    {
                        self.open_page(Page::new_node(Kind::Group, None, None));
                    }
                });
            });
            if let Some(roots) = self.browser.children.get(&None) {
                for j in 0..roots.len() {
                    let i = self.browser.children[&None][j];
                    let kind = &self.nodes[i].kind;
                    if *kind == section || (section == Kind::Tag && *kind == Kind::Group) {
                        self.tree_row(ui, ctx, i, 0);
                        if !self.in_library {
                            return;
                        }
                    }
                }
            }
        }
    }

    fn tree_row(&mut self, ui: &mut Ui, ctx: &Context, i: usize, depth: usize) {
        let n = &self.nodes[i];
        let id = n.id;
        let expanded = !self.browser.collapsed.contains(&id);
        let count = self.browser.children.get(&Some(id)).map_or(0, Vec::len);
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 29.));
        if ui.is_rect_visible(rect) {
            let parent = matches!(n.kind, Kind::Folder | Kind::Group);
            let active = match n.kind {
                Kind::Folder => self.criteria.folder == Some(id),
                Kind::Tag => self.criteria.tags.contains(&id),
                Kind::Smart => self.browser.smart == Some(id),
                Kind::Board => self.board_id == id,
                Kind::Group => false,
            };
            let x = rect.left() + (depth as f32 * 13.).min(rect.width() * 0.32);
            let y = rect.center().y;
            let edit_rect = Rect::from_center_size(pos2(rect.right() - 12., y), vec2(23., 26.));
            let add_rect = edit_rect.translate(vec2(-23., 0.));
            let caret = Rect::from_center_size(pos2(x + 8., y), vec2(16., 26.));
            let row_id = ui.make_persistent_id(("node", id));
            let mut hit = rect;
            hit.max.x = if parent {
                add_rect.left()
            } else {
                edit_rect.left()
            };
            if count > 0 {
                hit.min.x = caret.right();
            }
            let r = ui
                .interact(hit, row_id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let dropping = n.kind == Kind::Folder && r.dnd_hover_payload::<Assets>().is_some();
            let p = ui.painter();
            if active || dropping || r.hovered() {
                p.rect_filled(
                    rect,
                    RADIUS,
                    if dropping {
                        ACCENT
                    } else if active {
                        CHOSEN
                    } else {
                        TILE
                    },
                );
            }
            let fg = if dropping {
                INK
            } else if active {
                ACCENT
            } else {
                PAPER
            };
            let mut toggle = false;
            if count > 0 {
                let c = ui.interact(caret, row_id.with("toggle"), Sense::click());
                p.text(
                    caret.center(),
                    Align2::CENTER_CENTER,
                    if expanded {
                        glyph::CARET_DOWN
                    } else {
                        glyph::CARET_RIGHT
                    },
                    FontId::proportional(12.),
                    if c.hovered() { PAPER } else { MUTED },
                );
                toggle = c.clicked();
            }
            let icon = pos2(x + if parent { 26. } else { 15. }, y);
            let color = if dropping { INK } else { tint(n) };
            if n.kind == Kind::Tag {
                p.circle_filled(icon, 4., color);
            } else {
                p.text(
                    icon,
                    Align2::CENTER_CENTER,
                    category(&n.kind).0,
                    FontId::proportional(17.),
                    color,
                );
            }
            hit.min.x = icon.x + 13.;
            clipped(p, hit, &n.name, fg, 1);
            let action = |rect: Rect, glyph: &str, hint: &str| {
                let button = ui.interact(rect, row_id.with(glyph), Sense::click());
                p.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    glyph,
                    FontId::proportional(16.),
                    if button.hovered() { ACCENT } else { MUTED },
                );
                button.on_hover_text(hint).clicked()
            };
            if action(edit_rect, glyph::DOTS_THREE, "编辑、移动或删除") || r.secondary_clicked()
            {
                self.open_page(Page::Edit {
                    node: n.clone(),
                    send: false,
                });
            } else if parent && action(add_rect, glyph::PLUS, "新建子分类或标签") {
                let kind = if n.kind == Kind::Group {
                    Kind::Tag
                } else {
                    Kind::Folder
                };
                self.open_page(Page::new_node(kind, Some(id), None));
            } else if dropping && let Some(items) = r.dnd_release_payload::<Assets>() {
                self.browser.drop_target = Some((items, id));
                return;
            } else if r.clicked() {
                match n.kind {
                    Kind::Board => {
                        self.switch(ctx, Some(id));
                        return;
                    }
                    Kind::Folder => self.apply_filter(
                        ctx,
                        Filter {
                            folder: Some(id),
                            ..Default::default()
                        },
                        None,
                    ),
                    Kind::Group => toggle = true,
                    Kind::Smart => {
                        if let Some(f) = &n.filter {
                            self.apply_filter(ctx, f.clone(), Some(id));
                        }
                    }
                    Kind::Tag => {
                        let mut f = self.current_filter();
                        if f.tags.contains(&id) {
                            f.tags.retain(|&t| t != id);
                        } else {
                            f.tags.push(id);
                        }
                        self.apply_filter(ctx, f, None);
                    }
                }
            } else if r.hovered() {
                r.on_hover_text(&n.name);
            }
            if toggle && !self.browser.collapsed.remove(&id) {
                self.browser.collapsed.insert(id);
            }
        }
        if expanded {
            for j in 0..count {
                self.tree_row(ui, ctx, self.browser.children[&Some(id)][j], depth + 1);
            }
        }
    }

    fn select_results(&mut self, ctx: &Context) {
        if let Some(&i) = self.results.first()
            && self.select(ctx, Some(i))
        {
            self.browser.selected = self
                .results
                .iter()
                .map(|&j| self.entries[j].card.item.id)
                .collect();
            self.browser.anchor = Some(self.entries[i].card.item.id);
        }
    }

    fn pick_asset(&mut self, ctx: &Context, i: usize, modifiers: Modifiers) -> bool {
        let id = self.entries[i].card.item.id;
        if modifiers.command && !modifiers.shift && self.browser.selected.contains(&id) {
            let next = self
                .browser
                .selected
                .iter()
                .find(|&&other| other != id)
                .and_then(|key| {
                    self.entries
                        .binary_search_by_key(key, |e| e.card.item.id)
                        .ok()
                });
            if !self.select(ctx, next) {
                return false;
            }
            self.browser.selected.remove(&id);
            self.browser.anchor = next.map(|j| self.entries[j].card.item.id);
            return true;
        }
        if !self.select(ctx, Some(i)) {
            return false;
        }
        if !modifiers.command {
            self.browser.selected.clear();
        }
        if modifiers.shift
            && let Some(anchor) = self.browser.anchor
        {
            let position = |key: i64| {
                self.results
                    .binary_search_by(|&j| key.cmp(&self.entries[j].card.item.id))
            };
            if let (Ok(a), Ok(b)) = (position(anchor), position(id)) {
                self.browser.selected.extend(
                    self.results[a.min(b)..=a.max(b)]
                        .iter()
                        .map(|&j| self.entries[j].card.item.id),
                );
                return true;
            }
        }
        self.browser.selected.insert(id);
        self.browser.anchor = Some(id);
        true
    }

    fn asset_grid(&mut self, ui: &mut Ui, ctx: &Context) {
        let size = ui.available_size();
        if self.results.is_empty() {
            let (r, _) = ui.allocate_exact_size(size, Sense::hover());
            let empty = self.entries.is_empty();
            ui.painter().text(
                r.center() - vec2(0., 30.),
                Align2::CENTER_CENTER,
                if empty { glyph::STACK } else { glyph::FUNNEL },
                FontId::proportional(42.),
                MUTED,
            );
            ui.painter().text(
                r.center() + vec2(0., 12.),
                Align2::CENTER_CENTER,
                if empty {
                    "拖入文件或点击右上角导入"
                } else {
                    "没有符合条件的素材"
                },
                FontId::proportional(15.),
                PAPER,
            );
            return;
        }
        let gap = 10.;
        ui.spacing_mut().item_spacing = Vec2::splat(gap);
        let cols = ((size.x + gap) / (174. + self.browser.zoom))
            .floor()
            .max(1.) as usize;
        let w = ((size.x + gap - 8.) / cols as f32 - gap).min(340.);
        let h = (w * 0.75).round() + 35.;
        let mut scroll = ScrollArea::vertical()
            .id_salt("assets")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.browser.top) {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let mut pick = None;
        scroll.show_rows(ui, h, self.results.len().div_ceil(cols), |ui, rows| {
            for row in rows {
                let (_, strip) = ui.allocate_space(vec2(ui.available_width(), h));
                for col in 0..cols {
                    let Some(&i) = self.results.get(row * cols + col) else {
                        break;
                    };
                    let rect = Rect::from_min_size(
                        strip.min + vec2(col as f32 * (w + gap), 0.),
                        vec2(w, h),
                    );
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let id = self.entries[i].card.item.id;
                    let r = ui.interact(
                        rect,
                        ui.make_persistent_id(("asset", id)),
                        Sense::click_and_drag(),
                    );
                    self.thumbnail(ui, i, &r);
                    if r.clicked() || r.drag_started() {
                        pick = Some((i, r));
                    }
                }
            }
        });
        if let Some((i, r)) = pick {
            if r.drag_started() {
                if self
                    .browser
                    .selected
                    .contains(&self.entries[i].card.item.id)
                    || self.pick_asset(ctx, i, Modifiers::NONE)
                {
                    r.dnd_set_drag_payload(Assets(self.browser.selected.iter().copied().collect()));
                }
            } else if self.pick_asset(ctx, i, ctx.input(|i| i.modifiers)) && r.double_clicked() {
                self.inspector = true;
            }
        }
    }

    fn thumbnail(&mut self, ui: &Ui, i: usize, r: &Response) {
        let p = ui.painter();
        let rect = r.rect;
        let e = &self.entries[i];
        let it = &e.card.item;
        let active = self.browser.selected.contains(&it.id);
        let note = it.kind == "note";
        let body = Rect::from_min_max(rect.min + vec2(4., 4.), rect.max - vec2(4., 31.));
        p.rect_filled(
            rect,
            RADIUS,
            if active {
                CHOSEN
            } else if r.hovered() {
                TILE
            } else {
                SURFACE
            },
        );
        p.rect_filled(
            body,
            RADIUS,
            if note {
                Color32::from_rgb(65, 51, 43)
            } else {
                TILE
            },
        );
        let px = (body.width() * ui.ctx().pixels_per_point()).ceil() as u32;
        let preview = match (it.kind.as_str(), &e.card.path) {
            ("image", Some(path)) => self.pictures.preview(ui.ctx(), it.id, path, px),
            ("model", Some(path)) => self
                .models
                .preview(ui.ctx(), it.id, path, px, ORBIT)
                .map(|id| id.map(|id| (id, 4. / 3.))),
            _ => Ok(None),
        };
        let (icon, _) = kind_info(&it.kind);
        match preview {
            Ok(Some((id, aspect))) => {
                let w = body.width().min(body.height() * aspect);
                let size = vec2(w, w / aspect);
                egui::Image::new((id, size))
                    .corner_radius(RADIUS)
                    .paint_at(ui, Rect::from_center_size(body.center(), size));
            }
            Ok(None) if note => clipped(
                p,
                body.shrink(12.),
                if it.text.is_empty() {
                    "便签"
                } else {
                    &it.text
                },
                PAPER,
                (body.height() / 19.) as usize,
            ),
            Ok(None) => {
                p.text(
                    body.center(),
                    Align2::CENTER_CENTER,
                    icon,
                    FontId::proportional(32.),
                    MUTED,
                );
            }
            Err(msg) => clipped(p, body.shrink(12.), &msg, ACCENT, 4),
        }
        let y = rect.bottom() - 16.;
        p.text(
            pos2(rect.left() + 16., y),
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(16.),
            if active { ACCENT } else { MUTED },
        );
        clipped(
            p,
            Rect::from_min_max(pos2(rect.left() + 30., y - 13.), rect.max - vec2(9., 3.)),
            &it.name,
            PAPER,
            1,
        );
        if self.meta.get(&it.id).is_some_and(|m| m.favorite) {
            let at = body.right_top() + vec2(-15., 15.);
            p.circle_filled(at, 11., INK);
            p.text(
                at,
                Align2::CENTER_CENTER,
                glyph::STAR,
                FontId::proportional(16.),
                ACCENT,
            );
        }
        if active {
            p.rect_stroke(
                rect,
                RADIUS,
                Stroke::new(1.5_f32, ACCENT),
                StrokeKind::Inside,
            );
        } else {
            p.rect_stroke(
                rect,
                RADIUS,
                Stroke::new(1.0_f32, Color32::from_white_alpha(23)),
                StrokeKind::Inside,
            );
        }
        if r.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }

    fn selection_bar(&mut self, ui: &mut Ui, ctx: &Context) {
        let count = self.browser.selected.len();
        let wide = ui.available_width() > 420.;
        ui.spacing_mut().item_spacing.x = 4.;
        if count == 0 {
            if tool(ui, glyph::SELECTION_ALL, "全选当前结果  Ctrl+A", false) {
                self.select_results(ctx);
            }
            label(ui, &format!("{} 个素材", self.results.len()));
            if wide {
                label(ui, "Ctrl / Shift 多选 · 拖到分类添加，按 Shift 移动");
            }
        } else {
            if tool(ui, glyph::X, "取消选择  Esc", false) && self.select(ctx, None) {
                self.browser.selected.clear();
                return;
            }
            label(ui, &format!("已选 {count}"));
            let favorite = self
                .browser
                .selected
                .iter()
                .all(|id| self.meta.get(id).is_some_and(|m| m.favorite));
            if tool(
                ui,
                glyph::STAR,
                if favorite {
                    "取消收藏"
                } else {
                    "收藏所选素材"
                },
                favorite,
            ) {
                let ids: Vec<_> = self.browser.selected.iter().copied().collect();
                self.apply_changes(
                    ctx,
                    &ids,
                    &Changes {
                        favorite: Some(!favorite),
                        ..Default::default()
                    },
                );
                return;
            }
            if ui
                .button(if wide { "分类和标签" } else { "整理" })
                .clicked()
            {
                let mut counts = HashMap::new();
                for id in &self.browser.selected {
                    if let Some(meta) = self.meta.get(id) {
                        for &link in &meta.links {
                            *counts.entry(link).or_default() += 1;
                        }
                    }
                }
                self.open_page(Page::Organize {
                    ids: self.browser.selected.iter().copied().collect(),
                    counts,
                    changes: Changes::default(),
                });
            }
            ui.menu_button(if wide { "添加到画布" } else { "画布" }, |ui| {
                ui.set_min_width(150.);
                if ui.button("新建画布并添加").clicked() {
                    let mut page = Page::new_node(Kind::Board, None, None);
                    if let Page::Edit { send, .. } = &mut page {
                        *send = true;
                    }
                    self.open_page(page);
                    ui.close();
                }
                ui.separator();
                let mut target = None;
                ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                    for n in self.nodes.iter().filter(|n| n.kind == Kind::Board) {
                        if ui
                            .selectable_label(n.id == self.board_id, &n.name)
                            .clicked()
                        {
                            target = Some(n.id);
                        }
                    }
                });
                if let Some(board) = target {
                    ui.close();
                    let items: Vec<_> = self.browser.selected.iter().copied().collect();
                    self.add_to_board(ctx, &items, board);
                }
            });
        }
        if ui.available_width() > 130. {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let range = -50.0..=100.;
                let slider = ui
                    .scope(|ui| {
                        ui.set_opacity(0.);
                        ui.add(
                            Slider::new(&mut self.browser.zoom, range.clone())
                                .handle_shape(egui::style::HandleShape::Circle)
                                .show_value(false),
                        )
                    })
                    .inner
                    .on_hover_text("缩略图大小");
                if slider.drag_started() || slider.clicked() {
                    slider.request_focus();
                }
                let rect = slider.rect;
                // Match egui's circular slider travel while keeping the full hit area.
                let travel = rect.x_range().shrink(rect.height() / 2.5);
                let y = rect.center().y;
                let x = remap_clamp(self.browser.zoom, range, travel.min..=travel.max);
                let painter = ui.painter();
                let alpha = if slider.has_focus() { 100 } else { 48 };
                painter.hline(
                    travel,
                    y,
                    Stroke::new(3.0_f32, Color32::from_white_alpha(alpha)),
                );
                painter.circle_filled(pos2(x, y), 5., ACCENT);
                label(ui, glyph::GRID_FOUR);
            });
        }
    }

    fn apply_changes(&mut self, ctx: &Context, ids: &[i64], changes: &Changes) {
        if !self.save(ctx) {
            return;
        }
        match self.library.organize(ids, changes) {
            Ok(()) => {
                self.notify(ctx, format!("已整理 {} 个素材", ids.len()));
                self.reload(ctx);
                if self.criteria != Filter::default() || !self.query.is_empty() {
                    self.browser.selected.retain(|id| {
                        self.results
                            .binary_search_by(|&i| id.cmp(&self.entries[i].card.item.id))
                            .is_ok()
                    });
                    if let Some(i) = self.selected
                        && !self
                            .browser
                            .selected
                            .contains(&self.entries[i].card.item.id)
                    {
                        let next = self.browser.selected.first().and_then(|id| {
                            self.entries
                                .binary_search_by_key(id, |e| e.card.item.id)
                                .ok()
                        });
                        self.select(ctx, next);
                    }
                }
            }
            Err(err) => self.notify(ctx, err),
        }
    }

    fn open_page(&mut self, page: Page) {
        self.browser.dialog = Some(Dialog {
            page,
            focus: true,
            error: String::new(),
        });
    }

    fn browser_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.browser.dialog.take() else {
            return;
        };
        let mut delete = false;
        let mut save_as = false;
        let modal = Modal::new(Id::new("browser dialog"))
            .frame(glass().inner_margin(18))
            .show(ctx, |ui| {
                ui.set_width(390.);
                let deleting = matches!(dialog.page, Page::Delete(_));
                let mut enabled = true;
                let title = match &dialog.page {
                    Page::Edit { node, .. } => format!(
                        "{}{}",
                        if node.id == 0 { "新建" } else { "编辑" },
                        category(&node.kind).1
                    ),
                    Page::Filter(_) => "组合筛选".into(),
                    Page::Delete(n) => format!("删除{}？", category(&n.kind).1),
                    Page::Organize { ids, .. } => format!("整理 {} 个素材", ids.len()),
                };
                ui.heading(&title);
                ui.add_space(5.);
                let mut fields = ScrollArea::vertical()
                    .id_salt(("fields", &title))
                    .max_height((ctx.content_rect().height() - 225.).max(165.));
                let opening = std::mem::take(&mut dialog.focus);
                if opening {
                    fields = fields.vertical_scroll_offset(0.);
                }
                fields.show(ui, |ui| {
                    ui.set_width(378.);
                    match &mut dialog.page {
                        Page::Edit { node, .. } => {
                            let name = ui.add(
                                TextEdit::singleline(&mut node.name)
                                    .hint_text("名称")
                                    .desired_width(f32::INFINITY)
                                    .margin(8),
                            );
                            if opening {
                                name.request_focus();
                            }
                            enabled = !node.name.trim().is_empty();
                            if matches!(node.kind, Kind::Folder | Kind::Tag) {
                                let folder = node.kind == Kind::Folder;
                                label(ui, if folder { "上级分类" } else { "标签组" });
                                self.node_picker(
                                    ui,
                                    if folder { Kind::Folder } else { Kind::Group },
                                    &mut node.parent,
                                    node.id,
                                    if folder { "顶层分类" } else { "不分组" },
                                );
                            }
                            ui.horizontal(|ui| {
                                label(ui, "颜色");
                                let [r, g, b, _] = tint(node).to_array();
                                let mut color = [r, g, b];
                                if ui.color_edit_button_srgb(&mut color).changed() {
                                    let [r, g, b] = color;
                                    node.color = Some(format!("#{r:02X}{g:02X}{b:02X}"));
                                }
                                if ui.small_button("恢复默认").clicked() {
                                    node.color = None;
                                }
                            });
                            if let Some(f) = &mut node.filter {
                                self.filter_editor(ui, f);
                            }
                        }
                        Page::Delete(n) => {
                            ui.strong(&n.name);
                            ui.label(match n.kind {
                                Kind::Folder => "子分类会移到顶层，分类内的素材仍保留在素材库。",
                                Kind::Group => "组内标签会移到未分组，已关联的素材不受影响。",
                                Kind::Board => "将删除这张画布的布局和引用，素材仍保留在素材库。",
                                _ => "素材仍保留在素材库。",
                            });
                        }
                        Page::Filter(f) => self.filter_editor(ui, f),
                        Page::Organize {
                            ids,
                            counts,
                            changes,
                        } => self.organize_editor(ui, ids.len(), counts, changes),
                    }
                });
                if !dialog.error.is_empty() {
                    ui.colored_label(ACCENT, &dialog.error);
                }
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    if let Page::Edit { node, .. } = &dialog.page
                        && node.id != 0
                    {
                        let last = node.kind == Kind::Board
                            && self.nodes.iter().filter(|n| n.kind == Kind::Board).count() == 1;
                        delete = ui
                            .add_enabled(!last, Button::new("删除"))
                            .on_disabled_hover_text("请至少保留一张画布")
                            .clicked();
                    }
                    if matches!(dialog.page, Page::Filter(_)) {
                        save_as = ui.button("存为智能分类").clicked();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let submit = if deleting {
                            Button::new("确认删除").fill(Color32::from_rgb(182, 62, 54))
                        } else if matches!(dialog.page, Page::Edit { .. }) {
                            primary("保存")
                        } else {
                            primary("应用")
                        };
                        let ok = ui.add_enabled(enabled, submit).clicked();
                        if ui.button("取消").clicked() {
                            ui.close();
                        }
                        ok
                    })
                    .inner
                })
                .inner
            });
        if delete && let Page::Edit { node, .. } = dialog.page {
            self.open_page(Page::Delete(node));
            return;
        }
        if save_as && let Page::Filter(f) = dialog.page {
            self.open_page(Page::new_node(Kind::Smart, None, Some(f)));
            return;
        }
        if modal.should_close() {
            return;
        }
        if modal.inner && self.save(ctx) {
            match &dialog.page {
                Page::Edit { node, send } => match self.library.put_node(node.clone()) {
                    Ok(saved) => {
                        if let Some(parent) = saved.parent {
                            self.browser.collapsed.remove(&parent);
                        }
                        self.reload(ctx);
                        if *send {
                            let ids: Vec<_> = self.browser.selected.iter().copied().collect();
                            self.add_to_board(ctx, &ids, saved.id);
                        } else if let Some(f) = saved.filter {
                            self.apply_filter(ctx, f, Some(saved.id));
                        }
                        return;
                    }
                    Err(err) => dialog.error = err.to_string(),
                },
                Page::Delete(n) => match self.library.delete_node(n.id) {
                    Ok(()) => {
                        self.reload(ctx);
                        return;
                    }
                    Err(err) => dialog.error = err.to_string(),
                },
                Page::Filter(f) => {
                    self.apply_filter(ctx, f.clone(), None);
                    return;
                }
                Page::Organize { ids, changes, .. } => {
                    self.apply_changes(ctx, ids, changes);
                    return;
                }
            }
        }
        self.browser.dialog = Some(dialog);
    }

    fn node_path(&self, n: &Node) -> String {
        let mut path = vec![n.name.as_str()];
        let mut parent = n.parent;
        while let Some(p) = parent.and_then(|id| self.nodes.iter().find(|n| n.id == id)) {
            path.push(&p.name);
            parent = p.parent;
        }
        path.reverse();
        path.join(" / ")
    }

    fn node_picker(
        &self,
        ui: &mut Ui,
        kind: Kind,
        value: &mut Option<i64>,
        exclude: i64,
        empty: &str,
    ) {
        let text = value
            .and_then(|id| self.nodes.iter().find(|n| n.id == id))
            .map_or_else(|| empty.to_owned(), |n| self.node_path(n));
        ComboBox::from_id_salt(("node picker", category(&kind).1))
            .width(ui.available_width())
            .truncate()
            .selected_text(text)
            .show_ui(ui, |ui| {
                ui.selectable_value(value, None, empty);
                for n in self
                    .nodes
                    .iter()
                    .filter(|n| n.kind == kind && n.id != exclude)
                {
                    ui.selectable_value(value, Some(n.id), self.node_path(n));
                }
            });
    }

    fn filter_editor(&self, ui: &mut Ui, f: &mut Filter) {
        ui.separator();
        label(ui, "同时满足以下条件");
        ui.add(
            TextEdit::singleline(&mut f.query)
                .hint_text("搜索关键词")
                .desired_width(f32::INFINITY)
                .margin(8),
        );
        ui.horizontal(|ui| {
            for k in KINDS {
                if ui.selectable_label(f.kind == k, kind_name(k)).clicked() {
                    f.kind = k.into();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut f.favorite, "只看收藏");
            let mut recent = f.days.is_some();
            if ui.checkbox(&mut recent, "最近").changed() {
                f.days = recent.then_some(30);
            }
            if let Some(days) = &mut f.days {
                ui.add(DragValue::new(days).range(1..=u32::MAX).suffix(" 天"));
            }
        });
        if ui.checkbox(&mut f.unfiled, "只看未分类").changed() && f.unfiled {
            f.folder = None;
        }
        if !f.unfiled {
            self.node_picker(ui, Kind::Folder, &mut f.folder, 0, "所有分类");
        }
        self.node_picker(ui, Kind::Board, &mut f.board, 0, "不限画布");
        label(ui, "同时带有以下标签");
        for n in self.nodes.iter().filter(|n| n.kind == Kind::Tag) {
            let mut checked = f.tags.contains(&n.id);
            if ui
                .checkbox(
                    &mut checked,
                    RichText::new(self.node_path(n)).color(tint(n)),
                )
                .changed()
            {
                if checked {
                    f.tags.push(n.id);
                } else {
                    f.tags.retain(|&id| id != n.id);
                }
            }
        }
    }

    fn organize_editor(
        &self,
        ui: &mut Ui,
        total: usize,
        counts: &HashMap<i64, usize>,
        changes: &mut Changes,
    ) {
        label(ui, "勾选添加，取消勾选移除。横线表示部分素材已关联。");
        for kind in [Kind::Folder, Kind::Tag] {
            ui.separator();
            ui.strong(category(&kind).1);
            if kind == Kind::Folder
                && ui
                    .checkbox(&mut changes.replace_folders, "移动：用勾选的分类替换原分类")
                    .changed()
            {
                changes.remove.retain(|id| {
                    self.nodes
                        .iter()
                        .any(|n| n.id == *id && n.kind == Kind::Tag)
                });
            }
            let mut empty = true;
            for n in self.nodes.iter().filter(|n| n.kind == kind) {
                empty = false;
                let replaced = changes.replace_folders && kind == Kind::Folder;
                let count = counts.get(&n.id).copied().unwrap_or(0);
                let add = changes.add.contains(&n.id);
                let remove = changes.remove.contains(&n.id);
                let mixed = !replaced && !add && !remove && count > 0 && count < total;
                let mut checked = add || (!remove && !replaced && count == total);
                let mut text = self.node_path(n);
                if mixed {
                    text.push_str(&format!("  {count}/{total}"));
                }
                if ui
                    .add(
                        Checkbox::new(&mut checked, RichText::new(text).color(tint(n)))
                            .indeterminate(mixed),
                    )
                    .changed()
                {
                    changes.add.retain(|&id| id != n.id);
                    changes.remove.retain(|&id| id != n.id);
                    if checked {
                        changes.add.push(n.id);
                    } else if !replaced {
                        changes.remove.push(n.id);
                    }
                }
            }
            if empty {
                label(ui, "在左侧栏点击 + 新建");
            }
        }
    }
}
