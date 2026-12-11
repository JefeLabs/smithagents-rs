//! The main window's root view, [`AppRoot`], above the shell.
//!
//! It owns the window's one web engine ([`Engine`]): it builds the engine
//! once, as the root is built, attaches it to the window once and shuts it
//! down once, when the window closes or the app quits, after the shell. The engine therefore
//! outlives the shell, which reaches it through its own
//! [`ShellTabs`](crate::engine::ShellTabs) and closes only its own tabs when
//! it shuts down.
//!
//! The root reads the list of Workspaces from the app home
//! ([`WorkspacesStore`]), builds the one [`Shell`] for the Workspace opened
//! at launch ([`WorkspaceList::at_launch`]) from its [`ShellFactory`], with
//! that Workspace, the one of its runtimes it is shown at (the one it showed
//! last, or its first usable one: [`runtime_to_show`]; the runtime decides
//! its link) and its folder, names it, and draws it at full size. The shell
//! is connected to that runtime and to no other ([`AppRoot::shown_runtime`]);
//! [`AppRoot::show_runtime`] builds it again at another runtime of the open
//! Workspace. Launching
//! writes nothing to the list but the set-aside of one that could not be
//! understood. What loading the list found (it was set aside, it could not
//! be read or set aside, or another app process holds it) is said in the
//! shell's status bar, where it stays when the connection comes up, and on
//! the start page for the whole run.
//!
//! Opening another Workspace ([`AppRoot::open_workspace`]) records it in the
//! list, shuts the shell down and builds the next one, from the same factory
//! and on the same engine. The old shell's link goes before the next shell
//! is built: its thread is stopped and joined, and with it go a link's relay
//! (whose port a stopped link keeps while its Workspace is open) and any
//! `ssh` it started. Only the store that loaded the list saves it; a
//! list that could not be read or set aside is never saved, and every shell
//! says so.
//!
//! The root also owns the start page ([`WorkspacesPage`]), made once. ⇧⌘O
//! ([`ShowWorkspaces`], the app menu's "Workspaces…") draws it over the
//! shell, from the title bar's bottom to the window's: the open Workspace
//! stays connected underneath and its chat pages are hidden on the engine
//! ([`Engine::set_hidden`]). While it is shown the focus never rests in the
//! shell. Escape ([`CloseWorkspaces`]) or the page's way back closes it and
//! gives the focus back to where it was. What the page chooses reaches the
//! root as a [`PageEvent`], after the page's own update and outside any
//! update of the shell, so a switch from it can drop the shell.
//!
//! The page's New form creates a Workspace whose runtime is this computer or
//! another machine ([`AppRoot::create_workspace`]): its folder on this
//! computer is made, then the list is saved with it, then it opens. After
//! one whose runtime is another machine is created from the form, the root
//! asks whether to install the daemon there ([`runs`]); nothing is installed
//! there before that question's own button is pressed.
//!
//! A Workspace's menu renames it ([`AppRoot::rename_workspace`]), adds a
//! runtime to it ([`AppRoot::add_runtime`]: the list changes, nothing is
//! reached, and for another machine Install's question follows) or removes
//! it ([`AppRoot::remove_workspace`]) from the list; a runtime's menu edits
//! the runtime ([`AppRoot::edit_runtime`]: its name, and for one on another
//! machine how it is reached, never its kind). Wherever a runtime's place is
//! set (the New form, the Add form, an Edit) the list's rules hold: one
//! runtime on this computer per Workspace, one machine and SSH port once per
//! Workspace, one daemon (machine, SSH port and folder) once in the list. Removing deletes nothing on
//! disk: its folder, daemon home, database and app files stay. A name is a
//! label: the open Workspace and its runtime are renamed too, and the new
//! name shows at once on its card and the page, while every sentence about
//! the connection keeps the name its link was started with. The open
//! Workspace is never removed and how its runtime is reached never changes,
//! `local` is never removed, and a save that fails takes the change back.
//! The page lists the Workspaces again after each.
//!
//! In an app process that does not hold the app home's lock
//! ([`AppRootOptions::list_read_only`]) the list is read and shown as
//! always and Workspaces open, but nothing is saved to the list, a create,
//! an edit and a remove are refused, and the shells and the page say so.
//!
//! Every shell the root builds gets a Workspace card ([`WorkspaceCard`]) at
//! the top of its left pane. Its menu's choices reach the root after the
//! menu's click, outside any update of the shell: a Workspace
//! ([`AppRoot::open_from_card`], the same switch as the page's), the page
//! with its New form ([`AppRoot::show_page_with_form`]), or the page
//! ([`AppRoot::show_page`]). The menu lists what the root's list holds as
//! it opens. A switch takes the notifications of the shell it drops off
//! the window.
//!
//! The page's operations over SSH run on the root's runner, one at a time
//! ([`runs`]): "Check the machine" ([`AppRoot::run_check`]), and an upgrade,
//! a reinstall or a restart of a runtime's daemon, each asked first
//! ([`AppRoot::run_steps`]). While such a run holds a machine and folder,
//! no Workspace whose runtime may reach the same daemon is opened.

mod runs;

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::future::Shared;
use futures::FutureExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, Styled as _,
    Subscription, WeakFocusHandle, Window,
};
use smithagents_center_host::{CenterTabHost, HostError};
use smithagents_client::remote::{parse_address, BundleRoots, InstallKind, Remote};
use smithagents_core::agent::Isolation;
use smithagents_core::intent::AgentDefaults;

use crate::app_state::{AppStateStore, APP_STATE_FILE_NAME};
use crate::engine::{Engine, OcclusionGuard, OverlayLayer};
use crate::layout_store::TITLE_BAR_HEIGHT_REMS;
use crate::link::LinkError;
use crate::persistence::PersistenceWorker;
use crate::remote_runner::RemoteRunner;
use crate::shell::{ActualTextSize, LargerText, Shell, ShellOptions, SmallerText, TabHostFactory};
use crate::shell_state::{ConnectionEvent, ConnectionState, IntentsState};
use crate::tabs::PlaceholderHost;
use crate::view_models::StatusMessage;
use crate::views::workspaces::{CloseForm, PageEvent, WorkspaceCard, WorkspacesPage};
use crate::workspace_vm::{
    entry_shown_name, folder_failed_text, isolation_push, name_to_store, other_shown_names,
    place_refused_text, runtime_in_sentence, runtime_name_refused, runtime_name_to_store,
    runtime_shown_name, runtime_to_show, save_failed_text, shown_name_at, shown_name_or_id,
    shown_names, validate_name, validate_runtime_name, workspace_rows, FormField, ADDRESS_INVALID,
    LAST_RUNTIME_TEXT, NEWER_KIND_TEXT, NEXT_CANNOT_STAND_FIRST_TEXT, OPEN_ANOTHER_FIRST,
    PORT_INVALID, SHOW_ANOTHER_FIRST, UNREADABLE_TEXT,
};
use crate::workspaces::{
    make_workspace_folder, save_for_switch, workspace_folder, AddRefused, Kept, LoadedList, Place,
    RemoveRefused, Runtime, RuntimeEntry, RuntimeId, RuntimeRef, SshRuntime, Workspace,
    WorkspaceId, WorkspaceList, WorkspacesStore, LIST_READ_ONLY_TEXT,
    MORE_RUNTIMES_UNREADABLE_TEXT, WORKSPACES_FILE,
};
use crate::AppPersistence;

gpui_kit::actions!(
    smithagents_app,
    [
        /// Show the start page, the list of Workspaces, over the open
        /// Workspace.
        ShowWorkspaces,
        /// Close the start page: back to the open Workspace.
        CloseWorkspaces,
    ]
);

/// Key context of the root view, for its key bindings.
pub const KEY_CONTEXT: &str = "SmithAgentsApp";

/// Why `local` is never removed: the row menu has no `Remove…` for it.
const LOCAL_STAYS_TEXT: &str = "This Workspace is built in and cannot be removed.";
/// Why the built-in Workspace's first runtime is never removed: no menu
/// offers it, so a person reads this only if a caller asks.
const BUILT_IN_RUNTIME_STAYS_TEXT: &str =
    "The built-in Workspace's first runtime is this computer and cannot be removed.";
/// Why a Workspace that is not in the list is neither renamed, edited nor
/// removed.
const NOT_LISTED_TEXT: &str = "That Workspace is no longer in the list.";
/// Why a runtime that is not in its Workspace's list is not edited.
const RUNTIME_NOT_LISTED_TEXT: &str = "That runtime is no longer in the list.";
/// Why an edit that would move a runtime to another kind of place is
/// refused: the Edit form never offers it.
const SAME_RUNTIME_TEXT: &str =
    "A runtime cannot be changed from this computer to another machine, or back.";

/// cmd-shift-o: ShowWorkspaces (KEY_CONTEXT); escape: CloseWorkspaces (the page's context).
/// Escape in the page's New form is CloseForm, in the form's context: it is
/// deeper than the page's, so its binding comes first, and the form's text
/// box, which handles Escape and passes it on, closes the form, not the page.
///
/// Call it after [`crate::shell::init`]. The menu bar shows ⇧⌘O on its
/// "Workspaces…" item ([`crate::shell::app_menus`]).
pub fn init(cx: &mut App) {
    let show_workspaces_key = if cfg!(target_os = "macos") {
        "cmd-shift-o"
    } else {
        "ctrl-shift-o"
    };
    cx.bind_keys([
        KeyBinding::new(show_workspaces_key, ShowWorkspaces, Some(KEY_CONTEXT)),
        KeyBinding::new(
            "escape",
            CloseWorkspaces,
            Some(crate::views::workspaces::KEY_CONTEXT),
        ),
        KeyBinding::new(
            "escape",
            CloseForm,
            Some(crate::views::workspaces::FORM_KEY_CONTEXT),
        ),
    ]);
}

/// Builds the options of the shell for a Workspace at one of its usable
/// runtimes, given with the Workspace's folder on this computer (the folder
/// of its app files and, when the runtime is this computer, its daemon
/// home).
pub type ShellFactory = Box<dyn FnMut(&Workspace, &Runtime, &Path) -> ShellOptions>;

/// Builds the Remote of a runtime on another machine (or of the New form's values).
pub type RemoteFactory = Box<dyn Fn(&SshRuntime) -> Arc<dyn Remote>>;

/// How the root reaches another machine.
pub struct RemoteOptions {
    /// The [`Remote`] of each runtime on another machine; `run`'s is over the
    /// system's `ssh` ([`crate::remote_options`]), tests bring their own.
    pub remotes: RemoteFactory,
    /// Where the daemon's bundles are found, for a copy to another machine.
    pub bundles: BundleRoots,
}

/// How to build an [`AppRoot`].
pub struct AppRootOptions {
    /// Where the app keeps its files: the list of Workspaces, and every
    /// Workspace's folder ([`workspace_folder`]).
    pub app_home: PathBuf,
    /// Builds the engine, once, as the root is built; `None` is
    /// [`PlaceholderHost`].
    pub tab_host: Option<TabHostFactory>,
    /// Builds the shell's options; the root puts the shell on its engine
    /// (it replaces their `tab_host`), names the Workspace (their
    /// `workspace_name`) and says whether its runtime is on another machine
    /// (their `workspace_is_remote`) and what its runtime is called in a
    /// sentence (their `runtime_name`).
    pub shells: ShellFactory,
    /// Another app process holds the app home's lock (`run` takes it, see
    /// [`crate::app_lock`]): the list is read and shown as always but never
    /// saved, and the shells and the page say so.
    pub list_read_only: bool,
    /// How the root reaches another machine.
    pub remote: RemoteOptions,
}

/// The main window's root view: the engine, the list of Workspaces, the
/// one shell, for the open Workspace, and the start page.
pub struct AppRoot {
    engine: Engine,
    app_home: PathBuf,
    shells: ShellFactory,
    shell: Entity<Shell>,
    /// The start page, drawn over the shell while `page_shown`.
    page: Entity<WorkspacesPage>,
    page_shown: bool,
    page_occlusion: Option<OcclusionGuard>,
    /// Tracked on the element that holds the shell: the focus entering it
    /// while the page is shown goes to the page.
    shell_area: FocusHandle,
    /// What had the focus when the page was shown, for the way back.
    focus_before_page: Option<WeakFocusHandle>,
    /// The one writer of the list's file: only the store that loaded the
    /// list may save it.
    store: WorkspacesStore,
    list: WorkspaceList,
    /// The notice of a list the store refuses to save, which every shell
    /// says: one that could not be read or set aside (held), or one another
    /// app process holds (read-only). It decides whether a switch saves.
    unsaved_notice: Option<String>,
    /// What loading the list at launch found, of any kind (set aside, held
    /// or read-only), which the start page says for the whole run.
    launch_notice: Option<String>,
    /// The Workspace the shell is for.
    open_id: WorkspaceId,
    /// The runtime of the open Workspace the shell shows, and is connected
    /// to.
    shown: RuntimeId,
    /// Shared background coalescing writer (installed in desktop `run`, optional in tests).
    persistence: Option<Arc<PersistenceWorker>>,
    /// How the root reaches another machine.
    remote: RemoteOptions,
    /// Where the page's operations over SSH run: started as the root is
    /// built, shut down off the UI thread.
    runner: Option<RemoteRunner>,
    /// Shared handle to await an already-started non-blocking runner shutdown
    /// if `on_release` ran before `on_app_quit`.
    runner_shutdown: Option<Shared<futures::future::LocalBoxFuture<'static, ()>>>,
    /// The page's operation under way, and what the root keeps of the
    /// operations that ended.
    runs: runs::Runs,
    /// Pending async confirmed save of `app-workspaces.json`, when `persistence` is active.
    list_save_task: Option<gpui_kit::Task<()>>,
    /// Changes of the list the page asked for while a save of it was in
    /// flight, in order: each is handled again when that save completes.
    held_events: VecDeque<PageEvent>,
    /// A Workspace was opened while a save of the list was in flight: the
    /// one open then is made `last_opened`, and saved, once that save
    /// completes.
    last_opened_waits: bool,
    /// A failed save put back a key an Isolation choice had forgotten, and
    /// the list was cleared of it again: the file may still hold the key, so
    /// the next connect of such a runtime saves the list.
    chosen_key_unsaved: bool,
    /// A connect wanted that save while another save of the list was in
    /// flight: it is made once that save completes.
    chosen_save_waits: bool,
    /// The removal whose save is in flight, to drop its repeat.
    saving_removal: Option<PageEvent>,
    /// The runtimes whose kept isolation is on its way to their daemon: a
    /// push is sent once at a time for each ([`AppRoot::push_isolation`]).
    isolation_pushes: HashSet<(WorkspaceId, RuntimeId)>,
    /// The runtimes whose Isolation was chosen in Settings in this session:
    /// whatever the list keeps for them is forgotten, never pushed.
    isolation_chosen_here: HashSet<(WorkspaceId, RuntimeId)>,
    /// The shown shell's connection, heard for its connects; replaced with
    /// the shell.
    connection_watch: Subscription,
    _subscriptions: Vec<Subscription>,
}

impl AppRoot {
    /// Builds the engine from `options.tab_host` and attaches it to `window`,
    /// loads the list of Workspaces from the app home, then builds the shell
    /// from `options.shells` for the Workspace opened at launch, on the
    /// engine. A notice from loading the list goes to the shell's status
    /// bar, and is kept for the start page.
    pub fn new(options: AppRootOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let AppRootOptions {
            app_home,
            tab_host,
            mut shells,
            list_read_only,
            remote,
        } = options;
        let host = match tab_host {
            Some(factory) => factory(cx),
            None => Box::new(PlaceholderHost) as Box<dyn CenterTabHost>,
        };
        let engine = Engine::new(host);
        crate::views::overlay::register_window_engine(window, &engine, cx);
        // A failure is the shell's to say: its own attach answers the same.
        if let Err(e) = engine.attach(&*window) {
            // The error's text can hold what the engine reports: its kind only.
            let kind = match e {
                HostError::InvalidPort => "invalid port",
                HostError::Serialize(_) => "serialize",
                HostError::InvalidOrigin => "invalid origin",
                HostError::EmptyBootValue => "empty boot value",
                HostError::Engine(_) => "engine",
            };
            tracing::debug!("the web engine cannot attach to the window: {kind}");
        }
        let window_handle = window.window_handle();

        let mut store = if list_read_only {
            WorkspacesStore::read_only(&app_home)
        } else {
            WorkspacesStore::new(&app_home)
        };
        let LoadedList { list, notice } = store.load();
        let unsaved_notice = notice
            .clone()
            .filter(|_| store.is_held() || store.is_read_only());
        let launch_notice = notice.clone();
        let workspace = list.at_launch().clone();
        // At the runtime it showed last, or its first usable one; nothing is
        // written to its `app-state.json`.
        let remembered =
            AppStateStore::new(&workspace_folder(&app_home, &workspace.id)).shown_runtime();
        // The Workspace opened at launch is one this version opens, so it has
        // a usable runtime; the built-in Workspace stands in should it not.
        let (workspace, runtime) = match runtime_to_show(&workspace, remembered.as_deref()) {
            Some(runtime) => {
                let runtime = runtime.clone();
                (workspace, runtime)
            }
            None => {
                let local = Workspace::local();
                let runtime = Runtime::first_of(&local.id, Place::ThisComputer);
                (local, runtime)
            }
        };
        tracing::info!(workspace = %workspace.id, runtime = %runtime.id, "opening the Workspace");
        let persistence = cx.try_global::<AppPersistence>().map(|p| p.0.clone());
        let shell = build_shell(
            &mut shells,
            &engine,
            &app_home,
            &workspace,
            &runtime,
            window,
            cx,
        );
        let connection_watch = watch_connect(&shell, &workspace.id, &runtime.id, cx);
        if let Some(notice) = notice {
            say_lasting(&shell, notice, cx);
        }
        let page = cx.new(|cx| WorkspacesPage::new(window, cx));
        let shell_area = cx.focus_handle();

        let subscriptions = vec![
            cx.subscribe_in(&page, window, |this, _, event: &PageEvent, window, cx| {
                this.on_page_event(event, window, cx)
            }),
            // The focus never rests in the shell while the page is shown:
            // the title bar is the shell's, and a click there would give the
            // shell under the page the focus, so its keys would act on what
            // is hidden. Only the shell is guarded: what the Kit draws beside
            // the root (a dialog over the page) keeps the focus it takes.
            // The page takes it in its New form's field while that is open,
            // so the next Escape closes the form, not the page.
            cx.on_focus_in(&shell_area, window, |this, window, cx| {
                if this.page_shown {
                    tracing::debug!(
                        "the shell took the focus under the start page; giving it to the page"
                    );
                    this.page.update(cx, |page, cx| page.focus(window, cx));
                }
            }),
            // The guard above acts on the next drawn frame. When the focus is
            // lost altogether (a dialog over the page closes, or a focused
            // field on the page goes away), the shell's own fallback gives
            // the shell the focus within that frame, and nothing need draw
            // another. So, once the frame is done, the page takes the focus
            // if the shell has it or nothing does: run then, this wins over
            // the fallback whichever of the two hears the loss first.
            cx.on_focus_lost(window, |this, window, cx| {
                if !this.page_shown {
                    return;
                }
                cx.defer_in(window, |this, window, cx| {
                    let lost = window.focused(cx).is_none()
                        || this.shell_area.contains_focused(window, cx);
                    if this.page_shown && lost {
                        tracing::debug!(
                            "the focus was lost under the start page; giving it to the page"
                        );
                        this.page.update(cx, |page, cx| page.focus(window, cx));
                    }
                });
            }),
            // The app quits (a signal, or the system's own Quit) with the
            // window still open.
            cx.on_app_quit(|this, cx| {
                let runner = this.shut_down_sync(cx);
                let existing = this.runner_shutdown.clone();
                let persistence = this.persistence.clone();
                // The join blocks, so it runs on the background executor.
                let joining = runner.map(|runner| cx.background_spawn(runner.shutdown_async()));
                async move {
                    if let Some(joining) = joining {
                        joining.await;
                    }
                    if let Some(task) = existing {
                        task.await;
                    }
                    if let Some(persistence) = persistence {
                        if !persistence.flush_async(Duration::from_secs(2)).await {
                            tracing::warn!("timed out flushing persistence writes before quit");
                        }
                    }
                }
            }),
            // Closing the window (and Quit, which closes it first) releases
            // the root before the app quits.
            cx.on_release(move |this, cx| {
                crate::views::overlay::unregister_window_engine(window_handle, cx);
                if let Some(runner) = this.shut_down_sync(cx) {
                    let task = cx.background_spawn(runner.shutdown_async());
                    this.runner_shutdown = Some(task.boxed_local().shared());
                }
            }),
        ];
        Self {
            engine,
            app_home,
            shells,
            shell,
            page,
            page_shown: false,
            page_occlusion: None,
            shell_area,
            focus_before_page: None,
            store,
            list,
            unsaved_notice,
            launch_notice,
            open_id: workspace.id,
            shown: runtime.id,
            persistence,
            remote,
            runner: RemoteRunner::start()
                .inspect_err(|err| tracing::warn!(kind = ?err.kind(), "cannot start remote runner"))
                .ok(),
            runner_shutdown: None,
            runs: runs::Runs::default(),
            list_save_task: None,
            held_events: VecDeque::new(),
            last_opened_waits: false,
            chosen_key_unsaved: false,
            chosen_save_waits: false,
            saving_removal: None,
            isolation_pushes: HashSet::new(),
            isolation_chosen_here: HashSet::new(),
            connection_watch,
            _subscriptions: subscriptions,
        }
    }

    /// The Workspace the shell is for.
    pub fn open_id(&self) -> &WorkspaceId {
        &self.open_id
    }

    /// The runtime of the open Workspace the shell shows, and is connected
    /// to.
    pub fn shown_runtime(&self) -> &RuntimeId {
        &self.shown
    }

    /// The Workspaces this app knows.
    pub fn list(&self) -> &WorkspaceList {
        &self.list
    }

    pub fn shell(&self) -> &Entity<Shell> {
        &self.shell
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// The start page.
    pub fn page(&self) -> &Entity<WorkspacesPage> {
        &self.page
    }

    /// How the root reaches another machine.
    pub fn remote(&self) -> &RemoteOptions {
        &self.remote
    }

    /// Whether the start page is drawn over the shell.
    pub fn page_shown(&self) -> bool {
        self.page_shown
    }

    /// Hides the chat pages, lists the Workspaces on the page and focuses it.
    /// What had the focus is remembered, for the way back.
    ///
    /// The page says once, above the rows, what loading the list at launch
    /// found, for the whole run: that it was set aside, or that its changes
    /// are not saved (it could not be read or set aside, or another app
    /// process holds it). The status bar that said it at launch is under the
    /// page, and a later status may have replaced it there.
    ///
    /// Shown again while it is shown, the page keeps its open form (New,
    /// Rename or Edit), what was typed in it and a focus already on the
    /// page.
    pub fn show_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(workspace = %self.open_id, "showing the start page");
        self.list_on_page(cx);
        let notice = self.launch_notice.clone();
        self.page.update(cx, |page, cx| page.set_notice(notice, cx));
        if self.page_occlusion.is_none() {
            self.page_occlusion = Some(self.engine.occlude(OverlayLayer::WorkspacesPage));
        }
        if !self.page_shown {
            self.focus_before_page = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.page_shown = true;
        if !self.page.focus_handle(cx).contains_focused(window, cx) {
            self.page.update(cx, |page, cx| page.focus(window, cx));
        }
        cx.notify();
    }

    /// The page, with the New form open (the card's "New Workspace…"). A New
    /// form already open stays, with what was typed in it, as ⇧⌘O keeps it;
    /// a Rename or an Edit form gives way to it. It is the page's own New Workspace:
    /// what a create then does where the list is held or read-only is the
    /// root's, as for the page's button.
    pub fn show_page_with_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_page(window, cx);
        self.page.update(cx, |page, cx| page.open_form(window, cx));
    }

    /// The page, with the Add form of the open Workspace (the Runtime
    /// selector's "Add runtime…"). An Add form of that Workspace already
    /// open stays, with what was typed in it; where the Workspace may have
    /// no more runtimes, or is no longer listed, the page shows with no
    /// form.
    pub fn show_page_with_add_runtime(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_page(window, cx);
        let workspace = self.open_id.clone();
        self.page
            .update(cx, |page, cx| page.open_add_runtime(&workspace, window, cx));
    }

    /// A Workspace chosen in the card's menu: [`AppRoot::open_workspace`],
    /// which does nothing for the open one. The card is under the start
    /// page, but its menu, opened before ⇧⌘O showed the page, stays drawn
    /// over it: a choice made there is the page's own `Open`, which closes
    /// the page as well.
    ///
    /// That menu lists the Workspaces as they were when it opened: one
    /// removed on the page since is no longer a Workspace this version
    /// opens, and choosing it does nothing at all, so the page and a form
    /// open on it, with what was typed, stay.
    ///
    /// A Workspace that steps under way keep from opening
    /// ([`AppRoot::open_workspace`]) is not opened either, and the status
    /// bar says to wait for them.
    pub(crate) fn open_from_card(
        &mut self,
        id: &WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.list.workspace(id).is_none() {
            tracing::debug!(workspace = %id, "chosen in the card's menu, but no longer listed");
            return;
        }
        // Not while steps under way hold its runtime's machine and folder
        // (S1); the status bar says why.
        let held = self
            .list
            .workspace(id)
            .is_some_and(|chosen| self.held_by_a_run(chosen));
        if held && *id != self.open_id {
            tracing::debug!(workspace = %id, "chosen in the card's menu while steps hold its runtime");
            let state = self.shell.read(cx).state().clone();
            state.update(cx, |state, cx| {
                state.set_status(StatusMessage::info(crate::check_vm::ONE_OPERATION_TEXT), cx)
            });
            return;
        }
        if self.page_shown {
            self.on_page_event(&PageEvent::Open(id.clone()), window, cx);
        } else {
            self.open_workspace(id, window, cx);
        }
    }

    /// Gives the page the cards of the list as it is now: they are a
    /// snapshot, taken again after every change to the list while it shows.
    fn list_on_page(&mut self, cx: &mut Context<Self>) {
        let rows = workspace_rows(&self.list, &self.open_id, &self.shown, &self.app_home);
        let open_name = self.open_name();
        self.page
            .update(cx, |page, cx| page.set_list(rows, open_name, cx));
        // What a run holds is of the list as it is now.
        let busy = self.busy();
        self.page.update(cx, |page, cx| page.set_busy(busy, cx));
    }

    /// Shows the chat pages again and gives the focus back to what had it
    /// when the page was shown, when that is still drawn; else to the
    /// shell. The open form closes with the page.
    pub fn hide_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(workspace = %self.open_id, "closing the start page");
        self.page_shown = false;
        // A form whose change waits for its answer stays: the answer is for
        // it, and the page shows it still saving when it is shown again.
        self.page.update(cx, |page, cx| page.cancel_form(cx));
        // A daemon's log is kept only while the page shows it.
        self.log_hidden(cx);
        self.page_occlusion = None;
        let before = self
            .focus_before_page
            .take()
            .and_then(|weak| weak.upgrade())
            .filter(|focus| focus.is_rendered(window));
        match before {
            Some(focus) => focus.focus(window, cx),
            None => self.shell.update(cx, |shell, cx| shell.focus(window, cx)),
        }
        cx.notify();
    }

    /// `Open` (or `Back to it`, which opens nothing) then closes the page;
    /// `Back` closes it; `Create` creates a Workspace, whose failure the
    /// form says, the page and the form staying; a new Workspace whose
    /// runtime is another machine is saved and opened as any other, and
    /// then Install's question is asked for its runtime
    /// ([`AppRoot::ask_install`]). `Rename` and `EditRuntime`
    /// close their form once saved, else the form says why; `Remove` leaves the page
    /// shown, which says why when it failed. `Check` checks a machine
    /// ([`AppRoot::run_check`]), the page saying why when it is refused;
    /// `ClosePanel` takes the page's panel away. This runs after the page's
    /// update, never inside the shell's, so the switch may drop the shell.
    /// After a switch the new shell has the focus: what had it before was
    /// the old shell's.
    ///
    /// `Ask` asks the question before a runtime's daemon is changed, `Steps`
    /// runs what the question's own button confirmed, and `TryAgain` asks
    /// that question again ([`runs`]). `CancelCopy` ends the copy of the
    /// steps under way, and nothing else of them. `ShowLog` reads the log
    /// of a runtime's daemon and shows it ([`AppRoot::show_daemon_log`]),
    /// the page saying why when it is refused; `StepsLog` does so for the
    /// runtime the steps shown are of.
    fn handle_page_event(
        &mut self,
        event: &PageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PageEvent::Open(id) => {
                let before = self.open_id.clone();
                self.open_workspace(id, window, cx);
                if self.open_id != before {
                    self.focus_before_page = None;
                }
                self.hide_page(window, cx);
            }
            PageEvent::Back => self.hide_page(window, cx),
            PageEvent::Create {
                name,
                runtime_name,
                place,
                isolation,
            } => {
                // The list is asked first: a place it refuses shows under its
                // field, and nothing is created.
                if let Some((field, text)) = self.place_refusal(None, None, place) {
                    self.page
                        .update(cx, |page, cx| page.form_refused(field, text, cx));
                    return;
                }
                if let Some(worker) = self.persistence.clone() {
                    self.create_workspace_async(
                        worker,
                        name.clone(),
                        (runtime_name.clone(), place.clone(), *isolation),
                        window,
                        cx,
                    );
                } else {
                    let created = self.create_workspace(
                        name.clone(),
                        runtime_name.clone(),
                        place.clone(),
                        *isolation,
                        window,
                        cx,
                    );
                    // A new Workspace whose runtime is another machine is saved
                    // and open: Install's question follows.
                    if let (Ok(id), Place::Ssh(_)) = (&created, place) {
                        self.ask_install(id, window, cx);
                    }
                    if let Err(text) = created {
                        self.page.update(cx, |page, cx| page.form_failed(text, cx));
                    }
                }
            }
            PageEvent::Rename { id, name } => {
                if let Some(worker) = self.persistence.clone() {
                    self.rename_workspace_async(worker, id.clone(), name.clone(), window, cx);
                } else {
                    let renamed = self.rename_workspace(id, name.clone(), cx);
                    self.page.update(cx, |page, cx| match renamed {
                        Ok(()) => page.close_form(cx),
                        Err(text) => page.form_failed(text, cx),
                    });
                }
            }
            PageEvent::EditRuntime {
                workspace,
                runtime,
                name,
                place,
            } => {
                if let Some((field, text)) = self.edit_place_refusal(workspace, runtime, place) {
                    self.page
                        .update(cx, |page, cx| page.form_refused(field, text, cx));
                    return;
                }
                if let Some(worker) = self.persistence.clone() {
                    self.edit_runtime_async(
                        worker,
                        workspace.clone(),
                        runtime.clone(),
                        name.clone(),
                        place.clone(),
                        window,
                        cx,
                    );
                } else {
                    let edited =
                        self.edit_runtime(workspace, runtime, name.clone(), place.clone(), cx);
                    self.page.update(cx, |page, cx| match edited {
                        Ok(()) => page.close_form(cx),
                        Err(text) => page.form_failed(text, cx),
                    });
                }
            }
            PageEvent::AddRuntime {
                workspace,
                name,
                place,
                isolation,
            } => {
                // The list is asked first, then the name against the
                // Workspace's runtimes: each refusal shows under its field.
                if let Some((field, text)) = self.place_refusal(Some(workspace), None, place) {
                    self.page
                        .update(cx, |page, cx| page.form_refused(field, text, cx));
                    return;
                }
                let checked = match name.as_deref().map(validate_runtime_name).transpose() {
                    Ok(checked) => checked.flatten(),
                    Err(text) => {
                        self.page.update(cx, |page, cx| {
                            page.form_refused(FormField::RuntimeName, text.to_owned(), cx)
                        });
                        return;
                    }
                };
                if let Some(text) = self.add_name_refusal(workspace, checked, place) {
                    self.page.update(cx, |page, cx| {
                        page.form_refused(FormField::RuntimeName, text, cx)
                    });
                    return;
                }
                if let Some(worker) = self.persistence.clone() {
                    self.add_runtime_async(
                        worker,
                        workspace.clone(),
                        (name.clone(), place.clone(), *isolation),
                        window,
                        cx,
                    );
                    return;
                }
                match self.add_runtime(workspace, name.clone(), place.clone(), *isolation, cx) {
                    Ok(added) => {
                        let ssh = matches!(place, Place::Ssh(_));
                        self.runtime_added(workspace, &added, ssh, window, cx);
                    }
                    Err(text) => self.page.update(cx, |page, cx| page.form_failed(text, cx)),
                }
            }
            PageEvent::Remove(id) => {
                if let Some(worker) = self.persistence.clone() {
                    self.remove_workspace_async(worker, id.clone(), window, cx);
                } else if let Err(text) = self.remove_workspace(id, cx) {
                    self.page
                        .update(cx, |page, cx| page.remove_failed(text, cx));
                }
            }
            PageEvent::Check(target) => {
                if let Err(text) = self.run_check(target.clone(), window, cx) {
                    self.page
                        .update(cx, |page, cx| page.operation_failed(text, cx));
                }
            }
            PageEvent::ClosePanel => {
                // Steps whose "Connect" row was still followed go with it;
                // steps that come back from under a log they were left for
                // are still shown, and followed on.
                let steps_back = self.page.update(cx, |page, cx| page.close_panel(cx));
                if !steps_back {
                    self.panel_goes();
                }
            }
            PageEvent::CancelCopy => self.cancel_copy(cx),
            PageEvent::Ask {
                workspace,
                runtime,
                kind,
            } => self.ask_about(workspace, runtime, *kind, window, cx),
            PageEvent::Steps {
                workspace,
                runtime,
                kind,
                asked,
            } => self.question_confirmed(workspace, runtime, *kind, *asked, window, cx),
            PageEvent::TryAgain => self.try_again(window, cx),
            PageEvent::ShowLog { workspace, runtime } => {
                if let Err(text) = self.show_daemon_log(workspace, runtime, window, cx) {
                    self.page
                        .update(cx, |page, cx| page.operation_failed(text, cx));
                }
            }
            PageEvent::StepsLog => self.steps_log(window, cx),
            PageEvent::RemoveRuntime { workspace, runtime } => {
                if let Some(worker) = self.persistence.clone() {
                    self.remove_runtime_async(
                        worker,
                        workspace.clone(),
                        runtime.clone(),
                        window,
                        cx,
                    );
                } else if let Err(text) = self.remove_runtime(workspace, runtime, cx) {
                    self.page
                        .update(cx, |page, cx| page.remove_failed(text, cx));
                }
            }
        }
    }

    /// Adds a Workspace whose one runtime is at `place`, named
    /// `runtime_name` (blank or `None` is no name), makes its folder on
    /// this computer (0700, and `app-workspaces/` 0700 when missing), saves
    /// the list, then opens it and hides the page.
    /// No failure leaves an entry without a folder, nor a folder this call
    /// made without an entry:
    ///
    /// - A folder that cannot be made (or something that is not a folder in
    ///   its place) takes the entry back out and answers
    ///   [`folder_failed_text`].
    /// - A failed save takes the entry back out, removes the Workspace's
    ///   folder when this call made it and it is still empty, and answers
    ///   [`save_failed_text`].
    /// - In an app process that does not hold the app home's lock, a create
    ///   is refused before anything is done, with [`LIST_READ_ONLY_TEXT`].
    /// - On a list that could not be read or set aside, which is never
    ///   written, a create is refused before anything is done, with
    ///   [`save_failed_text`] of the store's refusal: no folder is made.
    ///
    /// The name is checked again ([`validate_name`]), and so are the
    /// runtime's name ([`validate_runtime_name`]) and the ports and the
    /// address of a runtime on another machine, which the file would not
    /// read back otherwise: a refused one answers its sentence and adds
    /// nothing. Nothing opens after a failure. A `app-workspaces/` the
    /// owner made with another mode keeps it.
    ///
    /// # Errors
    ///
    /// The sentence to show, for each refusal above and for a failed save.
    pub fn create_workspace(
        &mut self,
        name: String,
        runtime_name: Option<String>,
        place: Place,
        isolation: Option<Isolation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<WorkspaceId, String> {
        let (id, made) = self.create_in_list(name, runtime_name, place, isolation)?;
        if let Err(e) = self.store.save(&self.list) {
            tracing::warn!(
                workspace = %id,
                kind = ?e.kind(),
                "cannot save the list of Workspaces"
            );
            self.list.remove(&id);
            self.remove_folder_made(&id, made);
            return Err(save_failed_text(&e));
        }
        self.open_workspace(&id, window, cx);
        self.focus_before_page = None;
        // The Create's own answer closes its form, saving or not.
        self.page.update(cx, |page, cx| page.close_form(cx));
        self.hide_page(window, cx);
        Ok(id)
    }

    /// What a create does before it saves ([`AppRoot::create_workspace`]):
    /// its checks, then the entry added to the list and its folder made.
    /// Answers the new id and whether this call made the folder; refused,
    /// the list as it was and no folder made.
    fn create_in_list(
        &mut self,
        name: String,
        runtime_name: Option<String>,
        place: Place,
        isolation: Option<Isolation>,
    ) -> Result<(WorkspaceId, bool), String> {
        if self.store.is_read_only() {
            tracing::info!("not creating a Workspace: another app process holds the list");
            return Err(LIST_READ_ONLY_TEXT.to_owned());
        }
        if let Err(e) = self.store.writable() {
            tracing::info!(kind = ?e.kind(), "not creating a Workspace: the list cannot be written");
            return Err(save_failed_text(&e));
        }
        let name = validate_name(&name).map_err(str::to_owned)?;
        let runtime_name = match runtime_name {
            Some(runtime_name) => validate_runtime_name(&runtime_name).map_err(str::to_owned)?,
            None => None,
        };
        if let Some(text) = runtime_refused(&place) {
            return Err(text.to_owned());
        }
        // A machine and folder that are already a runtime anywhere in the
        // list: one daemon belongs to one Workspace.
        if let Some((_, text)) = self.place_refusal(None, None, &place) {
            return Err(text);
        }
        let here = matches!(place, Place::ThisComputer);
        let id = self.list.add(name, runtime_name, place, isolation);
        if here {
            tracing::info!(workspace = %id, "creating a Workspace with a runtime on this computer");
        } else {
            tracing::info!(workspace = %id, "creating a Workspace with a runtime on another machine");
        }
        let made = match make_workspace_folder(&self.app_home, &id) {
            Ok(made) => made,
            Err((folder, e)) => {
                tracing::warn!(workspace = %id, kind = ?e.kind(), "cannot create the Workspace's folder");
                self.list.remove(&id);
                return Err(folder_failed_text(&folder, &e));
            }
        };
        Ok((id, made))
    }

    /// Gives Workspace `id` the name `name`, checked and trimmed again
    /// ([`validate_name`]), and saves the list through the store that loaded
    /// it; the page lists the Workspaces again. A name sent as the form
    /// showed the one the file holds, unchanged, keeps that one as it is
    /// ([`name_to_store`]). Its runtimes are not
    /// touched: one this version cannot use is written back as it was read.
    /// Nothing on disk but `app-workspaces.json` is touched. The open
    /// Workspace is renamed too: a name is a label, which its card and the
    /// shell's state take at once, once saved (`open_workspace_changed`).
    /// Refused, the list as it was:
    ///
    /// - in an app process that does not hold the app home's lock, with
    ///   [`LIST_READ_ONLY_TEXT`];
    /// - a name the check refuses, with its sentence;
    /// - a Workspace that is no longer listed.
    ///
    /// A save that fails (it always does on a list that could not be read
    /// or set aside) takes the change back and answers [`save_failed_text`];
    /// the card has not changed.
    ///
    /// # Errors
    ///
    /// The sentence to show, for each refusal above and for a failed save.
    pub fn rename_workspace(
        &mut self,
        id: &WorkspaceId,
        name: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let before = self.rename_in_list(id, name)?;
        self.save_change(before, cx)
    }

    /// What a rename does before it saves ([`AppRoot::rename_workspace`]):
    /// its checks, then the list changed. Answers the list as it was before;
    /// refused, the list as it was.
    fn rename_in_list(&mut self, id: &WorkspaceId, name: String) -> Result<WorkspaceList, String> {
        if self.store.is_read_only() {
            tracing::info!(workspace = %id, "not renaming: another app process holds the list");
            return Err(LIST_READ_ONLY_TEXT.to_owned());
        }
        let name = validate_name(&name).map_err(str::to_owned)?;
        let name = match self.list.get(id) {
            Some(listed) => name_to_store(&listed.name, name),
            None => name,
        };
        let before = self.list.clone();
        if !self.list.rename(id, name) {
            return Err(NOT_LISTED_TEXT.to_owned());
        }
        tracing::info!(workspace = %id, "renaming a Workspace");
        Ok(before)
    }

    /// Gives the runtime `runtime` of Workspace `workspace` the name `name`,
    /// checked and trimmed again ([`validate_runtime_name`]; blank or `None`
    /// is no name; sent as the form showed the one the file holds,
    /// unchanged, that one as it is, [`runtime_name_to_store`]), and the
    /// place `place`, of the kind it has (for one on
    /// another machine its ports and address checked again, as a create's
    /// are); and saves the list through the store that loaded it; the page
    /// lists the Workspaces again. The Workspace's name, its other runtimes
    /// and every other entry are not touched. Nothing on disk but
    /// `app-workspaces.json` is touched. For the runtime the shell shows only
    /// the name changes, which its card and the page show at once, once
    /// saved; its link goes on as it was started. A runtime the shell does
    /// not show takes any place of its kind. Refused, the list as it was:
    ///
    /// - in an app process that does not hold the app home's lock, with
    ///   [`LIST_READ_ONLY_TEXT`];
    /// - for the runtime the shell shows, any place but the one it has,
    ///   whatever a form sends, with [`SHOW_ANOTHER_FIRST`]: how the
    ///   runtime the shell is connected to is reached does not change while
    ///   it is shown;
    /// - a name or a value the checks refuse, with its sentence;
    /// - a Workspace or a runtime that is no longer listed;
    /// - a runtime this version cannot use, which is never edited, with
    ///   [`NEWER_KIND_TEXT`] or [`UNREADABLE_TEXT`];
    /// - a runtime whose place steps under way hold
    ///   ([`AppRoot::runtime_held_by_a_run`]), with `ONE_OPERATION_TEXT`;
    /// - a place of the other kind: a runtime never moves between this
    ///   computer and another machine;
    /// - a name another runtime of the Workspace is shown by
    ///   ([`runtime_name_refused`]'s sentence), unless it is the name the
    ///   runtime was shown by already.
    ///
    /// A save that fails (it always does on a list that could not be read
    /// or set aside) takes the change back and answers [`save_failed_text`].
    ///
    /// # Errors
    ///
    /// The sentence to show, for each refusal above and for a failed save.
    pub fn edit_runtime(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        name: Option<String>,
        place: Place,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let before = self.edit_in_list(workspace, runtime, name, place)?;
        self.save_change(before, cx)
    }

    /// What an edit does before it saves ([`AppRoot::edit_runtime`]): its
    /// checks, then the list changed. Answers the list as it was before;
    /// refused, the list as it was.
    fn edit_in_list(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        name: Option<String>,
        place: Place,
    ) -> Result<WorkspaceList, String> {
        if self.store.is_read_only() {
            tracing::info!(workspace = %workspace, "not editing a runtime: another app process holds the list");
            return Err(LIST_READ_ONLY_TEXT.to_owned());
        }
        if *workspace == self.open_id && *runtime == self.shown {
            // Found by its id; one that is not listed, or that this
            // version cannot use, is refused below.
            let listed = self
                .list
                .get(workspace)
                .and_then(|open| {
                    open.runtimes()
                        .iter()
                        .find(|entry| entry.id() == Some(runtime))
                })
                .and_then(RuntimeEntry::known);
            if listed.is_some_and(|listed| listed.place != place) {
                return Err(SHOW_ANOTHER_FIRST.to_owned());
            }
        }
        let name = match name {
            Some(name) => validate_runtime_name(&name).map_err(str::to_owned)?,
            None => None,
        };
        if let Some(text) = runtime_refused(&place) {
            return Err(text.to_owned());
        }
        let Some(listed) = self.list.get(workspace) else {
            return Err(NOT_LISTED_TEXT.to_owned());
        };
        // Found by its id: where it stands may have changed.
        let Some(index) = listed
            .runtimes()
            .iter()
            .position(|entry| entry.id() == Some(runtime))
        else {
            return Err(RUNTIME_NOT_LISTED_TEXT.to_owned());
        };
        if let RuntimeEntry::Kept { why, .. } = &listed.runtimes()[index] {
            return Err(match why {
                Kept::NewerKind => NEWER_KIND_TEXT,
                Kept::Unreadable => UNREADABLE_TEXT,
            }
            .to_owned());
        }
        // Steps that hold its place: nothing is written until they end.
        if listed.runtimes()[index]
            .known()
            .is_some_and(|known| self.runtime_held_by_a_run(known))
        {
            return Err(crate::check_vm::ONE_OPERATION_TEXT.to_owned());
        }
        // A place the list refuses: another runtime of the Workspace has the
        // machine, or any runtime has the machine and folder. A place the
        // runtime has already is never refused again.
        if let Some((_, text)) = self.edit_place_refusal(workspace, runtime, &place) {
            return Err(text);
        }
        let stored = listed.runtimes()[index]
            .known()
            .and_then(|known| known.name.as_deref());
        let name = runtime_name_to_store(stored, name);
        // The name it was shown by until now.
        let was = entry_shown_name(listed, index);
        let before = self.list.clone();
        if !self.list.update_runtime(workspace, runtime, name, place) {
            return Err(SAME_RUNTIME_TEXT.to_owned());
        }
        // The name it is now shown by, against the others'.
        let taken = self.list.get(workspace).and_then(|edited| {
            let shown = edited.runtimes()[index]
                .known()
                .map(runtime_shown_name)
                .unwrap_or_default();
            runtime_name_refused(&other_shown_names(edited, index), was.as_deref(), &shown)
        });
        if let Some(text) = taken {
            self.list = before;
            return Err(text);
        }
        tracing::info!(workspace = %workspace, "editing a runtime");
        Ok(before)
    }

    /// Adds to Workspace `workspace` a runtime named `name` (checked and
    /// trimmed again, [`validate_runtime_name`]; blank or `None` is no name)
    /// at `place`, saves the list through the store that loaded it, and
    /// answers the new runtime's id; the page lists the Workspaces again and
    /// the open Workspace's card is given it anew. The shell, its link and
    /// the runtime it shows are not touched, and no `ssh` runs. For this
    /// computer the Workspace's folder is made when it is missing
    /// ([`make_workspace_folder`]), and is the daemon's home as it stands,
    /// with what it holds. Refused, the list as it was:
    ///
    /// - in an app process that does not hold the app home's lock, with
    ///   [`LIST_READ_ONLY_TEXT`]; on a list that cannot be written, with
    ///   [`save_failed_text`] of the store's refusal;
    /// - a Workspace that is no longer listed;
    /// - a Workspace whose `more_runtimes` another version wrote and this
    ///   one cannot read, with [`MORE_RUNTIMES_UNREADABLE_TEXT`];
    /// - a name or a value the checks refuse, with its sentence;
    /// - a place the list refuses ([`place_refused_text`]'s sentence: too
    ///   many runtimes, this computer twice, a machine twice, a daemon of
    ///   another runtime);
    /// - a name another runtime of the Workspace is shown by
    ///   ([`runtime_name_refused`], whatever the runtime is shown by when it
    ///   has no name);
    /// - a folder that cannot be made ([`folder_failed_text`]).
    ///
    /// A save that fails takes the runtime back out, removes a folder this
    /// call made when it is still empty, and answers [`save_failed_text`].
    ///
    /// # Errors
    ///
    /// The sentence to show, for each refusal above and for a failed save.
    pub fn add_runtime(
        &mut self,
        workspace: &WorkspaceId,
        name: Option<String>,
        place: Place,
        isolation: Option<Isolation>,
        cx: &mut Context<Self>,
    ) -> Result<RuntimeId, String> {
        let added = self.add_runtime_in_list(workspace, name, place, isolation)?;
        if let Err(text) = self.save_change(added.before, cx) {
            self.remove_folder_made(workspace, added.made);
            return Err(text);
        }
        Ok(added.id)
    }

    /// What an Add does before it saves ([`AppRoot::add_runtime`]): its
    /// checks, then the folder made when it is this computer's and missing,
    /// then the runtime added to the list. Refused, the list as it was and
    /// no folder made.
    fn add_runtime_in_list(
        &mut self,
        workspace: &WorkspaceId,
        name: Option<String>,
        place: Place,
        isolation: Option<Isolation>,
    ) -> Result<AddedRuntime, String> {
        if self.store.is_read_only() {
            tracing::info!(workspace = %workspace, "not adding a runtime: another app process holds the list");
            return Err(LIST_READ_ONLY_TEXT.to_owned());
        }
        if let Err(e) = self.store.writable() {
            tracing::info!(workspace = %workspace, kind = ?e.kind(), "not adding a runtime: the list cannot be written");
            return Err(save_failed_text(&e));
        }
        if self.list.get(workspace).is_none() {
            return Err(NOT_LISTED_TEXT.to_owned());
        }
        let name = match name {
            Some(name) => validate_runtime_name(&name).map_err(str::to_owned)?,
            None => None,
        };
        if let Some(text) = runtime_refused(&place) {
            return Err(text.to_owned());
        }
        if let Some((_, text)) = self.place_refusal(Some(workspace), None, &place) {
            return Err(text);
        }
        if let Some(text) = self.add_name_refusal(workspace, name.clone(), &place) {
            return Err(text);
        }
        // This computer: the Workspace's folder is the daemon's home as it
        // stands; it is made only when it is missing.
        let made = match &place {
            Place::ThisComputer => match make_workspace_folder(&self.app_home, workspace) {
                Ok(made) => made,
                Err((folder, e)) => {
                    tracing::warn!(workspace = %workspace, kind = ?e.kind(), "cannot create the Workspace's folder");
                    return Err(folder_failed_text(&folder, &e));
                }
            },
            Place::Ssh(_) => false,
        };
        let here = matches!(place, Place::ThisComputer);
        let before = self.list.clone();
        let added = match self.list.add_runtime(workspace, name, place, isolation) {
            Ok(added) => added,
            Err(AddRefused::MoreRuntimesUnreadable) => {
                self.remove_folder_made(workspace, made);
                return Err(MORE_RUNTIMES_UNREADABLE_TEXT.to_owned());
            }
            Err(_) => {
                // Checked above: a list that changed under it is not listed.
                self.remove_folder_made(workspace, made);
                return Err(NOT_LISTED_TEXT.to_owned());
            }
        };
        if here {
            tracing::info!(workspace = %workspace, runtime = %added, "adding a runtime on this computer");
        } else {
            tracing::info!(workspace = %workspace, runtime = %added, "adding a runtime on another machine");
        }
        Ok(AddedRuntime {
            id: added,
            before,
            made,
        })
    }

    /// After a saved Add: the form closes, and for a runtime on another
    /// machine Install's question follows, whose Cancel leaves it listed.
    fn runtime_added(
        &mut self,
        workspace: &WorkspaceId,
        added: &RuntimeId,
        on_another_machine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page.update(cx, |page, cx| page.close_form(cx));
        if on_another_machine {
            self.ask_about(workspace, added, InstallKind::Install, window, cx);
        }
    }

    /// Removes the folder of Workspace `workspace` when `made` (this call
    /// made it) and it is still empty: `remove_dir` refuses one that holds
    /// anything.
    fn remove_folder_made(&self, workspace: &WorkspaceId, made: bool) {
        if !made {
            return;
        }
        if let Err(e) = fs::remove_dir(workspace_folder(&self.app_home, workspace)) {
            tracing::warn!(workspace = %workspace, kind = ?e.kind(),
                "cannot remove the Workspace's folder again");
        }
    }

    /// What the list refuses of a runtime at `place` in Workspace
    /// `workspace` (`None`: a new Workspace), and where the refusal shows.
    fn place_refusal(
        &self,
        workspace: Option<&WorkspaceId>,
        except: Option<&RuntimeId>,
        place: &Place,
    ) -> Option<(FormField, String)> {
        let refused = self.list.place_refused(workspace, except, place)?;
        Some(place_refused_text(&self.list, &refused, place))
    }

    /// [`AppRoot::place_refusal`] for an edit of the runtime `runtime` of
    /// `workspace` to `place`: none when the runtime is not one this version
    /// uses, or when `place` is of another kind than it has (an edit never
    /// moves a runtime between kinds, and says so by itself).
    fn edit_place_refusal(
        &self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        place: &Place,
    ) -> Option<(FormField, String)> {
        let now = &self.list.get(workspace)?.find(runtime)?.place;
        let same_kind = matches!(
            (now, place),
            (Place::ThisComputer, Place::ThisComputer) | (Place::Ssh(_), Place::Ssh(_))
        );
        if !same_kind {
            return None;
        }
        self.place_refusal(Some(workspace), Some(runtime), place)
    }

    /// The sentence under a new runtime's name when another runtime of
    /// `workspace` is shown by the name the new one would be shown by, with
    /// `name` (checked, `None` when blank) at `place`.
    fn add_name_refusal(
        &self,
        workspace: &WorkspaceId,
        name: Option<String>,
        place: &Place,
    ) -> Option<String> {
        let listed = self.list.get(workspace)?;
        let shown = shown_name_at(name, place);
        runtime_name_refused(&shown_names(listed), None, &shown)
    }

    /// Takes Workspace `id` out of the list and saves it through the store
    /// that loaded it; the page lists the Workspaces again. Only the list
    /// changes: nothing on disk but `app-workspaces.json` is touched, so its
    /// folder, daemon home, database and app files all stay. Refused,
    /// changing nothing:
    ///
    /// - in an app process that does not hold the app home's lock, with
    ///   [`LIST_READ_ONLY_TEXT`];
    /// - on the open Workspace, with [`OPEN_ANOTHER_FIRST`];
    /// - on `local`, which is never removed.
    ///
    /// A save that fails puts the entry back where it was and answers
    /// [`save_failed_text`].
    ///
    /// # Errors
    ///
    /// The sentence to show, for each refusal above and for a failed save.
    pub fn remove_workspace(
        &mut self,
        id: &WorkspaceId,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let before = self.remove_in_list(id)?;
        self.save_change(before, cx)
    }

    /// What a remove does before it saves ([`AppRoot::remove_workspace`]):
    /// its checks, then the entry taken out. Answers the list as it was
    /// before; refused, the list as it was.
    fn remove_in_list(&mut self, id: &WorkspaceId) -> Result<WorkspaceList, String> {
        if self.store.is_read_only() {
            tracing::info!(workspace = %id, "not removing: another app process holds the list");
            return Err(LIST_READ_ONLY_TEXT.to_owned());
        }
        if *id == self.open_id {
            return Err(OPEN_ANOTHER_FIRST.to_owned());
        }
        if id.is_local() {
            return Err(LOCAL_STAYS_TEXT.to_owned());
        }
        let before = self.list.clone();
        if !self.list.remove(id) {
            return Err(NOT_LISTED_TEXT.to_owned());
        }
        tracing::info!(workspace = %id, "removing a Workspace from the list; its folder stays");
        Ok(before)
    }

    /// Takes `runtime` out of Workspace `workspace` and saves the list
    /// through the store that loaded it; the page lists the Workspaces
    /// again, and the open Workspace's card is given it anew. Only the list
    /// changes: no daemon is stopped, no `ssh` runs, nothing on disk but
    /// `app-workspaces.json` is touched (its folder, its daemon's home,
    /// `app-state.json` and everything on another machine stay). Refused,
    /// changing nothing:
    ///
    /// - in an app process that does not hold the app home's lock, with
    ///   [`LIST_READ_ONLY_TEXT`];
    /// - the runtime the shell shows, with [`SHOW_ANOTHER_FIRST`];
    /// - while an operation of that very runtime runs, a check or steps,
    ///   with `ONE_OPERATION_TEXT`;
    /// - what the list refuses: no longer listed ([`NOT_LISTED_TEXT`],
    ///   [`RUNTIME_NOT_LISTED_TEXT`]), the built-in Workspace's first
    ///   runtime, the Workspace's last one ([`LAST_RUNTIME_TEXT`]), and a
    ///   next one that cannot take the first place
    ///   ([`NEXT_CANNOT_STAND_FIRST_TEXT`]).
    ///
    /// A save that fails puts the runtime back where it was and answers
    /// [`save_failed_text`].
    ///
    /// # Errors
    ///
    /// The sentence to show, for each refusal above and for a failed save.
    pub fn remove_runtime(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeRef,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let before = self.remove_runtime_in_list(workspace, runtime)?;
        self.save_change(before, cx)
    }

    /// What a runtime's remove does before it saves
    /// ([`AppRoot::remove_runtime`]): its checks, then the runtime taken out.
    /// Answers the list as it was before; refused, the list as it was.
    fn remove_runtime_in_list(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeRef,
    ) -> Result<WorkspaceList, String> {
        if self.store.is_read_only() {
            tracing::info!(workspace = %workspace, "not removing a runtime: another app process holds the list");
            return Err(LIST_READ_ONLY_TEXT.to_owned());
        }
        if self.list.get(workspace).is_none() {
            return Err(NOT_LISTED_TEXT.to_owned());
        }
        let refused = self.list.remove_refused(workspace, runtime);
        match refused {
            Some(RemoveRefused::NotListed) => return Err(RUNTIME_NOT_LISTED_TEXT.to_owned()),
            Some(RemoveRefused::BuiltInFirst) => return Err(BUILT_IN_RUNTIME_STAYS_TEXT.to_owned()),
            Some(RemoveRefused::Last) => return Err(LAST_RUNTIME_TEXT.to_owned()),
            Some(RemoveRefused::NextCannotStandFirst) | None => {}
        }
        if let RuntimeRef::Id(id) = runtime {
            if *workspace == self.open_id && *id == self.shown {
                return Err(SHOW_ANOTHER_FIRST.to_owned());
            }
            if self.operation_is_of(workspace, id) {
                return Err(crate::check_vm::ONE_OPERATION_TEXT.to_owned());
            }
        }
        if refused == Some(RemoveRefused::NextCannotStandFirst) {
            return Err(NEXT_CANNOT_STAND_FIRST_TEXT.to_owned());
        }
        let before = self.list.clone();
        if self.list.remove_runtime(workspace, runtime).is_err() {
            return Err(RUNTIME_NOT_LISTED_TEXT.to_owned());
        }
        match runtime {
            RuntimeRef::Id(id) => tracing::info!(workspace = %workspace, runtime = %id,
                "removing a runtime from the list; nothing else is touched"),
            RuntimeRef::Place { .. } => tracing::info!(workspace = %workspace,
                "removing a runtime from the list; nothing else is touched"),
        }
        Ok(before)
    }

    /// Saves the list just changed, through the one store that loaded it;
    /// when that fails the list is `before` again. Once saved, a change to
    /// the open Workspace reaches its card and its shell's state
    /// ([`AppRoot::open_workspace_changed`]); one that fails never did.
    /// Either way the page lists the Workspaces as they are now.
    fn save_change(&mut self, before: WorkspaceList, cx: &mut Context<Self>) -> Result<(), String> {
        let saved = self.store.save(&self.list);
        match &saved {
            Err(e) => {
                tracing::warn!(kind = ?e.kind(), "cannot save the list of Workspaces");
                self.list = before;
                self.clear_chosen_isolation_keys();
            }
            Ok(()) => {
                if self.list.workspace(&self.open_id) != before.workspace(&self.open_id) {
                    self.open_workspace_changed(cx);
                }
            }
        }
        self.list_on_page(cx);
        saved.map_err(|e| save_failed_text(&e))
    }

    /// Single source of truth: updates [`WorkspaceMeta`], which wakes both the
    /// card and the shell header.
    fn open_workspace_changed(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.list.workspace(&self.open_id).cloned() else {
            return;
        };
        let meta = self.shell.read(cx).services().meta.clone();
        let shown = self.shown.clone();
        meta.update(cx, |meta, cx| meta.set_workspace(open, &shown, cx));
    }

    /// What the page said: held while a save of the list is in flight when
    /// it changes the list ([`AppRoot::holds_for_save`]), else handled
    /// ([`AppRoot::handle_page_event`]); a removal that started a save is
    /// remembered while that save is in flight, to drop its repeat.
    fn on_page_event(&mut self, event: &PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.holds_for_save(event) {
            return;
        }
        self.handle_page_event(event, window, cx);
        if is_removal(event) {
            self.saving_removal = self.list_save_task.is_some().then(|| event.clone());
        }
    }

    /// Holds a change of the list while a save of it is in flight: one save
    /// is in flight at a time, so a save's bytes never carry a change that
    /// another save is still to write, and a failed save puts back exactly
    /// the list it began with, less any key an Isolation choice forgot.
    /// True when `event` is held.
    fn holds_for_save(&mut self, event: &PageEvent) -> bool {
        let changes_the_list = matches!(
            event,
            PageEvent::Create { .. }
                | PageEvent::Rename { .. }
                | PageEvent::EditRuntime { .. }
                | PageEvent::AddRuntime { .. }
                | PageEvent::Remove(_)
                | PageEvent::RemoveRuntime { .. }
        );
        if changes_the_list && self.list_save_task.is_some() {
            // The same removal again, while the first is held or in flight,
            // is dropped: it would only say the entry is not listed.
            let repeat = is_removal(event)
                && (self.saving_removal.as_ref() == Some(event)
                    || self.held_events.contains(event));
            if repeat {
                tracing::debug!("a removal that is already waiting is not held again");
            } else {
                self.held_events.push_back(event.clone());
            }
            return true;
        }
        false
    }

    /// What follows a save of the list that completed, whether it was
    /// written or not (the list is then as the file is, less any key an
    /// Isolation choice forgot): a Workspace opened meanwhile is made
    /// `last_opened` and saved, a connect's save that waited is made, then
    /// the changes held meanwhile are handled in order, each from the list
    /// as it is, until one starts a save of its own.
    fn after_list_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saving_removal = None;
        // The Workspace open now, not the one opened first: a Create's
        // completion may have opened another since.
        if std::mem::take(&mut self.last_opened_waits) {
            let open = self.open_id.clone();
            if let Some(text) = self.save_last_opened(&open) {
                say_lasting(&self.shell, text, cx);
            }
        }
        if std::mem::take(&mut self.chosen_save_waits) {
            self.chosen_key_unsaved = false;
            let _ = self.save_list_unwaited();
        }
        while self.list_save_task.is_none() {
            let Some(event) = self.held_events.pop_front() else {
                break;
            };
            self.on_page_event(&event, window, cx);
        }
    }

    /// Makes `id` the Workspace opened at launch and saves the list (not
    /// waited for), as the switch to it does; the sentence to say when the
    /// list cannot be saved.
    fn save_last_opened(&mut self, id: &WorkspaceId) -> Option<String> {
        self.list.set_last_opened(id);
        self.save_list_unwaited()
    }

    /// Saves the list as it is, as a switch does: through the persistence
    /// worker when there is one (not waited for). The sentence to say when it
    /// cannot be saved.
    fn save_list_unwaited(&self) -> Option<String> {
        if let Some(worker) = &self.persistence {
            save_for_switch_async(
                &self.store,
                &self.list,
                self.unsaved_notice.as_deref(),
                worker,
            )
        } else {
            save_for_switch(&self.store, &self.list, self.unsaved_notice.as_deref())
        }
    }

    /// What the shell of runtime `runtime` of Workspace `workspace` does when
    /// it connects, which is also when it connects again: the isolation the
    /// list keeps for that runtime (the New form's Container) is sent to its
    /// daemon as the agent defaults' isolation, once. Nothing is sent when the
    /// list is read only (another app process holds it, so the key could not
    /// be removed afterwards), when a push of that runtime is in flight, when
    /// nothing is kept for it or the shell has not read the defaults, when
    /// its Isolation was chosen in Settings this session (what the list keeps
    /// is forgotten instead: a failed save may have put the key back, and
    /// such a connect then saves the list without it, after any save of the
    /// list in flight), or when it has no commands. The key is removed when
    /// the daemon answers; an answer that is an error keeps it, and the next
    /// connect tries again.
    fn push_isolation(
        &mut self,
        runtime: (&WorkspaceId, &RuntimeId),
        shell: (&Entity<ConnectionState>, &Entity<IntentsState>),
        cx: &mut Context<Self>,
    ) {
        let (workspace, runtime) = runtime;
        let key = (workspace.clone(), runtime.clone());
        if self.store.is_read_only() || self.isolation_pushes.contains(&key) {
            return;
        }
        if self.isolation_chosen_here.contains(&key) {
            // A failed save that put the key back may have left it in the
            // list's file: the list is saved without it once, and nothing is
            // pushed.
            self.clear_chosen_isolation_keys();
            if self.chosen_key_unsaved {
                if self.list_save_task.is_some() {
                    // The list holds a change the file does not: saved after
                    // the save in flight, as a switch's is.
                    self.chosen_save_waits = true;
                } else {
                    self.chosen_key_unsaved = false;
                    let _ = self.save_list_unwaited();
                }
            }
            return;
        }
        let kept = self
            .list
            .get(workspace)
            .and_then(|listed| listed.find(runtime))
            .and_then(|runtime| runtime.isolation);
        let (connection, intents) = shell;
        let Some(defaults) = isolation_push(kept, intents.read(cx).agent_defaults()) else {
            return;
        };
        let Some(command) = connection
            .read(cx)
            .intent_commands()
            .map(|commands| commands.set_agent_defaults(defaults))
        else {
            return;
        };
        tracing::info!(workspace = %workspace, runtime = %runtime,
            "sending the runtime's isolation to its daemon");
        self.isolation_pushes.insert(key.clone());
        cx.spawn(async move |root, cx| {
            let answer = command.await;
            let _ = root.update(cx, |root, _| root.isolation_push_answered(&key, answer));
        })
        .detach();
    }

    /// An Isolation choice was sent from Settings on runtime `runtime` of
    /// Workspace `workspace`: what the list keeps for it is forgotten, and
    /// the runtime is remembered for the session, so that no later push or
    /// restored list puts the key back to work.
    fn isolation_chosen_in_settings(&mut self, workspace: &WorkspaceId, runtime: &RuntimeId) {
        self.isolation_chosen_here
            .insert((workspace.clone(), runtime.clone()));
        self.forget_runtime_isolation(workspace, runtime, false);
    }

    /// Clears, in memory and with no save, the key the list keeps for every
    /// runtime whose Isolation was chosen in Settings this session. A list
    /// restored after a failed save can hold such a key again; whichever save
    /// comes next then writes none. True when a key was taken out.
    fn clear_chosen_isolation_keys(&mut self) -> bool {
        let mut cleared = false;
        for (workspace, runtime) in &self.isolation_chosen_here {
            let kept = self
                .list
                .get(workspace)
                .and_then(|listed| listed.find(runtime))
                .is_some_and(|runtime| runtime.isolation.is_some());
            if kept {
                self.list.set_runtime_isolation(workspace, runtime, None);
                cleared = true;
            }
        }
        cleared
    }

    /// A push of a runtime's isolation was answered: the runtime is no
    /// longer in flight, and the key is removed when the daemon took it.
    fn isolation_push_answered(
        &mut self,
        key: &(WorkspaceId, RuntimeId),
        answer: Result<AgentDefaults, LinkError>,
    ) {
        self.isolation_pushes.remove(key);
        match answer {
            Ok(_) => self.forget_runtime_isolation(&key.0, &key.1, true),
            Err(e) => tracing::info!(error = %e.logged(),
                "the runtime's isolation is sent at its next connect"),
        }
    }

    /// Removes the isolation the list keeps for runtime `runtime` of
    /// Workspace `workspace` and saves the list: after the daemon took it,
    /// or once an Isolation choice is made in Settings on that runtime, so
    /// that a push that failed earlier never undoes the choice. Nothing when
    /// the list is read only or nothing is kept. A save that fails puts the
    /// key back when `restore` is set (the daemon took it: it is sent again
    /// at the next connect); an Isolation choice never puts it back, so the
    /// key stays forgotten in memory for the rest of the session whatever
    /// the save says.
    fn forget_runtime_isolation(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        restore: bool,
    ) {
        let kept = self
            .list
            .get(workspace)
            .and_then(|listed| listed.find(runtime))
            .is_some_and(|runtime| runtime.isolation.is_some());
        if self.store.is_read_only() || !kept {
            return;
        }
        let before = self.list.clone();
        self.list.set_runtime_isolation(workspace, runtime, None);
        tracing::info!(workspace = %workspace, runtime = %runtime,
            "forgetting the isolation kept for a runtime");
        if self.save_list_unwaited().is_some() && restore {
            self.list = before;
        }
    }

    fn save_change_async(
        &mut self,
        worker: Arc<PersistenceWorker>,
        before: WorkspaceList,
        close_form_on_ok: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = self.store.writable() {
            tracing::info!(kind = ?e.kind(), "not saving the list: cannot be written");
            self.list = before;
            self.clear_chosen_isolation_keys();
            let text = save_failed_text(&e);
            self.page.update(cx, |page, cx| {
                if close_form_on_ok {
                    page.form_failed(text, cx);
                } else {
                    page.remove_failed(text, cx);
                }
            });
            return;
        }
        let bytes = match self.store.save_bytes(&self.list) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.list = before;
                self.clear_chosen_isolation_keys();
                let text = save_failed_text(&e);
                self.page.update(cx, |page, cx| {
                    if close_form_on_ok {
                        page.form_failed(text, cx);
                    } else {
                        page.remove_failed(text, cx);
                    }
                });
                return;
            }
        };
        let dir = self.store.home().to_path_buf();
        let fut = worker.write_confirmed(dir, WORKSPACES_FILE.to_string(), bytes);
        let task = cx.spawn_in(window, async move |root, cx| {
            let res = fut.await;
            let _ = root.update_in(cx, |root, window, cx| {
                root.list_save_task = None;
                match res {
                    Ok(()) => {
                        if root.list.workspace(&root.open_id) != before.workspace(&root.open_id) {
                            root.open_workspace_changed(cx);
                        }
                        root.list_on_page(cx);
                        if close_form_on_ok {
                            root.page.update(cx, |page, cx| page.close_form(cx));
                        }
                    }
                    Err(e) => {
                        tracing::warn!(kind = ?e.kind(), "cannot save the list of Workspaces");
                        root.list = before;
                        root.chosen_key_unsaved |= root.clear_chosen_isolation_keys();
                        root.list_on_page(cx);
                        let text = save_failed_text(&e);
                        root.page.update(cx, |page, cx| {
                            if close_form_on_ok {
                                page.form_failed(text, cx);
                            } else {
                                page.remove_failed(text, cx);
                            }
                        });
                    }
                }
                root.after_list_save(window, cx);
            });
        });
        self.list_save_task = Some(task);
    }

    fn create_workspace_async(
        &mut self,
        worker: Arc<PersistenceWorker>,
        name: String,
        runtime: (Option<String>, Place, Option<Isolation>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (runtime_name, place, isolation) = runtime;
        let ask_ssh = matches!(place, Place::Ssh(_));
        let (id, made) = match self.create_in_list(name, runtime_name, place, isolation) {
            Ok(created) => created,
            Err(text) => {
                self.page.update(cx, |page, cx| page.form_failed(text, cx));
                return;
            }
        };
        let bytes = match self.store.save_bytes(&self.list) {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::warn!(workspace = %id, kind = ?e.kind(), "cannot save the list of Workspaces");
                self.list.remove(&id);
                self.remove_folder_made(&id, made);
                self.page
                    .update(cx, |page, cx| page.form_failed(save_failed_text(&e), cx));
                return;
            }
        };
        let dir = self.store.home().to_path_buf();
        let fut = worker.write_confirmed(dir, WORKSPACES_FILE.to_string(), bytes);
        let task = cx.spawn_in(window, async move |root, cx| {
            let res = fut.await;
            let _ = root.update_in(cx, |root, window, cx| {
                root.list_save_task = None;
                match res {
                    Ok(()) => {
                        root.open_workspace(&id, window, cx);
                        root.focus_before_page = None;
                        // The Create's own answer closes its form.
                        root.page.update(cx, |page, cx| page.close_form(cx));
                        root.hide_page(window, cx);
                        if ask_ssh {
                            root.ask_install(&id, window, cx);
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            workspace = %id,
                            kind = ?e.kind(),
                            "cannot save the list of Workspaces"
                        );
                        root.list.remove(&id);
                        root.remove_folder_made(&id, made);
                        root.page
                            .update(cx, |page, cx| page.form_failed(save_failed_text(&e), cx));
                    }
                }
                root.after_list_save(window, cx);
            });
        });
        self.list_save_task = Some(task);
    }

    fn rename_workspace_async(
        &mut self,
        worker: Arc<PersistenceWorker>,
        id: WorkspaceId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.rename_in_list(&id, name) {
            Ok(before) => self.save_change_async(worker, before, true, window, cx),
            Err(text) => self.page.update(cx, |page, cx| page.form_failed(text, cx)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn edit_runtime_async(
        &mut self,
        worker: Arc<PersistenceWorker>,
        workspace: WorkspaceId,
        runtime: RuntimeId,
        name: Option<String>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.edit_in_list(&workspace, &runtime, name, place) {
            Ok(before) => self.save_change_async(worker, before, true, window, cx),
            Err(text) => self.page.update(cx, |page, cx| page.form_failed(text, cx)),
        }
    }

    fn remove_workspace_async(
        &mut self,
        worker: Arc<PersistenceWorker>,
        id: WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.remove_in_list(&id) {
            Ok(before) => self.save_change_async(worker, before, false, window, cx),
            Err(text) => self
                .page
                .update(cx, |page, cx| page.remove_failed(text, cx)),
        }
    }

    /// [`AppRoot::remove_runtime`] with the list saved by `worker`, off the
    /// UI thread; the page says why when it is refused or the save fails.
    fn remove_runtime_async(
        &mut self,
        worker: Arc<PersistenceWorker>,
        workspace: WorkspaceId,
        runtime: RuntimeRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.remove_runtime_in_list(&workspace, &runtime) {
            Ok(before) => self.save_change_async(worker, before, false, window, cx),
            Err(text) => self
                .page
                .update(cx, |page, cx| page.remove_failed(text, cx)),
        }
    }

    /// [`AppRoot::add_runtime`] with the list saved by `worker`, off the UI
    /// thread: once saved, the open Workspace's card is given it anew, the
    /// page lists the Workspaces again and [`AppRoot::runtime_added`]
    /// follows; refused, or a save that fails, the form says why, and a
    /// failed save takes the runtime back out and removes a folder this Add
    /// made when it is still empty.
    fn add_runtime_async(
        &mut self,
        worker: Arc<PersistenceWorker>,
        workspace: WorkspaceId,
        runtime: (Option<String>, Place, Option<Isolation>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, place, isolation) = runtime;
        let ssh = matches!(place, Place::Ssh(_));
        let added = match self.add_runtime_in_list(&workspace, name, place, isolation) {
            Ok(added) => added,
            Err(text) => {
                self.page.update(cx, |page, cx| page.form_failed(text, cx));
                return;
            }
        };
        let AddedRuntime { id, before, made } = added;
        let bytes = match self.store.save_bytes(&self.list) {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::warn!(kind = ?e.kind(), "cannot save the list of Workspaces");
                self.list = before;
                self.clear_chosen_isolation_keys();
                self.remove_folder_made(&workspace, made);
                self.page
                    .update(cx, |page, cx| page.form_failed(save_failed_text(&e), cx));
                return;
            }
        };
        let dir = self.store.home().to_path_buf();
        let fut = worker.write_confirmed(dir, WORKSPACES_FILE.to_string(), bytes);
        let task = cx.spawn_in(window, async move |root, cx| {
            let res = fut.await;
            let _ = root.update_in(cx, |root, window, cx| {
                root.list_save_task = None;
                match res {
                    Ok(()) => {
                        if root.list.workspace(&root.open_id) != before.workspace(&root.open_id) {
                            root.open_workspace_changed(cx);
                        }
                        root.list_on_page(cx);
                        root.runtime_added(&workspace, &id, ssh, window, cx);
                    }
                    Err(e) => {
                        tracing::warn!(kind = ?e.kind(), "cannot save the list of Workspaces");
                        root.list = before;
                        root.chosen_key_unsaved |= root.clear_chosen_isolation_keys();
                        root.list_on_page(cx);
                        root.remove_folder_made(&workspace, made);
                        root.page
                            .update(cx, |page, cx| page.form_failed(save_failed_text(&e), cx));
                    }
                }
                root.after_list_save(window, cx);
            });
        });
        self.list_save_task = Some(task);
    }

    fn on_show_workspaces(
        &mut self,
        _: &ShowWorkspaces,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_page(window, cx);
    }

    fn on_close_workspaces(
        &mut self,
        _: &CloseWorkspaces,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_page(window, cx);
    }

    /// The text size's keys where the focus is out of the shell (the start
    /// page): the shell's appearance is the window's. In the shell, the
    /// shell's own handlers take them first.
    fn on_larger_text(&mut self, _: &LargerText, _: &mut Window, cx: &mut Context<Self>) {
        let appearance = self.shell.read(cx).services().appearance.clone();
        appearance.update(cx, |appearance, cx| appearance.step_text_scale(true, cx));
    }

    fn on_smaller_text(&mut self, _: &SmallerText, _: &mut Window, cx: &mut Context<Self>) {
        let appearance = self.shell.read(cx).services().appearance.clone();
        appearance.update(cx, |appearance, cx| appearance.step_text_scale(false, cx));
    }

    fn on_actual_text_size(&mut self, _: &ActualTextSize, _: &mut Window, cx: &mut Context<Self>) {
        let appearance = self.shell.read(cx).services().appearance.clone();
        appearance.update(cx, |appearance, cx| appearance.reset_text_scale(cx));
    }

    /// The open Workspace's name, as shown.
    fn open_name(&self) -> String {
        self.list.workspace(&self.open_id).map_or_else(
            || self.open_id.to_string(),
            |open| shown_name_or_id(&open.name, &open.id),
        )
    }

    /// Opens Workspace `id`. Not a Workspace this version opens: nothing (a debug log).
    /// The open one: nothing is rebuilt. Another: records it as last_opened and saves the
    /// list (a failure is an Error status in the new shell: "Could not save the list of
    /// Workspaces: <error>"), shuts the current shell down (`Shell::shut_down`) and drops it,
    /// then builds the new one from the factory with its folder and name (a shell takes the
    /// focus as it is built), at the runtime it showed last ([`runtime_to_show`]; its first
    /// usable one when that is gone). Nothing is written to its `app-state.json`.
    ///
    /// While steps under way hold the machine and folder its runtime may
    /// reach (S1), nothing is opened either: nothing is built or saved, and
    /// the open Workspace stays.
    ///
    /// A list the store refuses to save (it could not be read or set aside,
    /// or another app process holds it) is not saved: the new shell says
    /// its notice instead, once. Both texts are lasting statuses, which the
    /// connection coming up does not clear.
    ///
    /// The old shell's shutdown saves its layout, so the new shell reads it,
    /// takes its pictures out of the window's atlas, closes its tabs on the
    /// engine and stops its daemon link, waiting for the link's thread,
    /// which ends at its next await: what the switch waits on is local
    /// files and, at most, a daemon being spawned, never the network.
    /// Then the notifications it pushed (a chat that did not open, the
    /// agents pane's) are taken off the window: they are about a Workspace
    /// no longer shown. Nothing keeps the old shell alive once it is
    /// replaced, nor its card, which goes with it.
    pub fn open_workspace(
        &mut self,
        id: &WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.list.workspace(id).cloned() else {
            tracing::debug!(workspace = %id, "not a Workspace this version opens");
            return;
        };
        if workspace.id == self.open_id {
            tracing::debug!(workspace = %id, "the Workspace is already open");
            return;
        }
        // Not while steps under way hold its runtime's machine and folder
        // (S1): nothing is built, and the open Workspace stays.
        if self.held_by_a_run(&workspace) {
            tracing::debug!(workspace = %id, "not opening: steps under way hold its runtime");
            return;
        }
        let remembered = AppStateStore::new(&workspace_folder(&self.app_home, id)).shown_runtime();
        let Some(runtime) = runtime_to_show(&workspace, remembered.as_deref()).cloned() else {
            tracing::debug!(workspace = %id, "not a Workspace this version opens");
            return;
        };
        tracing::info!(workspace = %id, runtime = %runtime.id, "opening the Workspace");
        // While a save of the list is in flight, the list holds a change the
        // file does not: `last_opened` is set and saved after that save.
        let status = if self.list_save_task.is_some() {
            self.last_opened_waits = true;
            None
        } else {
            self.save_last_opened(id)
        };

        self.replace_shell(
            &workspace,
            &runtime,
            runs::ShellGoes::AnotherWorkspace,
            window,
            cx,
        );
        self.open_id = workspace.id;
        self.shown = runtime.id;
        if let Some(text) = status {
            say_lasting(&self.shell, text, cx);
        }
        cx.notify();
    }

    /// Shows `runtime` of the open Workspace: remembers the choice in the
    /// Workspace's `app-state.json` ([`AppStateStore::set_shown_runtime`]; a
    /// failure is logged by its kind and the switch goes on), shuts the shell
    /// down and builds it again at that runtime, as [`AppRoot::reopen`] does
    /// (its chat tabs close, its link stops and is joined, no daemon is
    /// stopped), and draws. While the start page is shown, what had the
    /// focus keeps it. Nothing, with a debug log: the runtime shown already;
    /// a runtime that is not a usable one of the open Workspace. Refused
    /// while steps under way hold the machine and folder the runtime may
    /// reach: the status bar says so, and nothing else changes.
    ///
    /// The shell it drops "went", as at a switch of Workspaces: a steps
    /// panel's "Connect" row that followed it ends
    /// `ConnectState::LeftForRuntime` through the same function
    /// (`AppRoot::shell_goes`).
    pub fn show_runtime(
        &mut self,
        runtime: &RuntimeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if *runtime == self.shown {
            tracing::debug!(runtime = %runtime, "the runtime is already shown");
            return;
        }
        let Some(workspace) = self.list.workspace(&self.open_id).cloned() else {
            tracing::debug!(workspace = %self.open_id, "not a Workspace this version opens");
            return;
        };
        let Some(target) = workspace.find(runtime).cloned() else {
            tracing::debug!(runtime = %runtime, "not a usable runtime of the open Workspace");
            return;
        };
        // Not while steps under way hold the machine and folder this
        // runtime may reach (S1): nothing is written or built, and the
        // status bar says why.
        if self.runtime_held_by_a_run(&target) {
            tracing::debug!(runtime = %runtime, "not showing: steps under way hold its machine");
            let state = self.shell.read(cx).state().clone();
            state.update(cx, |state, cx| {
                state.set_status(StatusMessage::info(crate::check_vm::ONE_OPERATION_TEXT), cx)
            });
            return;
        }
        tracing::info!(workspace = %workspace.id, runtime = %target.id, "showing another runtime");
        self.remember_shown(&workspace.id, &target.id);
        let focused = self.page_shown.then(|| window.focused(cx)).flatten();
        self.replace_shell(
            &workspace,
            &target,
            runs::ShellGoes::AnotherRuntime,
            window,
            cx,
        );
        self.shown = target.id;
        // The page's rows say which runtime is shown.
        self.list_on_page(cx);
        if let Some(notice) = self.unsaved_notice.clone() {
            say_lasting(&self.shell, notice, cx);
        }
        if let Some(focused) = focused {
            focused.focus(window, cx);
        }
        cx.notify();
    }

    /// Remembers `runtime` as the runtime shown of Workspace `workspace` in
    /// its `app-state.json` ([`AppStateStore::set_shown_runtime`]): through
    /// the persistence worker when there is one, made over what the file
    /// holds when its turn comes, after the shell's own saves queued before
    /// it. A failure is logged by its kind, and nothing else.
    fn remember_shown(&self, workspace: &WorkspaceId, runtime: &RuntimeId) {
        let folder = workspace_folder(&self.app_home, workspace);
        let store = AppStateStore::new(&folder);
        let Some(worker) = &self.persistence else {
            if let Err(e) = store.set_shown_runtime(runtime) {
                tracing::warn!(workspace = %workspace, kind = ?e.kind(),
                    "cannot remember the runtime shown");
            }
            return;
        };
        let (shown, logged) = (runtime.clone(), workspace.clone());
        worker.enqueue_update(
            folder,
            APP_STATE_FILE_NAME.to_owned(),
            Box::new(move || store.shown_runtime_bytes(&shown)),
            Some(Box::new(move |e| {
                tracing::warn!(workspace = %logged, kind = ?e.kind(),
                    "cannot remember the runtime shown");
            })),
        );
    }

    /// Shuts the current shell down, takes its notifications off the window
    /// and builds the shell of `workspace` at its runtime `runtime` in its
    /// place, with its card: what a switch ([`AppRoot::open_workspace`]),
    /// showing another runtime ([`AppRoot::show_runtime`]) and opening the
    /// open Workspace again ([`AppRoot::reopen`]) share.
    fn replace_shell(
        &mut self,
        workspace: &Workspace,
        runtime: &Runtime,
        why: runs::ShellGoes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Steps whose "Connect" row follows this shell are told why it
        // goes.
        self.shell_goes(why, cx);
        self.shell
            .update(cx, |shell, cx| shell.shut_down(Some(window), cx));
        // Only the shells push notifications.
        window.clear_notifications(cx);
        // Replacing the shell drops the root's handle, the only one: the old
        // shell is released when this update ends, and its card with it.
        self.shell = build_shell(
            &mut self.shells,
            &self.engine,
            &self.app_home,
            workspace,
            runtime,
            window,
            cx,
        );
        self.connection_watch = watch_connect(&self.shell, &workspace.id, &runtime.id, cx);
        // Steps whose "Connect" row followed the shell that went follow
        // this one, when it is the same Workspace's.
        self.shell_built(why, cx);
    }

    /// Shuts the shell down (its tabs close on the engine), then the engine,
    /// then takes the runner so the caller can shut it down off the UI thread.
    fn shut_down_sync(&mut self, cx: &mut App) -> Option<RemoteRunner> {
        self.page_occlusion = None;
        self.shell.update(cx, |shell, cx| shell.shut_down(None, cx));
        self.engine.shutdown();
        self.runs_end_with_the_window();
        self.runner.take()
    }
}

/// Whether `event` removes a Workspace or a runtime.
fn is_removal(event: &PageEvent) -> bool {
    matches!(
        event,
        PageEvent::Remove(_) | PageEvent::RemoveRuntime { .. }
    )
}

/// A runtime an Add put in the list, before the list is saved
/// ([`AppRoot::add_runtime`]).
struct AddedRuntime {
    /// Its new id.
    id: RuntimeId,
    /// The list as it was before the Add.
    before: WorkspaceList,
    /// Whether the Add made the Workspace's folder.
    made: bool,
}

/// [`save_for_switch`] through `worker`: a list the store refuses to save
/// (held, or read-only: such a store always loads with a notice) is not
/// saved, and its notice is answered for the new shell to say, as the direct
/// path answers it; else the list is queued, and a store that cannot write
/// answers its sentence.
fn save_for_switch_async(
    store: &WorkspacesStore,
    list: &WorkspaceList,
    unsaved_notice: Option<&str>,
    worker: &Arc<PersistenceWorker>,
) -> Option<String> {
    if let Some(notice) = unsaved_notice {
        return Some(notice.to_owned());
    }
    if let Err(err) = store.writable() {
        return Some(format!("Could not save the list of Workspaces: {err}"));
    }
    match store.save_bytes(list) {
        Ok(bytes) => {
            worker.enqueue(
                store.home().to_path_buf(),
                WORKSPACES_FILE.to_string(),
                bytes,
                Some(Box::new(move |err| {
                    tracing::warn!(kind = ?err.kind(), "cannot save the list of Workspaces");
                })),
            );
            None
        }
        Err(err) => Some(format!("Could not save the list of Workspaces: {err}")),
    }
}

/// The shell of `workspace` at its runtime `runtime`: its options from
/// `shells` for them and the Workspace's folder, on its own host on `engine`,
/// with the Workspace's name as shown, whether the runtime is on another
/// machine and its name in a sentence, which its link starts with, and its
/// Workspace card, which shows the runtime and which only the shell holds;
/// its saves go through the app's persistence worker when there is one (the
/// one the root holds). It takes the focus.
fn build_shell(
    shells: &mut ShellFactory,
    engine: &Engine,
    app_home: &Path,
    workspace: &Workspace,
    runtime: &Runtime,
    window: &mut Window,
    cx: &mut Context<AppRoot>,
) -> Entity<Shell> {
    let persistence = cx.try_global::<AppPersistence>().map(|p| p.0.clone());
    let mut options = shells(
        workspace,
        runtime,
        &workspace_folder(app_home, &workspace.id),
    );
    options.workspace_name = Some(shown_name_or_id(&workspace.name, &workspace.id));
    options.workspace_is_remote = matches!(runtime.place, Place::Ssh(_));
    options.runtime_name = Some(runtime_in_sentence(runtime));
    options.persistence = persistence.clone();
    // Its Settings tell the root when they send an Isolation choice: the
    // isolation the list keeps for this runtime is then forgotten.
    let (root, chosen_for) = (cx.weak_entity(), (workspace.id.clone(), runtime.id.clone()));
    options.isolation_chosen = Some(Rc::new(move |cx: &mut App| {
        let _ = root.update(cx, |root, _| {
            root.isolation_chosen_in_settings(&chosen_for.0, &chosen_for.1)
        });
    }));
    if let Some(feedback) = options.feedback.as_mut() {
        feedback.persistence = persistence;
    }
    let shell_host = engine.shell_host();
    options.engine = Some(engine.clone());
    options.tab_host = Some(Box::new(move |_: &mut App| {
        Box::new(shell_host) as Box<dyn CenterTabHost>
    }));
    let shell = cx.new(|cx| Shell::new(options, window, cx));
    let services = shell.read(cx).services().clone();
    services.meta.update(cx, |meta, cx| {
        meta.set_workspace(workspace.clone(), &runtime.id, cx)
    });
    let root = cx.weak_entity();
    let card =
        cx.new(|cx| WorkspaceCard::new(root, services, workspace.clone(), runtime.id.clone(), cx));
    shell.update(cx, |shell, cx| shell.set_workspace_card(card.into(), cx));
    shell
}

/// Hears `shell`'s connection: each time it connects, the isolation the list
/// keeps for runtime `runtime` of Workspace `workspace` is sent to its
/// daemon ([`AppRoot::push_isolation`]). Held with the shell and replaced
/// with it.
fn watch_connect(
    shell: &Entity<Shell>,
    workspace: &WorkspaceId,
    runtime: &RuntimeId,
    cx: &mut Context<AppRoot>,
) -> Subscription {
    let services = shell.read(cx).services().clone();
    let (workspace, runtime) = (workspace.clone(), runtime.clone());
    let intents = services.intents.clone();
    cx.subscribe(
        &services.connection,
        move |root, connection, event: &ConnectionEvent, cx| {
            if matches!(event, ConnectionEvent::Connected) {
                root.push_isolation((&workspace, &runtime), (&connection, &intents), cx);
            }
        },
    )
}

/// The sentence for a value of `place` the file would not read back (a
/// port 0, an address [`parse_address`] refuses), which the form never
/// sends; `None` when there is none. The destination and the home were
/// checked when they were made.
fn runtime_refused(place: &Place) -> Option<&'static str> {
    let Place::Ssh(ssh) = place else {
        return None;
    };
    if ssh.port == Some(0) || ssh.https_port == 0 {
        return Some(PORT_INVALID);
    }
    match &ssh.https_address {
        Some(address) if parse_address(address).is_err() => Some(ADDRESS_INVALID),
        _ => None,
    }
}

/// Says `text` in `shell`'s status bar as an error the connection coming up
/// does not clear: it is about the app.
fn say_lasting(shell: &Entity<Shell>, text: String, cx: &mut App) {
    let chrome = shell.read(cx).services().chrome.clone();
    chrome.update(cx, |chrome, cx| {
        chrome.set_lasting_status(StatusMessage::error(text), cx)
    });
}

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::views::overlay::sync_dialog_occlusion(window, cx);
        let annotating = self.shell.read(cx).annotator().is_some();
        div()
            .key_context(KEY_CONTEXT)
            // Not while a screenshot is annotated: the menu's "Workspaces…"
            // is then disabled, as the shell's own items are.
            .when(!annotating, |this| {
                this.on_action(cx.listener(Self::on_show_workspaces))
            })
            .when(self.page_shown, |this| {
                this.on_action(cx.listener(Self::on_close_workspaces))
            })
            .on_action(cx.listener(Self::on_larger_text))
            .on_action(cx.listener(Self::on_smaller_text))
            .on_action(cx.listener(Self::on_actual_text_size))
            .relative()
            .size_full()
            .child(
                div()
                    .size_full()
                    .track_focus(&self.shell_area)
                    .child(self.shell.clone()),
            )
            // Below the title bar, which stays the shell's; the page takes
            // every click over the shell.
            .when(self.page_shown, |this| {
                this.child(
                    div()
                        .absolute()
                        .top(rems(TITLE_BAR_HEIGHT_REMS))
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .occlude()
                        .child(self.page.clone()),
                )
            })
    }
}
