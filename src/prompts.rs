use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock, Weak};

use pumpkin_plugin_api::events::{
    EventHandler, EventPriority, EventRef, PlayerChatEvent, PlayerLeaveEvent,
};
use pumpkin_plugin_api::player::Player;
use pumpkin_plugin_api::{Context, LocalBoxFuture, Server, TextComponent, scheduler};

use crate::uuid::ExaUuid;

#[cfg(feature = "text")]
use crate::text::legacy;

/// Контекст успешного ввода текста в чат.
pub struct PromptContext {
    pub player_uuid: ExaUuid,
    pub player_name: String,
    pub server: Server,
    pub message: String,
}

impl PromptContext {
    #[must_use]
    pub fn player(&self) -> Option<Player> {
        self.server.get_player_by_uuid(self.player_uuid.to_wit())
    }
}

/// Причина отмены ожидания ввода в чат.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptCancelReason {
    /// Игрок ввёл слово отмены (`cancel` / `отмена` и т.п.).
    CancelledByWord,
    /// Истекло время ожидания.
    Timeout,
    /// Игрок вышел с сервера.
    PlayerLeft,
    /// Предыдущее ожидание заменено новым вызовом или отменено программно.
    Replaced,
}

/// Контекст отмены ожидания ввода.
pub struct PromptCancelContext {
    pub player_uuid: ExaUuid,
    pub server: Option<Server>,
    pub reason: PromptCancelReason,
}

type InputCallback = Arc<dyn Fn(PromptContext) -> LocalBoxFuture<'static, ()> + Send + Sync>;
type CancelCallback =
    Arc<dyn Fn(PromptCancelContext) -> LocalBoxFuture<'static, ()> + Send + Sync>;

struct PromptEntry {
    id: u64,
    cancel_words: Vec<String>,
    timeout_task_id: u32,
    on_input: InputCallback,
    on_cancel: Option<CancelCallback>,
}

/// Параметры запроса ввода текста в чат (`PromptRequest`).
pub struct PromptRequest<'a> {
    player: &'a Player,
    prompt_legacy: String,
    timeout_secs: u64,
    cancel_words: Vec<String>,
    on_input: InputCallback,
    on_cancel: Option<CancelCallback>,
}

impl<'a> PromptRequest<'a> {
    #[must_use]
    pub fn new<F, Fut>(
        player: &'a Player,
        prompt_legacy: impl Into<String>,
        timeout_secs: u64,
        on_input: F,
    ) -> Self
    where
        F: Fn(PromptContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + 'static,
    {
        Self {
            player,
            prompt_legacy: prompt_legacy.into(),
            timeout_secs,
            cancel_words: vec!["cancel".to_owned(), "отмена".to_owned()],
            on_input: Arc::new(move |ctx| Box::pin(on_input(ctx))),
            on_cancel: None,
        }
    }

    /// Переопределяет список слов отмены (сравнение без учёта регистра, включая кириллицу).
    #[must_use]
    pub fn cancel_words<I, S>(mut self, words: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.cancel_words = words
            .into_iter()
            .map(|w| w.as_ref().trim().to_lowercase())
            .filter(|w| !w.is_empty())
            .collect();
        self
    }

    /// Назначает коллбэк при отмене (словом отмены, таймаутом или выходом).
    #[must_use]
    pub fn on_cancel<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(PromptCancelContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + 'static,
    {
        self.on_cancel = Some(Arc::new(move |ctx| Box::pin(f(ctx))));
        self
    }
}

/// Менеджер ожидания ввода текста в чат (например, после клика в GUI).
pub struct ChatPromptManager {
    active_count: AtomicUsize,
    next_id: AtomicU64,
    pending: RwLock<HashMap<ExaUuid, PromptEntry>>,
}

impl ChatPromptManager {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            active_count: AtomicUsize::new(0),
            next_id: AtomicU64::new(1),
            pending: RwLock::new(HashMap::new()),
        })
    }

    #[must_use]
    pub fn has_pending(&self, uuid: ExaUuid) -> bool {
        if self.active_count.load(Ordering::Relaxed) == 0 {
            return false;
        }
        let map = self.pending.read().unwrap_or_else(PoisonError::into_inner);
        map.contains_key(&uuid)
    }

    /// Подписывается на `PlayerChatEvent` (blocking = true) и `PlayerLeaveEvent`.
    pub fn register_events(self: &Arc<Self>, context: &Context) {
        context.register_event_handler::<PlayerChatEvent, _>(
            PromptChatHandler(Arc::clone(self)),
            EventPriority::Lowest,
            true,
        );
        context.register_event_handler::<PlayerLeaveEvent, _>(
            PromptLeaveHandler(Arc::clone(self)),
            EventPriority::Normal,
            false,
        );
    }

    /// Удобный короткий вызов: шлёт подсказку, закрывает GUI и ждёт ввод `timeout_secs` секунд.
    pub async fn await_input<F, Fut>(
        self: &Arc<Self>,
        player: &Player,
        prompt_legacy: impl Into<String>,
        timeout_secs: u64,
        on_input: F,
    ) where
        F: Fn(PromptContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + 'static,
    {
        self.ask(PromptRequest::new(player, prompt_legacy, timeout_secs, on_input))
            .await;
    }

    /// Полный вызов через [`PromptRequest`] (поддержка кастомных слов отмены и `on_cancel`).
    pub async fn ask(self: &Arc<Self>, req: PromptRequest<'_>) {
        let uuid = ExaUuid::from_wit(req.player.get_id());
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let delay_ticks = req.timeout_secs.max(1).saturating_mul(20);

        let weak: Weak<Self> = Arc::downgrade(self);
        let timeout_task_id = scheduler::schedule_delayed_task(delay_ticks, move |server| async move {
            let Some(mgr) = weak.upgrade() else {
                return;
            };
            let removed = {
                let mut map = mgr.pending.write().unwrap_or_else(PoisonError::into_inner);
                if map.get(&uuid).is_some_and(|e| e.id == id) {
                    let old = map.remove(&uuid);
                    if old.is_some() {
                        mgr.active_count.fetch_sub(1, Ordering::Relaxed);
                    }
                    old
                } else {
                    None
                }
            };
            if let Some(entry) = removed
                && let Some(cb) = entry.on_cancel
            {
                cb(PromptCancelContext {
                    player_uuid: uuid,
                    server: Some(server),
                    reason: PromptCancelReason::Timeout,
                })
                .await;
            }
        });

        let previous = {
            let mut map = self.pending.write().unwrap_or_else(PoisonError::into_inner);
            let prev = map.insert(
                uuid,
                PromptEntry {
                    id,
                    cancel_words: req.cancel_words,
                    timeout_task_id,
                    on_input: req.on_input,
                    on_cancel: req.on_cancel,
                },
            );
            if prev.is_none() {
                self.active_count.fetch_add(1, Ordering::Relaxed);
            }
            prev
        };

        if let Some(old) = previous {
            scheduler::cancel_task(old.timeout_task_id);
            if let Some(cb) = old.on_cancel {
                cb(PromptCancelContext {
                    player_uuid: uuid,
                    server: None,
                    reason: PromptCancelReason::Replaced,
                })
                .await;
            }
        }

        req.player
            .send_system_message(make_component(&req.prompt_legacy), false);
        req.player.close_inventory().await;
    }

    /// Отменяет активный ввод игрока (если был).
    pub async fn cancel(&self, uuid: ExaUuid, server: Option<Server>, reason: PromptCancelReason) {
        let removed = {
            let mut map = self.pending.write().unwrap_or_else(PoisonError::into_inner);
            let old = map.remove(&uuid);
            if old.is_some() {
                self.active_count.fetch_sub(1, Ordering::Relaxed);
            }
            old
        };

        if let Some(entry) = removed {
            scheduler::cancel_task(entry.timeout_task_id);
            if let Some(cb) = entry.on_cancel {
                cb(PromptCancelContext {
                    player_uuid: uuid,
                    server,
                    reason,
                })
                .await;
            }
        }
    }

    /// Отменяет все таймеры ожидания (вызывать при `on_unload`).
    pub fn shutdown(&self) {
        let task_ids: Vec<u32> = {
            let mut map = self.pending.write().unwrap_or_else(PoisonError::into_inner);
            self.active_count.store(0, Ordering::Relaxed);
            map.drain().map(|(_, e)| e.timeout_task_id).collect()
        };
        for id in task_ids {
            scheduler::cancel_task(id);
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

struct PromptChatHandler(Arc<ChatPromptManager>);

impl EventHandler<PlayerChatEvent> for PromptChatHandler {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerChatEvent>) {
        if self.0.active_count.load(Ordering::Relaxed) == 0 {
            return;
        }
        let Ok(mut ev) = event.get() else {
            return;
        };

        let uuid = ExaUuid::from_wit(ev.player.get_id());
        let entry = {
            let mut map = self.0.pending.write().unwrap_or_else(PoisonError::into_inner);
            let removed = map.remove(&uuid);
            if removed.is_some() {
                self.0.active_count.fetch_sub(1, Ordering::Relaxed);
            }
            removed
        };

        let Some(entry) = entry else {
            return;
        };

        scheduler::cancel_task(entry.timeout_task_id);

        let player_name = ev.player.get_name();
        let raw_msg = ev.message.clone();
        ev.cancelled = true;
        let _ = event.set(ev);

        let normalized = raw_msg.trim().to_lowercase();
        let is_cancel = entry.cancel_words.iter().any(|w| w == &normalized);

        if is_cancel {
            if let Some(cb) = entry.on_cancel {
                cb(PromptCancelContext {
                    player_uuid: uuid,
                    server: Some(server),
                    reason: PromptCancelReason::CancelledByWord,
                })
                .await;
            }
        } else {
            (entry.on_input)(PromptContext {
                player_uuid: uuid,
                player_name,
                server,
                message: raw_msg,
            })
            .await;
        }
    }
}

struct PromptLeaveHandler(Arc<ChatPromptManager>);

impl EventHandler<PlayerLeaveEvent> for PromptLeaveHandler {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerLeaveEvent>) {
        if self.0.active_count.load(Ordering::Relaxed) == 0 {
            return;
        }
        let Ok(ev) = event.get() else {
            return;
        };
        let uuid = ExaUuid::from_wit(ev.player.get_id());
        self.0
            .cancel(uuid, Some(server), PromptCancelReason::PlayerLeft)
            .await;
    }
}