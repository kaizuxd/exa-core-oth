use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use pumpkin_plugin_api::common::NamedColor;
use pumpkin_plugin_api::events::{EventHandler, EventPriority, EventRef, PlayerLeaveEvent};
use pumpkin_plugin_api::player::Player;
use pumpkin_plugin_api::scoreboard::{
    BedrockDisplaySlot, BedrockSortOrder, CollisionRule, DisplaySlot, NametagVisibility,
    NumberFormat, RenderType, TeamSettings,
};
use pumpkin_plugin_api::{Context, Server, TextComponent};

use crate::uuid::ExaUuid;

#[cfg(feature = "text")]
use crate::text::legacy;

const OBJECTIVE_NAME: &str = "exa_sidebar";
const MAX_SIDEBAR_LINES: usize = 15;

#[derive(Debug, Clone)]
struct PlayerBoardState {
    title: String,
    lines: Vec<String>,
    created_teams_mask: u16,
}

/// Менеджер боковых панелей (`Scoreboard`) для Java и Bedrock с diff-обновлением без мерцания.
///
/// - На **Java Edition** использует стабильные команды (`exa_sb_00..14`) и `NumberFormat::Blank`,
///   поэтому при изменении строки обновляется только `Team` префикс (0 мерцаний, поддержка цветов `&`).
/// - На **Bedrock Edition** автоматически конвертирует `&`-коды в `§` и обновляет только изменённые строки.
/// - Автоматически очищает состояние при `PlayerLeaveEvent`.
pub struct ScoreboardManager {
    boards: RwLock<HashMap<ExaUuid, PlayerBoardState>>,
}

impl ScoreboardManager {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            boards: RwLock::new(HashMap::new()),
        })
    }

    /// Подписывается на `PlayerLeaveEvent` для автоматической очистки памяти.
    pub fn register_events(self: &Arc<Self>, context: &Context) {
        context.register_event_handler::<PlayerLeaveEvent, _>(
            BoardLeaveHandler(Arc::clone(self)),
            EventPriority::Normal,
            false,
        );
    }

    /// Устанавливает или обновляет (in-place, только изменившиеся строки) боковую панель игрока.
    ///
    /// Поддерживает до `15` строк (`lines[0]` — самая верхняя строка).
    pub fn set_sidebar(&self, player: &Player, title_legacy: &str, lines_legacy: &[String]) {
        let uuid = ExaUuid::from_wit(player.get_id());
        let capped: Vec<String> = lines_legacy.iter().take(MAX_SIDEBAR_LINES).cloned().collect();

        let prev_state = {
            let map = self.boards.read().unwrap_or_else(PoisonError::into_inner);
            map.get(&uuid).cloned()
        };

        if let Some(java) = player.as_java() {
            let sb = java.get_scoreboard();
            let title_changed = prev_state
                .as_ref()
                .is_none_or(|p| p.title != title_legacy);

            if !sb.has_objective(OBJECTIVE_NAME) {
                sb.add_objective(
                    OBJECTIVE_NAME,
                    make_component(title_legacy),
                    RenderType::Integer,
                    Some(NumberFormat::Blank),
                );
                sb.set_display_slot(DisplaySlot::Sidebar, OBJECTIVE_NAME);
            } else if title_changed {
                sb.update_objective(
                    OBJECTIVE_NAME,
                    make_component(title_legacy),
                    RenderType::Integer,
                    Some(NumberFormat::Blank),
                );
            }

            let prev_lines = prev_state.as_ref().map_or(&[][..], |p| p.lines.as_slice());
            let prev_len = prev_lines.len();
            let new_len = capped.len();

            if prev_len > new_len {
                for idx in new_len..prev_len {
                    sb.remove_score(&java_entry_name(idx), OBJECTIVE_NAME);
                }
            }

            // Получаем список команд у хоста ТОЛЬКО при первом создании панели для игрока
            let mut teams_mask = match &prev_state {
                Some(prev) => prev.created_teams_mask,
                None => {
                    let existing = sb.get_teams();
                    let mut mask = 0u16;
                    for idx in 0..MAX_SIDEBAR_LINES {
                        let t = java_team_name(idx);
                        if existing.iter().any(|name| name == &t) {
                            mask |= 1u16 << idx;
                        }
                    }
                    mask
                }
            };

            for (idx, line) in capped.iter().enumerate() {
                let line_changed = prev_lines.get(idx).is_none_or(|old| old != line);
                let score_val = (new_len - idx) as i32;
                let entry = java_entry_name(idx);
                let team = java_team_name(idx);
                let bit = 1u16 << idx;

                if line_changed {
                    let settings = TeamSettings {
                        display_name: TextComponent::text(""),
                        friendly_fire: true,
                        see_friendly_invisibles: false,
                        nametag_visibility: NametagVisibility::Always,
                        collision_rule: CollisionRule::Always,
                        color: NamedColor::White,
                        prefix: make_component(line),
                        suffix: TextComponent::text(""),
                    };
                    if (teams_mask & bit) != 0 {
                        sb.update_team(&team, settings);
                    } else {
                        sb.create_team(&team, settings);
                        sb.add_player_to_team(&team, &entry);
                        teams_mask |= bit;
                    }
                }

                if idx >= prev_len || prev_len != new_len {
                    sb.update_score(&entry, OBJECTIVE_NAME, score_val, Some(NumberFormat::Blank));
                }
            }

            let mut map = self.boards.write().unwrap_or_else(PoisonError::into_inner);
            map.insert(
                uuid,
                PlayerBoardState {
                    title: title_legacy.to_owned(),
                    lines: capped,
                    created_teams_mask: teams_mask,
                },
            );
            return;
        }

        if let Some(bedrock) = player.as_bedrock() {
            let sb = bedrock.get_scoreboard();
            let title_sec = ampersand_to_section(title_legacy);
            let title_changed = prev_state
                .as_ref()
                .is_none_or(|p| p.title != title_legacy);

            if !sb.has_objective(OBJECTIVE_NAME) {
                sb.add_objective(OBJECTIVE_NAME, &title_sec, BedrockSortOrder::Descending);
                sb.set_display_slot(BedrockDisplaySlot::Sidebar, OBJECTIVE_NAME);
            } else if title_changed {
                sb.update_objective(OBJECTIVE_NAME, &title_sec, BedrockSortOrder::Descending);
            }

            let prev_lines = prev_state.as_ref().map_or(&[][..], |p| p.lines.as_slice());
            let new_len = capped.len();

            if prev_lines != capped.as_slice() {
                for (idx, old_line) in prev_lines.iter().enumerate() {
                    let old_entry = bedrock_unique_entry(old_line, idx);
                    sb.remove_score(&old_entry, OBJECTIVE_NAME);
                }
                for (idx, line) in capped.iter().enumerate() {
                    let entry = bedrock_unique_entry(line, idx);
                    let score_val = (new_len - idx) as i32;
                    sb.update_score(&entry, OBJECTIVE_NAME, score_val);
                }
            }

            let mut map = self.boards.write().unwrap_or_else(PoisonError::into_inner);
            map.insert(
                uuid,
                PlayerBoardState {
                    title: title_legacy.to_owned(),
                    lines: capped,
                    created_teams_mask: 0,
                },
            );
        }
    }

    /// Удаляет objective и команды панели, сбрасывая скорборд игрока.
    pub fn clear_player(&self, player: &Player) {
        let uuid = ExaUuid::from_wit(player.get_id());
        let prev = {
            let mut map = self.boards.write().unwrap_or_else(PoisonError::into_inner);
            map.remove(&uuid)
        };
        if let Some(java) = player.as_java() {
            let sb = java.get_scoreboard();
            if sb.has_objective(OBJECTIVE_NAME) {
                sb.remove_objective(OBJECTIVE_NAME);
            }
            if let Some(state) = prev {
                for idx in 0..MAX_SIDEBAR_LINES {
                    if (state.created_teams_mask & (1u16 << idx)) != 0 {
                        sb.remove_team(&java_team_name(idx));
                    }
                }
            }
            java.reset_scoreboard();
        }
        if let Some(bedrock) = player.as_bedrock() {
            let sb = bedrock.get_scoreboard();
            if sb.has_objective(OBJECTIVE_NAME) {
                sb.remove_objective(OBJECTIVE_NAME);
            }
            bedrock.reset_scoreboard();
        }
    }

    /// Сбрасывает все активные скорборды при выгрузке плагина (`on_unload`).
    pub fn shutdown(&self, server: &Server) {
        let uuids: Vec<ExaUuid> = {
            let mut map = self.boards.write().unwrap_or_else(PoisonError::into_inner);
            map.drain().map(|(u, _)| u).collect()
        };
        for uuid in uuids {
            if let Some(player) = server.get_player_by_uuid(uuid.to_wit()) {
                if let Some(java) = player.as_java() {
                    java.reset_scoreboard();
                }
                if let Some(bedrock) = player.as_bedrock() {
                    bedrock.reset_scoreboard();
                }
            }
        }
    }
}

fn java_entry_name(idx: usize) -> String {
    format!("\u{00a7}{idx:x}\u{00a7}r")
}

fn java_team_name(idx: usize) -> String {
    format!("exa_sb_{idx:02}")
}

fn bedrock_unique_entry(line_legacy: &str, idx: usize) -> String {
    let mut s = ampersand_to_section(line_legacy);
    for _ in 0..=idx {
        s.push_str("\u{00a7}r");
    }
    s
}

/// Конвертирует `&`-цвета в `§` для текстовых полей Bedrock.
#[must_use]
pub fn ampersand_to_section(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&'
            && let Some(&next) = chars.peek()
            && matches!(
                next,
                '0'..='9' | 'a'..='f' | 'A'..='F' | 'k'..='o' | 'K'..='O' | 'r' | 'R'
            )
        {
            out.push('\u{00a7}');
            out.push(next.to_ascii_lowercase());
            chars.next();
            continue;
        }
        out.push(c);
    }
    out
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

struct BoardLeaveHandler(Arc<ScoreboardManager>);

impl EventHandler<PlayerLeaveEvent> for BoardLeaveHandler {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerLeaveEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        let uuid = ExaUuid::from_wit(ev.player.get_id());
        let mut map = self
            .0
            .boards
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        map.remove(&uuid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_ampersand_codes_for_bedrock() {
        assert_eq!(ampersand_to_section("&aHello &lWorld &x"), "\u{00a7}aHello \u{00a7}lWorld &x");
    }

    #[test]
    fn generates_unique_java_and_bedrock_entries() {
        assert_ne!(java_entry_name(0), java_entry_name(1));
        assert_ne!(bedrock_unique_entry("", 0), bedrock_unique_entry("", 1));
    }
}