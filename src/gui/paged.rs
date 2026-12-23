use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use pumpkin_plugin_api::{LocalBoxFuture, Screen, TextComponent};

use super::{
    ClickOutcome, ClickPolicy, GuiClickContext, GuiContext, GuiItemSpec, GuiScreen, GuiSlot,
    Pagination, make_component,
};

/// 28 внутренних слотов стандартного сундука 9x6 (`4` строки по `7` слотов без боковых рамок).
pub const PAGED_28_SLOTS: [u32; 28] = [
    10, 11, 12, 13, 14, 15, 16, //
    19, 20, 21, 22, 23, 24, 25, //
    28, 29, 30, 31, 32, 33, 34, //
    37, 38, 39, 40, 41, 42, 43, //
];

const BORDER_SLOTS: [u32; 26] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, //
    9, 17, 18, 26, 27, 35, 36, 44, //
    45, 46, 47, 48, 49, 50, 51, 52, 53, //
];

type ItemRenderer<T> = Arc<dyn Fn(&T, usize) -> GuiItemSpec + Send + Sync>;
type ItemsLoader<T> = Arc<dyn Fn(&GuiContext<'_>) -> Vec<T> + Send + Sync>;
type SelectCallback<T> = Arc<
    dyn for<'a> Fn(&'a GuiClickContext<'a>, T, usize) -> LocalBoxFuture<'a, ClickOutcome>
        + Send
        + Sync,
>;
type ExtraCallback =
    Arc<dyn for<'a> Fn(&'a GuiClickContext<'a>) -> LocalBoxFuture<'a, ClickOutcome> + Send + Sync>;

struct ExtraButton {
    slot: u32,
    spec: GuiItemSpec,
    handler: Option<ExtraCallback>,
}

/// Готовый универсальный экран списков (`Screen::Generic9x6`, 28 слотов контента,
/// автоматическая пагинация `◀` / `▶` in-place без сброса курсора).
pub struct PagedListScreen<T> {
    title: String,
    page: AtomicUsize,
    items: RwLock<Vec<T>>,
    loader: Option<ItemsLoader<T>>,
    renderer: ItemRenderer<T>,
    on_select: Option<SelectCallback<T>>,
    border_primary: Option<GuiItemSpec>,
    border_secondary: Option<GuiItemSpec>,
    prev_slot: u32,
    next_slot: u32,
    info_slot: Option<u32>,
    prev_label: String,
    next_label: String,
    page_info_fmt: String,
    empty_item: Option<(u32, GuiItemSpec)>,
    extra_buttons: Vec<ExtraButton>,
    click_cooldown: Option<Duration>,
}

impl<T> PagedListScreen<T>
where
    T: Clone + Send + Sync + 'static,
{
    #[must_use]
    pub fn new<R>(title: impl Into<String>, items: Vec<T>, renderer: R) -> Self
    where
        R: Fn(&T, usize) -> GuiItemSpec + Send + Sync + 'static,
    {
        Self {
            title: title.into(),
            page: AtomicUsize::new(0),
            items: RwLock::new(items),
            loader: None,
            renderer: Arc::new(renderer),
            on_select: None,
            border_primary: None,
            border_secondary: None,
            prev_slot: 48,
            next_slot: 50,
            info_slot: Some(49),
            prev_label: "&6&l◀ Prev".to_owned(),
            next_label: "&6&lNext ▶".to_owned(),
            page_info_fmt: "&6&lPage &e{page}&7/&e{total} &8({items})".to_owned(),
            empty_item: None,
            extra_buttons: Vec::new(),
            click_cooldown: Some(Duration::from_millis(120)),
        }
    }

    /// Позволяет динамически перечитывать список при каждом `render()` / обновлении.
    #[must_use]
    pub fn with_loader<L>(mut self, loader: L) -> Self
    where
        L: Fn(&GuiContext<'_>) -> Vec<T> + Send + Sync + 'static,
    {
        self.loader = Some(Arc::new(loader));
        self
    }

    #[must_use]
    pub fn on_select<F>(mut self, f: F) -> Self
    where
        F: for<'a> Fn(&'a GuiClickContext<'a>, T, usize) -> LocalBoxFuture<'a, ClickOutcome>
            + Send
            + Sync
            + 'static,
    {
        self.on_select = Some(Arc::new(f));
        self
    }

    #[must_use]
    pub fn border_item(mut self, item: Option<GuiItemSpec>) -> Self {
        self.border_primary = item.clone();
        self.border_secondary = item;
        self
    }

    #[must_use]
    pub fn themed_borders(
        mut self,
        primary: Option<GuiItemSpec>,
        secondary: Option<GuiItemSpec>,
    ) -> Self {
        self.border_primary = primary;
        self.border_secondary = secondary;
        self
    }

    #[cfg(feature = "text")]
    #[must_use]
    pub fn with_theme(mut self, theme: &crate::text::ExaTheme) -> Self {
        if theme.show_gui_borders {
            self.border_primary = Some(GuiItemSpec::new(&theme.gui_border_primary, 1).name(" "));
            self.border_secondary =
                Some(GuiItemSpec::new(&theme.gui_border_secondary, 1).name(" "));
        } else {
            self.border_primary = None;
            self.border_secondary = None;
        }
        self.prev_label = format!("{}{} Prev", theme.primary_bold, crate::text::ExaIcons::PREV);
        self.next_label = format!("{}Next {}", theme.primary_bold, crate::text::ExaIcons::NEXT);
        self.page_info_fmt = format!(
            "{}Page {}{{page}}{}/{{total}} {}({{items}})",
            theme.primary_bold, theme.secondary, theme.text, theme.muted
        );
        self
    }

    #[must_use]
    pub fn nav_labels(
        mut self,
        prev_fmt: impl Into<String>,
        info_fmt: impl Into<String>,
        next_fmt: impl Into<String>,
    ) -> Self {
        self.prev_label = prev_fmt.into();
        self.page_info_fmt = info_fmt.into();
        self.next_label = next_fmt.into();
        self
    }

    #[must_use]
    pub const fn nav_slots(mut self, prev: u32, info: Option<u32>, next: u32) -> Self {
        self.prev_slot = prev;
        self.info_slot = info;
        self.next_slot = next;
        self
    }

    /// Показывает заглушку (например в слоте `22`), если список пуст.
    #[must_use]
    pub fn empty_placeholder(mut self, slot: u32, spec: GuiItemSpec) -> Self {
        self.empty_item = Some((slot, spec));
        self
    }

    /// Добавляет дополнительную кнопку (например, фильтр или «Назад» в нижней панели `45..53`).
    #[must_use]
    pub fn extra_button<F>(mut self, slot: u32, spec: GuiItemSpec, handler: F) -> Self
    where
        F: for<'a> Fn(&'a GuiClickContext<'a>) -> LocalBoxFuture<'a, ClickOutcome>
            + Send
            + Sync
            + 'static,
    {
        self.extra_buttons.push(ExtraButton {
            slot,
            spec,
            handler: Some(Arc::new(handler)),
        });
        self
    }

    #[must_use]
    pub const fn click_cooldown_opt(mut self, cd: Option<Duration>) -> Self {
        self.click_cooldown = cd;
        self
    }
}

impl<T> GuiScreen for PagedListScreen<T>
where
    T: Clone + Send + Sync + 'static,
{
    fn screen_type(&self) -> Screen {
        Screen::Generic9x6
    }

    fn policy(&self) -> ClickPolicy {
        ClickPolicy::ReadOnly
    }

    fn click_cooldown(&self) -> Option<Duration> {
        self.click_cooldown
    }

    fn title(&self, _ctx: &GuiContext<'_>) -> TextComponent {
        make_component(&self.title)
    }

    async fn render(&self, ctx: &GuiContext<'_>) -> Vec<(u32, GuiSlot)> {
        if let Some(ref loader) = self.loader {
            let fresh = loader(ctx);
            let mut guard = self.items.write().unwrap_or_else(PoisonError::into_inner);
            *guard = fresh;
        }

        let (total_items, clamped, total_pages, has_prev, has_next, page_specs) = {
            let guard = self.items.read().unwrap_or_else(PoisonError::into_inner);
            let pg = Pagination::new(self.page.load(Ordering::Relaxed), 28, guard.len());
            let clamped = pg.clamped_page();
            self.page.store(clamped, Ordering::Relaxed);
            let range = pg.range();
            let start = range.start;
            let specs: Vec<(u32, GuiItemSpec)> = guard[range]
                .iter()
                .enumerate()
                .filter_map(|(offset, item)| {
                    let slot = *PAGED_28_SLOTS.get(offset)?;
                    Some((slot, (self.renderer)(item, start + offset)))
                })
                .collect();
            (
                guard.len(),
                clamped,
                pg.total_pages(),
                pg.has_prev(),
                pg.has_next(),
                specs,
            )
        };

        let cur_1 = (clamped + 1).to_string();
        let total_s = total_pages.to_string();
        let items_s = total_items.to_string();

        let mut out = Vec::with_capacity(54);

        for (idx, &slot) in BORDER_SLOTS.iter().enumerate() {
            let chosen = if idx % 2 == 0 {
                self.border_primary.as_ref().or(self.border_secondary.as_ref())
            } else {
                self.border_secondary.as_ref().or(self.border_primary.as_ref())
            };
            if let Some(border) = chosen {
                out.push((slot, GuiSlot::Spec(border.clone())));
            }
        }

        if total_items == 0
            && let Some((slot, ref placeholder)) = self.empty_item
        {
            out.push((slot, GuiSlot::Spec(placeholder.clone())));
        } else {
            for (slot, spec) in page_specs {
                out.push((slot, GuiSlot::Spec(spec)));
            }
        }

        if has_prev {
            let label = format_nav(&self.prev_label, &cur_1, &total_s, &items_s);
            out.push((
                self.prev_slot,
                GuiSlot::Spec(
                    GuiItemSpec::new("minecraft:arrow", 1)
                        .name(label)
                        .add_lore(format!("&7Page &e{cur_1}&7/&e{total_s}")),
                ),
            ));
        }

        if let Some(info_slot) = self.info_slot {
            let label = format_nav(&self.page_info_fmt, &cur_1, &total_s, &items_s);
            let spec = GuiItemSpec::new("minecraft:book", (clamped as u8 + 1).min(64))
                .name(label)
                .add_lore(format!("&7Items: &f{items_s}"));
            #[cfg(feature = "text")]
            let spec = {
                let bar = crate::text::progress_bar(
                    (clamped + 1) as f64,
                    total_pages as f64,
                    10,
                    "&6|",
                    "&8.",
                );
                spec.add_lore(format!("&8[{bar}&8]"))
            };
            out.push((info_slot, GuiSlot::Spec(spec)));
        }

        if has_next {
            let label = format_nav(&self.next_label, &cur_1, &total_s, &items_s);
            out.push((
                self.next_slot,
                GuiSlot::Spec(
                    GuiItemSpec::new("minecraft:arrow", 1)
                        .name(label)
                        .add_lore(format!("&7Page &e{cur_1}&7/&e{total_s}")),
                ),
            ));
        }

        for btn in &self.extra_buttons {
            out.push((btn.slot, GuiSlot::Spec(btn.spec.clone())));
        }

        out
    }

    async fn on_click(&self, ctx: &GuiClickContext<'_>) -> ClickOutcome {
        if !ctx.is_top_inventory() {
            return ClickOutcome::Cancel;
        }
        let clicked = ctx.raw_slot as u32;

        if let Some(btn) = self.extra_buttons.iter().find(|b| b.slot == clicked) {
            return match &btn.handler {
                Some(h) => h(ctx).await,
                None => ClickOutcome::Cancel,
            };
        }

        let (total_len, pg) = {
            let guard = self.items.read().unwrap_or_else(PoisonError::into_inner);
            let len = guard.len();
            let p = Pagination::new(self.page.load(Ordering::Relaxed), 28, len);
            (len, p)
        };

        if clicked == self.prev_slot {
            if pg.has_prev() {
                self.page.store(pg.clamped_page() - 1, Ordering::Relaxed);
                return ClickOutcome::CancelAndRefresh;
            }
            return ClickOutcome::Cancel;
        }

        if clicked == self.next_slot {
            if pg.has_next() {
                self.page.store(pg.clamped_page() + 1, Ordering::Relaxed);
                return ClickOutcome::CancelAndRefresh;
            }
            return ClickOutcome::Cancel;
        }

        if let Some(pos) = PAGED_28_SLOTS.iter().position(|&s| s == clicked) {
            let item_idx = pg.clamped_page() * 28 + pos;
            if item_idx < total_len {
                let item_opt = {
                    let guard = self.items.read().unwrap_or_else(PoisonError::into_inner);
                    guard.get(item_idx).cloned()
                };
                if let (Some(item), Some(cb)) = (item_opt, &self.on_select) {
                    return cb(ctx, item, item_idx).await;
                }
            }
        }

        ClickOutcome::Cancel
    }
}

fn format_nav(template: &str, page: &str, total: &str, items: &str) -> String {
    template
        .replace("{page}", page)
        .replace("{total}", total)
        .replace("{items}", items)
}