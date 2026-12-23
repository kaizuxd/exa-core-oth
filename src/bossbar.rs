use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock, Weak};

use pumpkin_plugin_api::boss_bar::{BossBar, BossBarColor, BossBarDivision, BossBarMetadata};
use pumpkin_plugin_api::events::{EventHandler, EventPriority, EventRef, PlayerLeaveEvent};
use pumpkin_plugin_api::{Context, Server, TextComponent};

use crate::keyed_tasks::KeyedTasks;
use crate::uuid::ExaUuid;

#[cfg(feature = "text")]
use crate::text::legacy;

/// Удобный менеджер боссбаров с привязкой к ключам, таймерами и защитой от утечек при выходе игрока.
#[derive(Clone)]
struct ManagedBar {
    bar: Arc<BossBar>,
    exclusive_owner: Option<ExaUuid>,
}

pub struct BossBarManager {
    bars: RwLock<HashMap<String, ManagedBar>>,
    player_bars: RwLock<HashMap<ExaUuid, HashSet<String>>>,
    timers: Arc<KeyedTasks<String>>,
}

impl BossBarManager {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            bars: RwLock::new(HashMap::new()),
            player_bars: RwLock::new(HashMap::new()),
            timers: KeyedTasks::new(),
        })
    }

    /// Подписывается на `PlayerLeaveEvent` для автоматической отписки вышедших игроков.
    pub fn register_events(self: &Arc<Self>, context: &Context) {
        context.register_event_handler::<PlayerLeaveEvent, _>(
            BossBarLeaveHandler(Arc::clone(self)),
            EventPriority::Normal,
            false,
        );
    }

    /// Создаёт новый боссбар или обновляет существующий in-place (без пересоздания).
    pub async fn upsert(
        &self,
        id: &str,
        title_legacy: &str,
        health: f32,
        color: BossBarColor,
        division: BossBarDivision,
    ) -> Arc<BossBar> {
        self.upsert_with_owner(id, title_legacy, health, color, division, None)
            .await
    }

    async fn upsert_with_owner(
        &self,
        id: &str,
        title_legacy: &str,
        health: f32,
        color: BossBarColor,
        division: BossBarDivision,
        exclusive_owner: Option<ExaUuid>,
    ) -> Arc<BossBar> {
        let existing = {
            let map = self.bars.read().unwrap_or_else(PoisonError::into_inner);
            map.get(id).map(|m| Arc::clone(&m.bar))
        };

        let clamped_hp = health.clamp(0.0, 1.0);
        if let Some(bar) = existing {
            bar.set_title(make_component(title_legacy)).await;
            bar.set_health(clamped_hp).await;
            bar.set_color(color).await;
            bar.set_division(division).await;
            return bar;
        }

        let bar = Arc::new(BossBar::new(make_component(title_legacy), color, division));
        bar.set_health(clamped_hp).await;

        let mut map = self.bars.write().unwrap_or_else(PoisonError::into_inner);
        map.entry(id.to_owned()).or_insert_with(|| ManagedBar {
            bar: Arc::clone(&bar),
            exclusive_owner,
        });
        bar
    }

    /// Обновляет метаданные (затемнение неба, туман, флаг дракона).
    pub async fn set_metadata(&self, id: &str, metadata: BossBarMetadata) -> bool {
        let bar = {
            let map = self.bars.read().unwrap_or_else(PoisonError::into_inner);
            map.get(id).map(|m| Arc::clone(&m.bar))
        };
        let Some(bar) = bar else {
            return false;
        };
        bar.set_metadata(metadata).await;
        true
    }

    /// Показывает существующий боссбар игроку.
    pub async fn show_to(&self, id: &str, server: &Server, player_uuid: ExaUuid) -> bool {
        let bar = {
            let map = self.bars.read().unwrap_or_else(PoisonError::into_inner);
            map.get(id).map(|m| Arc::clone(&m.bar))
        };
        let Some(bar) = bar else {
            return false;
        };
        let Some(player) = server.get_player_by_uuid(player_uuid.to_wit()) else {
            return false;
        };

        let added = {
            let mut pmap = self
                .player_bars
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            pmap.entry(player_uuid).or_default().insert(id.to_owned())
        };
        if added {
            bar.add_player(player).await;
        }
        true
    }

    /// Скрывает боссбар от игрока.
    pub async fn hide_from(&self, id: &str, server: &Server, player_uuid: ExaUuid) -> bool {
        let bar = {
            let map = self.bars.read().unwrap_or_else(PoisonError::into_inner);
            map.get(id).map(|m| Arc::clone(&m.bar))
        };
        {
            let mut pmap = self
                .player_bars
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(set) = pmap.get_mut(&player_uuid) {
                set.remove(id);
                if set.is_empty() {
                    pmap.remove(&player_uuid);
                }
            }
        }

        let Some(bar) = bar else {
            return false;
        };
        if let Some(player) = server.get_player_by_uuid(player_uuid.to_wit()) {
            bar.remove_player(player).await;
        }
        true
    }

    /// Показывает временный боссбар одному игроку с автоудалением через `duration_ticks`.
    #[allow(clippy::too_many_arguments)]
    pub async fn show_timed_for_player(
        self: &Arc<Self>,
        id: &str,
        server: &Server,
        player_uuid: ExaUuid,
        title_legacy: &str,
        health: f32,
        color: BossBarColor,
        division: BossBarDivision,
        duration_ticks: u64,
    ) {
        let _ = self
            .upsert_with_owner(id, title_legacy, health, color, division, Some(player_uuid))
            .await;
        let _ = self.show_to(id, server, player_uuid).await;

        let weak: Weak<Self> = Arc::downgrade(self);
        let id_owned = id.to_owned();
        self.timers
            .schedule_delayed(id_owned.clone(), duration_ticks.max(1), move |_server| {
                let weak = weak.clone();
                let bar_id = id_owned.clone();
                async move {
                    if let Some(mgr) = weak.upgrade() {
                        mgr.remove_bar(&bar_id).await;
                    }
                }
            });
    }

    /// Полностью удаляет боссбар у всех игроков и отменяет связанный таймер.
    pub async fn remove_bar(&self, id: &str) -> bool {
        self.timers.cancel(&id.to_owned());

        let bar = {
            let mut map = self.bars.write().unwrap_or_else(PoisonError::into_inner);
            map.remove(id)
        };
        {
            let mut pmap = self
                .player_bars
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            pmap.retain(|_, set| {
                set.remove(id);
                !set.is_empty()
            });
        }

        let Some(managed) = bar else {
            return false;
        };
        managed.bar.remove_all().await;
        true
    }

    /// Снимает все боссбары при выгрузке плагина (`on_unload`).
    pub async fn shutdown(&self) {
        self.timers.cancel_all();
        let all_bars: Vec<Arc<BossBar>> = {
            let mut map = self.bars.write().unwrap_or_else(PoisonError::into_inner);
            map.drain().map(|(_, m)| m.bar).collect()
        };
        {
            let mut pmap = self
                .player_bars
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            pmap.clear();
        }
        for bar in all_bars {
            bar.remove_all().await;
        }
    }
}

fn make_component(raw: &str) -> TextComponent {
    #[cfg(feature = "text")]
    {
        legacy(raw)
    }
    #[cfg(not(feature = "text"))]
    {
        TextComponent::text(raw)
    }
}

struct BossBarLeaveHandler(Arc<BossBarManager>);

impl EventHandler<PlayerLeaveEvent> for BossBarLeaveHandler {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerLeaveEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        let uuid = ExaUuid::from_wit(ev.player.get_id());
        let bar_ids: Vec<String> = {
            let mut pmap = self
                .0
                .player_bars
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            pmap.remove(&uuid)
                .map(|s| s.into_iter().collect())
                .unwrap_or_default()
        };

        if bar_ids.is_empty() {
            return;
        }

        let (exclusive_ids, shared_bars): (Vec<String>, Vec<Arc<BossBar>>) = {
            let map = self.0.bars.read().unwrap_or_else(PoisonError::into_inner);
            let mut excl = Vec::new();
            let mut shared = Vec::new();
            for id in bar_ids {
                if let Some(m) = map.get(&id) {
                    if m.exclusive_owner == Some(uuid) {
                        excl.push(id);
                    } else {
                        shared.push(Arc::clone(&m.bar));
                    }
                }
            }
            (excl, shared)
        };

        for id in exclusive_ids {
            let _ = self.0.remove_bar(&id).await;
        }

        let mut player_opt = Some(ev.player);
        for bar in shared_bars {
            if let Some(p) = player_opt
                .take()
                .or_else(|| server.get_player_by_uuid(uuid.to_wit()))
            {
                bar.remove_player(p).await;
            }
        }
    }
}