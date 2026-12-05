//! Shared bounded-timeout / disconnect-aware command tracking for GPUI views.
//!
//! Replaces duplicated timeout/disconnect `oneshot` + `Task` boilerplate across
//! view modules and hosts shell-scoped fire-and-forget async waits cleanly.

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::{select, Either, LocalBoxFuture};
use gpui_kit::{Context, Task, WeakEntity, Window};

use crate::link::LinkError;
use crate::views::answered;

/// Result of racing an in-flight daemon command against the shell's timeout
/// and connection-drop signal.
#[derive(Debug)]
pub enum CommandOutcome<T> {
    Answered(T),
    Error(LinkError),
    TimedOut,
    Disconnected,
}

async fn race_command<T>(
    command: LocalBoxFuture<'static, Result<T, LinkError>>,
    timer: Task<()>,
    disconnect: oneshot::Receiver<()>,
) -> Option<CommandOutcome<T>> {
    let timed = Box::pin(answered(command, timer));
    match select(timed, disconnect).await {
        Either::Left((Some(Ok(val)), _)) => Some(CommandOutcome::Answered(val)),
        Either::Left((Some(Err(err)), _)) => Some(CommandOutcome::Error(err)),
        Either::Left((None, _)) => Some(CommandOutcome::TimedOut),
        Either::Right((Ok(()), _)) => Some(CommandOutcome::Disconnected),
        Either::Right((Err(_), _)) => None,
    }
}

struct InFlight<K> {
    gen: u64,
    key: K,
    _task: Task<()>,
    disconnect_tx: Option<oneshot::Sender<()>>,
}

/// Tracks at most one in-flight daemon command for a view or section, racing it
/// against `timeout` and explicit connection-drop `give_up()` signals while
/// holding only a `WeakEntity<V>`.
pub struct CommandSlot<K = ()> {
    next_gen: u64,
    in_flight: Option<InFlight<K>>,
}

impl<K> Default for CommandSlot<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K> CommandSlot<K> {
    pub fn new() -> Self {
        Self {
            next_gen: 0,
            in_flight: None,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.in_flight.is_some()
    }

    pub fn key(&self) -> Option<&K> {
        self.in_flight.as_ref().map(|entry| &entry.key)
    }

    /// Cancels any active command without invoking its completion handler.
    /// Returns `true` if a command was in flight.
    pub fn cancel(&mut self) -> bool {
        self.in_flight.take().is_some()
    }

    /// Signals an active command that the daemon connection dropped, waking it
    /// with [`CommandOutcome::Disconnected`]. Returns `true` if signaled.
    pub fn give_up(&mut self) -> bool {
        self.in_flight
            .as_mut()
            .and_then(|entry| entry.disconnect_tx.take())
            .is_some_and(|tx| tx.send(()).is_ok())
    }

    fn complete(&mut self, gen: u64) -> Option<K> {
        let matches = self
            .in_flight
            .as_ref()
            .is_some_and(|entry| entry.gen == gen);
        if matches {
            self.in_flight.take().map(|entry| entry.key)
        } else {
            None
        }
    }

    /// Spawns `command` inside `window` under `key`, replacing any prior
    /// in-flight command. Calls `on_done` on the main thread when complete,
    /// timed out, or disconnected (unless `cancel()` was called or `V` dropped).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_in<V, T, F>(
        &mut self,
        slot_mut: fn(&mut V) -> &mut Self,
        key: K,
        timeout: Duration,
        command: LocalBoxFuture<'static, Result<T, LinkError>>,
        window: &mut Window,
        cx: &mut Context<V>,
        on_done: F,
    ) where
        K: 'static,
        V: 'static,
        T: 'static,
        F: FnOnce(&mut V, K, CommandOutcome<T>, &mut Window, &mut Context<V>) + 'static,
    {
        self.cancel();
        let gen = self.next_gen;
        self.next_gen = self.next_gen.wrapping_add(1);
        let timer = cx.background_executor().timer(timeout);
        let (disconnect_tx, disconnect_rx) = oneshot::channel();
        let task = cx.spawn_in(window, async move |this, cx| {
            let Some(outcome) = race_command(command, timer, disconnect_rx).await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(key) = slot_mut(this).complete(gen) {
                    on_done(this, key, outcome, window, cx);
                }
            });
        });
        self.in_flight = Some(InFlight {
            gen,
            key,
            _task: task,
            disconnect_tx: Some(disconnect_tx),
        });
        cx.notify();
    }

    /// Windowless variant of [`Self::spawn_in`] using `cx.spawn`.
    pub fn spawn<V, T, F>(
        &mut self,
        slot_mut: fn(&mut V) -> &mut Self,
        key: K,
        timeout: Duration,
        command: LocalBoxFuture<'static, Result<T, LinkError>>,
        cx: &mut Context<V>,
        on_done: F,
    ) where
        K: 'static,
        V: 'static,
        T: 'static,
        F: FnOnce(&mut V, K, CommandOutcome<T>, &mut Context<V>) + 'static,
    {
        self.cancel();
        let gen = self.next_gen;
        self.next_gen = self.next_gen.wrapping_add(1);
        let timer = cx.background_executor().timer(timeout);
        let (disconnect_tx, disconnect_rx) = oneshot::channel();
        let task = cx.spawn(async move |this, cx| {
            let Some(outcome) = race_command(command, timer, disconnect_rx).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(key) = slot_mut(this).complete(gen) {
                    on_done(this, key, outcome, cx);
                }
            });
        });
        self.in_flight = Some(InFlight {
            gen,
            key,
            _task: task,
            disconnect_tx: Some(disconnect_tx),
        });
        cx.notify();
    }
}

struct MapEntry {
    gen: u64,
    _task: Task<()>,
    disconnect_tx: Option<oneshot::Sender<()>>,
}

/// Multi-flight variant of [`CommandSlot`] keyed by `K`.
pub struct CommandMap<K> {
    next_gen: u64,
    entries: HashMap<K, MapEntry>,
}

impl<K> Default for CommandMap<K> {
    fn default() -> Self {
        Self {
            next_gen: 0,
            entries: HashMap::new(),
        }
    }
}

impl<K> CommandMap<K>
where
    K: Eq + Hash + Clone + 'static,
{
    pub fn new() -> Self {
        Self {
            next_gen: 0,
            entries: HashMap::new(),
        }
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn cancel(&mut self, key: &K) -> bool {
        self.entries.remove(key).is_some()
    }

    pub fn cancel_all(&mut self) {
        self.entries.clear();
    }

    pub fn give_up_all(&mut self) {
        for entry in self.entries.values_mut() {
            if let Some(tx) = entry.disconnect_tx.take() {
                let _ = tx.send(());
            }
        }
    }

    fn complete(&mut self, key: &K, gen: u64) -> Option<K> {
        let matches = self.entries.get(key).is_some_and(|entry| entry.gen == gen);
        if matches {
            self.entries.remove(key);
            Some(key.clone())
        } else {
            None
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_in<V, T, F>(
        &mut self,
        map_mut: fn(&mut V) -> &mut Self,
        key: K,
        timeout: Duration,
        command: LocalBoxFuture<'static, Result<T, LinkError>>,
        window: &mut Window,
        cx: &mut Context<V>,
        on_done: F,
    ) where
        V: 'static,
        T: 'static,
        F: FnOnce(&mut V, K, CommandOutcome<T>, &mut Window, &mut Context<V>) + 'static,
    {
        let gen = self.next_gen;
        self.next_gen = self.next_gen.wrapping_add(1);
        let key_for_task = key.clone();
        let timer = cx.background_executor().timer(timeout);
        let (disconnect_tx, disconnect_rx) = oneshot::channel();
        let task = cx.spawn_in(window, async move |this, cx| {
            let Some(outcome) = race_command(command, timer, disconnect_rx).await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(key) = map_mut(this).complete(&key_for_task, gen) {
                    on_done(this, key, outcome, window, cx);
                }
            });
        });
        self.entries.insert(
            key,
            MapEntry {
                gen,
                _task: task,
                disconnect_tx: Some(disconnect_tx),
            },
        );
        cx.notify();
    }
}

/// Shell-owned host for bounded-lifetime async command tasks (for example,
/// post-close `RunSheet` approval/reread tasks) that should outlive a transient
/// modal entity without retaining a strong reference to it, and must cancel
/// immediately on shell shutdown or Workspace switch.
#[derive(Default)]
pub struct ShellCommandHost {
    next_id: u64,
    tasks: HashMap<u64, Task<()>>,
}

impl ShellCommandHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    /// Cancels all hosted tasks immediately (drops their [`Task`] handles).
    pub fn clear(&mut self) {
        self.tasks.clear();
    }

    /// Reserves a task id and weak host handle for caller-built `Task<()>`,
    /// which must invoke `complete(id)` upon finishing.
    pub fn track(
        &mut self,
        cx: &mut Context<Self>,
        build: impl FnOnce(u64, WeakEntity<Self>, &mut Context<Self>) -> Task<()>,
    ) {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let weak = cx.weak_entity();
        let task = build(id, weak, cx);
        self.tasks.insert(id, task);
    }

    /// Spawns a future without needing `AsyncWindowContext` and prunes it
    /// automatically when finished.
    pub fn spawn<Fut>(&mut self, cx: &mut Context<Self>, fut: Fut)
    where
        Fut: Future<Output = ()> + 'static,
    {
        self.track(cx, |id, weak, cx| {
            cx.spawn(async move |_, cx| {
                fut.await;
                let _ = weak.update(cx, |host, _| host.complete(id));
            })
        });
    }

    pub fn complete(&mut self, id: u64) {
        self.tasks.remove(&id);
    }
}
