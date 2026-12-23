use pumpkin_plugin_api::{ItemStack, Screen};

use super::{GuiItemSpec, GuiSlot, screen_slot_count};

/// Помощник для декларативной раскладки GUI-слотов по координатам `(x, y)` и зонам.
pub struct GuiCanvas {
    size: u32,
    slots: Vec<Option<GuiSlot>>,
}

impl GuiCanvas {
    /// Создаёт холст под `rows` строк по 9 слотов (`1..=6` -> `9..=54` слотов).
    #[must_use]
    pub fn new(rows: u32) -> Self {
        let clamped_rows = rows.clamp(1, 6);
        let size = clamped_rows * 9;
        Self {
            size,
            slots: std::iter::repeat_with(|| None)
                .take(size as usize)
                .collect(),
        }
    }

    /// Создаёт холст под размер конкретного `Screen`.
    #[must_use]
    pub fn for_screen(screen: Screen) -> Self {
        let size = screen_slot_count(screen);
        Self {
            size,
            slots: std::iter::repeat_with(|| None)
                .take(size as usize)
                .collect(),
        }
    }

    #[must_use]
    pub const fn size(&self) -> u32 {
        self.size
    }

    #[must_use]
    pub const fn rows(&self) -> u32 {
        self.size / 9
    }

    pub fn set(&mut self, slot: u32, content: GuiSlot) -> &mut Self {
        if let Some(cell) = self.slots.get_mut(slot as usize) {
            *cell = Some(content);
        }
        self
    }

    pub fn set_spec(&mut self, slot: u32, spec: GuiItemSpec) -> &mut Self {
        self.set(slot, GuiSlot::Spec(spec))
    }

    pub fn set_raw(&mut self, slot: u32, stack: ItemStack) -> &mut Self {
        self.set(slot, GuiSlot::Raw(stack))
    }

    pub fn clear(&mut self, slot: u32) -> &mut Self {
        self.set(slot, GuiSlot::Empty)
    }

    /// Ставит слот по координатам `x` (`0..9`) и `y` (`0..rows`).
    pub fn set_xy(&mut self, x: u32, y: u32, content: GuiSlot) -> &mut Self {
        if x < 9 && y < self.rows() {
            self.set(y * 9 + x, content);
        }
        self
    }

    pub fn set_xy_spec(&mut self, x: u32, y: u32, spec: GuiItemSpec) -> &mut Self {
        self.set_xy(x, y, GuiSlot::Spec(spec))
    }

    pub fn fill_row(&mut self, y: u32, spec: &GuiItemSpec) -> &mut Self {
        if y < self.rows() {
            let base = y * 9;
            for x in 0..9 {
                self.set(base + x, GuiSlot::Spec(spec.clone()));
            }
        }
        self
    }

    pub fn fill_col(&mut self, x: u32, spec: &GuiItemSpec) -> &mut Self {
        if x < 9 {
            for y in 0..self.rows() {
                self.set(y * 9 + x, GuiSlot::Spec(spec.clone()));
            }
        }
        self
    }

    /// Заполняет прямоугольник от `(x1, y1)` до `(x2, y2)` включительно.
    pub fn fill_rect(
        &mut self,
        x1: u32,
        y1: u32,
        x2: u32,
        y2: u32,
        spec: &GuiItemSpec,
    ) -> &mut Self {
        let rows = self.rows();
        if rows == 0 {
            return self;
        }
        let lx = x1.min(x2).min(8);
        let rx = x1.max(x2).min(8);
        let ty = y1.min(y2).min(rows - 1);
        let by = y1.max(y2).min(rows - 1);

        for y in ty..=by {
            for x in lx..=rx {
                self.set(y * 9 + x, GuiSlot::Spec(spec.clone()));
            }
        }
        self
    }

    /// Заполняет внешний контур сундука.
    pub fn fill_border(&mut self, spec: &GuiItemSpec) -> &mut Self {
        self.fill_border_alternating(spec, spec)
    }

    /// Заполняет внешний контур сундука с чередованием двух материалов.
    pub fn fill_border_alternating(
        &mut self,
        primary: &GuiItemSpec,
        secondary: &GuiItemSpec,
    ) -> &mut Self {
        let rows = self.rows();
        let mut step = 0usize;
        for y in 0..rows {
            for x in 0..9 {
                if y == 0 || y + 1 == rows || x == 0 || x == 8 {
                    let item = if step.is_multiple_of(2) {
                        primary
                    } else {
                        secondary
                    };
                    self.set(y * 9 + x, GuiSlot::Spec(item.clone()));
                    step += 1;
                }
            }
        }
        self
    }

    /// Заполняет все ещё не занятые слоты указанным фоном.
    pub fn fill_empty(&mut self, spec: &GuiItemSpec) -> &mut Self {
        for cell in &mut self.slots {
            if cell.is_none() {
                *cell = Some(GuiSlot::Spec(spec.clone()));
            }
        }
        self
    }

    #[must_use]
    pub fn build(self) -> Vec<(u32, GuiSlot)> {
        self.slots
            .into_iter()
            .enumerate()
            .filter_map(|(idx, opt)| opt.map(|slot| (idx as u32, slot)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_sets_xy_rect_and_border() {
        let mut canvas = GuiCanvas::new(3);
        let glass = GuiItemSpec::new("minecraft:gray_stained_glass_pane", 1).name(" ");
        let btn = GuiItemSpec::new("minecraft:diamond", 1).name("Center");

        canvas.fill_border(&glass);
        canvas.set_xy_spec(4, 1, btn);
        let built = canvas.build();

        assert_eq!(built.len(), 21); // 20 рамка + 1 центр (1*9+4 = 13)
        assert!(built.iter().any(|(slot, _)| *slot == 13));

        let mut rect_canvas = GuiCanvas::new(4);
        rect_canvas.fill_rect(1, 1, 2, 2, &glass);
        assert_eq!(rect_canvas.build().len(), 4);
    }
}