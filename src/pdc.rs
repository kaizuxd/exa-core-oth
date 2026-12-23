pub use pumpkin_plugin_api::PersistentDataHolder;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::ExaMeta;
use crate::error::{ExaError, Result};
use crate::uuid::ExaUuid;

/// Типобезопасный фасад над [`PersistentDataHolder`] с привязкой к `namespace` плагина
/// (поддерживает `ItemStack`, `Entity`, `BlockEntity`, `Chunk`, `World`, `Player`).
#[derive(Debug, Clone)]
pub struct ExaPdc {
    namespace: String,
}

impl ExaPdc {
    #[must_use]
    pub fn new(namespace: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
        }
    }

    #[must_use]
    pub fn from_meta(meta: ExaMeta) -> Self {
        Self::new(meta.name)
    }

    #[must_use]
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub async fn has<H: PersistentDataHolder>(&self, holder: &H, key: &str) -> bool {
        holder.has_custom_data(&self.namespace, key).await
    }

    pub async fn remove<H: PersistentDataHolder>(&self, holder: &H, key: &str) {
        holder.remove_custom_data(&self.namespace, key).await;
    }

    pub async fn set_string<H: PersistentDataHolder>(&self, holder: &H, key: &str, value: &str) {
        holder.set_string(&self.namespace, key, value).await;
    }

    pub async fn get_string<H: PersistentDataHolder>(&self, holder: &H, key: &str) -> Option<String> {
        holder.get_string(&self.namespace, key).await
    }

    pub async fn set_int<H: PersistentDataHolder>(&self, holder: &H, key: &str, value: i32) {
        holder.set_int(&self.namespace, key, value).await;
    }

    pub async fn get_int<H: PersistentDataHolder>(&self, holder: &H, key: &str) -> Option<i32> {
        holder.get_int(&self.namespace, key).await
    }

    pub async fn set_long<H: PersistentDataHolder>(&self, holder: &H, key: &str, value: i64) {
        holder.set_long(&self.namespace, key, value).await;
    }

    pub async fn get_long<H: PersistentDataHolder>(&self, holder: &H, key: &str) -> Option<i64> {
        holder.get_long(&self.namespace, key).await
    }

    pub async fn set_bool<H: PersistentDataHolder>(&self, holder: &H, key: &str, value: bool) {
        holder.set_bool(&self.namespace, key, value).await;
    }

    pub async fn get_bool<H: PersistentDataHolder>(&self, holder: &H, key: &str) -> Option<bool> {
        holder.get_bool(&self.namespace, key).await
    }

    pub async fn set_float<H: PersistentDataHolder>(&self, holder: &H, key: &str, value: f32) {
        holder.set_float(&self.namespace, key, value).await;
    }

    pub async fn get_float<H: PersistentDataHolder>(&self, holder: &H, key: &str) -> Option<f32> {
        holder.get_float(&self.namespace, key).await
    }

    pub async fn set_double<H: PersistentDataHolder>(&self, holder: &H, key: &str, value: f64) {
        holder.set_double(&self.namespace, key, value).await;
    }

    pub async fn get_double<H: PersistentDataHolder>(&self, holder: &H, key: &str) -> Option<f64> {
        holder.get_double(&self.namespace, key).await
    }

    /// Сохраняет `ExaUuid` как компактный 16-байтный `byte_array`.
    pub async fn set_uuid<H: PersistentDataHolder>(&self, holder: &H, key: &str, uuid: ExaUuid) {
        let bytes: Vec<i8> = uuid.as_u128().to_be_bytes().into_iter().map(|b| b as i8).collect();
        holder.set_byte_array(&self.namespace, key, bytes).await;
    }

    /// Читает `ExaUuid` (из 16-байтного `byte_array` или строкового UUID).
    pub async fn get_uuid<H: PersistentDataHolder>(&self, holder: &H, key: &str) -> Option<ExaUuid> {
        if let Some(bytes) = holder.get_byte_array(&self.namespace, key).await
            && bytes.len() == 16
        {
            let mut raw = [0u8; 16];
            for (dst, src) in raw.iter_mut().zip(bytes) {
                *dst = src as u8;
            }
            return Some(ExaUuid::from_u128(u128::from_be_bytes(raw)));
        }
        let s = holder.get_string(&self.namespace, key).await?;
        ExaUuid::parse(&s)
    }

    /// Сериализует произвольную `Serialize` структуру в NBT-строку под ключом `key`.
    pub async fn set_json<H: PersistentDataHolder, T: Serialize>(
        &self,
        holder: &H,
        key: &str,
        value: &T,
    ) -> Result<()> {
        let json = serde_json::to_string(value).map_err(|e| ExaError::Json {
            context: format!("pdc {}:{key}", self.namespace),
            message: e.to_string(),
        })?;
        holder.set_string(&self.namespace, key, &json).await;
        Ok(())
    }

    /// Десериализует структуру, сохранённую через [`Self::set_json`].
    pub async fn get_json<H: PersistentDataHolder, T: DeserializeOwned>(
        &self,
        holder: &H,
        key: &str,
    ) -> Result<Option<T>> {
        let Some(raw) = holder.get_string(&self.namespace, key).await else {
            return Ok(None);
        };
        let parsed = serde_json::from_str::<T>(&raw).map_err(|e| ExaError::Json {
            context: format!("pdc {}:{key}", self.namespace),
            message: e.to_string(),
        })?;
        Ok(Some(parsed))
    }

    /// Увеличивает целочисленный счётчик (например, убийства на RPG-мече) и возвращает новое значение.
    pub async fn increment_int<H: PersistentDataHolder>(
        &self,
        holder: &H,
        key: &str,
        delta: i32,
    ) -> i32 {
        let current = holder.get_int(&self.namespace, key).await.unwrap_or(0);
        let next = current.saturating_add(delta);
        holder.set_int(&self.namespace, key, next).await;
        next
    }
}