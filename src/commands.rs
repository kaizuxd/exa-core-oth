use std::future::Future;
use std::sync::{Arc, PoisonError, RwLock};

use pumpkin_plugin_api::TextComponent;
use pumpkin_plugin_api::command::{
    Arg, ArgumentType, CommandError, CommandNode, CommandSender, CommandSuggestion,
    CommandSuggestions, ConsumedArgs, StringType, SuggestionRequest,
};
use pumpkin_plugin_api::command_wit::Number;
use pumpkin_plugin_api::commands::{CommandHandler, CommandSuggestionHandler};
use pumpkin_plugin_api::common::BlockPos;
use pumpkin_plugin_api::player::Player;
#[cfg(feature = "storage")]
use pumpkin_plugin_api::Server;

use crate::ExaMeta;
use crate::perm::PermRegistry;
use crate::text::{
    ExaIcons, ExaPrefix, ExaTheme, PrefixStyle, ThemePreset, clickable_command, legacy,
};

#[cfg(feature = "i18n")]
use crate::i18n::{I18n, PlayerLocaleStore};

#[cfg(feature = "storage")]
use crate::name_cache::PlayerNameCache;

#[cfg(feature = "updater")]
use crate::updater::{GitHubUpdater, UpdateCheckResult};

pub fn send_reply(sender: &CommandSender, comp: TextComponent) {
    sender.send_message(comp);
}

pub fn require_player(
    sender: &CommandSender,
    error_legacy: &str,
    prefix: Option<&ExaPrefix>,
) -> Result<Player, CommandError> {
    sender.as_player().ok_or_else(|| {
        let comp = match prefix {
            Some(pfx) => pfx.legacy(error_legacy),
            None => legacy(error_legacy),
        };
        CommandError::CommandFailed(comp)
    })
}

pub async fn require_perm(
    sender: &CommandSender,
    perms: PermRegistry,
    short_node: &str,
) -> Result<(), CommandError> {
    if sender.has_permission(perms.node(short_node)).await {
        Ok(())
    } else {
        Err(CommandError::PermissionDenied)
    }
}

struct FnCommand<S, F> {
    state: S,
    f: F,
}

impl<S, F, Fut> CommandHandler for FnCommand<S, F>
where
    S: Clone + Send + Sync + 'static,
    F: Fn(S, CommandSender, pumpkin_plugin_api::Server, ConsumedArgs) -> Fut
        + Send
        + Sync
        + 'static,
    Fut: Future<Output = Result<i32, CommandError>> + 'static,
{
    async fn handle(
        &self,
        sender: CommandSender,
        server: pumpkin_plugin_api::Server,
        args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        (self.f)(self.state.clone(), sender, server, args).await
    }
}

/// Создаёт `CommandHandler` из async-замыкания без объявления отдельной структуры.
#[must_use]
pub fn cmd_fn<S, F, Fut>(state: S, f: F) -> impl CommandHandler
where
    S: Clone + Send + Sync + 'static,
    F: Fn(S, CommandSender, pumpkin_plugin_api::Server, ConsumedArgs) -> Fut
        + Send
        + Sync
        + 'static,
    Fut: Future<Output = Result<i32, CommandError>> + 'static,
{
    FnCommand { state, f }
}

struct PlayerFnCommand<S, F> {
    state: S,
    perms: PermRegistry,
    perm_short: Option<String>,
    prefix: ExaPrefix,
    players_only_msg: String,
    f: F,
}

impl<S, F, Fut> CommandHandler for PlayerFnCommand<S, F>
where
    S: Clone + Send + Sync + 'static,
    F: Fn(S, Player, pumpkin_plugin_api::Server, ConsumedArgs) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<i32, CommandError>> + 'static,
{
    async fn handle(
        &self,
        sender: CommandSender,
        server: pumpkin_plugin_api::Server,
        args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        if let Some(ref perm) = self.perm_short {
            require_perm(&sender, self.perms, perm).await?;
        }
        let player = require_player(&sender, &self.players_only_msg, Some(&self.prefix))?;
        (self.f)(self.state.clone(), player, server, args).await
    }
}

/// Создаёт `CommandHandler` только для игроков с опциональной проверкой права `<plugin>:<perm_short>`.
#[must_use]
pub fn player_cmd<S, F, Fut>(
    state: S,
    perms: PermRegistry,
    perm_short: Option<&str>,
    f: F,
) -> impl CommandHandler
where
    S: Clone + Send + Sync + 'static,
    F: Fn(S, Player, pumpkin_plugin_api::Server, ConsumedArgs) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<i32, CommandError>> + 'static,
{
    PlayerFnCommand {
        state,
        perms,
        perm_short: perm_short.map(str::to_owned),
        prefix: ExaPrefix::standard(perms.plugin_name()),
        players_only_msg: "&cOnly players can use this command.".to_owned(),
        f,
    }
}

#[must_use]
pub fn get_arg_str(args: &ConsumedArgs, key: &str) -> Option<String> {
    match args.get_value(key) {
        Arg::Simple(s)
        | Arg::Msg(s)
        | Arg::ResourceLocation(s)
        | Arg::Item(s)
        | Arg::Block(s) => Some(s),
        _ => None,
    }
}

#[must_use]
pub fn get_arg_i64(args: &ConsumedArgs, key: &str) -> Option<i64> {
    match args.get_value(key) {
        Arg::Num(Ok(Number::Int64(n))) => Some(n),
        Arg::Num(Ok(Number::Int32(n))) => Some(i64::from(n)),
        Arg::Time(t) => Some(i64::from(t)),
        _ => None,
    }
}

#[must_use]
pub fn get_arg_f64(args: &ConsumedArgs, key: &str) -> Option<f64> {
    match args.get_value(key) {
        Arg::Num(Ok(Number::Float64(n))) => Some(n),
        Arg::Num(Ok(Number::Float32(n))) => Some(f64::from(n)),
        Arg::Num(Ok(Number::Int64(n))) => Some(n as f64),
        Arg::Num(Ok(Number::Int32(n))) => Some(f64::from(n)),
        _ => None,
    }
}

#[must_use]
pub fn get_arg_bool(args: &ConsumedArgs, key: &str) -> Option<bool> {
    match args.get_value(key) {
        Arg::Bool(b) => Some(b),
        _ => None,
    }
}

#[must_use]
pub fn get_arg_players(args: &ConsumedArgs, key: &str) -> Option<Vec<Player>> {
    match args.get_value(key) {
        Arg::Players(list) => Some(list),
        _ => None,
    }
}

#[must_use]
pub fn get_arg_block_pos(args: &ConsumedArgs, key: &str) -> Option<BlockPos> {
    match args.get_value(key) {
        Arg::BlockPos(pos) => Some(pos),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct HelpEntry {
    pub usage: String,
    pub description: String,
    pub description_key: Option<String>,
    pub perm_short: Option<String>,
}

impl HelpEntry {
    #[must_use]
    pub fn new(usage: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            usage: usage.into(),
            description: description.into(),
            description_key: None,
            perm_short: None,
        }
    }

    #[must_use]
    pub fn desc_key(mut self, key: impl Into<String>) -> Self {
        self.description_key = Some(key.into());
        self
    }

    #[must_use]
    pub fn perm(mut self, short_node: impl Into<String>) -> Self {
        self.perm_short = Some(short_node.into());
        self
    }
}

#[derive(Clone)]
struct VisualState {
    theme: ExaTheme,
    prefix_style: PrefixStyle,
    prefix: ExaPrefix,
    custom_prefix_override: Option<ExaPrefix>,
}

type StyleSaveHook = Arc<dyn Fn(ThemePreset, PrefixStyle) -> Result<(), String> + Send + Sync>;
type BordersSaveHook = Arc<dyn Fn(bool) -> Result<(), String> + Send + Sync>;

/// Контекст стандартных подкоманд экосистемы `Exa*`.
#[derive(Clone)]
pub struct ExaCommandKit {
    pub meta: ExaMeta,
    pub perms: PermRegistry,
    pub root_command: String,
    pub description: String,
    pub authors: String,
    visual: Arc<RwLock<VisualState>>,
    pub reload_hook: Option<Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
    pub style_hook: Option<StyleSaveHook>,
    pub borders_hook: Option<BordersSaveHook>,
    #[cfg(feature = "i18n")]
    pub i18n: Option<Arc<I18n>>,
    #[cfg(feature = "i18n")]
    pub player_langs: Option<Arc<PlayerLocaleStore>>,
    #[cfg(feature = "updater")]
    pub updater: Option<Arc<GitHubUpdater>>,
}

impl ExaCommandKit {
    #[must_use]
    pub fn new(meta: ExaMeta) -> Self {
        let theme = ExaTheme::pumpkin();
        let style = PrefixStyle::Brackets;
        let prefix = theme.prefix(meta.name, style);

        Self {
            meta,
            perms: PermRegistry::new(meta.name),
            root_command: meta.name.to_ascii_lowercase(),
            description: String::new(),
            authors: String::new(),
            visual: Arc::new(RwLock::new(VisualState {
                theme,
                prefix_style: style,
                prefix,
                custom_prefix_override: None,
            })),
            reload_hook: None,
            style_hook: None,
            borders_hook: None,
            #[cfg(feature = "i18n")]
            i18n: None,
            #[cfg(feature = "i18n")]
            player_langs: None,
            #[cfg(feature = "updater")]
            updater: None,
        }
    }

    /// Основная команда плагина без слэша (используется в кликабельных кнопках `/lang` и `/style`).
    #[must_use]
    pub fn root_command(mut self, cmd: impl Into<String>) -> Self {
        self.root_command = cmd.into().trim_start_matches('/').to_owned();
        self
    }

    #[must_use]
    pub fn prefix(self, prefix: ExaPrefix) -> Self {
        let mut guard = self.visual.write().unwrap_or_else(PoisonError::into_inner);
        guard.prefix = prefix.clone();
        guard.custom_prefix_override = Some(prefix);
        drop(guard);
        self
    }

    #[must_use]
    pub fn theme(self, theme: ExaTheme) -> Self {
        let mut guard = self.visual.write().unwrap_or_else(PoisonError::into_inner);
        guard.theme = theme;
        if guard.custom_prefix_override.is_none() {
            guard.prefix = guard.theme.prefix(self.meta.name, guard.prefix_style);
        }
        drop(guard);
        self
    }

    #[must_use]
    pub fn prefix_style(self, style: PrefixStyle) -> Self {
        let mut guard = self.visual.write().unwrap_or_else(PoisonError::into_inner);
        guard.prefix_style = style;
        guard.custom_prefix_override = None;
        guard.prefix = guard.theme.prefix(self.meta.name, style);
        drop(guard);
        self
    }

    /// Живое обновление кастомного префикса (например, при `/reload`).
    pub fn set_custom_prefix(&self, prefix: ExaPrefix) {
        let mut guard = self.visual.write().unwrap_or_else(PoisonError::into_inner);
        guard.prefix = prefix.clone();
        guard.custom_prefix_override = Some(prefix);
    }

    #[must_use]
    pub fn current_prefix(&self) -> ExaPrefix {
        self.visual
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .prefix
            .clone()
    }

    #[must_use]
    pub fn current_theme(&self) -> ExaTheme {
        self.visual
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .theme
            .clone()
    }

    #[must_use]
    pub fn current_prefix_style(&self) -> PrefixStyle {
        self.visual
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .prefix_style
    }

    #[must_use]
    pub fn gui_borders(self, show: bool) -> Self {
        let mut guard = self.visual.write().unwrap_or_else(PoisonError::into_inner);
        guard.theme.show_gui_borders = show;
        drop(guard);
        self
    }

    #[must_use]
    pub fn current_gui_borders(&self) -> bool {
        self.visual
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .theme
            .show_gui_borders
    }

    /// Хук сохранения переключателя декоративных GUI-рамок (`true`/`false`) в конфиг.
    #[must_use]
    pub fn on_borders_change<F>(mut self, hook: F) -> Self
    where
        F: Fn(bool) -> Result<(), String> + Send + Sync + 'static,
    {
        self.borders_hook = Some(Arc::new(hook));
        self
    }

    #[must_use]
    pub fn info(mut self, description: impl Into<String>, authors: impl Into<String>) -> Self {
        self.description = description.into();
        self.authors = authors.into();
        self
    }

    #[must_use]
    pub fn on_reload<F>(mut self, hook: F) -> Self
    where
        F: Fn() -> Result<(), String> + Send + Sync + 'static,
    {
        self.reload_hook = Some(Arc::new(hook));
        self
    }

    /// Хук сохранения изменений темы/префикса в конфиг плагина из команды `/style`.
    #[must_use]
    pub fn on_style_change<F>(mut self, hook: F) -> Self
    where
        F: Fn(ThemePreset, PrefixStyle) -> Result<(), String> + Send + Sync + 'static,
    {
        self.style_hook = Some(Arc::new(hook));
        self
    }

    #[cfg(feature = "i18n")]
    #[must_use]
    pub fn with_i18n(
        mut self,
        i18n: Arc<I18n>,
        player_langs: Option<Arc<PlayerLocaleStore>>,
    ) -> Self {
        self.i18n = Some(i18n);
        self.player_langs = player_langs;
        self
    }

    #[cfg(feature = "updater")]
    #[must_use]
    pub fn with_updater(mut self, updater: Arc<GitHubUpdater>) -> Self {
        self.updater = Some(updater);
        self
    }

    /// Создаёт обработчик команды для игрока с текущим префиксом темы и проверкой права.
    #[must_use]
    pub fn player_cmd<S, F, Fut>(
        &self,
        state: S,
        perm_short: Option<&str>,
        f: F,
    ) -> impl CommandHandler
    where
        S: Clone + Send + Sync + 'static,
        F: Fn(S, Player, pumpkin_plugin_api::Server, ConsumedArgs) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<i32, CommandError>> + 'static,
    {
        PlayerFnCommand {
            state,
            perms: self.perms,
            perm_short: perm_short.map(str::to_owned),
            prefix: self.current_prefix(),
            players_only_msg: "&cOnly players can use this command.".to_owned(),
            f,
        }
    }

    #[must_use]
    pub fn about_node(&self, literal_name: &str) -> CommandNode {
        CommandNode::literal(literal_name).execute(AboutCmd(self.clone()))
    }

    #[must_use]
    pub fn help_node(&self, literal_name: &str, entries: Vec<HelpEntry>) -> CommandNode {
        CommandNode::literal(literal_name).execute(HelpCmd {
            kit: self.clone(),
            entries,
        })
    }

    #[must_use]
    pub fn reload_node(&self, literal_name: &str, perm_short: &str) -> CommandNode {
        CommandNode::literal(literal_name).execute(ReloadCmd {
            kit: self.clone(),
            perm_short: perm_short.to_owned(),
        })
    }

    /// Подкоманда `style [brackets|arrow|dot|pumpkin|emerald|amethyst|ocean]`.
    #[must_use]
    pub fn style_node(&self, literal_name: &str, perm_short: &str) -> CommandNode {
        CommandNode::literal(literal_name)
            .execute(StyleCmd {
                kit: self.clone(),
                perm_short: perm_short.to_owned(),
                has_arg: false,
            })
            .then(
                CommandNode::argument("value", &ArgumentType::String(StringType::SingleWord))
                    .suggest(StyleSuggest)
                    .execute(StyleCmd {
                        kit: self.clone(),
                        perm_short: perm_short.to_owned(),
                        has_arg: true,
                    }),
            )
    }

    #[cfg(feature = "i18n")]
    #[must_use]
    pub fn lang_node(&self, literal_name: &str, perm_short: Option<&str>) -> CommandNode {
        let perm = perm_short.map(str::to_owned);
        CommandNode::literal(literal_name)
            .execute(LangCmd {
                kit: self.clone(),
                perm_short: perm.clone(),
                has_arg: false,
            })
            .then(
                CommandNode::argument("locale", &ArgumentType::String(StringType::SingleWord))
                    .suggest(LangSuggest(self.clone()))
                    .execute(LangCmd {
                        kit: self.clone(),
                        perm_short: perm,
                        has_arg: true,
                    }),
            )
    }

    #[cfg(feature = "updater")]
    #[must_use]
    pub fn checkupdate_node(&self, literal_name: &str, perm_short: &str) -> CommandNode {
        CommandNode::literal(literal_name).execute(CheckUpdateCmd {
            kit: self.clone(),
            perm_short: perm_short.to_owned(),
        })
    }

    fn tr_or(
        &self,
        sender: &CommandSender,
        i18n_key: &str,
        args: &[(&str, &str)],
        fallback_legacy: &str,
    ) -> String {
        #[cfg(feature = "i18n")]
        if let Some(ref i18n) = self.i18n {
            let translated = i18n.tr_sender(sender, self.player_langs.as_deref(), i18n_key, args);
            if translated != i18n_key {
                return translated;
            }
        }
        #[cfg(not(feature = "i18n"))]
        let _ = sender;
        let _ = (i18n_key, args);
        fallback_legacy.to_owned()
    }

    fn format_reply(
        &self,
        sender: &CommandSender,
        fallback_legacy: &str,
        i18n_key: &str,
        args: &[(&str, &str)],
    ) -> TextComponent {
        let prefix = self.current_prefix();
        let text = self.tr_or(sender, i18n_key, args, fallback_legacy);
        prefix.legacy(&text)
    }
}

struct AboutCmd(ExaCommandKit);

impl CommandHandler for AboutCmd {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: pumpkin_plugin_api::Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        let meta = self.0.meta;
        let theme = self.0.current_theme();
        let root = &self.0.root_command;

        send_reply(&sender, theme.divider());

        let header = legacy("  ")
            .add_child(theme.brand_gradient(meta.name, true))
            .add_child(legacy(&format!(
                " {}{} {}v{} {}({}Pumpkin MC{})",
                theme.muted,
                ExaIcons::DOT,
                theme.text,
                meta.version,
                theme.muted,
                theme.secondary,
                theme.muted
            )));
        send_reply(&sender, header);

        if !self.0.description.is_empty() {
            send_reply(
                &sender,
                legacy(&format!("  {}{}", theme.text, self.0.description)),
            );
        }
        if !self.0.authors.is_empty() {
            let authors_lbl = self.0.tr_or(&sender, "cmd.about.authors", &[], "Authors");
            send_reply(
                &sender,
                legacy(&format!(
                    "  {}{} {}{authors_lbl}: {}{}",
                    theme.muted, ExaIcons::DOT, theme.text, theme.bright, self.0.authors
                )),
            );
        }

        let help_btn = self.0.tr_or(&sender, "cmd.about.btn_help", &[], "[Help]");
        let help_hover = self
            .0
            .tr_or(&sender, "cmd.about.hover_help", &[], "Click to view commands");
        let actions = legacy("  ").add_child(clickable_command(
            &format!("{}{help_btn}", theme.secondary),
            &format!("/{root} help"),
            false,
            Some(&format!("{}{help_hover}", theme.text)),
        ));
        #[cfg(feature = "i18n")]
        let actions = if self.0.i18n.is_some() {
            let lang_btn = self
                .0
                .tr_or(&sender, "cmd.about.btn_lang", &[], "[Language]");
            let lang_hover = self
                .0
                .tr_or(&sender, "cmd.about.hover_lang", &[], "Click to change language");
            actions.add_child(legacy(" ")).add_child(clickable_command(
                &format!("{}{lang_btn}", theme.primary),
                &format!("/{root} lang"),
                false,
                Some(&format!("{}{lang_hover}", theme.text)),
            ))
        } else {
            actions
        };
        #[cfg(feature = "updater")]
        let actions = if self.0.updater.is_some() {
            let upd_btn = self
                .0
                .tr_or(&sender, "cmd.about.btn_updates", &[], "[Updates]");
            let upd_hover = self.0.tr_or(
                &sender,
                "cmd.about.hover_updates",
                &[],
                "Click to check for updates",
            );
            actions.add_child(legacy(" ")).add_child(clickable_command(
                &format!("{}{upd_btn}", theme.success),
                &format!("/{root} checkupdate"),
                false,
                Some(&format!("{}{upd_hover}", theme.text)),
            ))
        } else {
            actions
        };
        send_reply(&sender, actions);
        send_reply(&sender, theme.divider());
        Ok(1)
    }
}

struct HelpCmd {
    kit: ExaCommandKit,
    entries: Vec<HelpEntry>,
}

impl CommandHandler for HelpCmd {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: pumpkin_plugin_api::Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        let theme = self.kit.current_theme();
        send_reply(&sender, theme.divider());
        send_reply(
            &sender,
            self.kit.format_reply(
                &sender,
                &format!(
                    "{}{} {}v{} {}{} {}Commands:",
                    theme.primary_bold,
                    self.kit.meta.name,
                    theme.text,
                    self.kit.meta.version,
                    theme.muted,
                    ExaIcons::ARROW_RIGHT,
                    theme.secondary
                ),
                "cmd.help.header",
                &[
                    ("plugin", self.kit.meta.name),
                    ("version", self.kit.meta.version),
                ],
            ),
        );
        for entry in &self.entries {
            if let Some(ref perm) = entry.perm_short
                && !sender.has_permission(self.kit.perms.node(perm)).await
            {
                continue;
            }
            let desc = resolve_help_desc(&self.kit, &sender, entry);
            let insert_hint =
                self.kit
                    .tr_or(&sender, "cmd.help.insert_hint", &[], "Click to insert command");
            let hover = match &entry.perm_short {
                Some(p) => format!(
                    "{}{insert_hint}\n{}Perm: {}{}",
                    theme.text,
                    theme.muted,
                    theme.secondary,
                    self.kit.perms.node(p)
                ),
                None => format!("{}{insert_hint}", theme.text),
            };
            let line = clickable_command(
                &format!("  {}{}", theme.primary, entry.usage),
                &entry.usage,
                true,
                Some(&hover),
            )
            .add_child(legacy(&format!(" {}— {}{desc}", theme.muted, theme.text)));
            send_reply(&sender, line);
        }
        send_reply(&sender, theme.divider());
        Ok(1)
    }
}

fn resolve_help_desc(kit: &ExaCommandKit, sender: &CommandSender, entry: &HelpEntry) -> String {
    #[cfg(feature = "i18n")]
    if let (Some(i18n), Some(key)) = (&kit.i18n, &entry.description_key) {
        let translated = i18n.tr_sender(sender, kit.player_langs.as_deref(), key, &[]);
        if translated != *key {
            return translated;
        }
    }
    #[cfg(not(feature = "i18n"))]
    let _ = (kit, sender);
    entry.description.clone()
}

struct ReloadCmd {
    kit: ExaCommandKit,
    perm_short: String,
}

impl CommandHandler for ReloadCmd {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: pumpkin_plugin_api::Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        require_perm(&sender, self.kit.perms, &self.perm_short).await?;

        #[cfg(feature = "i18n")]
        if let Some(ref i18n) = self.kit.i18n {
            i18n.reload();
        }

        if let Some(ref hook) = self.kit.reload_hook
            && let Err(err) = hook()
        {
            return Err(CommandError::CommandFailed(self.kit.format_reply(
                &sender,
                &format!("&c{} Reload failed: {err}", ExaIcons::CROSS),
                "cmd.reload.fail",
                &[("error", &err)],
            )));
        }

        send_reply(
            &sender,
            self.kit.format_reply(
                &sender,
                &format!("&a{} Configuration reloaded.", ExaIcons::CHECK),
                "cmd.reload.ok",
                &[],
            ),
        );
        Ok(1)
    }
}

struct StyleCmd {
    kit: ExaCommandKit,
    perm_short: String,
    has_arg: bool,
}

impl CommandHandler for StyleCmd {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: pumpkin_plugin_api::Server,
        args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        require_perm(&sender, self.kit.perms, &self.perm_short).await?;
        let root = &self.kit.root_command;

        if !self.has_arg {
            let theme = self.kit.current_theme();
            let style = self.kit.current_prefix_style();
            let prefix = self.kit.current_prefix();

            send_reply(
                &sender,
                prefix.legacy(&format!(
                    "{}Theme: {}{} {}│ {}Prefix: {}{}",
                    theme.text,
                    theme.secondary,
                    theme.preset.as_str(),
                    theme.muted,
                    theme.text,
                    theme.secondary,
                    style.as_str()
                )),
            );

            let mut theme_row = legacy(&format!("  {}Themes: ", theme.text));
            for (preset, label) in [
                ("pumpkin", "&6[Pumpkin]"),
                ("emerald", "&a[Emerald]"),
                ("amethyst", "&d[Amethyst]"),
                ("ocean", "&b[Ocean]"),
            ] {
                theme_row = theme_row.add_child(legacy(" ")).add_child(clickable_command(
                    label,
                    &format!("/{root} style {preset}"),
                    false,
                    Some(&format!("{}Click to apply {preset}", theme.text)),
                ));
            }
            send_reply(&sender, theme_row);

            let mut pfx_row = legacy(&format!("  {}Prefixes: ", theme.text));
            for (code, label) in [
                ("brackets", "&f[[Exa]]"),
                ("arrow", "&f[Exa »]"),
                ("dot", "&f[Exa •]"),
            ] {
                pfx_row = pfx_row.add_child(legacy(" ")).add_child(clickable_command(
                    label,
                    &format!("/{root} style {code}"),
                    false,
                    Some(&format!("{}Click to apply {code}", theme.text)),
                ));
            }
            send_reply(&sender, pfx_row);

            let borders_on = theme.show_gui_borders;
            let borders_btn = if borders_on {
                "&a[GUI Borders: ON]"
            } else {
                "&c[GUI Borders: OFF]"
            };
            let borders_row = legacy(&format!("  {}Panels: ", theme.text)).add_child(
                clickable_command(
                    borders_btn,
                    &format!("/{root} style borders"),
                    false,
                    Some(&format!("{}Click to toggle GUI filler panes", theme.text)),
                ),
            );
            send_reply(&sender, borders_row);
            return Ok(1);
        }

        let val = get_arg_str(&args, "value").unwrap_or_default();
        let lower_val = val.trim().to_ascii_lowercase();

        if matches!(lower_val.as_str(), "borders" | "borders_on" | "borders_off") {
            let new_borders = {
                let mut guard = self
                    .kit
                    .visual
                    .write()
                    .unwrap_or_else(PoisonError::into_inner);
                let next = match lower_val.as_str() {
                    "borders_on" => true,
                    "borders_off" => false,
                    _ => !guard.theme.show_gui_borders,
                };
                guard.theme.show_gui_borders = next;
                next
            };

            if let Some(ref hook) = self.kit.borders_hook
                && let Err(err) = hook(new_borders)
            {
                let prefix = self.kit.current_prefix();
                return Err(CommandError::CommandFailed(
                    prefix.legacy(&format!("&c{} Failed to save borders setting: {err}", ExaIcons::CROSS)),
                ));
            }

            let state_str = if new_borders { "ON" } else { "OFF" };
            let color = if new_borders { "&a" } else { "&c" };
            send_reply(
                &sender,
                self.kit.format_reply(
                    &sender,
                    &format!(
                        "&a{} GUI borders: {color}{state_str}",
                        ExaIcons::CHECK
                    ),
                    "cmd.style.borders",
                    &[("state", state_str)],
                ),
            );
            return Ok(1);
        }

        let (new_preset, new_style) = {
            let mut guard = self
                .kit
                .visual
                .write()
                .unwrap_or_else(PoisonError::into_inner);

            if let Some(preset) = ThemePreset::parse(&val) {
                let keep_borders = guard.theme.show_gui_borders;
                guard.theme = ExaTheme::from_preset(preset).with_gui_borders(keep_borders);
                guard.custom_prefix_override = None;
                guard.prefix = guard
                    .theme
                    .prefix(self.kit.meta.name, guard.prefix_style);
            } else if let Some(style) = PrefixStyle::parse(&val) {
                guard.prefix_style = style;
                guard.custom_prefix_override = None;
                guard.prefix = guard.theme.prefix(self.kit.meta.name, style);
            } else {
                let prefix = guard.prefix.clone();
                return Err(CommandError::CommandFailed(prefix.legacy(&format!(
                    "&c{} Unknown style '&e{val}&c'. Use: pumpkin, emerald, amethyst, ocean, brackets, arrow, dot, borders.",
                    ExaIcons::CROSS
                ))));
            }
            (guard.theme.preset, guard.prefix_style)
        };

        if let Some(ref hook) = self.kit.style_hook
            && let Err(err) = hook(new_preset, new_style)
        {
            let prefix = self.kit.current_prefix();
            return Err(CommandError::CommandFailed(
                prefix.legacy(&format!("&c{} Failed to save style: {err}", ExaIcons::CROSS)),
            ));
        }

        let theme = self.kit.current_theme();
        send_reply(
            &sender,
            self.kit.format_reply(
                &sender,
                &format!(
                    "{}{} Style updated: {}{} {}{} {}{}",
                    theme.success,
                    ExaIcons::CHECK,
                    theme.secondary,
                    new_preset.as_str(),
                    theme.muted,
                    ExaIcons::PIPE,
                    theme.secondary,
                    new_style.as_str()
                ),
                "cmd.style.updated",
                &[
                    ("theme", new_preset.as_str()),
                    ("prefix", new_style.as_str()),
                ],
            ),
        );
        Ok(1)
    }
}

struct StyleSuggest;

impl CommandSuggestionHandler for StyleSuggest {
    async fn suggest(
        &self,
        _sender: CommandSender,
        _server: pumpkin_plugin_api::Server,
        request: SuggestionRequest,
    ) -> CommandSuggestions {
        let prefix = request.remaining.trim().to_ascii_lowercase();
        let values = [
            "brackets",
            "arrow",
            "dot",
            "pumpkin",
            "emerald",
            "amethyst",
            "ocean",
            "borders",
            "borders_on",
            "borders_off",
        ]
        .into_iter()
        .filter(|v| v.starts_with(&prefix))
        .map(|v| CommandSuggestion {
            value: v.to_owned(),
            tooltip: None,
        })
        .collect();

        CommandSuggestions {
            start: request.start,
            length: request.remaining.len() as u32,
            values,
        }
    }
}

#[cfg(feature = "i18n")]
struct LangCmd {
    kit: ExaCommandKit,
    perm_short: Option<String>,
    has_arg: bool,
}

#[cfg(feature = "i18n")]
impl CommandHandler for LangCmd {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: pumpkin_plugin_api::Server,
        args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        if let Some(ref perm) = self.perm_short {
            require_perm(&sender, self.kit.perms, perm).await?;
        }

        let prefix = self.kit.current_prefix();
        let theme = self.kit.current_theme();
        let root = &self.kit.root_command;

        let (Some(i18n), Some(langs)) = (&self.kit.i18n, &self.kit.player_langs) else {
            return Err(CommandError::CommandFailed(
                prefix.legacy("&cPer-player languages are not enabled."),
            ));
        };

        let player =
            require_player(&sender, "&cOnly players can change their language.", Some(&prefix))?;
        let uuid = crate::uuid::ExaUuid::from_wit(player.get_id());

        if !self.has_arg {
            let current = langs
                .get_override(uuid)
                .unwrap_or_else(|| "auto".to_owned());

            let mut msg_comp = prefix.legacy(&format!(
                "{}Language ({}{current}{}): ",
                theme.text, theme.secondary, theme.text
            ));
            msg_comp = msg_comp.add_child(clickable_command(
                &format!(
                    "{}[auto]",
                    if current == "auto" {
                        &theme.success
                    } else {
                        &theme.primary
                    }
                ),
                &format!("/{root} lang auto"),
                false,
                Some(&format!("{}Use client language", theme.text)),
            ));

            for code in i18n.available_locales() {
                let color = if current == code {
                    &theme.success
                } else {
                    &theme.primary
                };
                msg_comp = msg_comp
                    .add_child(legacy(" "))
                    .add_child(clickable_command(
                        &format!("{color}[{code}]"),
                        &format!("/{root} lang {code}"),
                        false,
                        Some(&format!("{}Click to select {code}", theme.text)),
                    ));
            }
            send_reply(&sender, msg_comp);
            return Ok(1);
        }

        let chosen = get_arg_str(&args, "locale").unwrap_or_default();
        let norm = crate::i18n::normalize_locale(&chosen);

        if norm == "auto" {
            langs.set_player_locale(uuid, None);
            send_reply(
                &sender,
                self.kit.format_reply(
                    &sender,
                    &format!("&a{} Language set to auto.", ExaIcons::CHECK),
                    "cmd.lang.auto",
                    &[],
                ),
            );
            return Ok(1);
        }

        if !i18n.has_locale(&norm) {
            return Err(CommandError::CommandFailed(self.kit.format_reply(
                &sender,
                &format!("&c{} Unknown locale '&e{chosen}&c'.", ExaIcons::CROSS),
                "cmd.lang.unknown",
                &[("locale", &chosen)],
            )));
        }

        langs.set_player_locale(uuid, Some(&norm));
        send_reply(
            &sender,
            self.kit.format_reply(
                &sender,
                &format!("&a{} Language set to &e{norm}&a.", ExaIcons::CHECK),
                "cmd.lang.set",
                &[("locale", &norm)],
            ),
        );
        Ok(1)
    }
}

#[cfg(feature = "i18n")]
struct LangSuggest(ExaCommandKit);

#[cfg(feature = "i18n")]
impl CommandSuggestionHandler for LangSuggest {
    async fn suggest(
        &self,
        _sender: CommandSender,
        _server: pumpkin_plugin_api::Server,
        request: SuggestionRequest,
    ) -> CommandSuggestions {
        let mut values = vec![CommandSuggestion {
            value: "auto".to_owned(),
            tooltip: None,
        }];
        if let Some(ref i18n) = self.0.i18n {
            for code in i18n.available_locales() {
                values.push(CommandSuggestion {
                    value: code,
                    tooltip: None,
                });
            }
        }
        CommandSuggestions {
            start: request.start,
            length: request.remaining.len() as u32,
            values,
        }
    }
}

#[cfg(feature = "updater")]
struct CheckUpdateCmd {
    kit: ExaCommandKit,
    perm_short: String,
}

#[cfg(feature = "updater")]
impl CommandHandler for CheckUpdateCmd {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: pumpkin_plugin_api::Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        require_perm(&sender, self.kit.perms, &self.perm_short).await?;
        let prefix = self.kit.current_prefix();

        let Some(ref updater) = self.kit.updater else {
            return Err(CommandError::CommandFailed(
                prefix.legacy("&cUpdater is not configured."),
            ));
        };

        match updater.check().await {
            UpdateCheckResult::UpToDate { current } => {
                send_reply(
                    &sender,
                    self.kit.format_reply(
                        &sender,
                        &format!(
                            "&a{} You are running the latest version (&e{current}&a).",
                            ExaIcons::CHECK
                        ),
                        "cmd.update.up_to_date",
                        &[("version", &current)],
                    ),
                );
            }
            UpdateCheckResult::UpdateAvailable(info) => {
                let msg_txt = self.kit.tr_or(
                    &sender,
                    "cmd.update.available",
                    &[
                        ("current", &info.current_version),
                        ("latest", &info.latest_version),
                    ],
                    &format!(
                        "&eUpdate available: &c{} &7-> &a{} ",
                        info.current_version, info.latest_version
                    ),
                );
                let btn_txt = self
                    .kit
                    .tr_or(&sender, "cmd.update.download", &[], "&6&n[Download]");
                let hover_txt = self.kit.tr_or(
                    &sender,
                    "cmd.update.hover",
                    &[],
                    "&7Click to open release page",
                );
                send_reply(
                    &sender,
                    info.to_component_localized(
                        Some(&prefix),
                        Some(&msg_txt),
                        Some(&btn_txt),
                        Some(&hover_txt),
                    ),
                );
            }
            UpdateCheckResult::Unavailable { reason } => {
                send_reply(
                    &sender,
                    self.kit.format_reply(
                        &sender,
                        &format!(
                            "&e{} Could not check for updates: &7{reason}",
                            ExaIcons::WARN
                        ),
                        "cmd.update.unavailable",
                        &[("reason", &reason)],
                    ),
                );
            }
        }
        Ok(1)
    }
}

/// Готовый `CommandSuggestionHandler` для аргумента с ником игрока (онлайн + `PlayerNameCache`).
#[cfg(feature = "storage")]
#[derive(Clone)]
pub struct ExaPlayerSuggest {
    cache: Option<Arc<PlayerNameCache>>,
    limit: usize,
}

#[cfg(feature = "storage")]
impl ExaPlayerSuggest {
    #[must_use]
    pub const fn new(cache: Option<Arc<PlayerNameCache>>) -> Self {
        Self { cache, limit: 25 }
    }

    #[must_use]
    pub const fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }
}

#[cfg(feature = "storage")]
impl CommandSuggestionHandler for ExaPlayerSuggest {
    async fn suggest(
        &self,
        _sender: CommandSender,
        server: Server,
        request: SuggestionRequest,
    ) -> CommandSuggestions {
        let prefix = request.remaining.trim().to_ascii_lowercase();
        let mut names = std::collections::BTreeSet::new();

        for player in server.get_all_players() {
            let name = player.get_name();
            if name.to_ascii_lowercase().starts_with(&prefix) {
                names.insert(name);
            }
        }

        if let Some(ref cache) = self.cache {
            for name in cache.suggest_names(&prefix, self.limit) {
                names.insert(name);
            }
        }

        let values = names
            .into_iter()
            .take(self.limit)
            .map(|value| CommandSuggestion {
                value,
                tooltip: None,
            })
            .collect();

        CommandSuggestions {
            start: request.start,
            length: request.remaining.len() as u32,
            values,
        }
    }
}