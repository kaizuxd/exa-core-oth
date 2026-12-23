use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::{Arc, PoisonError, RwLock, Weak};

use pumpkin_plugin_api::{Server, scheduler};

#[derive(Debug, Clone, Copy)]
struct TaskSlot {
    task_id: u32,
    gen_id: u64,
}

#[derive(Debug)]
struct KeyedTasksInner<K> {
    tasks: HashMap<K, TaskSlot>,
    next_gen: u64,
}

/// Реестр отложенных и повторяющихся задач `scheduler`, привязанных к ключу `K`.
///
/// При назначении новой задачи на тот же ключ предыдущая автоматически отменяется
/// через `scheduler::cancel_task`. При `Drop` отменяет все оставшиеся задачи.
#[derive(Debug)]
pub struct KeyedTasks<K>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
{
    inner: RwLock<KeyedTasksInner<K>>,
}

impl<K> KeyedTasks<K>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
{
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: RwLock::new(KeyedTasksInner {
                tasks: HashMap::new(),
                next_gen: 1,
            }),
        })
    }

    /// Ставит одноразовую задачу через `delay_ticks`, отменяя предыдущую задачу по этому ключу.
    pub fn schedule_delayed<F, Fut>(
        self: &Arc<Self>,
        key: K,
        delay_ticks: u64,
        handler: F,
    ) -> u32
    where
        F: FnOnce(Server) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + 'static,
    {
        let (gen_id, old_task_id) = self.reserve_slot(key.clone());
        if let Some(old_id) = old_task_id {
            scheduler::cancel_task(old_id);
        }

        let weak: Weak<Self> = Arc::downgrade(self);
        let key_for_task = key.clone();

        let task_id = scheduler::schedule_delayed_task(delay_ticks, move |server| async move {
            if let Some(reg) = weak.upgrade() {
                let mut guard = reg.inner.write().unwrap_or_else(PoisonError::into_inner);
                if let Some(slot) = guard.tasks.get(&key_for_task)
                    && slot.gen_id == gen_id
                {
                    guard.tasks.remove(&key_for_task);
                }
            }
            handler(server).await;
        });

        self.commit_task_id(key, gen_id, task_id);
        task_id
    }

    /// Ставит повторяющуюся задачу, отменяя предыдущую задачу по этому ключу.
    pub fn schedule_repeating<F, Fut>(
        self: &Arc<Self>,
        key: K,
        delay_ticks: u64,
        period_ticks: u64,
        handler: F,
    ) -> u32
    where
        F: Fn(Server) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + 'static,
    {
        let (gen_id, old_task_id) = self.reserve_slot(key.clone());
        if let Some(old_id) = old_task_id {
            scheduler::cancel_task(old_id);
        }

        let task_id = scheduler::schedule_repeating_task(delay_ticks, period_ticks, handler);
        self.commit_task_id(key, gen_id, task_id);
        task_id
    }

    /// Отменяет задачу по конкретному ключу.
    pub fn cancel(&self, key: &K) -> bool {
        let removed = {
            let mut guard = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            guard.tasks.remove(key)
        };
        if let Some(slot) = removed {
            if slot.task_id != 0 {
                scheduler::cancel_task(slot.task_id);
            }
            return true;
        }
        false
    }

    /// Массово отменяет все задачи, ключи которых подходят под `predicate`
    /// (удобно для `KeyedTasks<(ExaUuid, &'static str)>` при выходе игрока).
    pub fn cancel_where(&self, mut predicate: impl FnMut(&K) -> bool) -> usize {
        let to_cancel: Vec<u32> = {
            let mut guard = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            let matching_keys: Vec<K> = guard
                .tasks
                .keys()
                .filter(|k| predicate(k))
                .cloned()
                .collect();
            let mut ids = Vec::with_capacity(matching_keys.len());
            for k in matching_keys {
                if let Some(slot) = guard.tasks.remove(&k)
                    && slot.task_id != 0
                {
                    ids.push(slot.task_id);
                }
            }
            ids
        };

        let count = to_cancel.len();
        for id in to_cancel {
            scheduler::cancel_task(id);
        }
        count
    }

    /// Отменяет все активные задачи реестра.
    pub fn cancel_all(&self) -> usize {
        let ids: Vec<u32> = {
            let mut guard = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            guard
                .tasks
                .drain()
                .map(|(_, slot)| slot.task_id)
                .filter(|&id| id != 0)
                .collect()
        };
        let count = ids.len();
        for id in ids {
            scheduler::cancel_task(id);
        }
        count
    }

    #[must_use]
    pub fn active_count(&self) -> usize {
        let guard = self.inner.read().unwrap_or_else(PoisonError::into_inner);
        guard.tasks.len()
    }

    fn reserve_slot(&self, key: K) -> (u64, Option<u32>) {
        let mut guard = self.inner.write().unwrap_or_else(PoisonError::into_inner);
        let gen_id = guard.next_gen;
        guard.next_gen = guard.next_gen.wrapping_add(1);
        let old = guard
            .tasks
            .insert(key, TaskSlot { task_id: 0, gen_id })
            .map(|s| s.task_id)
            .filter(|&id| id != 0);
        (gen_id, old)
    }

    fn commit_task_id(&self, key: K, gen_id: u64, task_id: u32) {
        let mut guard = self.inner.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = guard.tasks.get_mut(&key)
            && slot.gen_id == gen_id
        {
            slot.task_id = task_id;
        } else {
            drop(guard);
            scheduler::cancel_task(task_id);
        }
    }
}

impl<K> Drop for KeyedTasks<K>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
{
    fn drop(&mut self) {
        let _ = self.cancel_all();
    }
}