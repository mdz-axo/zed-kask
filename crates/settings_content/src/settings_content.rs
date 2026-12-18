mod action;
mod agent;
mod editor;
mod extension;
mod fallible_options;
mod language;
mod language_model;
pub mod merge_from;
mod project;
mod serde_helper;
mod terminal;
mod theme;
mod title_bar;
mod workspace;

pub use action::{ActionName, ActionWithArguments, CommandAliasTarget};
pub use agent::*;
use anyhow::Context;
pub use editor::*;
pub use extension::*;
pub use fallible_options::*;
pub use language::*;
pub use language_model::*;
pub use merge_from::MergeFrom as MergeFromTrait;
pub use project::*;
use serde::de::DeserializeOwned;
pub use serde_helper::{
    serialize_f32_with_two_decimal_places, serialize_optional_f32_with_two_decimal_places,
};
use settings_json::parse_json_with_comments;
pub use terminal::*;
pub use theme::*;
pub use title_bar::*;
pub use workspace::*;

use collections::{HashMap, IndexMap, IndexSet};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use settings_macros::{MergeFrom, with_fallible_options};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom)]
#[serde(default)]
pub struct ExperimentalSettingsContent {
    /// Permissions for acquiring and executing managed resources.
    pub permissions: Option<ResourcePermissionsContent>,
}

/// Policies for managing binaries and executing commands.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom)]
#[serde(default)]
pub struct ResourcePermissionsContent {
    /// Permission for commands without an explicit override.
    pub default: Option<ResourcePermission>,
    /// Policy for management attempts, including network checks, downloads and updates.
    pub management: Option<ResourceManagement>,
    /// Ordered resource rules. The first matching entry wins.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<Vec<ResourcePermissionContent>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResourcePermissionContent {
    pub resource: ResourceSpecifier,
    pub management: Option<ResourceManagement>,
    /// Ordered command rules. The first matching command wins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<CommandPermissionRule<NpmCommandKind>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NpmCommandKind {
    Install,
    BinaryPath,
    LatestVersion,
    Version,
    Run,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ResourceSpecifier {
    All(ResourceKind),
    Specific(ResourceId),
}

impl ResourceSpecifier {
    pub fn matches(&self, id: &ResourceId) -> bool {
        match self {
            Self::All(kind) => *kind == ResourceKind::from(id),
            Self::Specific(resource) => resource == id,
        }
    }
}

#[derive(
    Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, strum::EnumDiscriminants,
)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[strum_discriminants(name(ResourceKind))]
#[strum_discriminants(derive(Serialize, Deserialize, JsonSchema))]
#[strum_discriminants(serde(rename_all = "snake_case"))]
pub enum ResourceId {
    Npm { payload: NpmResourceId },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NpmResourceId {
    pub name: String,
}

impl ResourcePermissionsContent {
    pub fn resource(&self, id: &ResourceId) -> Option<&ResourcePermissionContent> {
        self.resources
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|entry| entry.resource.matches(id))
    }

    pub fn set_management_permission(
        &mut self,
        id: ResourceId,
        permission: Option<ResourcePermission>,
    ) {
        if permission.is_none() && self.resources.is_none() {
            return;
        }
        let resources = self.resources.get_or_insert_default();
        let insertion_position = resources
            .iter()
            .position(|entry| entry.resource.matches(&id))
            .unwrap_or(resources.len());
        let specifier = ResourceSpecifier::Specific(id);
        let position = resources
            .iter()
            .position(|entry| entry.resource == specifier);
        if permission.is_some() {
            let mut entry = if let Some(position) = position {
                resources.remove(position)
            } else {
                ResourcePermissionContent {
                    resource: specifier,
                    management: None,
                    commands: Vec::new(),
                }
            };
            entry.management = permission.map(Into::into);
            resources.insert(insertion_position, entry);
        } else if let Some(position) = position {
            let entry = &mut resources[position];
            entry.management = None;
            if entry.commands.is_empty() {
                resources.remove(position);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommandPermissionRule<T> {
    pub permission: ResourcePermission,
    pub command: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom)]
#[serde(rename_all = "snake_case")]
pub enum ResourcePermission {
    Allowed,
    Denied,
    Prompt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom)]
#[serde(rename_all = "snake_case")]
pub enum ResourceManagement {
    /// Zed may check for, install, and update its managed binaries.
    Automatic,
    /// Ask before each management attempt, including network checks.
    Ask,
    /// Only use existing binaries; never check for downloads or updates.
    Never,
}

impl From<ResourceManagement> for ResourcePermission {
    fn from(policy: ResourceManagement) -> Self {
        match policy {
            ResourceManagement::Automatic => Self::Allowed,
            ResourceManagement::Ask => Self::Prompt,
            ResourceManagement::Never => Self::Denied,
        }
    }
}

impl From<ResourcePermission> for ResourceManagement {
    fn from(permission: ResourcePermission) -> Self {
        match permission {
            ResourcePermission::Allowed => Self::Automatic,
            ResourcePermission::Prompt => Self::Ask,
            ResourcePermission::Denied => Self::Never,
        }
    }
}

/// A non-negative size in pixels.
///
/// Valid range: 0.0 and up
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    PartialEq,
    PartialOrd,
    derive_more::FromStr,
    derive_more::Deref,
    derive_more::From,
)]
#[serde(transparent)]
pub struct PixelSetting(
    #[serde(serialize_with = "crate::serialize_f32_with_two_decimal_places")] pub f32,
);

impl std::fmt::Display for PixelSetting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rounded = (self.0 * 100.0).round() / 100.0;
        write!(f, "{rounded}")
    }
}

/// Defines a settings override struct where each field is
/// `Option<Box<SettingsContent>>`, along with:
/// - `OVERRIDE_KEYS`: a `&[&str]` of the field names (the JSON keys)
/// - `get_by_key(&self, key) -> Option<&SettingsContent>`: accessor by key
///
/// The field list is the single source of truth for the override key strings.
macro_rules! settings_overrides {
    (
        $(#[$attr:meta])*
        pub struct $name:ident { $($field:ident),* $(,)? }
    ) => {
        $(#[$attr])*
        pub struct $name {
            $(pub $field: Option<Box<SettingsContent>>,)*
        }

        impl $name {
            /// The JSON override keys, derived from the field names on this struct.
            pub const OVERRIDE_KEYS: &[&str] = &[$(stringify!($field)),*];

            /// Look up an override by its JSON key name.
            pub fn get_by_key(&self, key: &str) -> Option<&SettingsContent> {
                match key {
                    $(stringify!($field) => self.$field.as_deref(),)*
                    _ => None,
                }
            }
        }
    }
}
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use std::sync::Arc;
pub use util::serde::default_true;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseStatus {
    /// Settings were parsed successfully
    Success,
    /// Settings file was not changed, so no parsing was performed
    Unchanged,
    /// Settings failed to parse
    Failed { error: String },
}

/// Determines when the mouse cursor should be hidden in response to keyboard
/// input.
///
/// Default: on_typing_and_action
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    MergeFrom,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum HideMouseMode {
    /// Never hide the mouse cursor
    Never,
    /// Hide only when typing
    OnTyping,
    /// Hide on typing and on key bindings that resolve to an action
    #[default]
    OnTypingAndAction,
}

/// Determines whether to reduce non-essential motion in the UI, such as
/// loading spinners and pulsating labels, by rendering them in a static state.
///
/// Default: off
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    MergeFrom,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum ReduceMotionMode {
    /// Always reduce motion
    On,
    /// Never reduce motion
    #[default]
    Off,
}

#[with_fallible_options]
#[derive(Debug, PartialEq, Default, Clone, Serialize, JsonSchema, MergeFrom)]
pub struct SettingsContent {
    #[serde(flatten)]
    pub project: ProjectSettingsContent,

    #[serde(flatten)]
    pub theme: Box<ThemeSettingsContent>,

    #[serde(flatten)]
    pub extension: ExtensionSettingsContent,

    #[serde(flatten)]
    pub workspace: WorkspaceSettingsContent,

    #[serde(flatten)]
    pub editor: EditorSettingsContent,

    #[serde(flatten)]
    pub remote: RemoteSettingsContent,

    /// Settings related to the command palette.
    pub command_palette: Option<CommandPaletteSettingsContent>,

    /// Settings related to the file finder.
    pub file_finder: Option<FileFinderSettingsContent>,

    pub call_hierarchy: Option<CallHierarchySettingsContent>,

    pub git_panel: Option<GitPanelSettingsContent>,
    pub git_graph: Option<GitGraphSettingsContent>,

    pub tabs: Option<ItemSettingsContent>,
    pub tab_bar: Option<TabBarSettingsContent>,
    pub tab_switcher: Option<TabSwitcherSettingsContent>,
    pub status_bar: Option<StatusBarSettingsContent>,

    pub preview_tabs: Option<PreviewTabsSettingsContent>,

    pub agent: Option<AgentSettingsContent>,

    /// Configuration of audio in Zed.
    pub audio: Option<AudioSettingsContent>,

    /// Whether or not to automatically check for updates.
    ///
    /// Default: true
    pub auto_update: Option<bool>,

    /// This base keymap settings adjusts the default keybindings in Zed to be similar
    /// to other common code editors. By default, Zed uses its own keymap, which
    /// corresponds to the "Zed" setting.
    ///
    /// Default: Zed
    pub base_keymap: Option<BaseKeymapContent>,

    pub debugger: Option<DebuggerSettingsContent>,

    /// Configuration for Diagnostics-related features.
    pub diagnostics: Option<DiagnosticsSettingsContent>,

    /// Configuration for Git-related features
    pub git: Option<GitSettings>,

    /// Common language server settings.
    pub global_lsp_settings: Option<GlobalLspSettingsContent>,

    /// The settings for the image viewer.
    pub image_viewer: Option<ImageViewerSettingsContent>,

    /// The settings for the markdown preview.
    pub markdown_preview: Option<MarkdownPreviewSettingsContent>,

    /// Whether or not to enable Helix mode.
    ///
    /// Default: false
    pub helix_mode: Option<bool>,

    /// Determines when the mouse cursor should be hidden in response to
    /// keyboard input. Applies globally across all input surfaces (editors,
    /// terminals, palettes, etc.).
    ///
    /// Default: on_typing_and_action
    pub hide_mouse: Option<HideMouseMode>,

    /// A map of log scopes to the desired log level.
    /// Useful for filtering out noisy logs or enabling more verbose logging.
    ///
    /// Example: {"log": {"client": "warn"}}
    pub log: Option<HashMap<String, String>>,

    pub line_indicator_format: Option<LineIndicatorFormat>,

    pub language_models: Option<AllLanguageModelSettingsContent>,

    pub outline_panel: Option<OutlinePanelSettingsContent>,

    pub project_panel: Option<ProjectPanelSettingsContent>,

    /// Configuration for Node-related features
    pub node: Option<NodeBinarySettings>,

    #[serde(default)]
    pub experimental: ExperimentalSettingsContent,

    pub proxy: Option<String>,

    /// Whether to reduce non-essential motion in the UI, such as loading
    /// spinners and pulsating labels, by rendering them in a static state.
    ///
    /// Default: off
    pub reduce_motion: Option<ReduceMotionMode>,

    /// The URL of the Zed server to connect to.
    pub server_url: Option<String>,

    /// The URL used as the key for credential storage.
    ///
    /// When set, credentials are stored under this URL instead of `server_url`.
    /// This allows running multiple Zed instances side by side without them
    /// overwriting each other's keychain entries.
    pub credentials_url: Option<String>,

    /// Configuration for session-related features
    pub session: Option<SessionSettingsContent>,
    /// Control what info is collected by Zed.
    pub telemetry: Option<TelemetrySettingsContent>,

    /// Configuration of the terminal in Zed.
    pub terminal: Option<TerminalSettingsContent>,

    pub title_bar: Option<TitleBarSettingsContent>,

    /// Whether or not to enable Vim mode.
    ///
    /// Default: false
    pub vim_mode: Option<bool>,

    /// Settings for the which-key popup.
    pub which_key: Option<WhichKeySettingsContent>,

    /// Settings related to Vim mode in Zed.
    pub vim: Option<VimSettingsContent>,

    /// Number of lines to search for modelines at the beginning and end of files.
    /// Modelines contain editor directives (e.g., vim/emacs settings) that configure
    /// the editor behavior for specific files.
    ///
    /// Default: 5
    pub modeline_lines: Option<usize>,

    /// Local overrides for feature flags, keyed by flag name.
    pub feature_flags: Option<FeatureFlagsMap>,

    /// Settings for developer-oriented instrumentation tools (profilers,
    /// tracers, etc.) that can be toggled at runtime.
    pub instrumentation: Option<InstrumentationSettingsContent>,

    /// hKask-specific settings (D9a). Non-secret config for kask features:
    /// MCP server load set, data-service toggles, curator/guard/memory settings.
    /// API keys are stored in the keychain via CredentialsProvider (D9b).
    pub kask: Option<KaskSettingsContent>,
}

/// Configuration for developer-oriented instrumentation tools that collect
/// diagnostic data about a running Zed instance.
#[with_fallible_options]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct InstrumentationSettingsContent {
    /// Configuration for the performance profiler, accessed via the
    /// `zed: open performance profiler` action.
    pub performance_profiler: Option<PerformanceProfilerSettingsContent>,
}

/// Configuration for the performance profiler which collects timing data
/// for foreground and background executor tasks.
#[with_fallible_options]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct PerformanceProfilerSettingsContent {
    /// Whether to collect timing data for foreground and background executor
    /// tasks. Enabling this may lead to increased memory usage, hence it's
    /// disabled by default for regular builds.
    ///
    /// Default: false
    pub enabled: Option<bool>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, MergeFrom)]
#[serde(transparent)]
pub struct FeatureFlagsMap(pub HashMap<String, String>);

// A manual `JsonSchema` impl keeps this type's schema registered under a
// unique name. The derived impl on a `#[serde(transparent)]` newtype around
// `HashMap<String, String>` would inline to the map's own schema name (`Map_of_string`),
// which is shared with every other `HashMap<String, String>` setting field in
// `SettingsContent`. A named placeholder lets `json_schema_store` find and
// replace just this field's schema at runtime without clobbering the others.
impl JsonSchema for FeatureFlagsMap {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "FeatureFlagsMap".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "object",
            "additionalProperties": { "type": "string" }
        })
    }
}

impl std::ops::Deref for FeatureFlagsMap {
    type Target = HashMap<String, String>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for FeatureFlagsMap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl SettingsContent {
    pub fn languages_mut(&mut self) -> &mut HashMap<String, LanguageSettingsContent> {
        &mut self.project.all_languages.languages.0
    }
}

fallible_options::flattened_deserialize!(SettingsContent {
    sections: { project, theme, extension, workspace, editor, remote },
    options: {
        call_hierarchy, command_palette, file_finder, git_panel, git_graph, tabs, tab_bar, tab_switcher, status_bar, preview_tabs, agent,
        audio, auto_update, base_keymap, debugger, diagnostics,
        git,
        global_lsp_settings, image_viewer, markdown_preview, helix_mode, hide_mouse,
        log, line_indicator_format, language_models, outline_panel, project_panel,
        node, proxy, reduce_motion, server_url, credentials_url, session, telemetry, terminal,
        title_bar, vim_mode, which_key, vim, modeline_lines, feature_flags,
        instrumentation, kask,
    },
    // A malformed permission policy must not be dropped in favor of default allowances.
    defaults: { experimental },
});

fallible_options::flattened_deserialize!(UserSettingsContent {
    sections: { content, release_channel_overrides, platform_overrides },
    options: {},
    defaults: { profiles },
});

// These impls are there to optimize builds by avoiding monomorphization downstream. Yes, they're repetitive, but using default impls
// break the optimization, for whatever reason.
pub trait RootUserSettings: Sized + DeserializeOwned {
    fn parse_json(json: &str) -> (Option<Self>, ParseStatus);
    fn parse_json_with_comments(json: &str) -> anyhow::Result<Self>;
}

impl RootUserSettings for SettingsContent {
    fn parse_json(json: &str) -> (Option<Self>, ParseStatus) {
        fallible_options::parse_json(json)
    }
    fn parse_json_with_comments(json: &str) -> anyhow::Result<Self> {
        parse_json_with_comments(json)
    }
}
// Explicit opt-in instead of blanket impl to avoid monomorphizing downstream. Just a hunch though.
impl RootUserSettings for Option<SettingsContent> {
    fn parse_json(json: &str) -> (Option<Self>, ParseStatus) {
        fallible_options::parse_json(json)
    }
    fn parse_json_with_comments(json: &str) -> anyhow::Result<Self> {
        parse_json_with_comments(json)
    }
}
impl RootUserSettings for UserSettingsContent {
    fn parse_json(json: &str) -> (Option<Self>, ParseStatus) {
        fallible_options::parse_json(json)
    }
    fn parse_json_with_comments(json: &str) -> anyhow::Result<Self> {
        parse_json_with_comments(json)
    }
}

settings_overrides! {
    #[with_fallible_options]
    #[derive(Debug, Default, PartialEq, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
    pub struct ReleaseChannelOverrides { dev, nightly, preview, stable }
}

settings_overrides! {
    #[with_fallible_options]
    #[derive(Debug, Default, PartialEq, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
    pub struct PlatformOverrides { macos, linux, windows }
}

/// Determines what settings a profile starts from before applying its overrides.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom,
)]
#[serde(rename_all = "snake_case")]
pub enum ProfileBase {
    /// Apply profile settings on top of the user's current settings.
    #[default]
    User,
    /// Apply profile settings on top of Zed's default settings, ignoring user customizations.
    Default,
}

/// A named settings profile that can temporarily override settings.
#[with_fallible_options]
#[derive(Debug, Default, PartialEq, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct SettingsProfile {
    /// What base settings to start from before applying this profile's overrides.
    ///
    /// - `user`: Apply on top of user's settings (default)
    /// - `default`: Apply on top of Zed's default settings, ignoring user customizations
    #[serde(default)]
    pub base: ProfileBase,

    /// The settings overrides for this profile.
    #[serde(default)]
    pub settings: Box<SettingsContent>,
}

#[with_fallible_options]
#[derive(Debug, Default, PartialEq, Clone, Serialize, JsonSchema, MergeFrom)]
pub struct UserSettingsContent {
    #[serde(flatten)]
    pub content: Box<SettingsContent>,

    #[serde(flatten)]
    pub release_channel_overrides: ReleaseChannelOverrides,

    #[serde(flatten)]
    pub platform_overrides: PlatformOverrides,

    #[serde(default)]
    pub profiles: IndexMap<String, SettingsProfile>,
}

pub struct ExtensionsSettingsContent {
    pub all_languages: AllLanguageSettingsContent,
}

/// Base key bindings scheme. Base keymaps can be overridden with user keymaps.
///
/// Default: Zed
#[derive(
    Copy,
    Clone,
    Debug,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    PartialEq,
    Eq,
    Default,
    strum::VariantArray,
)]
pub enum BaseKeymapContent {
    #[default]
    Zed,
    VSCode,
    JetBrains,
    SublimeText,
    Atom,
    TextMate,
    Emacs,
    None,
}

impl strum::VariantNames for BaseKeymapContent {
    const VARIANTS: &'static [&'static str] = &[
        "Zed",
        "VSCode",
        "JetBrains",
        "Sublime Text",
        "Atom",
        "TextMate",
        "Emacs",
        "None",
    ];
}

/// Configuration of audio in Zed.
#[with_fallible_options]
#[derive(Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema, MergeFrom, Debug)]
pub struct AudioSettingsContent {
    /// Select specific output audio device.
    #[serde(rename = "experimental.output_audio_device")]
    pub output_audio_device: Option<AudioOutputDeviceName>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize, JsonSchema, MergeFrom, PartialEq, Eq)]
#[serde(transparent)]
pub struct AudioOutputDeviceName(pub Option<String>);

impl AsRef<Option<String>> for AudioOutputDeviceName {
    fn as_ref(&self) -> &Option<String> {
        &self.0
    }
}

impl From<Option<String>> for AudioOutputDeviceName {
    fn from(value: Option<String>) -> Self {
        Self(value)
    }
}

/// Control what info is collected by Zed.
#[with_fallible_options]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Debug, MergeFrom)]
pub struct TelemetrySettingsContent {
    /// Send debug info like crash reports.
    ///
    /// Default: false
    pub diagnostics: Option<bool>,
    /// Send anonymized usage data like what languages you're using Zed with.
    ///
    /// Default: false
    pub metrics: Option<bool>,
    /// Allow sending requests to Anthropic models that cannot be offered with
    /// Zero Data Retention.
    ///
    /// Default: false
    pub anthropic_retention: Option<bool>,
}

impl Default for TelemetrySettingsContent {
    fn default() -> Self {
        Self {
            diagnostics: Some(false),
            metrics: Some(false),
            anthropic_retention: Some(false),
        }
    }
}

#[with_fallible_options]
#[derive(Default, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Clone, MergeFrom)]
pub struct DebuggerSettingsContent {
    /// Determines the stepping granularity.
    ///
    /// Default: line
    pub stepping_granularity: Option<SteppingGranularity>,
    /// Whether the breakpoints should be reused across Zed sessions.
    ///
    /// Default: true
    pub save_breakpoints: Option<bool>,
    /// Whether to show the debug button in the status bar.
    ///
    /// Default: true
    pub button: Option<bool>,
    /// Time in milliseconds until timeout error when connecting to a TCP debug adapter
    ///
    /// Default: 2000ms
    pub timeout: Option<u64>,
    /// Whether to log messages between active debug adapters and Zed
    ///
    /// Default: true
    pub log_dap_communications: Option<bool>,
    /// Whether to format dap messages in when adding them to debug adapter logger
    ///
    /// Default: true
    pub format_dap_log_messages: Option<bool>,
    /// The dock position of the debug panel
    ///
    /// Default: Bottom
    pub dock: Option<DockPosition>,
    /// Default width of the debug panel in pixels when docked to the left or right.
    ///
    /// Default: 300
    pub default_width: Option<PixelSetting>,
    /// Default height of the debug panel in pixels when docked to the bottom.
    ///
    /// Default: 300
    pub default_height: Option<PixelSetting>,
}

/// The granularity of one 'step' in the stepping requests `next`, `stepIn`, `stepOut`, and `stepBack`.
#[derive(
    PartialEq,
    Eq,
    Debug,
    Hash,
    Clone,
    Copy,
    Deserialize,
    Serialize,
    JsonSchema,
    MergeFrom,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum SteppingGranularity {
    /// The step should allow the program to run until the current statement has finished executing.
    /// The meaning of a statement is determined by the adapter and it may be considered equivalent to a line.
    /// For example 'for(int i = 0; i < 10; i++)' could be considered to have 3 statements 'int i = 0', 'i < 10', and 'i++'.
    Statement,
    /// The step should allow the program to run until the current source line has executed.
    Line,
    /// The step should allow one instruction to execute (e.g. one x86 instruction).
    Instruction,
}

#[derive(
    Copy,
    Clone,
    Debug,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    PartialEq,
    Eq,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum DockPosition {
    Left,
    Bottom,
    Right,
}

#[with_fallible_options]
#[derive(Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema, MergeFrom, Debug)]
pub struct GitPanelSettingsContent {
    /// Whether to show relative or absolute dates in commit history.
    ///
    /// Default: relative
    pub date_style: Option<GitDateStyle>,
    /// Whether to show the panel button in the status bar.
    ///
    /// Default: true
    pub button: Option<bool>,
    /// Where to dock the panel.
    ///
    /// Default: right (Agentic layout), left (Classic layout)
    pub dock: Option<DockPosition>,
    /// Default width of the panel in pixels.
    ///
    /// Default: 360
    pub default_width: Option<PixelSetting>,
    /// How entry statuses are displayed.
    ///
    /// Default: icon
    pub status_style: Option<StatusStyle>,

    /// Whether to show file icons in the git panel.
    ///
    /// Default: false
    pub file_icons: Option<bool>,

    /// What to show for directories in the git panel.
    ///
    /// Default: icon
    pub folder_indicator: Option<FolderIndicator>,

    /// How and when the scrollbar should be displayed.
    ///
    /// Default: inherits editor scrollbar settings
    pub scrollbar: Option<ScrollbarSettings>,

    /// What the default branch name should be when
    /// `init.defaultBranch` is not set in git
    ///
    /// Default: main
    pub fallback_branch_name: Option<String>,

    /// How to sort entries in the git panel.
    ///
    /// Default: path
    pub sort_by: Option<GitPanelSortBy>,

    /// How to group entries in the git panel.
    ///
    /// Default: status
    pub group_by: Option<GitPanelGroupBy>,

    /// Whether to collapse untracked files in the diff panel.
    ///
    /// Default: false
    pub collapse_untracked_diff: Option<bool>,

    /// Whether to show entries with tree or flat view in the panel
    ///
    /// Default: false
    pub tree_view: Option<bool>,

    /// Whether to show the addition/deletion change count next to each file in the Git panel.
    ///
    /// Default: true
    pub diff_stats: Option<bool>,

    /// Whether to show a badge on the git panel icon with the count of uncommitted changes.
    ///
    /// Default: false
    pub show_count_badge: Option<bool>,

    /// Whether the git panel should open on startup.
    ///
    /// Default: false
    pub starts_open: Option<bool>,

    /// Maximum length of the commit message title before a warning is shown.
    /// Set to 0 to disable.
    ///
    /// Default: 0
    pub commit_title_max_length: Option<usize>,

    /// Default action when clicking a changed file in the Git panel.
    ///
    /// Default: project_diff
    pub entry_primary_click_action: Option<GitPanelClickBehavior>,

    /// Whether the commit message editor is shown in the Git panel by default.
    ///
    /// Default: expanded
    pub commit_editor: Option<GitPanelCommitEditor>,
}

#[with_fallible_options]
#[derive(Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema, MergeFrom, Debug)]
pub struct GitGraphSettingsContent {
    /// Whether to show relative or absolute dates in graph rows.
    ///
    /// Default: absolute
    pub date_style: Option<GitDateStyle>,
}

#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    PartialEq,
    Eq,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum GitPanelCommitEditor {
    /// Show the commit message editor.
    #[default]
    Expanded,
    /// Hide the commit message editor, leaving only the commit button row.
    Collapsed,
}

#[derive(
    Default,
    Copy,
    Clone,
    Debug,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    PartialEq,
    Eq,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum GitPanelClickBehavior {
    /// Open the project diff, showing all changed files.
    #[default]
    ProjectDiff,
    /// Open a single-file diff view.
    FileDiff,
    /// Open the file in the editor without a diff view.
    ViewFile,
}

#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    PartialEq,
    Eq,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum GitPanelSortBy {
    #[default]
    Path,
    Name,
}

#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    PartialEq,
    Eq,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum GitPanelGroupBy {
    None,
    #[default]
    Status,
    Staging,
}

#[derive(
    Default,
    Copy,
    Clone,
    Debug,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    PartialEq,
    Eq,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum StatusStyle {
    #[default]
    Icon,
    LabelColor,
}

#[with_fallible_options]
#[derive(
    Copy, Clone, Default, Debug, Serialize, Deserialize, JsonSchema, MergeFrom, PartialEq, Eq,
)]
pub struct ScrollbarSettings {
    pub show: Option<ShowScrollbar>,
}

#[with_fallible_options]
#[derive(Clone, Default, Serialize, Deserialize, JsonSchema, MergeFrom, Debug, PartialEq)]
pub struct CommandPaletteSettingsContent {
    /// Whether to use command history ranking for sorting in the command palette.
    ///
    /// Default: true
    pub use_command_history: Option<bool>,
}

#[with_fallible_options]
#[derive(Clone, Default, Serialize, Deserialize, JsonSchema, MergeFrom, Debug, PartialEq)]
pub struct FileFinderSettingsContent {
    /// Whether to show file icons in the file finder.
    ///
    /// Default: true
    pub file_icons: Option<bool>,
    /// Determines how much space the file finder can take up in relation to the available window width.
    ///
    /// Default: small
    pub modal_max_width: Option<ModalWidthContent>,
    /// Determines whether the file finder should skip focus for the active file in search results.
    ///
    /// Default: true
    pub skip_focus_for_active_in_search: Option<bool>,
    /// Whether to use gitignored files when searching.
    /// Only the file Zed had indexed will be used, not necessary all the gitignored files.
    ///
    /// Default: Smart
    pub include_ignored: Option<IncludeIgnoredContent>,
    /// Whether to pre-fill the file finder's query with the text selected in the
    /// focused item (e.g. an editor or a terminal) when it is opened.
    ///
    /// Default: false
    pub prefill_query_from_selection: Option<bool>,
}

#[derive(
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum IncludeIgnoredContent {
    /// Use all gitignored files
    All,
    /// Use only the files Zed had indexed
    Indexed,
    /// Be smart and search for ignored when called from a gitignored worktree
    #[default]
    Smart,
}

#[derive(
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "lowercase")]
pub enum ModalWidthContent {
    #[default]
    Small,
    Medium,
    Large,
    XLarge,
    Full,
}

impl ModalWidthContent {
    pub fn to_pixels(self, base_width: gpui::Pixels, window_width: gpui::Pixels) -> gpui::Pixels {
        match self {
            ModalWidthContent::Small => base_width,
            ModalWidthContent::Full => window_width,
            ModalWidthContent::XLarge => (window_width - gpui::px(512.)).max(base_width),
            ModalWidthContent::Large => (window_width - gpui::px(768.)).max(base_width),
            ModalWidthContent::Medium => (window_width - gpui::px(1024.)).max(base_width),
        }
    }
}

#[with_fallible_options]
#[derive(Clone, Default, Serialize, Deserialize, JsonSchema, MergeFrom, Debug, PartialEq)]
pub struct CallHierarchySettingsContent {
    /// Determines how much space the call hierarchy picker can take up in relation to the available window width.
    ///
    /// Default: medium
    pub modal_max_width: Option<ModalWidthContent>,
}

#[with_fallible_options]
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug, JsonSchema, MergeFrom)]
pub struct VimSettingsContent {
    pub default_mode: Option<ModeContent>,
    pub toggle_relative_line_numbers: Option<bool>,
    pub use_system_clipboard: Option<UseSystemClipboard>,
    pub use_smartcase_find: Option<bool>,
    pub use_regex_search: Option<bool>,
    /// When enabled, the `:substitute` command replaces all matches in a line
    /// by default. The 'g' flag then toggles this behavior.,
    pub gdefault: Option<bool>,
    pub custom_digraphs: Option<HashMap<String, Arc<str>>>,
    pub highlight_on_yank_duration: Option<u64>,
    pub cursor_shape: Option<CursorShapeSettings>,
    /// When enabled, edit predictions are shown in Vim normal mode.
    /// By default, edit predictions are only shown in insert and replace modes.
    pub show_edit_predictions_in_normal_mode: Option<bool>,
}

#[derive(
    Copy,
    Clone,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    PartialEq,
    Debug,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum ModeContent {
    #[default]
    Normal,
    Insert,
}

/// Controls when to use system clipboard.
#[derive(
    Copy,
    Clone,
    Debug,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    MergeFrom,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum UseSystemClipboard {
    /// Don't use system clipboard.
    Never,
    /// Use system clipboard.
    Always,
    /// Use system clipboard for yank operations.
    OnYank,
}

/// Cursor shape configuration for insert mode in Vim.
#[derive(
    Copy,
    Clone,
    Debug,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    MergeFrom,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum VimInsertModeCursorShape {
    /// Inherit cursor shape from the editor's base cursor_shape setting.
    Inherit,
    /// Vertical bar cursor.
    Bar,
    /// Block cursor that surrounds the character.
    Block,
    /// Underline cursor.
    Underline,
    /// Hollow box cursor.
    Hollow,
}

/// The settings for cursor shape.
#[with_fallible_options]
#[derive(
    Copy, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, JsonSchema, MergeFrom,
)]
pub struct CursorShapeSettings {
    /// Cursor shape for the normal mode.
    ///
    /// Default: block
    pub normal: Option<CursorShape>,
    /// Cursor shape for the replace mode.
    ///
    /// Default: underline
    pub replace: Option<CursorShape>,
    /// Cursor shape for the visual mode.
    ///
    /// Default: block
    pub visual: Option<CursorShape>,
    /// Cursor shape for the insert mode.
    ///
    /// The default value follows the primary cursor_shape.
    pub insert: Option<VimInsertModeCursorShape>,
}

#[with_fallible_options]
#[derive(Clone, Default, Serialize, Deserialize, JsonSchema, MergeFrom, Debug, PartialEq)]
pub struct OutlinePanelSettingsContent {
    /// Whether to show the outline panel button in the status bar.
    ///
    /// Default: true
    pub button: Option<bool>,
    /// Customize default width (in pixels) taken by outline panel
    ///
    /// Default: 240
    pub default_width: Option<PixelSetting>,
    /// The position of outline panel
    ///
    /// Default: right (Agentic layout), left (Classic layout)
    pub dock: Option<DockSide>,
    /// Whether to show file icons in the outline panel.
    ///
    /// Default: true
    pub file_icons: Option<bool>,
    /// What to show for directories in the outline panel.
    ///
    /// Default: icon
    pub folder_indicator: Option<FolderIndicator>,
    /// Whether to show the git status in the outline panel.
    ///
    /// Default: true
    pub git_status: Option<bool>,
    /// Amount of indentation (in pixels) for nested items.
    ///
    /// Default: 20
    pub indent_size: Option<PixelSetting>,
    /// Whether to reveal it in the outline panel automatically,
    /// when a corresponding project entry becomes active.
    /// Gitignored entries are never auto revealed.
    ///
    /// Default: true
    pub auto_reveal_entries: Option<bool>,
    /// Whether to fold directories automatically
    /// when directory has only one directory inside.
    ///
    /// Default: true
    pub auto_fold_dirs: Option<bool>,
    /// Settings related to indent guides in the outline panel.
    pub indent_guides: Option<IndentGuidesSettingsContent>,
    /// Scrollbar-related settings
    pub scrollbar: Option<ScrollbarSettingsContent>,
    /// Default depth to expand outline items in the current file.
    /// The default depth to which outline entries are expanded on reveal.
    /// - Set to 0 to collapse all items that have children
    /// - Set to 1 or higher to collapse items at that depth or deeper
    ///
    /// Default: 100
    pub expand_outlines_with_depth: Option<usize>,
    /// Whether to hide symbols, excerpts and search matches in the outline panel
    /// when a multi-buffer view (e.g. a diff or search results) is active,
    /// showing only files and directories.
    /// Does not affect single-file views.
    ///
    /// Default: false
    pub multi_buffer_hide_symbols: Option<bool>,
}

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum DockSide {
    Left,
    Right,
}

#[derive(
    Copy,
    Clone,
    Debug,
    PartialEq,
    Eq,
    Deserialize,
    Serialize,
    JsonSchema,
    MergeFrom,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum ShowIndentGuides {
    Always,
    Never,
}

#[with_fallible_options]
#[derive(
    Copy, Clone, Debug, Serialize, Deserialize, JsonSchema, MergeFrom, PartialEq, Eq, Default,
)]
pub struct IndentGuidesSettingsContent {
    /// When to show the scrollbar in the outline panel.
    pub show: Option<ShowIndentGuides>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug, JsonSchema, MergeFrom, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineIndicatorFormat {
    Short,
    #[default]
    Long,
}

/// The settings for the markdown preview.
#[with_fallible_options]
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, MergeFrom, Default, PartialEq)]
pub struct MarkdownPreviewSettingsContent {
    /// The name of a font to use for rendering in the markdown preview.
    /// Falls back to the UI font if unset.
    pub font_family: Option<FontFamilyName>,
    /// The name of a font to use for code (code blocks and inline code) in the
    /// markdown preview. Falls back to the buffer font if unset.
    pub code_font_family: Option<FontFamilyName>,
    /// The font size to use for rendering in the markdown preview.
    /// Falls back to the UI font size if unset.
    pub font_size: Option<FontSize>,
    /// The theme to use for the markdown preview.
    /// Falls back to the main editor theme if unset.
    pub theme: Option<ThemeSelection>,
    /// The weight of headings (H1 through H6) in the markdown preview, in CSS
    /// units from 100 to 900. Also applies to rendered Markdown cells in
    /// notebooks, which share the preview typography.
    ///
    /// Default: 600
    pub heading_font_weight: Option<FontWeightContent>,
    /// Whether to automatically open Markdown files in the preview.
    ///
    /// Default: false
    pub open_markdown_files_in_preview: Option<bool>,
    /// Whether to limit the width of the rendered markdown content. When
    /// enabled, content is constrained to `max_width` and centered
    /// horizontally within the preview pane, for optimal readability.
    ///
    /// Default: true
    pub limit_content_width: Option<bool>,
    /// The maximum width, in pixels, of the rendered markdown content when
    /// `limit_content_width` is enabled.
    ///
    /// Default: 800
    pub max_width: Option<PixelSetting>,
}

/// The settings for the image viewer.
#[with_fallible_options]
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, MergeFrom, Default, PartialEq)]
pub struct ImageViewerSettingsContent {
    /// The unit to use for displaying image file sizes.
    ///
    /// Default: "binary"
    pub unit: Option<ImageFileSizeUnit>,
}

#[with_fallible_options]
#[derive(
    Clone,
    Copy,
    Debug,
    Serialize,
    Deserialize,
    JsonSchema,
    MergeFrom,
    Default,
    PartialEq,
    strum::VariantArray,
    strum::VariantNames,
)]
#[serde(rename_all = "snake_case")]
pub enum ImageFileSizeUnit {
    /// Displays file size in binary units (e.g., KiB, MiB).
    #[default]
    Binary,
    /// Displays file size in decimal units (e.g., KB, MB).
    Decimal,
}

#[with_fallible_options]
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema, MergeFrom, PartialEq)]
pub struct RemoteSettingsContent {
    pub ssh_connections: Option<Vec<SshConnection>>,
    pub wsl_connections: Option<Vec<WslConnection>>,
    pub dev_container_connections: Option<Vec<DevContainerConnection>>,
    pub read_ssh_config: Option<bool>,
    pub use_podman: Option<bool>,
    /// Whether to build dev container images with BuildKit.
    ///
    /// When unset, Zed auto-detects BuildKit by probing for the `buildx` CLI
    /// plugin. Set to `false` to force the classic Docker builder, which is
    /// required for Docker-compatible engines that lack an integrated BuildKit
    /// (e.g. Apple Container via a Docker-API bridge), where BuildKit builds
    /// cannot resolve locally-built images.
    ///
    /// Default: null (auto-detect)
    pub dev_container_use_buildkit: Option<bool>,
}

#[with_fallible_options]
#[derive(
    Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, JsonSchema, MergeFrom, Hash,
)]
pub struct DevContainerConnection {
    pub name: String,
    pub remote_user: String,
    pub container_id: String,
    pub use_podman: bool,
    pub extension_ids: Vec<String>,
    pub remote_env: BTreeMap<String, String>,
}

#[with_fallible_options]
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, JsonSchema, MergeFrom)]
pub struct SshConnection {
    pub host: String,
    pub username: Option<String>,
    pub port: Option<u16>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub projects: collections::BTreeSet<RemoteProject>,
    /// Name to use for this server in UI.
    pub nickname: Option<String>,
    // By default Zed will download the binary to the host directly.
    // If this is set to true, Zed will download the binary to your local machine,
    // and then upload it over the SSH connection. Useful if your SSH server has
    // limited outbound internet access.
    pub upload_binary_over_ssh: Option<bool>,

    pub port_forwards: Option<Vec<SshPortForwardOption>>,
    /// Timeout in seconds for SSH connection and downloading the remote server binary.
    /// Defaults to 10 seconds if not specified.
    pub connection_timeout: Option<u16>,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, JsonSchema, MergeFrom, Debug)]
pub struct WslConnection {
    pub distro_name: String,
    pub user: Option<String>,
    #[serde(default)]
    pub projects: BTreeSet<RemoteProject>,
}

#[with_fallible_options]
#[derive(
    Clone, Debug, Default, Serialize, PartialEq, Eq, PartialOrd, Ord, Deserialize, JsonSchema,
)]
pub struct RemoteProject {
    pub paths: Vec<String>,
}

#[with_fallible_options]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize, JsonSchema, MergeFrom)]
pub struct SshPortForwardOption {
    pub local_host: Option<String>,
    pub local_port: u16,
    pub remote_host: Option<String>,
    pub remote_port: u16,
}

/// Settings for configuring the tab switcher behaviour.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct TabSwitcherSettingsContent {
    /// When false, files are not shown while cycling through the tab switcher.
    /// Only the confirmed file (when the modifier key is released) is shown and
    /// recorded in the MRU history.
    ///
    /// Default: true
    pub show_file_preview: Option<bool>,
}

/// Settings for configuring the which-key popup behaviour.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct WhichKeySettingsContent {
    /// Whether to show the which-key popup when holding down key combinations.
    /// When enabled, the pending keystrokes indicator remains visible, but its binding preview
    /// popover is disabled.
    ///
    /// Default: false
    pub enabled: Option<bool>,
    /// Delay in milliseconds before showing the which-key popup.
    ///
    /// Default: 1000
    pub delay_ms: Option<u64>,
}

// An ExtendingVec in the settings can only accumulate new values.
//
// This is useful for things like private files where you only want
// to allow new values to be added.
//
// Consider using a HashMap<String, bool> instead of this type
// (like auto_install_extensions) so that user settings files can both add
// and remove values from the set.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtendingVec<T>(pub Vec<T>);

impl<T> Into<Vec<T>> for ExtendingVec<T> {
    fn into(self) -> Vec<T> {
        self.0
    }
}
impl<T> From<Vec<T>> for ExtendingVec<T> {
    fn from(vec: Vec<T>) -> Self {
        ExtendingVec(vec)
    }
}

impl<T: Clone> merge_from::MergeFrom for ExtendingVec<T> {
    fn merge_from(&mut self, other: &Self) {
        self.0.extend_from_slice(other.0.as_slice());
    }
}

// A SplicingVec in the settings replaces the value it merges over, except that
// a `...` entry expands to that previous value.
//
// This lets a settings file add to a list without restating what it inherits,
// while omitting `...` still replaces the list outright. Unlike ExtendingVec,
// entries can be dropped by leaving `...` out and listing what to keep.
//
// Entries collapse to their first occurrence, so naming a value that `...`
// already covers keeps it at the position it was written in rather than
// repeating it.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SplicingVec(pub Vec<String>);

impl SplicingVec {
    pub const REST: &str = "...";
}

impl From<Vec<String>> for SplicingVec {
    fn from(vec: Vec<String>) -> Self {
        SplicingVec(vec)
    }
}

impl merge_from::MergeFrom for SplicingVec {
    fn merge_from(&mut self, other: &Self) {
        let inherited = std::mem::take(&mut self.0);
        self.0 = other
            .0
            .iter()
            .flat_map(|entry| {
                if entry == Self::REST {
                    inherited.clone()
                } else {
                    vec![entry.clone()]
                }
            })
            .collect::<IndexSet<_>>()
            .into_iter()
            .collect();
    }
}

// An ExtendingSet in the settings can only accumulate new values, and ignores
// values that are already present, so merging the same source more than once
// (e.g. re-importing VS Code settings) is idempotent.
//
// Insertion order is preserved, so it round-trips through the user's settings
// file without reordering their entries.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtendingSet<T: std::hash::Hash + Eq>(pub IndexSet<T>);

impl<T: std::hash::Hash + Eq> From<Vec<T>> for ExtendingSet<T> {
    fn from(vec: Vec<T>) -> Self {
        ExtendingSet(vec.into_iter().collect())
    }
}

impl<T: Clone + std::hash::Hash + Eq> merge_from::MergeFrom for ExtendingSet<T> {
    fn merge_from(&mut self, other: &Self) {
        self.0.extend(other.0.iter().cloned());
    }
}

// A SaturatingBool in the settings can only ever be set to true,
// later attempts to set it to false will be ignored.
//
// Used by `disable_ai`.
#[derive(Debug, Default, Copy, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SaturatingBool(pub bool);

impl From<bool> for SaturatingBool {
    fn from(value: bool) -> Self {
        SaturatingBool(value)
    }
}

impl From<SaturatingBool> for bool {
    fn from(value: SaturatingBool) -> bool {
        value.0
    }
}

impl merge_from::MergeFrom for SaturatingBool {
    fn merge_from(&mut self, other: &Self) {
        self.0 |= other.0
    }
}

#[derive(
    Copy,
    Clone,
    Default,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    MergeFrom,
    JsonSchema,
)]
#[serde(transparent)]
pub struct DelayMs(pub u64);

impl From<u64> for DelayMs {
    fn from(n: u64) -> Self {
        Self(n)
    }
}

impl std::fmt::Display for DelayMs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}ms", self.0)
    }
}

impl std::str::FromStr for DelayMs {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.trim()
            .trim_suffix("ms")
            .parse::<u64>()
            .map(DelayMs)
            .with_context(|| format!("failed to parse delay duration: {s}"))
    }
}

/// hKask settings content (the `"kask"` section in settings.json).
///
/// This is the settings-content representation (deserialized from JSON).
/// The actual settings struct is `kask_bridge::KaskSettings` (D9a).
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskSettingsContent {
    /// Kask data directory — root for all kask databases and agent state
    /// (the hidden infrastructure tree). When empty, the runtime resolves a
    /// platform default (~/.local/share/zed-kask on Linux).
    #[serde(default)]
    pub data_dir: Option<String>,

    /// Kask artifacts directory — the visible root for ALL artifact files
    /// and outputs of the MCP servers (reports, screens, transactions,
    /// generated media, corpus cache) at `{server}-mcp/{artifact-type}/`.
    /// When empty, the runtime resolves a platform default
    /// (~/Documents/zk-data/).
    #[serde(default)]
    pub artifacts_dir: Option<String>,

    /// Kask-wide general configuration: global inference concurrency + batching.
    #[serde(default)]
    pub general: Option<KaskGeneralSettingsContent>,

    /// MCP server configuration.
    #[serde(default)]
    pub mcp: Option<KaskMcpSettingsContent>,

    /// Curator configuration.
    #[serde(default)]
    pub curator: Option<KaskCuratorSettingsContent>,

    /// Per-turn instrument-affordance injection (spec B): surfaces the
    /// task-matched skill candidates and the exact instrument handles at
    /// the request tail for substantive prompts. Default false — flip
    /// after reading the native-first-rate baseline so the pre/post
    /// comparison stays clean.
    #[serde(default)]
    pub affordance: Option<KaskAffordanceSettingsContent>,

    /// Memory consolidation and recall configuration.
    #[serde(default)]
    pub memory: Option<KaskMemorySettingsContent>,

    /// Condenser configuration for context management.
    #[serde(default)]
    pub condenser: Option<KaskCondenserSettingsContent>,

    /// Research MCP server configuration.
    #[serde(default)]
    pub research: Option<KaskResearchSettingsContent>,

    /// Experimentation MCP server configuration.
    #[serde(default)]
    pub experimentation: Option<KaskExperimentationSettingsContent>,

    /// Corpus MCP server configuration.
    #[serde(default)]
    pub corpus: Option<KaskCorpusSettingsContent>,

    /// Scenarios MCP server configuration.
    #[serde(default)]
    pub scenarios: Option<KaskScenariosSettingsContent>,

    /// Media MCP server configuration: research transcription and vision models.
    #[serde(default)]
    pub media: Option<KaskMediaSettingsContent>,

    /// Kask-wide model configuration: default inference model, embedding model,
    /// and classifier model. These are provider-prefixed strings (e.g.
    /// `"openrouter/z-ai/glm-5.2"`) that override the kask defaults.
    #[serde(default)]
    pub models: Option<KaskModelsSettingsContent>,

    /// Private-thread policy: the MCP servers disabled on privacy-marked
    /// threads and the local models that serve private memory. Which
    /// models a private thread may run is not configurable — see
    /// [`PRIVATE_THREAD_LOCAL_PROVIDERS`].
    #[serde(default)]
    pub private_inference: Option<KaskPrivateInferenceSettingsContent>,

    /// Nostr configuration (the `"kask.nostr"` section in settings.json).
    /// Public data only: no key is ever stored in settings.
    #[serde(default)]
    pub nostr: Option<KaskNostrSettingsContent>,

    /// Listening-post registry (the `"kask.listening_posts"` section in
    /// settings.json). Public policy only: credential references are
    /// `kask://credentials/...` pointers, never secret values.
    #[serde(default)]
    pub listening_posts: Option<KaskListeningPostsSettingsContent>,

    /// Cashu + Lightning wallet policy (the `"kask.wallet"` section in settings.json, D110).
    /// Public policy only: no seed, DB passphrase, or NWC secret URI is ever stored here.
    #[serde(default)]
    pub wallet: Option<KaskWalletSettingsContent>,

    /// Security mediation policy (the `"kask.security"` section in settings.json).
    /// S1 information-flow observe mode. Default off: no labels, taint
    /// tracking, or observe records.
    #[serde(default)]
    pub security: Option<KaskSecuritySettingsContent>,
}

/// Security mediation policy (the `"kask.security"` section in settings.json).
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskSecuritySettingsContent {
    /// S1 indirect-prompt-injection observe mode. When `true`, trust labels
    /// are attached at ingress, turn-scoped taint is tracked, and sensitive
    /// sinks reached from a tainted context emit a would-be decision record.
    /// Nothing is blocked in this phase. Default `false`.
    #[serde(default)]
    pub ifc_enabled: Option<bool>,
    /// S1 N1 experimental control/data-flow prototype for the terminal.
    /// Independent of `ifc_enabled`. When `true`, the planner request hides
    /// untrusted payloads behind value handles and terminal arguments may
    /// reference them. Default `false`.
    #[serde(default)]
    pub ifc_provenance_prototype: Option<bool>,
}

/// Nostr configuration (the `"kask.nostr"` section in settings.json).
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskNostrSettingsContent {
    /// The public identity the Nostr client server reads for, as an `npub`
    /// (`"kask.nostr.npub"`). Public data: never put an `nsec` here. The
    /// client server reports a value it cannot read as an `npub`, in
    /// `nostr_account`, without repeating it.
    pub npub: Option<String>,
    /// Relays the Nostr client server starts from (`"kask.nostr.seed_relays"`).
    /// Empty or absent: none.
    #[serde(default)]
    pub seed_relays: Option<Vec<String>>,
    /// Public Blossom media servers (`"kask.nostr.blossom_servers"`, BUD-02)
    /// the Nostr client server uploads media files to when `nostr_publish_note`
    /// is called with `media_paths`. Empty or absent: none.
    #[serde(default)]
    pub blossom_servers: Option<Vec<String>>,
    /// Publish without the operator's approval (`"kask.nostr.autopublish"`).
    /// Absent or `false`: the editor shows each publication the Curator
    /// initiates (its text, the signing `npub`, the target relays) and signs
    /// it only when the operator approves. `true`: that step is removed and
    /// the Curator publishes directly. Operator ruling 2026-11-13. The switch
    /// is read where the signature is made, in the editor; it is delivered
    /// to no MCP server.
    #[serde(default)]
    pub autopublish: Option<bool>,
    /// Sign via a NIP-46 remote bunker (`"kask.nostr.use_remote_bunker"`) using
    /// the `bunker://` URI stored in the OS keychain (`kask://credentials/nostr_bunker_uri`)
    /// instead of a local NIP-49 `ncryptsec`. Off by default; runs behind the
    /// same native editor approval prompt and never reaches any MCP server.
    #[serde(default)]
    pub use_remote_bunker: Option<bool>,
    /// Opt-in bounded auto-zap when liking (`+`) a note in the Nostr Panel
    /// (`"kask.nostr.auto_zap_enabled"`). Off by default; strictly bounded by
    /// `auto_zap_max_sats` (ceiling 1,000) and `auto_zap_daily_cap_sats`
    /// (ceiling 10,000), and still subject to wallet approval/allowlists.
    #[serde(default)]
    pub auto_zap_enabled: Option<bool>,
    /// Amount in satoshis for each opt-in auto-zap (`"kask.nostr.auto_zap_sats"`,
    /// default 21). Clamped/refused against `auto_zap_max_sats`.
    #[serde(default)]
    pub auto_zap_sats: Option<u64>,
    /// Maximum satoshis permitted for any single auto-zap
    /// (`"kask.nostr.auto_zap_max_sats"`, default 21, hard ceiling 1,000).
    #[serde(default)]
    pub auto_zap_max_sats: Option<u64>,
    /// Maximum cumulative satoshis permitted for auto-zaps per UTC day
    /// (`"kask.nostr.auto_zap_daily_cap_sats"`, default 210, hard ceiling 10,000).
    #[serde(default)]
    pub auto_zap_daily_cap_sats: Option<u64>,
    /// The local relay server's policy (`"kask.nostr.relay"`).
    #[serde(default)]
    pub relay: Option<KaskNostrRelaySettingsContent>,
    /// The local Blossom media sidecar's policy (`"kask.nostr.blossom"`).
    #[serde(default)]
    pub blossom: Option<KaskNostrBlossomSettingsContent>,
    /// Git-on-Nostr (NIP-34) configuration (`"kask.nostr.git"`).
    #[serde(default)]
    pub git: Option<KaskNostrGitSettingsContent>,
}

/// Listening-post registry (`"kask.listening_posts"`).
///
/// Public policy only. Each post names an operator-authorized source, its
/// domain and trust scope, a rotation policy, and an auth reference. Secret
/// values never appear here: `auth.credential_ref` is a
/// `kask://credentials/...` pointer into the OS keychain.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskListeningPostsSettingsContent {
    /// Schema version. Absent: 1.
    #[serde(default)]
    pub version: Option<u32>,
    /// Operator-authorized sources. Empty: no listening posts.
    #[serde(default)]
    pub posts: Vec<KaskListeningPostContent>,
}

/// One listening post in `kask.listening_posts`.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskListeningPostContent {
    /// Stable slug, unique within the registry.
    pub id: String,
    /// Human-readable name.
    pub label: String,
    /// Source kind.
    #[serde(default)]
    pub kind: KaskListeningPostKind,
    /// Subject area the source is trusted for.
    #[serde(default)]
    pub domain: String,
    /// Scoped trust decision.
    #[serde(default)]
    pub trust_scope: KaskListeningTrustScopeContent,
    /// Whether rotation may select this post.
    #[serde(default)]
    pub enabled: bool,
    /// Rotation policy.
    #[serde(default)]
    pub rotation: KaskListeningRotationContent,
    /// Auth reference. Never a secret value.
    #[serde(default)]
    pub auth: KaskListeningAuthContent,
    /// Source-specific non-secret configuration.
    #[serde(default)]
    pub config: KaskListeningPostConfigContent,
}

/// Source kind for a listening post.
#[derive(
    Debug, PartialEq, Eq, Default, Clone, Copy, Serialize, Deserialize, JsonSchema, MergeFrom,
)]
#[serde(rename_all = "snake_case")]
pub enum KaskListeningPostKind {
    #[default]
    NostrFollowSet,
    NostrAuthor,
    NostrWot,
    SubstackRss,
    NewsletterEmail,
    Rss,
    Web,
    OfflineChat,
}

/// Scoped trust decision for a listening post.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskListeningTrustScopeContent {
    /// Topics within the domain.
    #[serde(default)]
    pub topics: Vec<String>,
    /// `discovery` (leads only), `evidence` (citable with provenance), or
    /// `authoritative` (primary within the domain, still not truth).
    #[serde(default)]
    pub level: KaskListeningTrustLevel,
    /// Optional operator note.
    #[serde(default)]
    pub note: Option<String>,
}

/// Trust level for a listening post.
#[derive(
    Debug, PartialEq, Eq, Default, Clone, Copy, Serialize, Deserialize, JsonSchema, MergeFrom,
)]
#[serde(rename_all = "snake_case")]
pub enum KaskListeningTrustLevel {
    Discovery,
    #[default]
    Evidence,
    Authoritative,
}

/// Rotation policy for a listening post.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskListeningRotationContent {
    /// `manual`, `hourly`, `daily`, or `weekly`.
    #[serde(default)]
    pub cadence: KaskListeningCadence,
    /// Relative selection weight in [0,1].
    #[serde(default)]
    pub weight: f64,
}

/// Rotation cadence for a listening post.
#[derive(
    Debug, PartialEq, Eq, Default, Clone, Copy, Serialize, Deserialize, JsonSchema, MergeFrom,
)]
#[serde(rename_all = "snake_case")]
pub enum KaskListeningCadence {
    #[default]
    Manual,
    Hourly,
    Daily,
    Weekly,
}

/// Auth reference for a listening post. Never a secret value.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskListeningAuthContent {
    /// `none`, `keychain`, `mailbox_oauth`, or `nostr_signer`.
    #[serde(default)]
    pub mode: KaskListeningAuthMode,
    /// `kask://credentials/...` pointer into the OS keychain.
    #[serde(default)]
    pub credential_ref: Option<String>,
}

/// Auth mode for a listening post.
#[derive(
    Debug, PartialEq, Eq, Default, Clone, Copy, Serialize, Deserialize, JsonSchema, MergeFrom,
)]
#[serde(rename_all = "snake_case")]
pub enum KaskListeningAuthMode {
    #[default]
    None,
    Keychain,
    MailboxOauth,
    NostrSigner,
}

/// Source-specific non-secret configuration for a listening post.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskListeningPostConfigContent {
    /// Nostr follow-set population (`operator_follows` or an explicit list id).
    #[serde(default)]
    pub population: Option<String>,
    /// Relays for Nostr sources.
    #[serde(default)]
    pub relays: Vec<String>,
    /// Collection window for Nostr sources.
    #[serde(default)]
    pub window_hours: Option<u32>,
    /// RSS/Atom feed URL.
    #[serde(default)]
    pub feed_url: Option<String>,
    /// Publication URL for a Substack RSS source.
    #[serde(default)]
    pub publication_url: Option<String>,
    /// Brainstorm API base URL.
    #[serde(default)]
    pub api_base: Option<String>,
    /// Brainstorm scores relay.
    #[serde(default)]
    pub scores_relay: Option<String>,
    /// Brainstorm observer (`house` or the local npub).
    #[serde(default)]
    pub observer: Option<String>,
    /// Brainstorm perspective label.
    #[serde(default)]
    pub perspective: Option<String>,
    /// Mailbox provider for newsletter email.
    #[serde(default)]
    pub provider: Option<String>,
    /// Mailbox label for newsletter email.
    #[serde(default)]
    pub label: Option<String>,
    /// Trusted sender addresses for newsletter email.
    #[serde(default)]
    pub senders: Vec<String>,
    /// Generic web source URL.
    #[serde(default)]
    pub url: Option<String>,
    /// Offline source profile name.
    #[serde(default)]
    pub profile: Option<String>,
}

/// Visibility mode for a Git-on-Nostr (NIP-34) repository connection.
#[derive(
    Debug, PartialEq, Eq, Default, Clone, Copy, Serialize, Deserialize, JsonSchema, MergeFrom,
)]
#[serde(rename_all = "snake_case")]
pub enum NostrGitVisibilityContent {
    /// Publish NIP-34 events strictly to local/private relays; refuse public broadcast.
    #[default]
    Private,
    /// Publish NIP-34 events to configured public Git relays (and archive locally).
    Public,
}

/// Default backing Git object host for new Git-on-Nostr connections.
#[derive(
    Debug, PartialEq, Eq, Default, Clone, Copy, Serialize, Deserialize, JsonSchema, MergeFrom,
)]
#[serde(rename_all = "snake_case")]
pub enum NostrGitBackingHostContent {
    #[default]
    Github,
    Gitlab,
    Custom,
}

/// Git-on-Nostr (NIP-34) settings (`"kask.nostr.git"`).
///
/// Public policy only — zero secrets. Signing always runs in the editor
/// process through `kask_bridge::nostr_signing`.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskNostrGitSettingsContent {
    /// Default visibility for new Git-on-Nostr connections (`"private"` by default).
    #[serde(default)]
    pub default_visibility: Option<NostrGitVisibilityContent>,
    /// Default backing Git object store (`"github"` by default).
    #[serde(default)]
    pub default_backing_host: Option<NostrGitBackingHostContent>,
    /// Public `wss://` relays used when publishing Public NIP-34 events.
    #[serde(default)]
    pub public_relays: Option<Vec<String>>,
    /// Private relays used for Private NIP-34 connections (in addition to the local loopback relay).
    #[serde(default)]
    pub private_relays: Option<Vec<String>>,
    /// Offer/publish `kind: 30618` repository state updates on push (`false` by default).
    #[serde(default)]
    pub announce_state_on_push: Option<bool>,
    /// GitLab base URL for the `gitlab` backing host (`https://gitlab.com` by default).
    #[serde(default)]
    pub gitlab_url: Option<String>,
    /// Optional GitHub organization or GitLab group for new repositories.
    #[serde(default)]
    pub hosting_namespace: Option<String>,
    /// Custom backing host: base clone URL (HTTPS, SSH, or file).
    #[serde(default)]
    pub custom_clone_base_url: Option<String>,
    /// Custom backing host: optional distinct push URL base.
    #[serde(default)]
    pub custom_push_base_url: Option<String>,
    /// Custom backing host: optional `user@host` used to create bare repositories over SSH.
    #[serde(default)]
    pub custom_ssh_target: Option<String>,
    /// Custom backing host: absolute repository root on the SSH host or local filesystem.
    #[serde(default)]
    pub custom_repo_root: Option<String>,
}

/// Bitcoin/Lightning network for `kask.wallet.network` (D110).
#[derive(
    Debug, PartialEq, Eq, Default, Clone, Copy, Serialize, Deserialize, JsonSchema, MergeFrom,
)]
#[serde(rename_all = "snake_case")]
pub enum WalletNetworkContent {
    #[default]
    Regtest,
    Signet,
    Mainnet,
}

/// Cashu + Lightning wallet policy (`"kask.wallet"`, D110).
///
/// Public policy only — zero secrets. Mnemonic seed, SQLCipher DB passphrase,
/// and NWC connection URI live exclusively in dedicated OS keychain slots in
/// `kask_bridge::credentials`.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskWalletSettingsContent {
    /// Target network: `"regtest"` (default), `"signet"`, or `"mainnet"`.
    #[serde(default)]
    pub network: Option<WalletNetworkContent>,
    /// Explicit opt-in required before mainnet payments are admitted. Default: `false`.
    #[serde(default)]
    pub mainnet_enabled: Option<bool>,
    /// Hard per-transaction cap in satoshis (enforced in editor). Default: `10_000`.
    #[serde(default)]
    pub per_tx_cap_sats: Option<u64>,
    /// Hard rolling 24-hour spend cap in satoshis (enforced in editor). Default: `50_000`.
    #[serde(default)]
    pub daily_cap_sats: Option<u64>,
    /// Hard maximum fee cap in satoshis (enforced in editor). Default: `100`.
    #[serde(default)]
    pub max_fee_sats: Option<u64>,
    /// Operator-allowlisted Cashu mint URLs (`https://` only on mainnet/signet).
    #[serde(default)]
    pub allowed_mints: Option<Vec<String>>,
    /// Default Cashu mint URL (must be in `allowed_mints`).
    #[serde(default)]
    pub default_mint: Option<String>,
    /// Optional NWC display label (public metadata only — never the secret URI).
    #[serde(default)]
    pub nwc_label: Option<String>,
}

/// Policy for the local Blossom media sidecar (`"kask.nostr.blossom"`).
///
/// Reuses `kask.nostr.relay.allowed_authors` as its upload/delete allowlist.
/// The operator sets this; no agent tool can change it.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskNostrBlossomSettingsContent {
    /// Loopback port the Blossom sidecar listens on. Absent or 0 picks a free
    /// port at each start.
    pub port: Option<u16>,
    /// Maximum total bytes stored in the local Blossom blob directory. Absent
    /// defaults to 10 GiB; 0 means unlimited.
    pub max_bytes: Option<u64>,
    /// Optional public `https://` base URL when the sidecar is fronted by a
    /// reverse proxy / Tailscale Funnel. Empty or absent: loopback only.
    pub public_base_url: Option<String>,
}

/// Policy for the local Nostr relay MCP server (`"kask.nostr.relay"`).
///
/// The operator sets this; no agent tool can change it. The relay server
/// validates each value at startup and reports any it could not use in
/// `nostr_relay_status`.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskNostrRelaySettingsContent {
    /// Loopback port the relay listens on. Absent or 0 picks a free port at
    /// each start; set a port to give other Nostr apps a stable address.
    pub port: Option<u16>,
    /// Authors whose events the relay archives, as npubs or 64-character
    /// hex public keys. Empty or absent: the relay admits nothing.
    #[serde(default)]
    pub allowed_authors: Option<Vec<String>>,
    /// Public relays the relay's sync reads from. Each must be `wss://`
    /// with a public host. Empty or absent: sync has nothing to ask.
    #[serde(default)]
    pub sync_relays: Option<Vec<String>>,
    /// Require structural funding proof for WoN Commits. Default false:
    /// the relay stays generic.
    #[serde(default)]
    pub won_require_funding_proof: Option<bool>,
    /// Maximum admitted WoN Escalations per author. 0 or absent: unlimited.
    #[serde(default)]
    pub won_escalation_limit_per_author: Option<u64>,
    /// Days to keep the relay's separate Following cache, and the look-back
    /// window for followed accounts (`kask.nostr.relay.cache_days`, default
    /// 30). 0 disables age eviction.
    #[serde(default)]
    pub cache_days: Option<u32>,
}

/// Per-turn instrument-affordance injection (D94, spec B). Surfaces the
/// task-matched skill candidates and the exact instrument handles in a
/// bounded block at the request tail — converting skill discovery from
/// recall into perception (the measured failure: 100% activation when the
/// operator names a skill, 0/3 primary-contract discovery otherwise).
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskAffordanceSettingsContent {
    /// Inject the per-turn affordance block. Default `false`: the operator
    /// enables it after reading the native-first-rate baseline (the affordance
    /// study record was removed 2026-10-30 — git history retains it), keeping
    /// the pre/post comparison clean. Flips apply to the next turn
    /// without a restart (read per turn at the call site).
    pub enabled: Option<bool>,
}

/// Kask-wide general configuration for inference admission, deadlines, and
/// local circuit-breaker resilience.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskGeneralSettingsContent {
    /// Maximum concurrent cloud inference provider calls across the whole
    /// process — skills, corpus OCR, MCP tool calls, any consumer of the
    /// global concurrency service. Default 96. Providers throttle at
    /// different levels; OpenRouter scales to this ceiling.
    pub max_concurrency: Option<u32>,

    /// Wall-clock timeout for a single inference call. 0 disables (legacy
    /// behavior). Default 300 (5 minutes).
    pub inference_timeout_secs: Option<u64>,

    /// Consecutive transient failures required to open the inference circuit.
    /// Default 3.
    pub inference_circuit_failure_threshold: Option<u32>,

    /// Seconds an open inference circuit rejects work before one half-open
    /// recovery probe is admitted. Default 30.
    pub inference_circuit_open_secs: Option<u64>,
}

#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskMcpSettingsContent {
    /// Parent-owned tool grants by child server ID. Missing entries deny delegated tools.
    pub delegated_tools: Option<HashMap<String, Vec<String>>>,
    pub load_default: Option<bool>,
    #[serde(default)]
    pub overrides: HashMap<String, bool>,
}

#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskCuratorSettingsContent {
    pub always_on: Option<bool>,
    pub algedonic_threshold: Option<f64>,
    /// How the user works with the Curator (the user–Curator dyad level).
    /// Set only by the user. Default: `collaboration` (Level 2).
    pub interaction_mode: Option<CuratorInteractionMode>,
}

/// The level the user–Curator dyad works at, chosen by the user
/// (`kask/docs/architecture/functional-interaction-spec.md` §9). Level 4 (trust, protected
/// expectations, mutual delegation) is a future release and has no variant.
#[derive(
    Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema, MergeFrom, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum CuratorInteractionMode {
    /// Level 1 — the user is controller and regulator; the Curator proposes.
    Control,
    /// Level 2 — the user and the Curator collaborate toward shared
    /// understanding and shared solutions.
    #[default]
    Collaboration,
    /// Level 3 — collaboration plus bidirectional learning: the user and the
    /// Curator challenge and learn from each other.
    LearningCollaboration,
}

#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskMemorySettingsContent {
    pub consolidation_cadence_secs: Option<u64>,
    pub confidence_floor: Option<f64>,
    pub recall_limit: Option<u32>,
    pub recall_min_confidence: Option<f64>,
    pub auto_inject: Option<bool>,
    /// Opt in to injecting selected federated sources into curator chat.
    pub federated_auto_inject: Option<bool>,
    /// IDs selected from the curator federated sources manifest.
    pub federated_source_ids: Option<Vec<String>>,
    /// Memory life S in days (Wozniak-Gorzelanczyk 1995 forgetting curve:
    /// R(t) = exp(-t/S)). After S days without recall, confidence decays to
    /// exp(-1) ≈ 36.8%; the half-life is S·ln(2). Recalling a memory resets
    /// its decay clock. Overridden by the `HKASK_MEMORY_LIFE_DAYS` env var.
    pub memory_life_days: Option<f64>,
    /// ALWAYS-mode distillation cadence in seconds (0 = disabled). The
    /// curator server's background pass distills finished threads into
    /// candidate lesson h_mems on this cadence.
    pub distillation_cadence_secs: Option<u64>,
    /// A thread counts as finished when its newest turn is at least this
    /// many seconds old — the distillation pass skips younger threads.
    pub distillation_idle_secs: Option<u64>,
    /// Distillation-gated forgetting age in days (0 = disabled). The
    /// curator server's background pass forgets (expires) the
    /// shared-copy turns of threads whose distillation watermark is
    /// older than this — the goldfish principle's automatic leg.
    pub forgetting_days: Option<u64>,
    /// Exclude the Curator's own prior turns from the context recall injected
    /// into Curator prompts. Attenuates the self-observation loop (the Curator
    /// reading its own output as ambient evidence). Default: false (off) —
    /// opt in after evaluating the recall-quality tradeoff.
    pub recall_exclude_curator_authored: Option<bool>,
}

#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskCondenserSettingsContent {
    pub profile: Option<String>,
    pub auto_compress_tool_results: Option<bool>,
}

#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskResearchSettingsContent {
    /// Research database path (feed substrate + research-run ledger). When
    /// empty, the server resolves a default path under the hKask data
    /// directory.
    pub research_db: Option<String>,
}

#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskExperimentationSettingsContent {
    /// Evaluator-reliability rule settings.
    #[serde(default)]
    pub reliability: Option<KaskReliabilitySettingsContent>,
}

#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskReliabilitySettingsContent {
    /// Baseline pass rate at or above which headroom is flagged as at risk.
    /// Ratified default 0.75 (operator, 2026-12-08); must be in [0,1).
    pub no_headroom_baseline_pass_rate: Option<f64>,
    /// Minimum `max_runs` per registered variant before the budget is flagged.
    /// Provisional default 2; must be positive.
    pub budget_runs_per_variant: Option<u64>,
}

#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskCorpusSettingsContent {
    pub embedding_dim: Option<u32>,
    pub embedding_model: Option<String>,
    pub template_root: Option<String>,
}

#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskScenariosSettingsContent {}

/// Media MCP server configuration (the `"kask.media"` section in settings.json).
///
/// Provider-prefixed transcription and vision model overrides. Absent fields
/// use settings-layer defaults; an explicitly empty value disables that
/// pipeline with a visible configuration error, never a server-side fallback.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskMediaSettingsContent {
    pub stt_model: Option<String>,
    /// Additional STT models for the bounded transcription cross-check
    /// (transcript-reel Phase 1b) — addressed per call via the transcribe
    /// tools' `model` override and listed by `model_list`. Absent uses the
    /// settings-layer default fleet; an explicitly empty list disables the
    /// cross-check fleet.
    pub cross_check_stt_models: Option<Vec<String>>,
    pub vision_model: Option<String>,
    pub sound_annotation_model: Option<String>,
    /// Additional operator-authorized local directories that `hkask-mcp-media`
    /// may read/organize in place (read-only; destructive deletes remain
    /// confined to the project root and `~/Documents/zk-data/media-mcp/`).
    /// Empty by default (fail-closed to standard D28 roots).
    pub allowed_gallery_roots: Option<Vec<String>>,
    /// Maximum stream height for platform video playback in the media and
    /// Nostr panels (`kask.media.stream_max_height`, default 720). The
    /// panels pass it to the widget's yt-dlp format selector.
    #[serde(default)]
    pub stream_max_height: Option<u32>,
    /// Days to keep the media server's reading-image cache
    /// (`kask.media.cache_days`, default 30). `0` disables age eviction.
    #[serde(default)]
    pub cache_days: Option<u32>,
}

/// Default classifier model (provider-prefixed) when
/// `kask.models.classifier_model` is absent. It must be a non-thinking model
/// or one that can disable thinking: classification and compaction need
/// output tokens, not reasoning tokens.
pub const DEFAULT_CLASSIFIER_MODEL: &str = "OpenRouter/z-ai/glm-5.2";

/// Kask-wide model configuration (the `"kask.models"` section in settings.json).
///
/// These fields let the user override the kask defaults for the primary
/// inference model, the embedding model used by the corpus/memory subsystems,
/// and the classifier model used for guard/regulation classification tasks.
/// All are provider-prefixed strings (e.g. `"openrouter/z-ai/glm-5.2"`).
/// Defaults are resolved by KaskModelsSettings; QA generation and verification
/// have no default models.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskModelsSettingsContent {
    /// Default inference model for kask subsystems (provider-prefixed).
    /// When set, overrides the kask default for the Curator, skill execution,
    /// and kask panel inference.
    pub default_model: Option<String>,
    /// Embedding model for corpus indexing and memory semantic recall
    /// (provider-prefixed). When empty, falls back to the corpus MCP server's
    /// `embedding_model` setting, then to the kask default.
    pub embedding_model: Option<String>,
    /// Classifier model for guard/regulation classification tasks and
    /// context compaction (provider-prefixed). When empty, falls back to
    /// the kask default.
    pub classifier_model: Option<String>,
    /// Dedicated QA generator (provider-prefixed). Empty means unconfigured;
    /// never falls back to the active chat model.
    pub qa_generation_model: Option<String>,
    /// OCR vision model for scanned document OCR (provider-prefixed).
    /// When empty, falls back to the kask default (`RunPod/kask-ocr`,
    /// `hkask_inference::model_constants::DEFAULT_OCR_MODEL`).
    pub ocr_model: Option<String>,
    /// Rerank model for the research server's deep-search rerank stage
    /// (provider-prefixed). When empty, falls back to the kask default
    /// (`OpenRouter/qwen/qwen3-reranker-8b`).
    pub rerank_model: Option<String>,
    /// Decision model for bounded structured judgments (provider-prefixed;
    /// served over the provider's Decisions API — e.g.
    /// `OpenRouter/typesafe/jev-1.14`, NOT a chat endpoint). When empty,
    /// decision routes refuse rather than serve the chat model.
    pub decision_model: Option<String>,
    /// Local models that use the D107 compact harness regardless of their
    /// context window, as provider-qualified ids (e.g.
    /// `"ollama/qwen3.8:latest"`). Empty by default; cloud models are never
    /// affected. This is a harness-selection override, not a context-window
    /// override — the model's configured `num_ctx` is unchanged.
    pub compact_profile_models: Option<Vec<String>>,
}

/// Private-thread policy (the `"kask.private_inference"` section in
/// settings.json).
///
/// Private inference is served by the local Ollama or llama.cpp install
/// through Zed's built-in providers; this section carries only what a
/// privacy-marked thread still needs from kask: the tool perimeter and
/// the local models that embed, tag and rerank private memory. The set of
/// providers a private thread may run is fixed
/// ([`PRIVATE_THREAD_LOCAL_PROVIDERS`]) and has no key here — the
/// retired `provider_id`, `host`, `port` and `local_provider_ids` keys
/// are ignored if an older settings file still carries them.
#[derive(Debug, PartialEq, Default, Clone, Serialize, Deserialize, JsonSchema, MergeFrom)]
pub struct KaskPrivateInferenceSettingsContent {
    /// zed-kask: D100 (operator ruling 2026-11-05) — MCP servers whose
    /// tool surface is DISABLED on privacy-marked threads: their
    /// assisting inference cannot run locally, so the tool itself is
    /// refused rather than let it route private content to cloud models
    /// (the named default: the media server — its vision/STT/OCR passes
    /// rely on cloud inference with no local path). Absent uses the
    /// settings-layer default.
    #[serde(default)]
    pub private_thread_disabled_servers: Option<Vec<String>>,
    /// zed-kask: D100 item 3 (operator 2026-11-05) — the private leg's
    /// LOCAL embedding model (provider-qualified for the local ollama
    /// provider, e.g. `"ollama/qwen3-embedding:0.6b"`). Private-store
    /// chunks at ingest and private-context recall queries embed through
    /// the local port bound to this model ONLY — the configured cloud
    /// embedder never sees private content. Absent uses the
    /// settings-layer default; an EXPLICITLY EMPTY string is the
    /// operator's opt-out (private content stays keyword-only, surfaced).
    #[serde(default)]
    pub embedding_model: Option<String>,
    /// zed-kask: D100 classifier lift (operator ruling 2026-11-06) — the
    /// private leg's LOCAL classifier model (provider-qualified for a
    /// local provider, e.g. `"ollama/qwen3.5:4b"`). Private-turn chunk
    /// tagging runs through this model only; the configured cloud
    /// classifier never sees private content. Absent uses the
    /// settings-layer default; an EXPLICITLY EMPTY string is the
    /// operator's opt-out (structural tags only, surfaced).
    #[serde(default)]
    pub classifier_model: Option<String>,
    /// zed-kask: D100 §8.1 routed shape (operator ruling 2026-11-06) — the
    /// private leg's LOCAL rerank model (provider-qualified for a local
    /// provider, e.g. `"ollama/qwen3-reranker-4b:latest"`).
    /// Private-provenance deep-search rerank runs through this model only,
    /// served by the local ollama instance's judge protocol; the configured
    /// cloud reranker never sees private content. Absent uses the
    /// settings-layer default; an EXPLICITLY EMPTY string is the
    /// operator's opt-out (the surfaced heuristic skip).
    #[serde(default)]
    pub rerank_model: Option<String>,
}

/// zed-kask: D100 (operator ruling 2026-11-11) — the providers whose
/// models a privacy-marked thread may run: Zed's built-in Ollama and
/// llama.cpp providers, by their registered provider ids. Fixed: no
/// setting adds to it, so a thread cannot be widened to a cloud provider
/// by configuration. Both providers' server URLs are user-editable in
/// Zed's own provider settings; "local" holds only while those point at
/// this machine.
pub const PRIVATE_THREAD_LOCAL_PROVIDERS: &[&str] = &["ollama", "llama.cpp"];

/// The Ollama provider id — the one member of
/// [`PRIVATE_THREAD_LOCAL_PROVIDERS`] that can also list cloud-proxied
/// models.
const OLLAMA_PROVIDER_ID: &str = "ollama";

/// zed-kask: D100 — may a privacy-marked thread run this model? True iff
/// the provider is in [`PRIVATE_THREAD_LOCAL_PROVIDERS`] and, for Ollama,
/// the model is not a cloud-proxied entry
/// ([`is_ollama_cloud_model_name`]). The one admission home: the
/// thread's storage and request gates and the agent panel's model list
/// all resolve through it.
pub fn is_private_thread_local_model(provider_id: &str, model_name: &str) -> bool {
    PRIVATE_THREAD_LOCAL_PROVIDERS.contains(&provider_id)
        && !(provider_id == OLLAMA_PROVIDER_ID && is_ollama_cloud_model_name(model_name))
}

/// Minimum parameter count (in billions) for auto-discovered local models to
/// advertise tool-calling by default. Sub-3B local models (such as
/// `qwen3:1.7b`, `qwen3:0.6b`, `llama3.2:1b`) emit malformed or unsolicited
/// tool calls on conversational prompts even when their chat template carries
/// a `.Tools` block. Users can still opt a specific model in via
/// `available_models` (`supports_tools: true`).
pub const MIN_LOCAL_TOOL_MODEL_BILLIONS: f64 = 3.0;

/// True when a local provider's configured `api_url` resolves to this machine
/// (empty default or loopback `http`/`https` host with no userinfo). Used by
/// both context-window capping and private-thread dispatch so a remote
/// `ollama.api_url` or `llama.cpp.api_url` cannot carry private-thread traffic
/// off-machine.
pub fn is_local_provider_api_url(api_url: &str) -> bool {
    if api_url.is_empty() {
        return true;
    }
    let Some((scheme, rest)) = api_url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.chars().any(char::is_whitespace)
    {
        return false;
    }
    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((ipv6_str, remainder)) = bracketed.split_once(']') else {
            return false;
        };
        if !remainder.is_empty() {
            let Some(port) = remainder.strip_prefix(':') else {
                return false;
            };
            if port.parse::<u16>().is_err() {
                return false;
            }
        }
        return ipv6_str
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|addr| addr.is_loopback() || addr.is_unspecified());
    }
    let host = match authority.rsplit_once(':') {
        Some((host_part, port_part)) => {
            if host_part.contains(':') || port_part.parse::<u16>().is_err() {
                return false;
            }
            host_part
        }
        None => authority,
    };
    if host.is_empty() {
        return false;
    }
    if let Ok(ipv4) = host.parse::<std::net::Ipv4Addr>() {
        return ipv4.is_loopback() || ipv4.is_unspecified();
    }
    let domain = host.to_ascii_lowercase();
    (domain == "localhost" || (domain.ends_with(".localhost") && !domain.starts_with('.')))
        && domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

fn parse_size_token_billions(token: &str) -> Option<f64> {
    let trimmed = token.trim();
    let last = trimmed.chars().last()?;
    let multiplier = match last {
        'b' | 'B' => 1.0,
        'm' | 'M' => 0.001,
        _ => return None,
    };
    let number_part = &trimmed[..trimmed.len() - last.len_utf8()];
    if number_part.is_empty() || !number_part.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let value = number_part.parse::<f64>().ok()?;
    (value.is_finite() && value > 0.0).then_some(value * multiplier)
}

/// True when a local model's reported `parameter_size` (e.g. `"1.7B"`,
/// `"500M"`) or tag name (e.g. `"qwen3:1.7b"`, `"llama3.2:1b"`) places it
/// strictly below [`MIN_LOCAL_TOOL_MODEL_BILLIONS`]. For MoE model names
/// carrying both total and active counts (e.g. `"16b-a2.4b"`), the largest
/// size token in the name governs so total model capacity is respected.
///
/// D107-2: llama.cpp aliases commonly carry a file suffix
/// (`qwen3-1.7b.gguf`). The suffix is stripped before tokenizing so the
/// size token is the final `:`/`-`/`_`/`/` segment; without this, the
/// `1.7b.gguf` token fails to parse and a sub-3B model keeps tool access.
pub fn is_unsupported_small_local_tool_model(
    model_name: &str,
    parameter_size: Option<&str>,
) -> bool {
    if let Some(size_billions) = parameter_size.and_then(parse_size_token_billions) {
        return size_billions < MIN_LOCAL_TOOL_MODEL_BILLIONS;
    }
    let trimmed = model_name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let stem = [".gguf", ".ggml", ".bin"]
        .iter()
        .find_map(|suffix| lower.strip_suffix(suffix).map(|s| &trimmed[..s.len()]))
        .unwrap_or(trimmed);
    let max_tag_billions = stem
        .split([':', '-', '_', '/'])
        .filter_map(parse_size_token_billions)
        .fold(None::<f64>, |acc, val| {
            Some(acc.map_or(val, |prev| prev.max(val)))
        });
    max_tag_billions.is_some_and(|b| b < MIN_LOCAL_TOOL_MODEL_BILLIONS)
}

/// zed-kask: D100/F1 (2026-11-08) — true when a provider model name
/// carries ollama's cloud namespace token as its final `:`/`-`
/// segment. Ollama >= 0.40 lists cloud-proxied entries
/// (`remote_host: "https://ollama.com"` in `/api/tags`) under names
/// like `glm-5.3:cloud` and `qwen3.5:397b-cloud`; locally served
/// entries never end in a `cloud` token (both forms verified live
/// against ollama 0.40.12, 2026-11-08). The registry's model type
/// carries only provider and id — the structured `remote_host` field
/// never reaches the policy layers — so the naming convention is the
/// one model-level signal available at every admission or projection
/// site, and dispatch addresses cloud models by the same name, so no
/// route to them bypasses the check. Fail-closed in the cloud
/// direction: the token matches case-insensitively, and a name
/// carrying it refuses the model; a name without it keeps the
/// provider-level admission unchanged.
pub fn is_ollama_cloud_model_name(model_name: &str) -> bool {
    model_name
        .rsplit([':', '-'])
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case("cloud"))
}

/// zed-kask: D100 — the default set of MCP servers disabled on
/// privacy-marked threads (operator ruling 2026-11-05): the media server —
/// its analysis passes (vision, STT, OCR) rely on cloud inference in ways
/// that cannot run locally, so a private thread refuses the tool surface
/// rather than leak content to cloud models. **The corpus server joins the
/// set (operator ruling 2026-11-06, the tool-query-embed design §8.2's
/// ruling — shape 2, the perimeter):** the corpus server's
/// assisting-inference legs (`corpus_embed`, `corpus_tag_chunks`, the OCR
/// vision leg) cannot run locally either, so the same posture applies —
/// private threads refuse the corpus tool surface (the PI can still
/// override the set via `private_thread_disabled_servers`). **The Nostr
/// relay server joins the set (operator ruling 2026-11-12):** its sync tool
/// contacts public relays, and a private thread shares nothing with a
/// public network. **The Nostr client server joins the set (operator ruling
/// 2026-11-11: "nostr is not enabled or is disabled on private threads -
/// you shouldn't be sharing private threads on a public network"):** the
/// whole server, so every tool it has or gains is refused there. **The
/// research server joins the set (D9-1):** its deep-search rerank and
/// embedding legs route through configured cloud providers, so a private
/// thread refuses the whole server rather than leak query content. This
/// list is the single home: the runtime fallback and the settings UI both
/// resolve it, so an explicit write of the displayed default preserves the
/// perimeter.
pub const DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS: &[&str] = &[
    "media",
    "corpus",
    "research",
    "nostr-relay",
    "nostr-client",
    "git-nostr",
    "nostr-blossom",
    "wallet",
];

impl KaskPrivateInferenceSettingsContent {
    /// zed-kask: D100 — resolve the MCP server set disabled on privacy-
    /// marked threads (default:
    /// [`DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS`]). Trimmed, empties
    /// and duplicates dropped; the one resolution home.
    pub fn resolved_private_thread_disabled_servers(&self) -> Vec<String> {
        let servers = self
            .private_thread_disabled_servers
            .clone()
            .unwrap_or_else(|| {
                DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS
                    .iter()
                    .map(|id| id.to_string())
                    .collect()
            });
        let mut out: Vec<String> = Vec::new();
        for raw in servers {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !out.iter().any(|s| s == trimmed) {
                out.push(trimmed.to_string());
            }
        }
        out
    }
}

#[cfg(test)]
mod private_inference_local_set_tests {
    use super::*;

    /// The admission decision table: Zed's built-in Ollama and llama.cpp
    /// providers serve a private thread; every other provider is refused,
    /// including the retired kask `private-local` provider and other
    /// OpenAI-compatible entries; an Ollama cloud-proxied model is
    /// refused while a local Ollama model is admitted. The cloud-name
    /// convention is Ollama's, so it does not refuse a llama.cpp model.
    #[test]
    fn only_local_ollama_and_llama_cpp_models_serve_a_private_thread() {
        assert!(is_private_thread_local_model("ollama", "qwen3.5:4b"));
        assert!(is_private_thread_local_model("llama.cpp", "qwen36-35b-a3b"));
        assert!(is_private_thread_local_model("llama.cpp", "notes-cloud"));

        assert!(!is_private_thread_local_model("ollama", "glm-5.3:cloud"));
        assert!(!is_private_thread_local_model(
            "ollama",
            "qwen3.5:397b-cloud"
        ));

        for provider in [
            "private-local",
            "openrouter",
            "anthropic",
            "openai",
            "lmstudio",
            "DeepInfra",
            "Ollama",
            "llama_cpp",
            "",
        ] {
            assert!(
                !is_private_thread_local_model(provider, "some-model"),
                "{provider:?} is not a private-thread provider"
            );
        }
    }

    /// No setting widens the set: an older settings file's retired keys
    /// (`provider_id`, `host`, `port`, `local_provider_ids`) still parse —
    /// the file is not rejected — and are dropped, so a provider named
    /// there gains nothing.
    #[test]
    fn retired_keys_parse_and_cannot_widen_the_set() {
        let parsed: KaskPrivateInferenceSettingsContent = serde_json::from_str(
            r#"{
                "provider_id": "private-local",
                "host": "127.0.0.1",
                "port": 8010,
                "local_provider_ids": ["openrouter"],
                "embedding_model": "ollama/qwen3-embedding:0.6b"
            }"#,
        )
        .expect("an older settings section still parses");
        assert_eq!(
            parsed,
            KaskPrivateInferenceSettingsContent {
                embedding_model: Some("ollama/qwen3-embedding:0.6b".to_string()),
                ..Default::default()
            },
            "the retired keys are dropped; the surviving key is kept"
        );
        assert!(!is_private_thread_local_model("openrouter", "some-model"));
        assert!(!is_private_thread_local_model("private-local", "flint"));
    }

    /// F1 (2026-11-08): the cloud-name classifier's decision table — the
    /// live-observed ollama 0.40.12 cloud forms (colon and hyphen tags,
    /// case-insensitive) classify as cloud; local model names classify as
    /// local.
    #[test]
    fn is_ollama_cloud_model_name_classifies_the_live_forms() {
        for name in [
            "glm-5.3:cloud",
            "qwen3.5:397b-cloud",
            "gemma4:31b-cloud",
            "GLM-5.3:CLOUD",
        ] {
            assert!(is_ollama_cloud_model_name(name), "{name} is a cloud entry");
        }
        for name in [
            "qwen3.5:4b",
            "ornith:9b",
            "bonsai-27b:latest",
            "qwen3-reranker-4b:latest",
            "flint",
            "qwen36-35b-a3b",
            "qwen35-0.8b-edited",
            "qwen3-8-flash-next",
            "muse-glimmer-30b",
            "",
        ] {
            assert!(!is_ollama_cloud_model_name(name), "{name} is a local entry");
        }
    }

    #[test]
    fn local_provider_api_url_admits_loopback_and_refuses_remote_or_userinfo() {
        for local in [
            "",
            "http://localhost:11434",
            "https://LOCALHOST:8080",
            "http://127.0.0.1:11434",
            "http://127.0.0.2:8080/",
            "http://[::1]:11434",
            "http://0.0.0.0:11434",
            "http://ollama.localhost:11434",
        ] {
            assert!(is_local_provider_api_url(local), "{local:?} must be local");
        }
        for remote in [
            "https://ollama.com",
            "http://192.168.1.20:11434",
            "http://evil.com@localhost:11434",
            "http://localhost.example.com:11434",
            "ftp://localhost:11434",
            "not a url",
        ] {
            assert!(
                !is_local_provider_api_url(remote),
                "{remote:?} must be refused"
            );
        }
    }

    #[test]
    fn sub_3b_local_models_are_classified_as_unsupported_for_default_tools() {
        assert!(is_unsupported_small_local_tool_model(
            "qwen3:1.7b",
            Some("1.7B")
        ));
        assert!(is_unsupported_small_local_tool_model("qwen3:1.7b", None));
        assert!(is_unsupported_small_local_tool_model("qwen3:0.6b", None));
        assert!(is_unsupported_small_local_tool_model(
            "smollm2:latest",
            Some("360M")
        ));
        assert!(is_unsupported_small_local_tool_model(
            "qwen2.5-coder:1.5b",
            None
        ));

        assert!(!is_unsupported_small_local_tool_model(
            "qwen3.5:4b",
            Some("4.3B")
        ));
        assert!(!is_unsupported_small_local_tool_model("qwen3.5:4b", None));
        assert!(!is_unsupported_small_local_tool_model(
            "qwen36-35b-a3b",
            None
        ));
        assert!(!is_unsupported_small_local_tool_model(
            "deepseek-moe-16b-a2.4b",
            None
        ));

        // D107-2: llama.cpp file suffixes must not hide the size token.
        assert!(is_unsupported_small_local_tool_model(
            "qwen3-1.7b.gguf",
            None
        ));
        assert!(is_unsupported_small_local_tool_model(
            "Qwen3-1.7B.GGUF",
            None
        ));
        assert!(is_unsupported_small_local_tool_model(
            "qwen3-1.7b-q4_k_m.gguf",
            None
        ));
        assert!(!is_unsupported_small_local_tool_model(
            "qwen3-4b.gguf",
            None
        ));
    }
}

#[cfg(test)]
mod nostr_settings_tests {
    use super::*;

    /// What an operator might type. Deliberately not a key: this layer stores
    /// the text as written and never decides whether it is a usable `npub`.
    const PLACEHOLDER_NPUB: &str = "npub-as-typed-in-settings";

    /// expect: the public Nostr identity an operator writes under
    /// `"kask": { "nostr": … }` survives a parse and a write.
    /// pre: `npub` and `seed_relays` beside the relay's `relay` section.
    /// post: both values come back unchanged, and the relay section is kept.
    #[test]
    fn nostr_identity_settings_round_trip() {
        let parsed: KaskSettingsContent = serde_json::from_value(serde_json::json!({
            "nostr": {
                "npub": PLACEHOLDER_NPUB,
                "seed_relays": ["wss://relay.example.com", "wss://other.example.com"],
                "relay": { "port": 7447 }
            }
        }))
        .expect("kask.nostr parses");
        let written = serde_json::to_value(&parsed).expect("kask.nostr serializes");
        assert_eq!(written["nostr"]["npub"], PLACEHOLDER_NPUB);
        assert_eq!(
            written["nostr"]["seed_relays"],
            serde_json::json!(["wss://relay.example.com", "wss://other.example.com"])
        );
        assert_eq!(written["nostr"]["relay"]["port"], 7447);
    }

    /// expect: `kask.nostr` holds public data only. A Nostr key cannot be
    /// rotated, so no field of this section may ever hold one; a field added
    /// here fails this test and needs a ruling first. `autopublish` was added
    /// under the operator ruling of 2026-11-13, `blossom_servers` under
    /// 2026-11-17, `use_remote_bunker`/`auto_zap_*` under D110, and `git`
    /// under the operator ruling of 2026-11-28 (NIP-34 Git-on-Nostr).
    /// pre: the section's generated JSON schema.
    /// post: its fields are strictly the ratified public fields.
    #[test]
    fn nostr_section_has_only_ratified_public_fields() {
        let schema = serde_json::to_value(schemars::schema_for!(KaskNostrSettingsContent))
            .expect("schema serializes");
        let mut fields: Vec<&str> = schema["properties"]
            .as_object()
            .expect("the section is an object with properties")
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort_unstable();
        assert_eq!(
            fields,
            [
                "auto_zap_daily_cap_sats",
                "auto_zap_enabled",
                "auto_zap_max_sats",
                "auto_zap_sats",
                "autopublish",
                "blossom",
                "blossom_servers",
                "git",
                "npub",
                "relay",
                "seed_relays",
                "use_remote_bunker",
            ]
        );
    }

    #[test]
    fn nostr_git_settings_round_trip_and_default_private() {
        let parsed: KaskSettingsContent = serde_json::from_value(serde_json::json!({
            "nostr": {
                "git": {
                    "default_visibility": "private",
                    "default_backing_host": "github",
                    "public_relays": ["wss://relay.ngit.dev"],
                    "private_relays": ["wss://private.tailnet.ts.net"],
                    "announce_state_on_push": true
                }
            }
        }))
        .expect("kask.nostr.git parses");
        let git = parsed
            .nostr
            .as_ref()
            .and_then(|n| n.git.as_ref())
            .expect("git section present");
        assert_eq!(
            git.default_visibility,
            Some(NostrGitVisibilityContent::Private)
        );
        assert_eq!(
            git.default_backing_host,
            Some(NostrGitBackingHostContent::Github)
        );
        assert_eq!(git.announce_state_on_push, Some(true));
        assert_eq!(
            NostrGitVisibilityContent::default(),
            NostrGitVisibilityContent::Private
        );
        assert_eq!(
            NostrGitBackingHostContent::default(),
            NostrGitBackingHostContent::Github
        );
    }

    /// expect: a `kask.nostr` section that does not mention autopublish
    /// leaves it unset, so the resolved default (off) applies; a section
    /// that turns it on survives a parse and a write.
    /// pre: one section without the key, one with `"autopublish": true`.
    /// post: `None` for the first; `Some(true)` written back for the second.
    #[test]
    fn nostr_autopublish_is_absent_unless_written_and_round_trips() {
        let absent: KaskNostrSettingsContent =
            serde_json::from_value(serde_json::json!({ "npub": PLACEHOLDER_NPUB }))
                .expect("kask.nostr parses without autopublish");
        assert_eq!(absent.autopublish, None);

        let on: KaskNostrSettingsContent =
            serde_json::from_value(serde_json::json!({ "autopublish": true }))
                .expect("kask.nostr parses with autopublish");
        assert_eq!(on.autopublish, Some(true));
        let written = serde_json::to_value(&on).expect("kask.nostr serializes");
        assert_eq!(written["autopublish"], true);
    }

    #[test]
    fn telemetry_settings_content_defaults_strictly_false() {
        let defaults = TelemetrySettingsContent::default();
        assert_eq!(
            defaults.diagnostics,
            Some(false),
            "S164-F01 / P1: TelemetrySettingsContent::default().diagnostics must never default to true"
        );
        assert_eq!(
            defaults.metrics,
            Some(false),
            "S164-F01 / P1: TelemetrySettingsContent::default().metrics must never default to true"
        );
        assert_eq!(defaults.anthropic_retention, Some(false));
    }

    #[test]
    fn bundled_default_json_disables_edit_predictions_for_zed_kask_config_dir() {
        let raw = include_str!("../../../assets/settings/default.json");
        let parsed: SettingsContent =
            serde_json_lenient::from_str_lenient(raw).expect("assets/settings/default.json parses");
        let globs = parsed
            .project
            .all_languages
            .edit_predictions
            .as_ref()
            .and_then(|ep| ep.disabled_globs.as_ref())
            .expect("default.json defines edit_predictions.disabled_globs");
        assert!(
            globs.0.iter().any(|g| g == "~/.config/zed-kask/**"),
            "S103-F01 / P1: edit_predictions.disabled_globs must cover ~/.config/zed-kask/**, got: {globs:?}"
        );
        assert!(
            globs.0.iter().any(|g| g == "/**/zed-kask/settings.json"),
            "edit_predictions.disabled_globs must cover /**/zed-kask/settings.json, got: {globs:?}"
        );
        assert_eq!(
            globs.0.iter().any(|g| g == "/**/zed-kask/keymap.json"),
            true,
        );
    }

    #[test]
    fn wallet_section_has_only_public_policy_fields_and_is_private_thread_disabled() {
        let schema = serde_json::to_value(schemars::schema_for!(KaskWalletSettingsContent))
            .expect("schema serializes");
        let mut fields: Vec<&str> = schema["properties"]
            .as_object()
            .expect("the section is an object with properties")
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort_unstable();
        assert_eq!(
            fields,
            [
                "allowed_mints",
                "daily_cap_sats",
                "default_mint",
                "mainnet_enabled",
                "max_fee_sats",
                "network",
                "nwc_label",
                "per_tx_cap_sats",
            ]
        );
        assert!(
            DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS.contains(&"wallet"),
            "D100/D110: wallet must be disabled on private threads by default"
        );
    }

    #[test]
    fn default_private_thread_disabled_servers_includes_research() {
        assert!(
            DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS.contains(&"research"),
            "D9-1: research must be in the single-home default so an explicit \
             settings write of the displayed default preserves the perimeter"
        );
    }
}

#[cfg(test)]
mod listening_posts_settings_tests {
    use super::*;

    #[test]
    fn listening_posts_round_trip() {
        let parsed: KaskSettingsContent = serde_json::from_value(serde_json::json!({
            "listening_posts": {
                "version": 1,
                "posts": [
                    {
                        "id": "nostr-core-follows",
                        "label": "Nostr core follows",
                        "kind": "nostr_follow_set",
                        "domain": "Nostr protocol engineering",
                        "trust_scope": {
                            "topics": ["nostr", "nip-34"],
                            "level": "evidence"
                        },
                        "enabled": true,
                        "rotation": {"cadence": "daily", "weight": 0.4},
                        "auth": {"mode": "none"},
                        "config": {
                            "population": "operator_follows",
                            "relays": ["wss://relay.primal.net"],
                            "window_hours": 24
                        }
                    },
                    {
                        "id": "newsletter-inbox",
                        "label": "Newsletter inbox",
                        "kind": "newsletter_email",
                        "domain": "Subscribed newsletters",
                        "trust_scope": {"topics": ["technology"], "level": "evidence"},
                        "enabled": false,
                        "rotation": {"cadence": "daily", "weight": 0.2},
                        "auth": {
                            "mode": "mailbox_oauth",
                            "credential_ref": "kask://credentials/listening_mailbox"
                        },
                        "config": {"provider": "gmail", "label": "Newsletters"}
                    }
                ]
            }
        }))
        .expect("kask.listening_posts parses");

        let posts = &parsed
            .listening_posts
            .as_ref()
            .expect("listening_posts present")
            .posts;
        assert_eq!(posts.len(), 2);
        assert_eq!(posts[0].id, "nostr-core-follows");
        assert_eq!(posts[0].kind, KaskListeningPostKind::NostrFollowSet);
        assert_eq!(
            posts[0].trust_scope.level,
            KaskListeningTrustLevel::Evidence
        );
        assert_eq!(posts[0].rotation.cadence, KaskListeningCadence::Daily);
        assert_eq!(posts[1].auth.mode, KaskListeningAuthMode::MailboxOauth);
        assert_eq!(
            posts[1].auth.credential_ref.as_deref(),
            Some("kask://credentials/listening_mailbox")
        );

        let written = serde_json::to_value(&parsed).expect("kask.listening_posts serializes");
        assert_eq!(written["listening_posts"]["version"], 1);
        assert_eq!(
            written["listening_posts"]["posts"][1]["kind"],
            "newsletter_email"
        );
    }

    #[test]
    fn listening_posts_default_to_absent() {
        let parsed: KaskSettingsContent =
            serde_json::from_value(serde_json::json!({})).expect("empty kask parses");
        assert!(parsed.listening_posts.is_none());
    }

    #[test]
    fn listening_post_kind_serializes_snake_case() {
        assert_eq!(
            serde_json::to_value(KaskListeningPostKind::NostrWot).expect("kind serializes"),
            "nostr_wot"
        );
        assert_eq!(
            serde_json::to_value(KaskListeningPostKind::SubstackRss).expect("kind serializes"),
            "substack_rss"
        );
    }

    #[test]
    fn listening_posts_schema_has_no_secret_fields() {
        let schemas = [
            serde_json::to_value(schemars::schema_for!(KaskListeningPostsSettingsContent))
                .expect("schema serializes"),
            serde_json::to_value(schemars::schema_for!(KaskListeningPostContent))
                .expect("schema serializes"),
            serde_json::to_value(schemars::schema_for!(KaskListeningAuthContent))
                .expect("schema serializes"),
        ];
        for schema in schemas {
            let properties = schema["properties"]
                .as_object()
                .expect("schema has properties");
            for field in properties.keys() {
                let field = field.to_lowercase();
                for forbidden in ["password", "nsec", "secret"] {
                    assert!(
                        !field.contains(forbidden),
                        "listening_posts schema must not expose a {forbidden} field"
                    );
                }
            }
        }
    }
}
