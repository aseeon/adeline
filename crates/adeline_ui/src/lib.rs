//! The desktop UI: the `Adeline` root view, its `Action`s and the window it opens.
mod activity;
mod agent_form;
mod changes;
mod chat;
mod client;
#[cfg(feature = "control")]
pub mod control;
mod conversation_ui;
mod docs;
mod fonts;
#[cfg(feature = "profiler")]
mod frame_log;
mod interaction;
mod mcp_ui;
mod menu_bar;
mod panes;
mod project_bar;
mod project_ui;
mod runtime_ui;
mod settings;
mod theme;
mod themed_icon;
mod titlebar;
mod ui_state;
mod views;
use adeline_assets::embedded;
use adeline_core::{
    agents, config, conversation, data, harness, install, ipc, machines, prepared, profiles,
    protocol, recency,
};
use config::Section;
use data::*;
use gpui_kit::base::actions::Cancel;
use gpui_kit::component::{
    ActiveTheme, Icon, Root, Selectable, Sizable, TitleBar, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputModeKind, InputState, TextareaState},
    notification,
};
use gpui_kit::{prelude::*, *};
use std::borrow::Cow;

#[derive(Debug)]
pub struct Assets;
#[derive(Clone, Default)]
struct Harnesses(harness::Catalog);
impl Global for Harnesses {}
impl std::ops::Deref for Harnesses {
    type Target = harness::Catalog;
    fn deref(&self) -> &harness::Catalog {
        &self.0
    }
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match embedded(path) {
            Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
            None => match harness::icon(path) {
                Some(bytes) => Ok(Some(Cow::Owned(bytes))),
                None => assets::Assets.load(path),
            },
        }
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        assets::Assets.list(path)
    }
}
fn row() -> Div {
    div().flex().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn text(s: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(fonts::text_pixels(size))
        .text_color(rgb(color))
        .child(s.into())
}
fn search_field(input: Input, state: &Entity<InputState>, window: &Window, cx: &App) -> Input {
    use gpui_kit::base::FocusableExt as _;
    let focused = state.focus_handle(cx).contains_focused(window, cx);
    input
        .focus_ring(false)
        .when(focused, |input| input.border_color(cx.theme().primary))
}
fn icon(name: &str) -> themed_icon::ThemedIcon {
    themed_icon::ThemedIcon::new(name)
        .size(px(16.))
        .flex_shrink_0()
}
fn provider(s: &str) -> &'static str {
    if s == "claude" {
        "Claude Code"
    } else {
        "Codex"
    }
}
#[derive(Clone)]
enum Action {
    Project(usize),
    CloseProject(usize),
    RemoveClosedProject(String),
    UndoProjectRemoval(String),
    RenameProject(usize),
    SaveRename,
    ToggleProjectSort,
    OpenFolder,
    AddProject,
    SaveProject,
    DeleteProject,
    ConfirmDeleteProject,
    ForceDeleteProject,
    HideToolCalls,
    SubmitOnEnter,
    AddAgent,
    Section(Section),
    Chat(usize),
    NewChat,
    AgentFilter(Option<std::sync::Arc<str>>),
    ClearChatFilters,
    ShowCompleted,
    ShowArchived,
    ToggleSidePanel,
    ToggleLeftPanel,
    Complete,
    Projects,
    AppMenu,
    Machines,
    Agents,
    Machine(String),
    MachineRetry(String),
    ManageMachines,
    MachineUpgrade(String),
    ConfirmUpgrade,
    AnswerPrompt(bool),
    FolderMachine(String),
    ProjectMachine(String),
    BrowseTo(std::path::PathBuf),
    BrowsePick(Option<String>),
    About,
    QuitApp,
    Settings,
    AppSettings,
    AgentSettings,
    EditAgent,
    ModeSettings,
    ConfigureModeSettings,
    Close,
    SaveSettings,
    AgentMenu,
    Agent(String),
    Speed(usize),
    ToggleMode(Section),
    Send,
    SendNow,
    OptionMenu(conversation::Category),
    SetOption {
        category: conversation::Category,
        option: String,
        value: String,
    },
    EditQueued(u64),
    EditLastQueued,
    RemoveQueued(u64),
    SendQueuedNow(u64),
    AttachFile,
    RemoveAttachment(usize),
    DismissError(String),
    PreviewImage(usize, usize),
    ToggleThought(String),
    ShowThinking,
    TodoList,
    TrafficView,
    PanelTab(panes::SideTab),
    CopyTraffic,
    Login(String),
    Restart,
    Stop,
    ForceStop,
    StopAll,
    QuitStopAll,
    FinishInBackground,
    StartEngine,
    EngineRetry,
    EngineWait,
    EngineStopOld,
    RetryPrompt,
    RetryStorage,
    ReplaceSession,
    PermissionResponse {
        conversation: String,
        request: u64,
        option: String,
    },
    ToggleTool(String),
    ReplyTo(usize),
    CopyMessage(usize),
    Fork(usize),
    ArchiveChat(usize),
    Decision(usize),
    InsertFiles,
    AddFile,
    AddDirectory,
    Tint(usize),
    Docs(docs::Act),
    Changes(changes::Act),
    OpenCard {
        route: adeline_core::card::EntityRef,
        chat: String,
    },
}
#[derive(Clone, Copy)]
enum Area {
    Menu(&'static str),
    Project,
    Chat,
    App,
}

impl Action {
    #[expect(clippy::too_many_lines, reason = "one exhaustive arm per action")]
    fn area(&self) -> Area {
        match self {
            Self::AppMenu => Area::Menu("app"),
            Self::ModeSettings => Area::Menu("mode-settings"),
            Self::Machines => Area::Menu("machines"),
            Self::Projects => Area::Menu("projects"),
            Self::Agents => Area::Menu("agents"),
            Self::AgentMenu => Area::Menu("agent"),
            Self::InsertFiles => Area::Menu("files"),
            Self::AddProject
            | Self::ProjectMachine(..)
            | Self::SaveProject
            | Self::Settings
            | Self::SaveSettings
            | Self::RenameProject(..)
            | Self::SaveRename
            | Self::DeleteProject
            | Self::ConfirmDeleteProject
            | Self::ForceDeleteProject
            | Self::Project(..)
            | Self::RemoveClosedProject(..)
            | Self::UndoProjectRemoval(..)
            | Self::ToggleProjectSort
            | Self::OpenFolder
            | Self::FolderMachine(..)
            | Self::CloseProject(..)
            | Self::BrowseTo(..)
            | Self::BrowsePick(..)
            | Self::Tint(..)
            | Self::Machine(..)
            | Self::MachineRetry(..)
            | Self::MachineUpgrade(..)
            | Self::ConfirmUpgrade
            | Self::AnswerPrompt(..)
            | Self::StartEngine
            | Self::EngineRetry
            | Self::EngineWait
            | Self::EngineStopOld => Area::Project,
            Self::AppSettings
            | Self::AgentSettings
            | Self::EditAgent
            | Self::AddAgent
            | Self::ConfigureModeSettings
            | Self::ManageMachines
            | Self::QuitApp
            | Self::About
            | Self::Close
            | Self::StopAll
            | Self::QuitStopAll
            | Self::FinishInBackground
            | Self::SubmitOnEnter
            | Self::HideToolCalls
            | Self::ShowThinking
            | Self::ToggleLeftPanel
            | Self::ToggleSidePanel
            | Self::TrafficView
            | Self::PanelTab(..)
            | Self::TodoList
            | Self::CopyTraffic
            | Self::ToggleMode(..) => Area::App,
            Self::Section(..)
            | Self::Chat(..)
            | Self::NewChat
            | Self::AgentFilter(..)
            | Self::ClearChatFilters
            | Self::ShowCompleted
            | Self::ShowArchived
            | Self::ToggleThought(..)
            | Self::OptionMenu(..)
            | Self::SetOption { .. }
            | Self::EditQueued(..)
            | Self::EditLastQueued
            | Self::RemoveQueued(..)
            | Self::SendQueuedNow(..)
            | Self::DismissError(..)
            | Self::RemoveAttachment(..)
            | Self::PreviewImage(..)
            | Self::Login(..)
            | Self::Restart
            | Self::Complete
            | Self::ArchiveChat(..)
            | Self::Agent(..)
            | Self::Speed(..)
            | Self::Send
            | Self::SendNow
            | Self::Stop
            | Self::ForceStop
            | Self::RetryPrompt
            | Self::RetryStorage
            | Self::ReplaceSession
            | Self::PermissionResponse { .. }
            | Self::ReplyTo(..)
            | Self::CopyMessage(..)
            | Self::Fork(..)
            | Self::ToggleTool(..)
            | Self::Decision(..)
            | Self::AddFile
            | Self::AttachFile
            | Self::AddDirectory
            | Self::Docs(..)
            | Self::Changes(..)
            | Self::OpenCard { .. } => Area::Chat,
        }
    }

    fn menu_target(&self) -> Option<&'static str> {
        match self.area() {
            Area::Menu(menu) => Some(menu),
            _ => None,
        }
    }

    fn open_menu(menu: &str) -> Self {
        match menu {
            "agents" => Self::Agents,
            "agent" => Self::AgentMenu,
            "mode-settings" => Self::ModeSettings,
            "files" => Self::InsertFiles,
            _ => Self::AppMenu,
        }
    }

    fn keeps_menu_open(&self) -> bool {
        matches!(
            self,
            Self::ShowCompleted
                | Self::ShowArchived
                | Self::HideToolCalls
                | Self::ShowThinking
                | Self::SubmitOnEnter
                | Self::Docs(_)
        )
    }

    fn works_without_project(&self) -> bool {
        matches!(
            self,
            Self::Project(_)
                | Self::AddProject
                | Self::SaveProject
                | Self::AddAgent
                | Self::Agents
                | Self::Agent(_)
                | Self::AgentMenu
                | Self::Projects
                | Self::Machines
                | Self::Machine(_)
                | Self::MachineRetry(_)
                | Self::ManageMachines
                | Self::MachineUpgrade(_)
                | Self::ConfirmUpgrade
                | Self::AnswerPrompt(_)
                | Self::FolderMachine(_)
                | Self::ProjectMachine(_)
                | Self::BrowseTo(_)
                | Self::BrowsePick(_)
                | Self::AppMenu
                | Self::AppSettings
                | Self::AgentSettings
                | Self::EditAgent
                | Self::About
                | Self::QuitApp
                | Self::Close
                | Self::StopAll
                | Self::QuitStopAll
                | Self::FinishInBackground
                | Self::StartEngine
                | Self::EngineRetry
                | Self::EngineWait
                | Self::EngineStopOld
                | Self::HideToolCalls
                | Self::SubmitOnEnter
                | Self::ToggleMode(_)
                | Self::RemoveClosedProject(_)
                | Self::UndoProjectRemoval(_)
                | Self::RenameProject(_)
                | Self::SaveRename
                | Self::ToggleProjectSort
                | Self::OpenFolder
                | Self::Docs(
                    docs::Act::SaveAll
                        | docs::Act::Discard
                        | docs::Act::Gitignore
                        | docs::Act::LeftPanel
                        | docs::Act::ChatPanel
                        | docs::Act::OpenIn
                )
                | Self::Changes(changes::Act::LeftPanel | changes::Act::ChatPanel)
        )
    }
}
actions!(
    adeline,
    [
        NewThread,
        Search,
        OpenSettings,
        SendMessage,
        Quit,
        NextFocus,
        PreviousFocus,
        SendNow,
        StopTurn,
        RestartAgent,
        ModelMenu,
        EffortMenu,
        ModeMenu,
        MoreMenu,
        AttachFile,
        TrafficView,
        TodoList,
        ActivityTab,
        NextProject,
        PreviousProject,
        CloseProjectTab,
        OpenFolder,
        MachinesMenu,
        MainMenu,
        FocusMessage,
        DismissErrors,
        ForkChat,
        ForkSource,
        CopyCode,
        ToggleChatList,
        ToggleSidePane,
        ProjectPalette
    ]
);
#[expect(clippy::struct_excessive_bools, reason = "independent view toggles")]
pub struct Adeline {
    main_window: WindowHandle<Root>,
    projects: Vec<Workspace>,
    open_projects: Vec<bool>,
    empty_workspace: Workspace,
    demo_mode: bool,
    verbose: bool,
    catalogs: std::collections::HashMap<String, agents::AgentCatalog>,
    empty_catalog: agents::AgentCatalog,
    loaded_machines: std::collections::HashSet<String>,
    project_machine: String,
    browser: Option<project_ui::Browser>,
    browser_return: Option<&'static str>,
    upgrade_machine: Option<String>,
    prompt_input: Entity<InputState>,
    selected_agent: Option<String>,
    runtime: runtime_ui::Runtime,
    project_directory_input: Entity<InputState>,
    project_error: Option<String>,
    delete_project: Option<String>,
    rename_project: Option<String>,
    project_search: Entity<InputState>,
    project_sort: project_bar::ProjectSort,
    project_highlight: Option<String>,
    project_list_scroll: ScrollHandle,
    pending_removal: Option<project_bar::PendingRemoval>,
    removal_generation: u64,
    project: usize,
    section: Section,
    selected: Option<usize>,
    agent_filter: Option<std::sync::Arc<str>>,
    chat_search_open: bool,
    composer_height: std::rc::Rc<std::cell::Cell<Pixels>>,
    show_completed: bool,
    show_archived: bool,
    side_panel_open: bool,
    panes: ui_state::Panes,
    activity: activity::ActivityPanel,
    query: Entity<InputState>,
    composer: Entity<TextareaState>,
    name_input: Entity<InputState>,
    modal: Option<&'static str>,
    modals_opened: usize,
    menu: Option<&'static str>,
    command_popup: Option<Entity<component::command::CommandState>>,
    speed: usize,
    attachments: Vec<conversation::Attachment>,
    attachment_error: Option<String>,
    dismissed_errors: std::collections::HashSet<(String, Option<usize>, String)>,
    slash: Option<usize>,
    slash_dismissed: Option<String>,
    side_tab: panes::SideTab,
    traffic: Vec<conversation::TrafficEntry>,
    traffic_scroll: ScrollHandle,
    open_thoughts: std::collections::HashSet<String>,
    logged_in: std::collections::HashSet<String>,
    pictures: std::cell::RefCell<std::collections::HashMap<String, std::sync::Arc<Image>>>,
    rail_slides: std::cell::RefCell<std::collections::HashMap<&'static str, panes::Slide>>,
    left_panel_open: bool,
    selected_tint: usize,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
    project_tints: Vec<usize>,
    chat_list: Entity<chat::ChatList>,
    transcript: Entity<chat::Transcript>,
    composer_region: Entity<chat::Composer>,
    composer_glide: std::rc::Rc<std::cell::RefCell<panes::GlideState>>,
    header_region: Entity<chat::Header>,
    side_panel: Entity<conversation_ui::SidePanel>,
    chat_header: Entity<views::ChatHeader>,
    docs: docs::Docs,
    changes: changes::Changes,
}
impl std::fmt::Debug for Adeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Adeline").finish_non_exhaustive()
    }
}
impl Adeline {
    fn initial_projects(
        demo_mode: bool,
        snapshot: &mut protocol::Snapshot,
    ) -> (
        Vec<Workspace>,
        std::collections::HashMap<String, agents::AgentCatalog>,
    ) {
        let checked = machines::checked();
        let mut catalogs = std::collections::HashMap::new();
        if demo_mode {
            let mut projects = load();
            projects.retain(|project| checked.contains(&project.machine));
            for machine in &checked {
                catalogs.insert(machine.clone(), agents::AgentCatalog::new(true));
            }
            (projects, catalogs)
        } else {
            let mut projects = std::mem::take(&mut snapshot.projects);
            for project in &mut projects {
                project.machine = machines::LOCAL.into();
            }
            ui_state::apply(machines::LOCAL, &mut projects);
            let mut catalog = agents::AgentCatalog::remote();
            catalog.entries = std::mem::take(&mut snapshot.agents);
            catalog.errors = std::mem::take(&mut snapshot.agent_errors);
            catalogs.insert(machines::LOCAL.to_owned(), catalog);
            (projects, catalogs)
        }
    }

    fn input_subscriptions(
        query: &Entity<InputState>,
        project_search: &Entity<InputState>,
        composer: &Entity<TextareaState>,
        docs: &docs::Docs,
        changes: &changes::Changes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subscriptions = vec![cx.subscribe_in(
            query,
            window,
            |app, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => app.search_sidebar(cx),
                InputEvent::Focus | InputEvent::Blur => {
                    if matches!(event, InputEvent::Blur) && app.query.read(cx).value().is_empty() {
                        app.chat_search_open = false;
                    }
                    app.chat_list.update(cx, |_, cx| cx.notify());
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(ix) = app.chat_list.read(cx).first_result() {
                        app.act(Action::Chat(ix), window, cx);
                    }
                }
            },
        )];
        subscriptions.push(cx.subscribe(
            project_search,
            |app, _, event: &InputEvent, cx| match event {
                InputEvent::Change => app.search_projects(cx),
                InputEvent::Focus | InputEvent::Blur => {
                    app.header_region.update(cx, |_, cx| cx.notify());
                }
                InputEvent::PressEnter { .. } => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            composer,
            window,
            |app, _, event: &InputEvent, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false
                    }
                ) && config::current().modes.chats.submit_on_enter
                {
                    app.act(Action::Send, window, cx);
                }
            },
        ));
        subscriptions.push(
            cx.subscribe(&docs.editor, |app, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    app.docs_edited(cx);
                }
            }),
        );
        subscriptions.push(
            cx.subscribe(&docs.search, |app, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    app.docs_refresh_rows(cx);
                }
            }),
        );
        subscriptions.push(
            cx.subscribe(&changes.search, |app, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    app.changes_refresh_rows(cx);
                }
            }),
        );
        subscriptions.push(cx.subscribe_in(
            &changes.comment,
            window,
            |app, _, event: &InputEvent, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false
                    }
                ) {
                    app.act(Action::Changes(changes::Act::SaveComment), window, cx);
                }
            },
        ));
        subscriptions
    }

    fn spawn_quiet_refresh(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(15))
                    .await;
                let alive = this.update(cx, |app, cx| {
                    if app
                        .current_live()
                        .is_some_and(|live| live.quiet_since.is_some())
                    {
                        app.transcript.update(cx, chat::Transcript::invalidate);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn new(
        demo_mode: bool,
        verbose: bool,
        snapshot: Option<protocol::Snapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let local_loaded = snapshot.is_some();
        let mut snapshot = snapshot.unwrap_or_default();
        let (projects, catalogs) = Self::initial_projects(demo_mode, &mut snapshot);
        if demo_mode {
            snapshot.live = demo_live();
        }
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 12)
                .submit_on_enter(config::current().modes.chats.submit_on_enter)
                .placeholder("Ask your agent to do anything")
        });
        let owner = cx.weak_entity();
        let composer_height = std::rc::Rc::new(std::cell::Cell::new(px(0.)));
        Self {
            main_window: kit_root(window),
            empty_workspace: Workspace::default(),
            open_projects: vec![true; projects.len()],
            project_tints: (0..projects.len()).map(default_tint).collect(),
            demo_mode,
            verbose,
            catalogs,
            empty_catalog: agents::AgentCatalog::remote(),
            loaded_machines: std::collections::HashSet::new(),
            project_machine: machines::LOCAL.into(),
            browser: None,
            browser_return: None,
            upgrade_machine: None,
            prompt_input: cx.new(|cx| InputState::new(window, cx).masked(true)),
            selected_agent: None,
            runtime: runtime_ui::Runtime {
                conversations: snapshot.live,
                ..Default::default()
            },
            project_directory_input: cx
                .new(|cx| InputState::new(window, cx).placeholder("Existing working directory")),
            project_error: None,
            delete_project: None,
            rename_project: None,
            project_search: cx.new(|cx| InputState::new(window, cx).placeholder("Search projects")),
            project_sort: project_bar::ProjectSort::default(),
            project_highlight: None,
            project_list_scroll: ScrollHandle::new(),
            pending_removal: None,
            removal_generation: 0,
            projects,
            project: 0,
            section: Section::Chats,
            selected: None,
            agent_filter: None,
            chat_search_open: false,
            transcript: cx.new(|cx| {
                chat::Transcript::new(owner.clone(), std::rc::Rc::clone(&composer_height), cx)
            }),
            composer_height,
            show_completed: true,
            show_archived: false,
            side_panel_open: false,
            panes: ui_state::panes(),
            activity: activity::ActivityPanel::default(),
            query: cx.new(|cx| InputState::new(window, cx).placeholder("Search chats")),
            composer_region: cx.new(|cx| chat::Composer::new(owner.clone(), &composer, cx)),
            composer,
            name_input: cx.new(|cx| InputState::new(window, cx).placeholder("Project name")),
            modal: None,
            modals_opened: 0,
            menu: None,
            command_popup: None,
            speed: 0,
            attachments: Vec::new(),
            attachment_error: None,
            dismissed_errors: std::collections::HashSet::new(),
            slash: None,
            slash_dismissed: None,
            side_tab: panes::SideTab::Activity,
            traffic: Vec::new(),
            traffic_scroll: ScrollHandle::new(),
            open_thoughts: std::collections::HashSet::new(),
            logged_in: std::collections::HashSet::new(),
            pictures: std::cell::RefCell::default(),
            rail_slides: std::cell::RefCell::default(),
            left_panel_open: true,
            selected_tint: 3,
            focus: cx.focus_handle(),
            _subscriptions: Vec::new(),
            chat_list: cx.new(|cx| chat::ChatList::new(owner.clone(), cx)),
            composer_glide: std::rc::Rc::default(),
            header_region: cx.new(|_| chat::Header(owner.clone())),
            side_panel: cx.new(|_| conversation_ui::SidePanel(owner.clone())),
            chat_header: cx.new(|_| views::ChatHeader(owner.clone())),
            docs: docs::Docs::new(window, cx),
            changes: changes::Changes::new(window, cx),
        }
        .setup(local_loaded, &snapshot.errors, window, cx)
    }

    fn setup(
        mut self,
        local_loaded: bool,
        errors: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if local_loaded {
            self.loaded_machines.insert(machines::LOCAL.to_owned());
        }
        let mut subscriptions = Self::input_subscriptions(
            &self.query,
            &self.project_search,
            &self.composer,
            &self.docs,
            &self.changes,
            window,
            cx,
        );
        subscriptions.push(cx.observe_self(Self::notify_cached_views));
        subscriptions.push(cx.on_focus_lost(window, |app, window, cx| {
            if app.has_open_project() && app.section == Section::Chats {
                window.focus(&app.composer.focus_handle(cx), cx);
            } else {
                window.focus(&app.focus, cx);
            }
        }));
        let mut app = Self {
            _subscriptions: subscriptions,
            ..self
        };
        app.load_settings();
        if app.demo_mode || app.agent_catalog().entries.len() == 1 {
            app.selected_agent = app
                .agent_catalog()
                .entries
                .first()
                .map(|entry| entry.id.clone());
        }
        if !errors.is_empty() {
            app.notify_toast(&errors.join("\n"), cx);
        }
        if let Some(error) = theme::load_error() {
            app.notify_toast(&error, cx);
        }
        app.sync_sidebar(cx);
        app.transcript
            .update(cx, |view, cx| view.sync(&app, false, cx));
        app.defer_with_window(cx, |app, window, cx| app.open_last_active_chat(window, cx));
        Self::spawn_quiet_refresh(cx);
        app
    }
    fn current_machine(&self) -> String {
        if self.has_open_project() {
            self.workspace().machine.clone()
        } else {
            machines::checked()
                .into_iter()
                .next()
                .unwrap_or_else(|| machines::LOCAL.into())
        }
    }
    fn catalog(&self, machine: &str) -> &agents::AgentCatalog {
        self.catalogs.get(machine).unwrap_or(&self.empty_catalog)
    }
    fn catalog_mut(&mut self, machine: &str) -> &mut agents::AgentCatalog {
        self.catalogs
            .entry(machine.to_owned())
            .or_insert_with(agents::AgentCatalog::remote)
    }
    fn agent_catalog(&self) -> &agents::AgentCatalog {
        self.catalog(&self.current_machine())
    }
    fn selected_definition(&self) -> Option<&agents::AgentDefinition> {
        let id = self.selected_agent.as_ref()?;
        self.agent_catalog()
            .entries
            .iter()
            .find(|entry| &entry.id == id)
            .map(|entry| &entry.definition)
    }

    fn agents_changed(
        &mut self,
        previous_id: Option<&str>,
        saved_id: Option<&str>,
        select_first: bool,
        cx: &mut Context<Self>,
    ) {
        if select_first || (previous_id.is_some() && self.selected_agent.as_deref() == previous_id)
        {
            self.selected_agent = saved_id.map(str::to_owned);
        }
        if self.selected_definition().is_none() {
            self.selected_agent = None;
        }
        self.composer_region.update(cx, |_, cx| cx.notify());
        self.header_region.update(cx, |_, cx| cx.notify());
        cx.notify();
        cx.refresh_windows();
    }

    fn notify_cached_views(&mut self, cx: &mut Context<Self>) {
        self.transcript.update(cx, chat::Transcript::invalidate);
        self.chat_list.update(cx, |_, cx| cx.notify());
        self.side_panel.update(cx, |_, cx| cx.notify());
        self.chat_header.update(cx, |_, cx| cx.notify());
    }

    fn side_chat(&self) -> bool {
        matches!(self.section, Section::Docs | Section::Changes)
    }

    fn has_open_project(&self) -> bool {
        self.open_projects
            .get(self.project)
            .copied()
            .unwrap_or(false)
    }
    pub fn open_chat(&self) -> Option<&str> {
        self.selected
            .and_then(|i| self.workspace().threads.get(i))
            .map(|thread| thread.title.as_str())
    }
    pub fn last_prompt(&self) -> Option<&str> {
        let thread = self.workspace().threads.get(self.selected?)?;
        thread
            .messages
            .iter()
            .rfind(|message| message.role == conversation::MessageRole::User)
            .map(|message| message.text.as_str())
    }
    pub fn chat_option(&self, category: conversation::Category) -> Option<String> {
        let live = self.runtime.conversations.get(&self.current_id()?)?;
        conversation::option(&live.options, category).map(conversation::SessionOption::current)
    }
    fn workspace(&self) -> &Workspace {
        if !self.has_open_project() {
            return &self.empty_workspace;
        }
        self.projects
            .get(self.project)
            .unwrap_or(&self.empty_workspace)
    }
    fn query(&self, cx: &App) -> String {
        self.query.read(cx).value().to_lowercase()
    }
    fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .label(label)
            .small()
            .on_click(cx.listener(move |app, _, window, cx| {
                cx.stop_propagation();
                app.act(action.clone(), window, cx);
            }))
    }
    fn icon_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        icon: Icon,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        let label = label.into();
        Button::new(id)
            .icon(icon)
            .accessibility_label(label.clone())
            .tooltip(label)
            .small()
            .ghost()
            .on_click(cx.listener(move |app, _, window, cx| {
                cx.stop_propagation();
                app.act(action.clone(), window, cx);
            }))
    }
    fn focus_chat_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_search_open = true;
        window.focus(&self.query.focus_handle(cx), cx);
        self.chat_list.update(cx, |_, cx| cx.notify());
        cx.notify();
    }
    fn toggle_chat_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_search_open || !self.query.read(cx).value().is_empty() {
            self.chat_search_open = false;
            self.act(Action::ClearChatFilters, window, cx);
            window.focus(&self.focus, cx);
            self.chat_list.update(cx, |_, cx| cx.notify());
        } else {
            self.focus_chat_search(window, cx);
        }
    }
    fn notify_toast(&self, value: &str, cx: &mut Context<Self>) {
        let handle = self.main_window;
        let value = value.to_owned();
        cx.defer(move |cx| {
            let _ = cx.update_window(handle.into(), |_, window, cx| {
                window.push_notification(toast(value.clone()), cx);
            });
        });
    }
    fn no_project_body(&self, cx: &Context<Self>) -> AnyElement {
        col()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .p_6()
            .child(div().text_lg().child("Open a project to start a chat"))
            .child(
                row()
                    .gap_2()
                    .child(self.button("empty-create", "New project…", Action::AddProject, cx))
                    .child(self.button("empty-open", "Open project…", Action::Projects, cx)),
            )
            .into_any_element()
    }

    fn bind_actions(&self, content: Div, cx: &Context<Self>) -> Div {
        content
            .on_action(act_on::<Cancel>(Action::Close, cx))
            .on_action(act_on::<OpenSettings>(Action::AppSettings, cx))
            .on_action(act_on::<NewThread>(Action::NewChat, cx))
            .on_action(cx.listener(Self::on_search))
            .on_action(act_on::<SendMessage>(Action::Send, cx))
            .on_action(act_on::<SendNow>(Action::SendNow, cx))
            .on_action(act_on::<StopTurn>(Action::Stop, cx))
            .on_action(act_on::<RestartAgent>(Action::Restart, cx))
            .on_action(act_on::<ModelMenu>(
                Action::OptionMenu(conversation::Category::Model),
                cx,
            ))
            .on_action(act_on::<EffortMenu>(
                Action::OptionMenu(conversation::Category::Effort),
                cx,
            ))
            .on_action(act_on::<ModeMenu>(
                Action::OptionMenu(conversation::Category::Mode),
                cx,
            ))
            .on_action(act_on::<MoreMenu>(
                Action::OptionMenu(conversation::Category::Other),
                cx,
            ))
            .on_action(act_on::<AttachFile>(Action::AttachFile, cx))
            .on_action(act_on::<TrafficView>(Action::TrafficView, cx))
            .on_action(act_on::<TodoList>(Action::TodoList, cx))
            .on_action(act_on::<ActivityTab>(
                Action::PanelTab(panes::SideTab::Activity),
                cx,
            ))
            .on_action(cx.listener(|app, _: &NextProject, window, cx| {
                app.step_project(true, window, cx);
            }))
            .on_action(cx.listener(|app, _: &PreviousProject, window, cx| {
                app.step_project(false, window, cx);
            }))
            .on_action(cx.listener(Self::on_close_project_tab))
            .on_action(act_on::<OpenFolder>(Action::OpenFolder, cx))
            .on_action(cx.listener(Self::on_machines_menu))
            .on_action(act_on::<MainMenu>(Action::AppMenu, cx))
            .on_action(cx.listener(|app, _: &FocusMessage, window, cx| {
                window.focus(&app.composer.focus_handle(cx), cx);
            }))
            .on_action(
                cx.listener(|app, _: &DismissErrors, window, cx| app.dismiss_errors(window, cx)),
            )
            .on_action(cx.listener(Self::on_fork_chat))
            .on_action(cx.listener(Self::on_copy_code))
            .on_action(cx.listener(Self::on_fork_source))
            .on_action(cx.listener(Self::on_toggle_chat_list))
            .on_action(cx.listener(Self::on_toggle_side_pane))
            .on_action(cx.listener(Self::on_project_palette))
            .on_action(cx.listener(|_, _: &NextFocus, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &PreviousFocus, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(Self::on_switch_mode))
    }

    fn on_search(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_open_project() && self.section == Section::Changes {
            window.focus(&self.changes.search.focus_handle(cx), cx);
        } else if self.has_open_project() && self.section == Section::Docs {
            window.focus(&self.docs.search.focus_handle(cx), cx);
        } else if self.has_open_project() && self.section == Section::Chats {
            self.focus_chat_search(window, cx);
        } else {
            self.act(Action::Projects, window, cx);
        }
    }

    fn on_close_project_tab(
        &mut self,
        _: &CloseProjectTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_open_project() {
            self.act(Action::CloseProject(self.project), window, cx);
        }
    }

    fn on_machines_menu(&mut self, _: &MachinesMenu, window: &mut Window, cx: &mut Context<Self>) {
        if !machines::remotes().is_empty() {
            self.act(Action::Machines, window, cx);
        }
    }

    fn on_fork_chat(&mut self, _: &ForkChat, window: &mut Window, cx: &mut Context<Self>) {
        let thread = self.selected.map(|ix| &self.workspace().threads[ix]);
        if let Some(reply) = thread.and_then(|t| (0..t.messages.len()).rfind(|&i| t.ends_turn(i))) {
            self.act(Action::Fork(reply), window, cx);
        }
    }

    fn on_copy_code(&mut self, _: &CopyCode, _: &mut Window, cx: &mut Context<Self>) {
        let thread = self.selected.map(|ix| &self.workspace().threads[ix]);
        let code = thread.and_then(|t| {
            t.messages
                .iter()
                .rev()
                .find(|m| m.role != conversation::MessageRole::User)
                .and_then(|m| last_code_block(&m.text))
        });
        if let Some(code) = code {
            cx.write_to_clipboard(ClipboardItem::new_string(code));
        }
    }

    fn on_fork_source(&mut self, _: &ForkSource, window: &mut Window, cx: &mut Context<Self>) {
        let threads = &self.workspace().threads;
        let source = self
            .selected
            .and_then(|ix| threads[ix].fork.as_ref())
            .and_then(|fork| threads.iter().position(|t| t.id == fork.id));
        if let Some(ix) = source {
            self.act(Action::Chat(ix), window, cx);
        }
    }

    fn on_toggle_chat_list(
        &mut self,
        _: &ToggleChatList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = if self.section == Section::Docs {
            Action::Docs(docs::Act::LeftPanel)
        } else if self.section == Section::Changes {
            Action::Changes(changes::Act::LeftPanel)
        } else {
            Action::ToggleLeftPanel
        };
        self.act(action, window, cx);
    }

    fn on_toggle_side_pane(
        &mut self,
        _: &ToggleSidePane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = if self.section == Section::Docs {
            Action::Docs(docs::Act::ChatPanel)
        } else if self.section == Section::Changes {
            Action::Changes(changes::Act::ChatPanel)
        } else {
            Action::ToggleSidePanel
        };
        self.act(action, window, cx);
    }

    fn on_project_palette(
        &mut self,
        _: &ProjectPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_open_project() && self.section == Section::Docs {
            window.focus(&self.docs.search.focus_handle(cx), cx);
        } else if self.has_open_project() && self.section == Section::Changes {
            window.focus(&self.changes.search.focus_handle(cx), cx);
        } else {
            self.act(Action::Projects, window, cx);
        }
    }

    fn on_switch_mode(
        &mut self,
        action: &docs::SwitchMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(section) = project_bar::rail_sections().get(action.index) {
            self.act(Action::Section(*section), window, cx);
        }
    }
}
impl Render for Adeline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.changes_follow(cx);
        let body = if let Some(screen) = self.engine_screen(cx) {
            screen
        } else if !self.has_open_project() {
            self.no_project_body(cx)
        } else if self.section == Section::Chats {
            self.chats(window, cx)
        } else if self.section == Section::Docs {
            self.docs_load_images(cx);
            self.docs_card(cx)
        } else if self.section == Section::Changes {
            self.changes_card(window, cx)
        } else {
            div().size_full().into_any_element()
        };
        let content = col()
            .relative()
            .size_full()
            .bg(theme::islands(cx).bg)
            .font_family(cx.theme().font_family.clone())
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .key_context("Adeline");
        self.bind_actions(content, cx)
            .when(
                self.section == Section::Docs && self.has_open_project(),
                |content| self.docs_actions(content, cx),
            )
            .when(
                self.section == Section::Changes && self.has_open_project(),
                |content| self.changes_actions(content, cx),
            )
            .child(self.header_region.clone())
            .children(self.engine_banner(cx))
            .child(self.islands(body, window, cx))
            .child(self.menu_overlays(cx))
    }
}

pub fn open(demo_mode: bool, verbose: bool, control: bool) {
    #[cfg(feature = "profiler")]
    frame_log::start();
    application().with_assets(Assets).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1440.), px(940.)), cx);
        if control && std::env::args().any(|arg| arg == "--hidden") {
            cx.set_global(titlebar::Hidden);
        }
        let opening = start(
            demo_mode,
            verbose,
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(800.), px(600.))),
                ..titlebar::main_window_options(cx)
            },
            cx,
        );
        cx.spawn(async move |cx| {
            let adeline = opening.await.expect("open Adeline window");
            cx.update(|cx| {
                let window = adeline.read(cx).main_window;
                let _ = window.update(cx, |_, window, cx| {
                    titlebar::size_hidden(window, bounds, cx);
                });
                #[cfg(feature = "control")]
                if control && let Err(error) = control::serve(demo_mode, cx) {
                    tracing::event!(
                        name: "control.serve.failed",
                        tracing::Level::WARN,
                        error.message = format!("{error:#}"),
                        "{{error.message}}"
                    );
                }
                #[cfg(not(feature = "control"))]
                let _ = control;
            });
        })
        .detach();
        cx.activate(true);
    });
}

pub fn start(
    demo_mode: bool,
    verbose: bool,
    options: WindowOptions,
    cx: &mut App,
) -> Task<Result<Entity<Adeline>>> {
    machines::init(demo_mode);
    init(cx);
    fonts::init(cx);
    Root::register_plugin(cx, |_, _| fonts::Ligatures);
    config::init();
    theme::init();
    theme::apply(cx);
    cx.set_global(Harnesses(harness::Catalog {
        harnesses: if demo_mode {
            harness::load()
        } else {
            Vec::new()
        },
        detected: demo_mode,
        demo: demo_mode,
        ..Default::default()
    }));
    let mut initial = (!demo_mode && machines::is_checked(machines::LOCAL))
        .then(client::connect_existing)
        .flatten();
    let snapshot = initial.as_mut().and_then(|initial| initial.snapshot.take());
    client::init(demo_mode, initial, snapshot.as_ref(), cx);
    bind_keys(cx);
    cx.on_action(|_: &NextFocus, cx| {
        cx.defer(|cx| {
            if let Some(handle) = cx.active_window() {
                let _ = cx.update_window(handle, |_, window, cx| window.focus_next(cx));
            }
        });
    });
    cx.on_action(|_: &PreviousFocus, cx| {
        cx.defer(|cx| {
            if let Some(handle) = cx.active_window() {
                let _ = cx.update_window(handle, |_, window, cx| window.focus_prev(cx));
            }
        });
    });
    let adeline = std::rc::Rc::new(std::cell::RefCell::new(None));
    let built = std::rc::Rc::clone(&adeline);
    let window = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| Adeline::new(demo_mode, verbose, snapshot, window, cx));
        *built.borrow_mut() = Some(view.clone());
        client::set_owner(view.downgrade(), cx);
        let handle = window
            .window_handle()
            .downcast::<Root>()
            .expect("Kit root window");
        let owner = view.downgrade();
        let closing_owner = owner.clone();
        window.on_window_should_close(cx, move |_, cx| {
            interaction::request_close(handle, closing_owner.clone(), cx);
            false
        });
        menu_bar::init(handle, owner, demo_mode, cx);
        cx.on_window_closed(move |cx, closed| {
            if closed == handle.window_id() {
                settings::close_for(handle, cx);
            }
        })
        .detach();
        view.update(cx, |app, cx| window.focus(&app.focus, cx));
        cx.new(|cx| Root::new(view, window, cx).bg(transparent_black()))
    });
    cx.spawn(async move |_| {
        window.await?;
        Ok(adeline.take().expect("Adeline view"))
    })
}

fn last_code_block(text: &str) -> Option<String> {
    let mut block = None;
    let mut open: Option<Vec<&str>> = None;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            match open.take() {
                Some(lines) => block = Some(lines.join("\n")),
                None => open = Some(Vec::new()),
            }
        } else if let Some(lines) = &mut open {
            lines.push(line);
        }
    }
    block
}

fn muted(text: impl IntoElement, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

fn kit_root(window: &Window) -> WindowHandle<Root> {
    window
        .window_handle()
        .downcast::<Root>()
        .expect("Kit root window")
}

fn toast_err(result: Result<()>, window: &mut Window, cx: &mut App) {
    if let Err(error) = result {
        window.push_notification(toast(format!("{error:#}")), cx);
    }
}

fn act_on<A: gpui_kit::Action>(
    action: Action,
    cx: &Context<Adeline>,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    cx.listener(move |app, _: &A, window, cx| app.act(action.clone(), window, cx))
}

fn clear_input<M: InputModeKind>(
    input: &Entity<base::input::InputBaseState<M>>,
    window: &mut Window,
    cx: &mut App,
) {
    input.update(cx, |input, cx| input.set_value("", window, cx));
}

fn toggle_member<T: Eq + std::hash::Hash>(set: &mut std::collections::HashSet<T>, key: T) {
    if !set.remove(&key) {
        set.insert(key);
    }
}

fn toast(message: impl Into<SharedString>) -> notification::Notification {
    let message = message.into();
    notification::Notification::new().content(move |_, _, _| {
        div()
            .id("toast")
            .test_support()
            .role(Role::Status)
            .aria_label(message.clone())
            .text_sm()
            .child(message.clone())
            .into_any_element()
    })
}

fn default_tint(ix: usize) -> usize {
    [0, 2, 3][ix.min(2)]
}

fn key_binding<A: gpui_kit::Action>(
    keys: &str,
    action: A,
    context: Option<&str>,
    cx: &App,
) -> KeyBinding {
    let context = context.map(|context| {
        std::rc::Rc::new(KeyBindingContextPredicate::parse(context).expect("key context"))
    });
    KeyBinding::load(keys, Box::new(action), context, false, None, cx).expect("built-in shortcut")
}

fn bind_keys(cx: &mut App) {
    let keys = config::current().general.keymap;
    let mut bindings = Vec::new();
    macro_rules! bind {
        ($keys:expr, $action:expr) => {
            for key in &$keys {
                match KeyBinding::load(key, Box::new($action), None, false, None, cx) {
                    Ok(binding) => bindings.push(binding),
                    Err(error) => config::set_error(format!("Invalid shortcut {key}: {error}")),
                }
            }
        };
    }
    bind!(keys.open_settings, OpenSettings);
    bind!(keys.new_chat, NewThread);
    bind!(keys.focus_search, Search);
    bind!(keys.send_message, SendMessage);
    bind!(keys.close_dialog_or_popup, Cancel);
    bind!(keys.next_control, NextFocus);
    bind!(keys.previous_control, PreviousFocus);
    bindings.push(KeyBinding::new("cmd-q", Quit, None));
    for modifier in ["ctrl", "cmd"] {
        let key = |rest: &str| format!("{modifier}-{rest}");
        bindings.extend([
            key_binding(&key("shift-enter"), SendNow, None, cx),
            key_binding(&key("."), StopTurn, None, cx),
            key_binding(&key("shift-r"), RestartAgent, None, cx),
            key_binding(&key("shift-a"), AttachFile, None, cx),
            key_binding(&key("shift-l"), TrafficView, None, cx),
            key_binding(&key("shift-t"), TodoList, None, cx),
            key_binding(&key("shift-i"), ActivityTab, None, cx),
            key_binding(&key("w"), CloseProjectTab, None, cx),
            key_binding(&key("o"), OpenFolder, None, cx),
            key_binding(&key("l"), FocusMessage, None, cx),
            key_binding(&key("shift-d"), DismissErrors, None, cx),
            key_binding(&key("shift-f"), ForkChat, None, cx),
            key_binding(&key("shift-g"), ForkSource, None, cx),
            key_binding(&key("shift-c"), CopyCode, None, cx),
            key_binding(&key("b"), ToggleChatList, None, cx),
            key_binding(&key("shift-b"), ToggleSidePane, None, cx),
            key_binding(&key("p"), ProjectPalette, None, cx),
        ]);
    }
    bindings.extend([
        KeyBinding::new("ctrl-tab", NextProject, None),
        KeyBinding::new("ctrl-shift-tab", PreviousProject, None),
    ]);
    let menu = |letter: &str| {
        if cfg!(target_os = "macos") {
            format!("cmd-shift-{letter}")
        } else {
            format!("alt-{letter}")
        }
    };
    bindings.extend([
        key_binding(&menu("m"), ModelMenu, None, cx),
        key_binding(&menu("e"), EffortMenu, None, cx),
        key_binding(&menu("o"), ModeMenu, None, cx),
        key_binding(&menu("p"), MoreMenu, None, cx),
        key_binding(&menu("h"), MachinesMenu, None, cx),
        key_binding(&menu("s"), MainMenu, None, cx),
    ]);
    bindings.extend(docs::key_bindings(cx));
    bindings.extend(changes::key_bindings(cx));
    cx.bind_keys(bindings);
}
