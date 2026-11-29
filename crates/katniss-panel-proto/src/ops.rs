//! Request operations. `PROTOCOL.md` §3–4.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::desk::{IslandActivity, KillSignal, ProcGroup, ProcSort, Snippet};
use crate::launcher::{ClipKind, ClipOffer, PasteMode};
use crate::path::PathValue;
use crate::results::SearchMode;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(flatten)]
    pub op: Op,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Hello {
        protocol: u32,
        client: String,
        #[serde(default)]
        pid: u32,
    },
    PanelOpened,
    Typing {
        text: String,
        #[serde(default)]
        code: bool,
    },
    Search {
        text: String,
        mode: SearchMode,
        #[serde(default)]
        code: bool,
        #[serde(default)]
        kinds: Option<Vec<String>>,
        #[serde(default = "default_limit")]
        limit: u32,
        #[serde(default)]
        prefix_last: bool,
        gen: u64,
    },
    Cancel {
        target_id: u64,
    },
    Thumbnail {
        #[serde(default)]
        segment_id: Option<i64>,
        #[serde(default)]
        path: Option<PathValue>,
        size: u32,
        #[serde(default)]
        code: bool,
    },
    Preview {
        segment_id: i64,
        width: u32,
        #[serde(default)]
        code: bool,
    },
    TextOfSegment {
        segment_id: i64,
        #[serde(default)]
        code: bool,
    },
    Open {
        #[serde(default)]
        segment_id: Option<i64>,
        #[serde(default)]
        path: Option<PathValue>,
        #[serde(default)]
        code: bool,
        #[serde(default)]
        loc: Option<f64>,
    },
    Reveal {
        path: PathValue,
    },
    CopyPath {
        path: PathValue,
    },
    QuickLook {
        segment_id: i64,
    },
    Subscribe {
        topics: Vec<String>,
    },
    Status,
    /// Stops indexing. `reason` defaults to `user`; another reason (`assistant`: Katniss is listening or speaking and
    /// needs the GPU) never clears a pause the person made, and with `for_secs` it lifts by itself.
    Pause {
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        for_secs: Option<u64>,
    },
    /// Starts indexing again; with a `reason`, only a pause made for that reason is lifted.
    Resume {
        #[serde(default)]
        reason: Option<String>,
    },
    Sync {
        #[serde(default)]
        code: bool,
    },
    ConfigGet,
    ConfigSet {
        patch: Value,
    },
    Estimate {
        paths: Vec<PathValue>,
        #[serde(default)]
        code: bool,
    },
    ModelStatus,
    ModelDownload {
        action: String,
    },
    Doctor,
    SetHotkey {
        chord: String,
    },
    // Protocol v2 (D22): applications, clipboard, calculator. `LAUNCHER-PLAN.md` §3.
    /// Supersedes the connection's older `apps_query`. Empty `text` is frecency order.
    AppsQuery {
        #[serde(default)]
        text: String,
        #[serde(default = "default_apps_limit")]
        limit: u32,
        gen: u64,
        /// Command ids whose learned signals to return with the rows (`AppsResult::commands`).
        #[serde(default)]
        commands: Vec<String>,
    },
    // Params are `app_id` / `clip_id`: a bare `id` would collide with the envelope's request id.
    AppLaunch {
        app_id: String,
        #[serde(default)]
        action: Option<String>,
        /// What was typed when the app was picked; learned as a search term.
        #[serde(default)]
        query: Option<String>,
    },
    /// A built-in command ran from the search (learned like an app launch).
    CommandRun {
        command_id: String,
        #[serde(default)]
        query: Option<String>,
    },
    AppHide {
        app_id: String,
        hidden: bool,
    },
    /// Home (an empty Super+D, D37): the pinned apps and commands, in order.
    HomeGet,
    /// Pin (`position` = where, default last) or unpin an `app:<id>` / `cmd:<id>` item.
    HomePin {
        item_id: String,
        pinned: bool,
        #[serde(default)]
        position: Option<u32>,
    },
    ClipQuery {
        #[serde(default)]
        text: String,
        #[serde(default)]
        kinds: Option<Vec<ClipKind>>,
        #[serde(default = "default_clip_limit")]
        limit: u32,
        #[serde(default)]
        offset: u32,
        gen: u64,
    },
    ClipGet {
        clip_id: i64,
    },
    /// The UI hides the panel before sending this (D21).
    ClipPaste {
        clip_id: i64,
        #[serde(default)]
        mode: PasteMode,
    },
    ClipPin {
        clip_id: i64,
        pinned: bool,
    },
    ClipDelete {
        clip_id: i64,
    },
    ClipClear {
        #[serde(default = "yes")]
        keep_pinned: bool,
    },
    /// Incognito. `minutes: 0` resumes; absent pauses until resumed.
    ClipPause {
        #[serde(default)]
        minutes: Option<u32>,
    },
    /// Internal: `panel clip-capture` hands over spooled offers. Refused for other peers.
    ClipIngest {
        types: Vec<String>,
        offers: Vec<ClipOffer>,
        #[serde(default)]
        source_app: Option<String>,
    },
    /// Copies Omarchy's clipboard history into Katniss's (D20). Existing entries are left alone.
    ClipImport {
        #[serde(default = "omarchy")]
        source: String,
    },
    /// Supersedes the connection's older `calc`.
    Calc {
        text: String,
        #[serde(default)]
        force: bool,
        gen: u64,
    },
    CalcHistory {
        #[serde(default = "default_calc_history_limit")]
        limit: u32,
    },
    /// Copies or pastes a result through the clipboard path (D21); `expr` is recorded in history.
    CalcCopy {
        text: String,
        #[serde(default)]
        expr: Option<String>,
        #[serde(default)]
        mode: PasteMode,
    },
    // ---- v3 (Phase 9, PHASE9-PLAN §3) ----
    /// Adds or replaces an activity; subscribers to `island` get the new list.
    IslandPost {
        activity: IslandActivity,
    },
    IslandDismiss {
        activity_id: String,
    },
    /// A button on an expanded activity was pressed; routed to its producer.
    IslandAction {
        activity_id: String,
        action: String,
    },
    IslandList,
    /// One level of the mic (the person) or of her voice as it is heard (`island-voice`): `voice_level` events to
    /// subscribers of that topic, so the Island's light follows the sound. `level` 0…1, `t` Unix seconds it is heard.
    VoiceLevel {
        source: String,
        level: f64,
        #[serde(default)]
        t: Option<f64>,
    },
    /// `proc` events every `interval_ms` on this connection until `proc_unsubscribe` or close.
    ProcSubscribe {
        #[serde(default = "default_proc_interval")]
        interval_ms: u32,
        #[serde(default)]
        sort: ProcSort,
        #[serde(default)]
        group: ProcGroup,
        #[serde(default)]
        all_users: bool,
    },
    ProcUnsubscribe,
    ProcDetail {
        pid: i32,
    },
    /// `confirm` carries the typed name for a protected process (P-D30).
    ProcKill {
        pids: Vec<i32>,
        signal: KillSignal,
        #[serde(default)]
        confirm: Option<String>,
    },
    SystemCommands,
    SystemRun {
        command_id: String,
    },
    /// `text` ("25m tea", "at 15:30") or an explicit `seconds` + `label`.
    TimerStart {
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        seconds: Option<f64>,
        #[serde(default)]
        label: Option<String>,
    },
    TimerParse {
        text: String,
    },
    TimerList,
    TimerPause {
        timer_id: i64,
    },
    TimerResume {
        timer_id: i64,
    },
    TimerAdd {
        timer_id: i64,
        seconds: f64,
    },
    TimerCancel {
        timer_id: i64,
    },
    SnippetQuery {
        #[serde(default)]
        text: String,
        #[serde(default = "default_snippet_limit")]
        limit: u32,
    },
    SnippetGet {
        snippet_id: i64,
    },
    /// `id` 0 creates; otherwise updates.
    SnippetSave {
        snippet: Snippet,
    },
    SnippetDelete {
        snippet_id: i64,
    },
    /// Expands placeholders (`args` fills `{argument:name}`) and pastes or copies (D21 path).
    SnippetPaste {
        snippet_id: i64,
        #[serde(default)]
        mode: PasteMode,
        #[serde(default)]
        args: std::collections::BTreeMap<String, String>,
    },
    SnippetImport {
        path: String,
    },
    SnippetExport {
        path: String,
    },
    // ---- v4 (Phase 12): extensions. An extension connects like any client, says hello with
    // `client: "extension"`, then registers. Shapes (Command, Source, ViewDecl, ExtRow, Preview)
    // are validated by the daemon; see EXTENSIONS.md. ----
    /// `ext` is the extension's id (`[a-z0-9][a-z0-9.-]{2,63}`); `id` is the request envelope's.
    ExtRegister {
        ext: String,
        name: String,
        #[serde(default)]
        version: String,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        commands: Vec<Value>,
        #[serde(default)]
        sources: Vec<Value>,
        #[serde(default)]
        views: Vec<Value>,
    },
    ExtUpdate {
        #[serde(default)]
        commands: Option<Vec<Value>>,
        #[serde(default)]
        sources: Option<Vec<Value>>,
        #[serde(default)]
        views: Option<Vec<Value>>,
    },
    /// Answer to a daemon `ext_query`; may repeat (streaming), the last carries `done: true`.
    ExtRows {
        request_id: u64,
        rows: Vec<Value>,
        #[serde(default)]
        done: bool,
    },
    ExtViewRows {
        view_session: u64,
        rows: Vec<Value>,
        #[serde(default)]
        status: Option<String>,
        /// Chip id → number shown on the chip (`{"open": 7}`).
        #[serde(default)]
        counts: Option<Value>,
        /// Empty the view's field after this answer (an add row was taken: the field is ready for the next).
        #[serde(default)]
        clear_query: bool,
        #[serde(default)]
        done: bool,
    },
    ExtPreview {
        request_id: u64,
        preview: Value,
    },
    ExtText {
        stream_id: String,
        #[serde(default)]
        delta: Option<String>,
        #[serde(default)]
        replace: Option<String>,
        #[serde(default)]
        done: bool,
        #[serde(default)]
        error: Option<String>,
        /// Protocol v5 (17.G) stream parts, relayed to panels: a thinking line ("Reading 12 notes").
        #[serde(default)]
        status: Option<String>,
        /// `[{n, title, meta?, kind?, target?}]`: the answer's sources (Ctrl+n opens source n).
        #[serde(default)]
        sources: Option<Vec<Value>>,
        /// Up to three follow-up questions drawn as chips under the answer.
        #[serde(default)]
        suggestions: Option<Vec<Value>>,
        /// `{elapsed_ms, model?}`: the answer is complete (the caret goes, the status shows the time).
        #[serde(default)]
        finish: Option<Value>,
    },
    ExtToast {
        text: String,
        #[serde(default)]
        ttl_ms: Option<u32>,
        /// A button on the toast: `{id, label, keys?}` (`keys` only `ctrl+z`). Pressing it sends the
        /// extension `ext_action` with `row_id: "toast"` and this `id`.
        #[serde(default)]
        action: Option<Value>,
        /// Phase 17.B: `progress`, `success`, `failure` or `neutral` (the icon in the action bar); anything else is
        /// dropped and Katniss reads the style from the words.
        #[serde(default)]
        style: Option<String>,
        /// Protocol v5: a toast with the same `toast_id` replaces the visible one in place (progress → success).
        /// Named `toast_id` on the wire because `id` is the request envelope's.
        #[serde(default)]
        toast_id: Option<String>,
    },
    /// Protocol v5: push the extension's view `view_id` on top of the view whose session is `view_session`.
    /// Without `view_session` (a toast button, say) the view is pushed onto whatever the panel shows.
    ExtPush {
        #[serde(default)]
        view_session: Option<u64>,
        view_id: String,
        #[serde(default)]
        params: Value,
    },
    /// Protocol v5: a `detail` view's content: any preview kind, the actions ↵ / Ctrl+1–9 / Ctrl+K run, and
    /// the action bar's status.
    ExtViewDetail {
        view_session: u64,
        preview: Value,
        #[serde(default)]
        actions: Option<Vec<Value>>,
        #[serde(default)]
        status: Option<String>,
        /// Empty the view's field after this answer (a follow-up was taken).
        #[serde(default)]
        clear_query: bool,
    },
    /// Up to 64 texts of at most 8 KiB each; `purpose` picks EmbeddingGemma's task prefix.
    EmbedTexts {
        texts: Vec<String>,
        #[serde(default)]
        purpose: EmbedPurpose,
    },
    // UI -> daemon.
    ExtList,
    /// The main field changed: fan out to the matching sources. Answers arrive as `ext_rows` events.
    ExtQueryMain {
        text: String,
        gen: u64,
    },
    ExtViewOpen {
        ext: String,
        view_id: String,
        #[serde(default)]
        params: Value,
    },
    ExtViewQuery {
        view_session: u64,
        #[serde(default)]
        text: String,
        #[serde(default)]
        filter: Option<String>,
    },
    ExtViewClose {
        view_session: u64,
    },
    /// The selection changed: ask the extension for its preview.
    ExtSelect {
        ext: String,
        row_id: String,
        #[serde(default)]
        view_session: Option<u64>,
    },
    /// A managed extension (`extensions/<id>.toml`): stop it and start it again.
    ExtRestart {
        ext: String,
    },
    ExtRun {
        ext: String,
        row_id: String,
        action_id: String,
        #[serde(default)]
        view_session: Option<u64>,
        #[serde(default)]
        form: Option<Value>,
        /// Protocol v5: ↵ with text in a `detail` view's field runs its `enter` action with that text.
        #[serde(default)]
        query: Option<String>,
        /// `ext-ui-4`: the search accessory's new value (`row_id: "accessory"`): an option id, `YYYY-MM-DD` or null.
        #[serde(default)]
        value: Option<Value>,
    },
    /// `ext-ui-4`: a view's loading bar, the action bar's status text and its search accessory. Each field is applied
    /// only when sent; `status: null` restores the default text, `search_accessory: null` removes the accessory.
    /// Round 2: `empty` (`{title, subtitle?, icon?}`, null restores the declared empty text) and `scope` (a scope id,
    /// or null: no scope tab selected).
    ExtViewState {
        view_session: u64,
        #[serde(default)]
        loading: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        status: Option<Option<String>>,
        #[serde(default, deserialize_with = "present")]
        search_accessory: Option<Option<Value>>,
        #[serde(default, deserialize_with = "present")]
        empty: Option<Option<Value>>,
        #[serde(default, deserialize_with = "present")]
        scope: Option<Option<String>>,
    },
    // ---- Scriptable by design (CLAUDE.md): what the panel did itself, as ops any client can send -------------------
    /// Show the panel on a built-in view (`view`: `clipboard`, `timers`, …; absent: the search), or an extension's view
    /// (`ext` + `view_id`, `params`), with `query` typed in. Sent as `panel_show` to the panels.
    PanelShow {
        #[serde(default)]
        view: Option<String>,
        #[serde(default)]
        ext: Option<String>,
        #[serde(default)]
        view_id: Option<String>,
        #[serde(default)]
        params: Value,
        #[serde(default)]
        query: Option<String>,
    },
    /// Open a link in the person's browser or app: `http`, `https`, `mailto` and `obsidian` only.
    OpenUrl {
        url: String,
    },
    /// One look at the processes, by name: `text` matches a row's name or app id (empty: all), sorted, at most `limit`.
    ProcList {
        #[serde(default)]
        text: String,
        #[serde(default)]
        sort: ProcSort,
        #[serde(default)]
        group: ProcGroup,
        #[serde(default = "default_proc_list_limit")]
        limit: usize,
    },
    /// Lock every physical keyboard for `seconds` (the Lock Keyboard command), unlocked by a timer that survives Katniss.
    KeyboardLock {
        seconds: u32,
    },
    KeyboardUnlock,
    KeyboardStatus,
    /// Whether Katniss starts at login, and turning that on or off.
    AutostartGet,
    AutostartSet {
        on: bool,
    },
}

fn default_proc_list_limit() -> usize {
    20
}

/// A field that may be sent as `null` on purpose: absent is `None`, `null` is `Some(None)`.
fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbedPurpose {
    #[default]
    Document,
    Query,
}

fn default_proc_interval() -> u32 {
    1000
}

fn default_snippet_limit() -> u32 {
    50
}

fn default_limit() -> u32 {
    60
}

fn default_apps_limit() -> u32 {
    8
}

fn default_clip_limit() -> u32 {
    50
}

fn default_calc_history_limit() -> u32 {
    20
}

fn omarchy() -> String {
    "omarchy".into()
}

fn yes() -> bool {
    true
}

/// Closed set of `op` names (v4). Anything else is `unknown_op`.
pub const KNOWN_OPS: &[&str] = &[
    "hello",
    "panel_opened",
    "typing",
    "search",
    "cancel",
    "thumbnail",
    "preview",
    "text_of_segment",
    "open",
    "reveal",
    "copy_path",
    "quick_look",
    "subscribe",
    "status",
    "pause",
    "resume",
    "sync",
    "config_get",
    "config_set",
    "estimate",
    "model_status",
    "model_download",
    "doctor",
    "set_hotkey",
    "apps_query",
    "app_launch",
    "app_hide",
    "home_get",
    "home_pin",
    "command_run",
    "clip_query",
    "clip_get",
    "clip_paste",
    "clip_pin",
    "clip_delete",
    "clip_clear",
    "clip_pause",
    "clip_ingest",
    "clip_import",
    "calc",
    "calc_history",
    "calc_copy",
    "island_post",
    "island_dismiss",
    "island_action",
    "island_list",
    "proc_subscribe",
    "proc_unsubscribe",
    "proc_detail",
    "proc_kill",
    "system_commands",
    "system_run",
    "timer_start",
    "timer_parse",
    "timer_list",
    "timer_pause",
    "timer_resume",
    "timer_add",
    "timer_cancel",
    "snippet_query",
    "snippet_get",
    "snippet_save",
    "snippet_delete",
    "snippet_paste",
    "snippet_import",
    "snippet_export",
    "ext_register",
    "ext_update",
    "ext_rows",
    "ext_view_rows",
    "ext_preview",
    "ext_text",
    "ext_toast",
    "embed_texts",
    "ext_list",
    "ext_query_main",
    "ext_view_open",
    "ext_view_query",
    "ext_view_close",
    "ext_select",
    "ext_run",
    "ext_restart",
    "ext_push",
    "ext_view_detail",
    "ext_view_state",
    "panel_show",
    "open_url",
    "proc_list",
    "keyboard_lock",
    "keyboard_unlock",
    "keyboard_status",
    "autostart_get",
    "autostart_set",
    "voice_level",
];

impl Op {
    /// Ops added in protocol v2 (apps, clipboard, calculator).
    pub fn is_v2(&self) -> bool {
        matches!(
            self,
            Self::AppsQuery { .. }
                | Self::AppLaunch { .. }
                | Self::AppHide { .. }
                | Self::HomeGet
                | Self::HomePin { .. }
                | Self::CommandRun { .. }
                | Self::ClipQuery { .. }
                | Self::ClipGet { .. }
                | Self::ClipPaste { .. }
                | Self::ClipPin { .. }
                | Self::ClipDelete { .. }
                | Self::ClipClear { .. }
                | Self::ClipPause { .. }
                | Self::ClipIngest { .. }
                | Self::ClipImport { .. }
                | Self::Calc { .. }
                | Self::CalcHistory { .. }
                | Self::CalcCopy { .. }
        )
    }

    /// Ops added in protocol v3 (Phase 9).
    pub fn is_v3(&self) -> bool {
        matches!(
            self,
            Self::IslandPost { .. }
                | Self::IslandDismiss { .. }
                | Self::IslandAction { .. }
                | Self::IslandList
                | Self::ProcSubscribe { .. }
                | Self::ProcUnsubscribe
                | Self::ProcDetail { .. }
                | Self::ProcKill { .. }
                | Self::SystemCommands
                | Self::SystemRun { .. }
                | Self::TimerStart { .. }
                | Self::TimerParse { .. }
                | Self::TimerList
                | Self::TimerPause { .. }
                | Self::TimerResume { .. }
                | Self::TimerAdd { .. }
                | Self::TimerCancel { .. }
                | Self::OpenUrl { .. }
                | Self::ProcList { .. }
                | Self::KeyboardLock { .. }
                | Self::KeyboardUnlock
                | Self::KeyboardStatus
                | Self::AutostartGet
                | Self::AutostartSet { .. }
                | Self::SnippetQuery { .. }
                | Self::SnippetGet { .. }
                | Self::SnippetSave { .. }
                | Self::SnippetDelete { .. }
                | Self::SnippetPaste { .. }
                | Self::SnippetImport { .. }
                | Self::SnippetExport { .. }
                | Self::VoiceLevel { .. }
        )
    }

    /// Ops added in protocol v4 (Phase 12).
    pub fn is_v4(&self) -> bool {
        matches!(
            self,
            Self::ExtRegister { .. }
                | Self::ExtUpdate { .. }
                | Self::ExtRows { .. }
                | Self::ExtViewRows { .. }
                | Self::ExtPreview { .. }
                | Self::ExtText { .. }
                | Self::ExtToast { .. }
                | Self::EmbedTexts { .. }
                | Self::ExtList
                | Self::ExtQueryMain { .. }
                | Self::ExtViewOpen { .. }
                | Self::ExtViewQuery { .. }
                | Self::ExtViewClose { .. }
                | Self::ExtSelect { .. }
                | Self::ExtRun { .. }
                | Self::ExtRestart { .. }
                | Self::ExtPush { .. }
                | Self::ExtViewDetail { .. }
                | Self::ExtViewState { .. }
                | Self::PanelShow { .. }
        )
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::PanelOpened => "panel_opened",
            Self::Typing { .. } => "typing",
            Self::Search { .. } => "search",
            Self::Cancel { .. } => "cancel",
            Self::Thumbnail { .. } => "thumbnail",
            Self::Preview { .. } => "preview",
            Self::TextOfSegment { .. } => "text_of_segment",
            Self::Open { .. } => "open",
            Self::Reveal { .. } => "reveal",
            Self::CopyPath { .. } => "copy_path",
            Self::QuickLook { .. } => "quick_look",
            Self::Subscribe { .. } => "subscribe",
            Self::Status => "status",
            Self::Pause { .. } => "pause",
            Self::Resume { .. } => "resume",
            Self::Sync { .. } => "sync",
            Self::ConfigGet => "config_get",
            Self::ConfigSet { .. } => "config_set",
            Self::Estimate { .. } => "estimate",
            Self::ModelStatus => "model_status",
            Self::ModelDownload { .. } => "model_download",
            Self::Doctor => "doctor",
            Self::SetHotkey { .. } => "set_hotkey",
            Self::AppsQuery { .. } => "apps_query",
            Self::AppLaunch { .. } => "app_launch",
            Self::AppHide { .. } => "app_hide",
            Self::HomeGet => "home_get",
            Self::HomePin { .. } => "home_pin",
            Self::CommandRun { .. } => "command_run",
            Self::ClipQuery { .. } => "clip_query",
            Self::ClipGet { .. } => "clip_get",
            Self::ClipPaste { .. } => "clip_paste",
            Self::ClipPin { .. } => "clip_pin",
            Self::ClipDelete { .. } => "clip_delete",
            Self::ClipClear { .. } => "clip_clear",
            Self::ClipPause { .. } => "clip_pause",
            Self::ClipIngest { .. } => "clip_ingest",
            Self::ClipImport { .. } => "clip_import",
            Self::Calc { .. } => "calc",
            Self::CalcHistory { .. } => "calc_history",
            Self::CalcCopy { .. } => "calc_copy",
            Self::IslandPost { .. } => "island_post",
            Self::IslandDismiss { .. } => "island_dismiss",
            Self::IslandAction { .. } => "island_action",
            Self::IslandList => "island_list",
            Self::VoiceLevel { .. } => "voice_level",
            Self::ProcSubscribe { .. } => "proc_subscribe",
            Self::ProcUnsubscribe => "proc_unsubscribe",
            Self::ProcDetail { .. } => "proc_detail",
            Self::ProcKill { .. } => "proc_kill",
            Self::SystemCommands => "system_commands",
            Self::SystemRun { .. } => "system_run",
            Self::TimerStart { .. } => "timer_start",
            Self::TimerParse { .. } => "timer_parse",
            Self::TimerList => "timer_list",
            Self::TimerPause { .. } => "timer_pause",
            Self::TimerResume { .. } => "timer_resume",
            Self::TimerAdd { .. } => "timer_add",
            Self::TimerCancel { .. } => "timer_cancel",
            Self::SnippetQuery { .. } => "snippet_query",
            Self::SnippetGet { .. } => "snippet_get",
            Self::SnippetSave { .. } => "snippet_save",
            Self::SnippetDelete { .. } => "snippet_delete",
            Self::SnippetPaste { .. } => "snippet_paste",
            Self::SnippetImport { .. } => "snippet_import",
            Self::SnippetExport { .. } => "snippet_export",
            Self::ExtRegister { .. } => "ext_register",
            Self::ExtUpdate { .. } => "ext_update",
            Self::ExtRows { .. } => "ext_rows",
            Self::ExtViewRows { .. } => "ext_view_rows",
            Self::ExtPreview { .. } => "ext_preview",
            Self::ExtText { .. } => "ext_text",
            Self::ExtToast { .. } => "ext_toast",
            Self::EmbedTexts { .. } => "embed_texts",
            Self::ExtList => "ext_list",
            Self::ExtQueryMain { .. } => "ext_query_main",
            Self::ExtViewOpen { .. } => "ext_view_open",
            Self::ExtViewQuery { .. } => "ext_view_query",
            Self::ExtViewClose { .. } => "ext_view_close",
            Self::ExtSelect { .. } => "ext_select",
            Self::ExtRun { .. } => "ext_run",
            Self::ExtRestart { .. } => "ext_restart",
            Self::ExtPush { .. } => "ext_push",
            Self::ExtViewDetail { .. } => "ext_view_detail",
            Self::ExtViewState { .. } => "ext_view_state",
            Self::PanelShow { .. } => "panel_show",
            Self::OpenUrl { .. } => "open_url",
            Self::ProcList { .. } => "proc_list",
            Self::KeyboardLock { .. } => "keyboard_lock",
            Self::KeyboardUnlock => "keyboard_unlock",
            Self::KeyboardStatus => "keyboard_status",
            Self::AutostartGet => "autostart_get",
            Self::AutostartSet { .. } => "autostart_set",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloOk {
    pub protocol: u32,
    pub daemon: String,
    pub capabilities: Vec<String>,
    pub state: String,
}
