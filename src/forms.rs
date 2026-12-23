use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use pumpkin_plugin_api::events::{
    BedrockFormResponseEvent, EventHandler, EventPriority, EventRef, PlayerLeaveEvent,
};
use pumpkin_plugin_api::host::forms::{
    CustomForm, CustomFormElement, Form, FormImage, ImageType, ModalForm, SimpleForm,
    SimpleFormButton,
};
use pumpkin_plugin_api::player::Player;
use pumpkin_plugin_api::{Context, LocalBoxFuture, Server, TextComponent};
use serde_json::Value;

use crate::uuid::ExaUuid;

#[cfg(feature = "text")]
use crate::text::legacy;

/// Билдер простой формы с кнопками для Bedrock Edition.
#[derive(Default)]
pub struct BedrockSimpleForm {
    title: String,
    content: String,
    buttons: Vec<SimpleFormButton>,
}

impl BedrockSimpleForm {
    #[must_use]
    pub fn new(title_legacy: impl Into<String>, content_legacy: impl Into<String>) -> Self {
        Self {
            title: title_legacy.into(),
            content: content_legacy.into(),
            buttons: Vec::new(),
        }
    }

    #[must_use]
    pub fn button(mut self, text_legacy: impl Into<String>) -> Self {
        let raw = text_legacy.into();
        self.buttons.push(SimpleFormButton {
            text: make_component(&raw),
            image: None,
        });
        self
    }

    #[must_use]
    pub fn button_with_image(
        mut self,
        text_legacy: impl Into<String>,
        image_type: ImageType,
        url_or_path: impl Into<String>,
    ) -> Self {
        let raw = text_legacy.into();
        self.buttons.push(SimpleFormButton {
            text: make_component(&raw),
            image: Some(FormImage {
                type_: image_type,
                data: url_or_path.into(),
            }),
        });
        self
    }

    #[must_use]
    pub fn build(self) -> Form {
        Form::Simple(SimpleForm {
            title: make_component(&self.title),
            content: make_component(&self.content),
            buttons: self.buttons,
        })
    }
}

/// Билдер модального окна («Да» / «Нет») для Bedrock Edition.
pub struct BedrockModalForm {
    title: String,
    content: String,
    button1: String,
    button2: String,
}

impl BedrockModalForm {
    #[must_use]
    pub fn new(
        title_legacy: impl Into<String>,
        content_legacy: impl Into<String>,
        button1_legacy: impl Into<String>,
        button2_legacy: impl Into<String>,
    ) -> Self {
        Self {
            title: title_legacy.into(),
            content: content_legacy.into(),
            button1: button1_legacy.into(),
            button2: button2_legacy.into(),
        }
    }

    #[must_use]
    pub fn build(self) -> Form {
        Form::Modal(ModalForm {
            title: make_component(&self.title),
            content: make_component(&self.content),
            button1: make_component(&self.button1),
            button2: make_component(&self.button2),
        })
    }
}

/// Билдер анкеты (`CustomForm`) с полями ввода, слайдерами и переключателями для Bedrock Edition.
#[derive(Default)]
pub struct BedrockCustomForm {
    title: String,
    elements: Vec<CustomFormElement>,
}

impl BedrockCustomForm {
    #[must_use]
    pub fn new(title_legacy: impl Into<String>) -> Self {
        Self {
            title: title_legacy.into(),
            elements: Vec::new(),
        }
    }

    #[must_use]
    pub fn label(mut self, text_legacy: impl Into<String>) -> Self {
        let raw = text_legacy.into();
        self.elements.push(CustomFormElement::Label(make_component(&raw)));
        self
    }

    #[must_use]
    pub fn toggle(mut self, text_legacy: impl Into<String>, default_value: bool) -> Self {
        let raw = text_legacy.into();
        self.elements
            .push(CustomFormElement::Toggle((make_component(&raw), default_value)));
        self
    }

    #[must_use]
    pub fn slider(
        mut self,
        text_legacy: impl Into<String>,
        min: f32,
        max: f32,
        step: f32,
        default_value: f32,
    ) -> Self {
        let raw = text_legacy.into();
        self.elements.push(CustomFormElement::Slider((
            make_component(&raw),
            min,
            max,
            step,
            default_value,
        )));
        self
    }

    #[must_use]
    pub fn step_slider<I, S>(
        mut self,
        text_legacy: impl Into<String>,
        steps: I,
        default_index: u32,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let raw = text_legacy.into();
        let list: Vec<String> = steps.into_iter().map(Into::into).collect();
        self.elements.push(CustomFormElement::StepSlider((
            make_component(&raw),
            list,
            default_index,
        )));
        self
    }

    #[must_use]
    pub fn dropdown<I, S>(
        mut self,
        text_legacy: impl Into<String>,
        options: I,
        default_index: u32,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let raw = text_legacy.into();
        let list: Vec<String> = options.into_iter().map(Into::into).collect();
        self.elements.push(CustomFormElement::Dropdown((
            make_component(&raw),
            list,
            default_index,
        )));
        self
    }

    #[must_use]
    pub fn input(
        mut self,
        text_legacy: impl Into<String>,
        placeholder: impl Into<String>,
        default_value: impl Into<String>,
    ) -> Self {
        let raw = text_legacy.into();
        self.elements.push(CustomFormElement::Input((
            make_component(&raw),
            placeholder.into(),
            default_value.into(),
        )));
        self
    }

    #[must_use]
    pub fn build(self) -> Form {
        Form::Custom(CustomForm {
            title: make_component(&self.title),
            elements: self.elements,
        })
    }
}

/// Разобранные значения полей из ответа на `CustomForm`.
#[derive(Debug, Clone)]
pub struct CustomFormValues {
    pub values: Vec<Value>,
}

impl CustomFormValues {
    #[must_use]
    pub fn parse_json(raw: &str) -> Option<Self> {
        let Value::Array(values) = serde_json::from_str::<Value>(raw).ok()? else {
            return None;
        };
        Some(Self { values })
    }

    #[must_use]
    pub fn get_bool(&self, index: usize) -> Option<bool> {
        self.values.get(index)?.as_bool()
    }

    #[must_use]
    pub fn get_f32(&self, index: usize) -> Option<f32> {
        self.values.get(index)?.as_f64().map(|v| v as f32)
    }

    #[must_use]
    pub fn get_u32(&self, index: usize) -> Option<u32> {
        self.values
            .get(index)?
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
    }

    #[must_use]
    pub fn get_str(&self, index: usize) -> Option<&str> {
        self.values.get(index)?.as_str()
    }
}

/// Контекст ответа Bedrock-игрока на форму.
pub struct FormReplyContext<T> {
    pub player_uuid: ExaUuid,
    pub player_name: String,
    pub server: Server,
    pub form_id: u32,
    /// `None` означает, что игрок закрыл форму без выбора.
    pub response: Option<T>,
}

type FormCallback =
    Arc<dyn Fn(ExaUuid, String, Server, u32, Option<String>) -> LocalBoxFuture<'static, ()> + Send + Sync>;

/// Асинхронный маршрутизатор форм для Bedrock Edition (`BedrockFormResponseEvent`).
pub struct FormManager {
    active_count: AtomicUsize,
    pending: RwLock<HashMap<(ExaUuid, u32), FormCallback>>,
}

impl FormManager {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            active_count: AtomicUsize::new(0),
            pending: RwLock::new(HashMap::new()),
        })
    }

    pub fn register_events(self: &Arc<Self>, context: &Context) {
        context.register_event_handler::<BedrockFormResponseEvent, _>(
            FormResponseHandler(Arc::clone(self)),
            EventPriority::Normal,
            false,
        );
        context.register_event_handler::<PlayerLeaveEvent, _>(
            FormLeaveHandler(Arc::clone(self)),
            EventPriority::Normal,
            false,
        );
    }

    /// Открывает `BedrockSimpleForm`. Возвращает `false`, если игрок на Java Edition.
    pub async fn open_simple<F, Fut>(
        &self,
        player: &Player,
        form: BedrockSimpleForm,
        on_reply: F,
    ) -> bool
    where
        F: Fn(FormReplyContext<usize>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + 'static,
    {
        let cb: FormCallback = Arc::new(move |uuid, name, server, form_id, raw_opt| {
            let parsed = raw_opt
                .as_deref()
                .and_then(|s| s.trim().parse::<usize>().ok());
            Box::pin(on_reply(FormReplyContext {
                player_uuid: uuid,
                player_name: name,
                server,
                form_id,
                response: parsed,
            }))
        });
        self.open_raw(player, form.build(), cb).await
    }

    /// Открывает `BedrockModalForm`. Возвращает `false`, если игрок на Java Edition.
    pub async fn open_modal<F, Fut>(
        &self,
        player: &Player,
        form: BedrockModalForm,
        on_reply: F,
    ) -> bool
    where
        F: Fn(FormReplyContext<bool>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + 'static,
    {
        let cb: FormCallback = Arc::new(move |uuid, name, server, form_id, raw_opt| {
            let parsed = raw_opt.as_deref().and_then(|s| match s.trim() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            });
            Box::pin(on_reply(FormReplyContext {
                player_uuid: uuid,
                player_name: name,
                server,
                form_id,
                response: parsed,
            }))
        });
        self.open_raw(player, form.build(), cb).await
    }

    /// Открывает `BedrockCustomForm`. Возвращает `false`, если игрок на Java Edition.
    pub async fn open_custom<F, Fut>(
        &self,
        player: &Player,
        form: BedrockCustomForm,
        on_reply: F,
    ) -> bool
    where
        F: Fn(FormReplyContext<CustomFormValues>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + 'static,
    {
        let cb: FormCallback = Arc::new(move |uuid, name, server, form_id, raw_opt| {
            let parsed = raw_opt
                .as_deref()
                .and_then(CustomFormValues::parse_json);
            Box::pin(on_reply(FormReplyContext {
                player_uuid: uuid,
                player_name: name,
                server,
                form_id,
                response: parsed,
            }))
        });
        self.open_raw(player, form.build(), cb).await
    }

    async fn open_raw(&self, player: &Player, form: Form, cb: FormCallback) -> bool {
        let Some(bedrock) = player.as_bedrock() else {
            return false;
        };
        let uuid = ExaUuid::from_wit(player.get_id());
        let form_id = bedrock.open_form(form).await;

        let mut map = self.pending.write().unwrap_or_else(PoisonError::into_inner);
        if map.insert((uuid, form_id), cb).is_none() {
            self.active_count.fetch_add(1, Ordering::Relaxed);
        }
        true
    }

    pub fn shutdown(&self) {
        let mut map = self.pending.write().unwrap_or_else(PoisonError::into_inner);
        map.clear();
        self.active_count.store(0, Ordering::Relaxed);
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

struct FormResponseHandler(Arc<FormManager>);

impl EventHandler<BedrockFormResponseEvent> for FormResponseHandler {
    async fn handle(&self, server: Server, event: EventRef<'_, BedrockFormResponseEvent>) {
        if self.0.active_count.load(Ordering::Relaxed) == 0 {
            return;
        }
        let Ok(ev) = event.get() else {
            return;
        };
        let uuid = ExaUuid::from_wit(ev.player.get_id());
        let name = ev.player.get_name();
        let cb = {
            let mut map = self
                .0
                .pending
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            let removed = map.remove(&(uuid, ev.form_id));
            if removed.is_some() {
                self.0.active_count.fetch_sub(1, Ordering::Relaxed);
            }
            removed
        };

        if let Some(callback) = cb {
            callback(uuid, name, server, ev.form_id, ev.response_data).await;
        }
    }
}

struct FormLeaveHandler(Arc<FormManager>);

impl EventHandler<PlayerLeaveEvent> for FormLeaveHandler {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerLeaveEvent>) {
        if self.0.active_count.load(Ordering::Relaxed) == 0 {
            return;
        }
        let Ok(ev) = event.get() else {
            return;
        };
        let uuid = ExaUuid::from_wit(ev.player.get_id());
        let mut map = self
            .0
            .pending
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        map.retain(|&(u, _), _| u != uuid);
        self.0.active_count.store(map.len(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_custom_form_json_array() {
        let parsed = CustomFormValues::parse_json(r#"[null, true, 4.5, 2, "Alex"]"#);
        assert!(parsed.is_some());
        if let Some(vals) = parsed {
            assert_eq!(vals.get_bool(1), Some(true));
            assert_eq!(vals.get_f32(2), Some(4.5));
            assert_eq!(vals.get_u32(3), Some(2));
            assert_eq!(vals.get_str(4), Some("Alex"));
        }
    }
}