//! The client's own "Reply" and "Edit Message" commands for MessageClickActions (task 2.4.18).
//!
//! Phoenix runs both from the message's context menu and the row's hover buttons through one
//! click handler each (found structurally, `phoecord_sigs::locate::chat::pane_commands`):
//!
//! ```text
//! fn(pane: &WeakEntity<ChatPaneView>, app: &mut App, message_id: &u64, window: &mut Window)
//! ```
//!
//! It upgrades the weak handle to the chat pane and runs the command in the pane's update: the
//! pane looks the message up in its own list, so a message that is not on screen does nothing, and
//! "Edit Message" opens the editor only on a message the client lets the user edit. The menu
//! items are ordinary click listeners (`Fn(&ClickEvent, &mut Window, &mut App)`), so the handler
//! is called the same way: from a click listener, on the UI thread, with that listener's window
//! and app ([`Commands::run_pending`]).
//!
//! **`app` and `window` are passed through as the listener got them** (one level of pointer, not
//! a pointer to a stack slot). Checked on 0.1.0.2498: each menu item's `call` slot (`0x7cb15c0`
//! edit, `0x7cb15e0` reply; `rcx` = the closure, `rdx` = the event, `r8` = window, `r9` = app) does
//! `mov rdx, r9; mov r9, r8; lea r8, [rcx+0x40]; call handler`, so the handler's `rdx` is the
//! listener's app and its `r9` the listener's window, with no `lea` of a local in between.
//! The same on 0.1.0.2208 (slots `0xd7d1f90` edit, `0xd7d1fb0` reply, read from the release exe).
//!
//! **The pane handle.** The handler needs the pane's [`WeakEntity`](Handle): 32 bytes, an entity
//! id (`+0`), a `Weak` to the app's reference counts (`+8`, `-1` when dangling) and the entity's
//! `TypeId` (`+0x10`), which for the chat pane is the locator's `pane_type`. Two places show it:
//! a message menu's build call receives a pair of them (its third argument, the context menu
//! hook reports it, [`Commands::offer_pair`]), and the message row's state is searched for one
//! ([`Commands::scan`]). Either way a handle is only accepted when its type id is the chat pane's.
//! The copy is bitwise and never dropped: its `Weak` points into the app's own, process-long
//! reference counts, and a pane that went away just fails the handler's upgrade.
//!
//! **The menu's own Reply item (2.0.101321).** On Stable 2.0.101321 neither of those showed a
//! handle (a double click said "no chat pane is known yet" all run long), and a handle copied out
//! of memory one pointer away crashed the client (#817, reverted in #819). So the handle now comes
//! from the client's own "Reply"/"Edit Message" item of a message menu ([`Commands::learn_item`]):
//! the item's click handler is an `Rc<dyn Fn>` whose closure starts with the pane's handle and
//! holds the message id at `+disp`, and its `call` slot runs the command as
//! `mov rdx, r9; mov r9, r8; lea r8, [rcx+disp]; call handler`. The loader reads that slot's code
//! ([`check_listener`]): only when it is exactly this shuffle around a call of the located handler
//! is the command ever called (the ABI is then the one [`Commands::run_pending`] uses), and only
//! when the closure's first 32 bytes are a handle of the chat pane and `+disp` is the menu's
//! message. The closure is kept alive by one more strong count on its `RcBox` (the client's own
//! `Rc` clone, done in place), so the handle inside it stays counted for as long as the loader
//! uses it; the double click passes that closure itself as the pane, as the item does.
//!
//! The plugin's [`Host::message_command`](phoecord_core::Host::message_command) lands in
//! [`SharedSink`], which only queues the command ([`Commands::queue`]): the plugin runs inside the
//! click listener (a double click needs no REST call), and the listener runs the queue once the
//! plugin has returned. Not run on Phoenix (2.5.1): that the row's state carries the handle, and
//! that the handlers open the editor and the pending reply as the menu does.

use crate::hooks::abi::Memory;
use phoecord_core::MessageCommand;
use phoecord_transport::message_command::MessageCommandSink;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// A `WeakEntity<ChatPaneView>`: entity id, `Weak`, `TypeId`.
pub const HANDLE_SIZE: usize = 0x20;
/// In a handle: the `Weak` to the app's reference counts.
const HANDLE_WEAK: usize = 0x08;
/// In a handle: the entity's `TypeId`.
const HANDLE_TYPE: usize = 0x10;
/// How much of a row's state is searched for a handle.
pub const SCAN_LEN: usize = 0x400;
/// The most commands waiting for the click that runs them.
const QUEUE_MAX: usize = 4;

/// Bytes of one handle.
pub type Handle = [u8; HANDLE_SIZE];

/// The command handler: `(pane, app, message id, window)`; what it returns is the client's.
pub type CommandFn = unsafe extern "C-unwind" fn(*const u8, usize, *const u64, usize) -> usize;

/// Whether `bytes` is a handle of the chat pane: its type id is `pane_type`, its `Weak` is
/// dangling or an address in user space, and its entity id is not empty.
fn is_pane_handle(bytes: &[u8], pane_type: &[u8; 16]) -> bool {
    if bytes.len() < HANDLE_SIZE || bytes[HANDLE_TYPE..HANDLE_TYPE + 16] != pane_type[..] {
        return false;
    }
    let weak = u64::from_le_bytes(
        bytes[HANDLE_WEAK..HANDLE_WEAK + 8]
            .try_into()
            .unwrap_or_default(),
    );
    let id = u32::from_le_bytes(bytes[..4].try_into().unwrap_or_default());
    let plausible =
        weak == u64::MAX || ((0x1_0000..0x8000_0000_0000).contains(&weak) && weak % 8 == 0);
    plausible && id != 0
}

/// The first handle of the chat pane in `memory[at..at + len]`, searched on 8-byte steps.
pub fn find_handle(
    memory: &impl Memory,
    at: usize,
    len: usize,
    pane_type: &[u8; 16],
) -> Option<Handle> {
    let mut buf = vec![0u8; len];
    if !memory.read(at, &mut buf) {
        return None;
    }
    // The type id sits at `+0x10` of the handle: the handle starts 0x10 before it.
    (HANDLE_TYPE..=len.saturating_sub(16))
        .step_by(8)
        .filter(|at| buf[*at..*at + 16] == pane_type[..])
        .find_map(|at| {
            let start = at - HANDLE_TYPE;
            let bytes = buf.get(start..start + HANDLE_SIZE)?;
            is_pane_handle(bytes, pane_type).then(|| bytes.try_into().ok())?
        })
}

/// How much of a menu item's `call` slot is read for the call of the command.
pub const LISTENER_LEN: usize = 0x40;
/// The most a closure of a menu item is read.
pub const CLOSURE_LEN: usize = 0x80;
/// `mov rdx, r9; mov r9, r8; lea r8, [rcx+disp8]`: the item's shuffle before `call handler`, as
/// read on 0.1.0.2498 and 0.1.0.2208 (the disp8 byte follows).
const SHUFFLE: [u8; 9] = [0x4C, 0x89, 0xCA, 0x4D, 0x89, 0xC1, 0x4C, 0x8D, 0x41];

/// Bytes as the log writes them.
pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The target of the `call rel32` / `jmp rel32` at `code[at]` (code read from `base`).
fn rel32_target(code: &[u8], base: usize, at: usize) -> Option<usize> {
    let rel = i32::from_le_bytes(code.get(at + 1..at + 5)?.try_into().ok()?);
    (base + at + 5).checked_add_signed(rel as isize)
}

/// Where a menu item's `call` slot, whose code `code` was read at `slot`, calls `handler`:
/// `Ok(Ok(disp))`, the closure offset of the message id it passes, when the call is preceded by
/// exactly the shuffle of the known builds ([`SHUFFLE`]) with at most a `sub rsp` before it (so
/// `rcx`, the closure, reaches the command as the pane); `Err` says what was found instead.
/// `Ok(Err(to))` when the code starts with a `jmp` to `to` elsewhere (a thunk): the caller
/// follows it once.
pub fn check_listener(
    code: &[u8],
    slot: usize,
    handler: usize,
) -> Result<Result<u8, usize>, String> {
    if code.first() == Some(&0xE9)
        && let Some(to) = rel32_target(code, slot, 0)
        && to != handler
    {
        return Ok(Err(to));
    }
    let call = (0..code.len().saturating_sub(4)).find(|&at| {
        matches!(code[at], 0xE8 | 0xE9) && rel32_target(code, slot, at) == Some(handler)
    });
    let Some(at) = call else {
        return Err(format!(
            "no call of the command at {handler:#x} in its first {:#x} bytes",
            code.len()
        ));
    };
    let from = at.checked_sub(SHUFFLE.len() + 1);
    let before = from.map(|from| &code[from..at]);
    // Nothing but a stack frame before the shuffle, so `rcx` is the closure as the slot got it.
    let prologue = from.map(|from| &code[..from]);
    let plain = matches!(
        prologue,
        Some([] | [0x48, 0x83, 0xEC, _] | [0x48, 0x81, 0xEC, _, _, _, _])
    );
    match before {
        Some(b) if b[..SHUFFLE.len()] == SHUFFLE && plain => Ok(Ok(b[SHUFFLE.len()])),
        Some(b) if b[..SHUFFLE.len()] == SHUFFLE => Err(format!(
            "the shuffle comes after more than a stack frame ({})",
            hex(prologue.unwrap_or_default())
        )),
        _ => Err(format!(
            "the command is called at +{at:#x}, not after `mov rdx, r9; mov r9, r8; lea r8, [rcx+disp8]` (bytes before it: {})",
            hex(&code[at.saturating_sub(16)..at])
        )),
    }
}

/// Whether a menu item's closure `closure` starts with a handle of the chat pane and holds
/// `message` at `disp` (any snowflake when `message` is 0, the menu's id unknown).
pub fn closure_fits(
    closure: &[u8],
    pane_type: &[u8; 16],
    disp: u8,
    message: u64,
) -> Result<(), String> {
    if !is_pane_handle(closure, pane_type) {
        return Err(format!(
            "its closure does not start with a handle of the chat pane (first 0x20 bytes: {})",
            hex(&closure[..closure.len().min(HANDLE_SIZE)])
        ));
    }
    let at = usize::from(disp);
    let Some(id) = closure
        .get(at..at + 8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default()))
    else {
        return Err(format!(
            "its closure is shorter than the message id's offset {at:#x}"
        ));
    };
    let fits = if message != 0 {
        id == message
    } else {
        crate::ui::context_menu::plausible_snowflake(id)
    };
    if fits {
        Ok(())
    } else {
        Err(format!(
            "its closure holds {id} at +{at:#x}, not the menu's message {message}"
        ))
    }
}

/// Where the pane handle comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pane {
    /// The closure of the client's own Reply or Edit item at this address (inside an `RcBox` the
    /// loader holds one strong count of): its first 32 bytes are the handle.
    Closure(usize),
    /// A copy of a handle seen in a row's state or a menu build's arguments.
    Copy(Handle),
}

/// Whether the command's ABI was read from the client's own item (Windows x64); elsewhere the
/// documented ABI is assumed, as before.
#[cfg(all(windows, target_arch = "x86_64"))]
const ABI_ASSUMED: bool = false;
#[cfg(not(all(windows, target_arch = "x86_64")))]
const ABI_ASSUMED: bool = true;

/// What the loader found of the commands, in this process.
#[derive(Clone, Copy, Debug)]
struct Entries {
    reply: usize,
    edit: usize,
    pane_type: [u8; 16],
}

/// A command waiting for the click that runs it.
type Pending = (MessageCommand, u64);

/// The commands of this process: where they are, the pane handle seen last, and what waits.
#[derive(Default)]
pub struct Commands {
    entries: OnceLock<Entries>,
    handle: Mutex<Option<Pane>>,
    pending: Mutex<VecDeque<Pending>>,
    /// Per command (reply, edit): `Some(Ok)` once its item's call was read and fits the ABI,
    /// `Some(Err(why))` once it did not.
    abi: Mutex<[Option<Result<(), String>>; 2]>,
}

impl Commands {
    /// Says where the commands are: absolute addresses of the client's handlers and the pane's
    /// type id. A second call changes nothing.
    pub fn configure(&self, reply: usize, edit: usize, pane_type: [u8; 16]) {
        let _ = self.entries.set(Entries {
            reply,
            edit,
            pane_type,
        });
    }

    /// Whether [`Commands::configure`] was called: the build has the commands.
    pub fn is_configured(&self) -> bool {
        self.entries.get().is_some()
    }

    fn handle(&self) -> Option<Pane> {
        *self.handle.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps a copied handle, unless a counted one from a menu item is held.
    fn keep_copy(&self, found: Handle) {
        let mut held = self.handle.lock().unwrap_or_else(PoisonError::into_inner);
        if !matches!(*held, Some(Pane::Closure(_))) {
            *held = Some(Pane::Copy(found));
        }
    }

    /// Whether a handle came from the client's own menu item.
    pub fn has_counted_handle(&self) -> bool {
        matches!(self.handle(), Some(Pane::Closure(_)))
    }

    /// Why `command` may not be called yet, if it may not.
    fn abi_refusal(&self, command: MessageCommand) -> Option<String> {
        if ABI_ASSUMED {
            return None;
        }
        let abi = self.abi.lock().unwrap_or_else(PoisonError::into_inner);
        let (own, other) = match command {
            MessageCommand::Edit => (&abi[1], &abi[0]),
            _ => (&abi[0], &abi[1]),
        };
        match (own, other) {
            (Some(Ok(())), _) => None,
            (Some(Err(why)), _) => {
                Some(format!("the client's own item calls it otherwise ({why})"))
            }
            // Both items are built alike: the other one's check stands for this one until its
            // own item is seen (Edit is only on your own messages).
            (None, Some(Ok(()))) => None,
            (None, Some(Err(why))) => Some(format!(
                "the client's own items call the commands otherwise ({why})"
            )),
            (None, None) => {
                Some("the client's Reply item was not read yet (open a message's menu once)".into())
            }
        }
    }

    /// Reads the client's own `id` item ("reply" or "edit") of a message menu being built: its
    /// click handler's `RcBox` at `rc` (value at `+0x10`) and vtable at `vtable`, the menu's
    /// message `message` (0 when unknown). When its `call` slot runs the located command with the
    /// known ABI and its closure starts with the chat pane's handle, the loader takes one strong
    /// count of the `RcBox` and uses that closure as the pane from then on. Returns what to log
    /// (`None`: nothing new).
    ///
    /// # Safety
    /// Only from the message menu's build, on the client's UI thread, with `rc` and `vtable` read
    /// from a native record of that menu just pushed (the `Rc`'s count is not atomic).
    pub unsafe fn learn_item(
        &self,
        memory: &impl Memory,
        id: &str,
        rc: usize,
        vtable: usize,
        message: u64,
    ) -> Option<String> {
        let entries = self.entries.get()?;
        let (n, handler, name) = match id {
            "reply" => (0, entries.reply, "Reply"),
            "edit" => (1, entries.edit, "Edit"),
            _ => return None,
        };
        let checked = self.abi.lock().unwrap_or_else(PoisonError::into_inner)[n].is_some();
        let verdict = (|| -> Result<u8, String> {
            if rc < 0x10000 || vtable < 0x10000 {
                return Err(format!(
                    "its handler is not an Rc<dyn Fn> ({rc:#x}, {vtable:#x})"
                ));
            }
            let (Some(size), Some(align), Some(slot)) = (
                memory.word(vtable + 8),
                memory.word(vtable + 0x10),
                memory.word(vtable + 0x28),
            ) else {
                return Err(format!("its handler's vtable at {vtable:#x} is unreadable"));
            };
            if !align.is_power_of_two() || align > 0x10 || size < HANDLE_SIZE || size > 0x1000 {
                return Err(format!(
                    "its handler's vtable says size {size:#x}, align {align:#x}"
                ));
            }
            let mut code = [0u8; LISTENER_LEN];
            if !memory.read(slot, &mut code) {
                return Err(format!("its call slot {slot:#x} is unreadable"));
            }
            let disp = match check_listener(&code, slot, handler)? {
                Ok(disp) => disp,
                Err(thunk) => {
                    if !memory.read(thunk, &mut code) {
                        return Err(format!("its call slot jumps to {thunk:#x}, unreadable"));
                    }
                    match check_listener(&code, thunk, handler)? {
                        Ok(disp) => disp,
                        Err(again) => {
                            return Err(format!(
                                "its call slot jumps twice ({thunk:#x}, {again:#x})"
                            ));
                        }
                    }
                }
            };
            let mut closure = vec![0u8; size.min(CLOSURE_LEN)];
            if !memory.read(rc + 0x10, &mut closure) {
                return Err(format!("its closure at {:#x} is unreadable", rc + 0x10));
            }
            closure_fits(&closure, &entries.pane_type, disp, message)?;
            Ok(disp)
        })();
        match verdict {
            Ok(disp) => {
                self.abi.lock().unwrap_or_else(PoisonError::into_inner)[n] = Some(Ok(()));
                let pane = rc + 0x10;
                let mut held = self.handle.lock().unwrap_or_else(PoisonError::into_inner);
                let mut same = false;
                if let Some(Pane::Closure(old)) = *held {
                    let (mut a, mut b) = ([0u8; HANDLE_SIZE], [0u8; HANDLE_SIZE]);
                    same = memory.read(old, &mut a) && memory.read(pane, &mut b) && a == b;
                }
                if same {
                    return (!checked).then(|| {
                        format!("message row clicks: the menu's {name} item runs the command as known (message id at +{disp:#x})")
                    });
                }
                let Some(strong) = memory.word(rc) else {
                    return Some(format!(
                        "message row clicks: the menu's {name} item's RcBox at {rc:#x} is unreadable"
                    ));
                };
                if strong == 0 || strong > 1 << 20 {
                    return Some(format!(
                        "message row clicks: the menu's {name} item's RcBox at {rc:#x} counts {strong}; not kept"
                    ));
                }
                // SAFETY: `rc` is the `RcBox` of the client's own `Rc<dyn Fn>` handler of a record
                // just pushed (the caller's contract), readable above with a plausible strong count;
                // `Rc` counts are plain words changed only on the UI thread, which this is. One more
                // strong count is the client's own `Rc::clone`: the closure (and the pane handle it
                // owns) lives until the process ends, the loader never drops it.
                unsafe { *(rc as *mut usize) = strong + 1 };
                let was = held.replace(Pane::Closure(pane));
                drop(held);
                Some(format!(
                    "message row clicks: chat pane learnt from the menu's {name} item (closure {pane:#x}, message id at +{disp:#x}, {})",
                    match was {
                        Some(Pane::Closure(_)) => "replaces the pane of an earlier menu",
                        Some(Pane::Copy(_)) => "replaces a copied handle",
                        None => "the first",
                    }
                ))
            }
            Err(why) => {
                let mut abi = self.abi.lock().unwrap_or_else(PoisonError::into_inner);
                let first = abi[n].is_none();
                if first {
                    abi[n] = Some(Err(why.clone()));
                }
                first.then(|| format!("message row clicks: the menu's {name} item is not run from a double click: {why}"))
            }
        }
    }

    /// Whether a pane handle is known.
    pub fn has_handle(&self) -> bool {
        self.handle().is_some()
    }

    /// Looks for the chat pane's handle in a row's state at `state`; keeps the last one found.
    /// `true` when one was found.
    pub fn scan(&self, memory: &impl Memory, state: usize) -> bool {
        let Some(entries) = self.entries.get() else {
            return false;
        };
        match find_handle(memory, state, SCAN_LEN, &entries.pane_type) {
            Some(found) => {
                self.keep_copy(found);
                true
            }
            None => false,
        }
    }

    /// Takes the pane handle from a pair of handles at `pair` (a message menu's build call gets
    /// one, its context's two weak entities), the first when it is the chat pane's.
    pub fn offer_pair(&self, memory: &impl Memory, pair: usize) -> bool {
        self.offer_pair_why(memory, pair).is_ok()
    }

    /// As [`Commands::offer_pair`]; `Err` says what `pair` held instead (for the log).
    pub fn offer_pair_why(&self, memory: &impl Memory, pair: usize) -> Result<(), String> {
        let Some(entries) = self.entries.get() else {
            return Err("the commands were not found on this build".into());
        };
        let mut bytes = [0u8; 2 * HANDLE_SIZE];
        if pair < 0x10000 || !memory.read(pair, &mut bytes) {
            return Err(format!(
                "its third argument {pair:#x} is not readable memory"
            ));
        }
        if !is_pane_handle(&bytes, &entries.pane_type) {
            let second = is_pane_handle(&bytes[HANDLE_SIZE..], &entries.pane_type);
            return Err(format!(
                "its third argument {pair:#x} does not start with a handle of the chat pane (type {}; the second handle {} it; bytes: {})",
                hex(&entries.pane_type),
                if second { "is" } else { "is not" },
                hex(&bytes)
            ));
        }
        let mut first = [0u8; HANDLE_SIZE];
        first.copy_from_slice(&bytes[..HANDLE_SIZE]);
        self.keep_copy(first);
        Ok(())
    }

    /// Queues `command` for the click that is running; `Err` says why it cannot run.
    pub fn queue(&self, command: MessageCommand, message: u64) -> Result<(), String> {
        if !self.is_configured() {
            return Err("the client's reply and edit commands were not found on this build".into());
        }
        if !self.has_handle() {
            return Err("no chat pane is known yet (open a message's menu once)".into());
        }
        if let Some(why) = self.abi_refusal(command) {
            return Err(why);
        }
        let mut queue = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if queue.len() >= QUEUE_MAX {
            queue.pop_front();
        }
        queue.push_back((command, message));
        Ok(())
    }

    /// Runs what is queued with the window and app of the click listener that is running.
    /// Returns how many commands were called.
    ///
    /// # Safety
    /// Only from a click listener the client called, on its UI thread, with that listener's
    /// `window` and `app`; the addresses given to [`Commands::configure`] must be the client's
    /// own handlers of this process.
    pub unsafe fn run_pending(&self, window: usize, app: usize) -> usize {
        let (Some(entries), Some(pane)) = (self.entries.get(), self.handle()) else {
            return 0;
        };
        // The closure is kept alive by the loader's strong count; a copy lives in this frame.
        let copy;
        let handle: *const u8 = match pane {
            Pane::Closure(at) => at as *const u8,
            Pane::Copy(bytes) => {
                copy = bytes;
                copy.as_ptr()
            }
        };
        let queued: Vec<Pending> = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect();
        for (command, message) in &queued {
            let at = match command {
                MessageCommand::Reply => entries.reply,
                MessageCommand::Edit => entries.edit,
                _ => continue,
            };
            if self.abi_refusal(*command).is_some() {
                continue;
            }
            // SAFETY: `at` is the client's handler with this signature (the locator checked its
            // callers and the menu's own items; on Windows the item's own call was read and is
            // this ABI, `abi_refusal`); `handle` is a pane handle with the chat pane's type id
            // (the client's own counted one inside a kept closure, or a copy), `message` a local
            // the call reads, `window` and `app` the running click's.
            unsafe {
                let call: CommandFn = std::mem::transmute::<usize, CommandFn>(at);
                call(handle, app, message, window);
            }
        }
        queued.len()
    }

    /// Marks both commands' ABI as read (tests: the stand-ins have it).
    #[cfg(test)]
    fn assume_abi(&self) {
        *self.abi.lock().unwrap() = [Some(Ok(())), Some(Ok(()))];
    }

    /// What is waiting.
    pub fn waiting(&self) -> usize {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

/// The commands of this process.
pub fn shared() -> Arc<Commands> {
    static SHARED: OnceLock<Arc<Commands>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

/// The transport's sink for `Host::message_command`: queues the command in [`shared`].
pub struct SharedSink;

impl MessageCommandSink for SharedSink {
    fn run(&self, _plugin: &str, command: MessageCommand, message: u64) -> Result<(), String> {
        shared().queue(command, message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const PANE: [u8; 16] = *b"chat-pane-typeid";
    const OTHER: [u8; 16] = *b"another-type-id!";

    /// A memory image of one block at `at`.
    struct Block {
        at: usize,
        bytes: Vec<u8>,
    }

    impl Memory for Block {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let Some(from) = addr.checked_sub(self.at) else {
                return false;
            };
            match self.bytes.get(from..from + buf.len()) {
                Some(src) => {
                    buf.copy_from_slice(src);
                    true
                }
                None => false,
            }
        }
    }

    fn handle(id: u32, weak: u64, kind: [u8; 16]) -> Handle {
        let mut h = [0u8; HANDLE_SIZE];
        h[..4].copy_from_slice(&id.to_le_bytes());
        h[4..8].copy_from_slice(&1u32.to_le_bytes());
        h[HANDLE_WEAK..HANDLE_WEAK + 8].copy_from_slice(&weak.to_le_bytes());
        h[HANDLE_TYPE..].copy_from_slice(&kind);
        h
    }

    fn row_with(at: usize, handle: Handle) -> Block {
        let mut bytes = vec![0x11u8; SCAN_LEN];
        bytes[at..at + HANDLE_SIZE].copy_from_slice(&handle);
        Block {
            at: 0x7000_0000,
            bytes,
        }
    }

    #[test]
    fn a_handle_of_the_chat_pane_is_found_in_a_rows_state() {
        let want = handle(5, 0x2000_0000, PANE);
        let row = row_with(0x1d8, want);
        assert_eq!(find_handle(&row, row.at, SCAN_LEN, &PANE), Some(want));
        // A dangling weak is still a handle; the client's upgrade fails it.
        let dangling = handle(5, u64::MAX, PANE);
        let row = row_with(0x40, dangling);
        assert_eq!(find_handle(&row, row.at, SCAN_LEN, &PANE), Some(dangling));
    }

    #[test]
    fn other_types_and_odd_handles_are_refused() {
        let row = row_with(0x80, handle(5, 0x2000_0000, OTHER));
        assert_eq!(find_handle(&row, row.at, SCAN_LEN, &PANE), None);
        for bad in [
            handle(0, 0x2000_0000, PANE),
            handle(5, 0x20, PANE),
            handle(5, 0x2000_0004, PANE),
            handle(5, 0xffff_8000_0000_0000, PANE),
        ] {
            let row = row_with(0x80, bad);
            assert_eq!(find_handle(&row, row.at, SCAN_LEN, &PANE), None, "{bad:x?}");
        }
        // A row that cannot be read is not searched.
        let short = Block {
            at: 0x7000_0000,
            bytes: vec![0; 0x20],
        };
        assert_eq!(find_handle(&short, short.at, SCAN_LEN, &PANE), None);
    }

    #[test]
    fn a_pair_from_a_menu_build_gives_the_first_handle_when_it_is_the_panes() {
        let commands = Commands::default();
        let pair = row_with(0, handle(9, 0x2000_0000, PANE));
        assert!(!commands.offer_pair(&pair, pair.at), "not configured yet");
        commands.configure(1, 2, PANE);
        assert!(commands.offer_pair(&pair, pair.at));
        assert!(commands.has_handle());
        let wrong = row_with(0, handle(9, 0x2000_0000, OTHER));
        let fresh = Commands::default();
        fresh.configure(1, 2, PANE);
        assert!(!fresh.offer_pair(&wrong, wrong.at));
        assert!(!fresh.offer_pair(&wrong, 0), "a null pair");
        assert!(!fresh.has_handle());
    }

    #[test]
    fn a_command_waits_for_a_handle_and_for_the_builds_commands() {
        let commands = Commands::default();
        let refused = commands.queue(MessageCommand::Edit, 7).unwrap_err();
        assert!(refused.contains("not found on this build"), "{refused}");
        commands.configure(1, 2, PANE);
        let refused = commands.queue(MessageCommand::Edit, 7).unwrap_err();
        assert!(refused.contains("no chat pane"), "{refused}");
        let row = row_with(0x100, handle(5, 0x2000_0000, PANE));
        assert!(commands.scan(&row, row.at));
        if !ABI_ASSUMED {
            let refused = commands.queue(MessageCommand::Edit, 7).unwrap_err();
            assert!(refused.contains("not read yet"), "{refused}");
        }
        commands.assume_abi();
        assert_eq!(commands.queue(MessageCommand::Edit, 7), Ok(()));
        assert_eq!(commands.waiting(), 1);
        // The queue keeps the newest few.
        for m in 0..10 {
            commands.queue(MessageCommand::Reply, m).unwrap();
        }
        assert_eq!(commands.waiting(), QUEUE_MAX);
    }

    /// A `call` slot at `slot` as 0.1.0.2498 builds it: the shuffle, then `call handler`.
    fn listener(slot: usize, handler: usize, disp: u8) -> Vec<u8> {
        let mut code = vec![0x48, 0x83, 0xEC, 0x28];
        code.extend_from_slice(&SHUFFLE);
        code.push(disp);
        let next = slot + code.len() + 5;
        code.push(0xE8);
        code.extend_from_slice(&((handler as i64 - next as i64) as i32).to_le_bytes());
        code.resize(LISTENER_LEN, 0xCC);
        code
    }

    #[test]
    fn the_items_call_is_read_for_the_message_ids_offset() {
        let (slot, handler) = (0x1_4000_0000usize, 0x1_4100_0000usize);
        assert_eq!(
            check_listener(&listener(slot, handler, 0x40), slot, handler),
            Ok(Ok(0x40))
        );
        // A call of something else, or another shuffle, is refused with what was seen.
        assert!(check_listener(&listener(slot, handler + 16, 0x40), slot, handler).is_err());
        let mut other = listener(slot, handler, 0x40);
        other[4] = 0x48;
        assert!(check_listener(&other, slot, handler).is_err());
        // Anything but a stack frame before the shuffle may move `rcx`: refused.
        let mut moved = listener(slot, handler, 0x40);
        moved[..4].copy_from_slice(&[0x48, 0x83, 0xC1, 0x08]);
        let refused = check_listener(&moved, slot, handler).unwrap_err();
        assert!(refused.contains("more than a stack frame"), "{refused}");
        // A thunk is followed by the caller.
        let mut thunk = vec![0xE9];
        thunk.extend_from_slice(&0x100i32.to_le_bytes());
        thunk.resize(LISTENER_LEN, 0xCC);
        assert_eq!(
            check_listener(&thunk, slot, handler),
            Ok(Err(slot + 5 + 0x100))
        );
    }

    #[test]
    fn the_items_closure_holds_the_pane_and_the_message() {
        let mut closure = vec![0u8; 0x50];
        closure[..HANDLE_SIZE].copy_from_slice(&handle(5, 0x2000_0000, PANE));
        closure[0x40..0x48].copy_from_slice(&MESSAGE_ID.to_le_bytes());
        assert_eq!(closure_fits(&closure, &PANE, 0x40, MESSAGE_ID), Ok(()));
        assert_eq!(closure_fits(&closure, &PANE, 0x40, 0), Ok(()));
        assert!(closure_fits(&closure, &PANE, 0x40, MESSAGE_ID + 1).is_err());
        assert!(closure_fits(&closure, &OTHER, 0x40, MESSAGE_ID).is_err());
        assert!(closure_fits(&closure, &PANE, 0x48, MESSAGE_ID).is_err());
    }

    const MESSAGE_ID: u64 = 1_581_818_945_109_753_917;

    static EDITED: AtomicUsize = AtomicUsize::new(0);
    static REPLIED: AtomicUsize = AtomicUsize::new(0);
    static WINDOW: AtomicUsize = AtomicUsize::new(0);
    static APP: AtomicUsize = AtomicUsize::new(0);
    static ID_SEEN: AtomicUsize = AtomicUsize::new(0);
    static TYPE_SEEN: AtomicUsize = AtomicUsize::new(0);

    fn note(pane: *const u8, app: usize, message: *const u64, window: usize) {
        APP.store(app, Ordering::SeqCst);
        WINDOW.store(window, Ordering::SeqCst);
        // SAFETY: the stand-ins are called with the handle and message `run_pending` owns.
        unsafe {
            ID_SEEN.store(*message as usize, Ordering::SeqCst);
            TYPE_SEEN.store(usize::from(*pane.add(HANDLE_TYPE)), Ordering::SeqCst);
        }
    }

    unsafe extern "C-unwind" fn stand_in_edit(
        pane: *const u8,
        app: usize,
        message: *const u64,
        window: usize,
    ) -> usize {
        EDITED.fetch_add(1, Ordering::SeqCst);
        note(pane, app, message, window);
        0
    }

    unsafe extern "C-unwind" fn stand_in_reply(
        pane: *const u8,
        app: usize,
        message: *const u64,
        window: usize,
    ) -> usize {
        REPLIED.fetch_add(1, Ordering::SeqCst);
        note(pane, app, message, window);
        0
    }

    static APP_WORD: AtomicUsize = AtomicUsize::new(0);
    static WINDOW_WORD: AtomicUsize = AtomicUsize::new(0);

    /// Reads `app` and `window` the way the real handler does: one dereference each (the handler
    /// loads the word at `[app]` / `[window]`), so a pointer to a pointer would read a stack address.
    unsafe extern "C-unwind" fn stand_in_reads_app(
        _pane: *const u8,
        app: usize,
        _message: *const u64,
        window: usize,
    ) -> usize {
        // SAFETY: the test passes the addresses of two live words.
        unsafe {
            APP_WORD.store(*(app as *const usize), Ordering::SeqCst);
            WINDOW_WORD.store(*(window as *const usize), Ordering::SeqCst);
        }
        0
    }

    #[test]
    fn app_and_window_reach_the_handler_as_the_listener_got_them() {
        let commands = Commands::default();
        commands.configure(
            stand_in_reads_app as unsafe extern "C-unwind" fn(_, _, _, _) -> usize as usize,
            stand_in_reads_app as unsafe extern "C-unwind" fn(_, _, _, _) -> usize as usize,
            PANE,
        );
        commands.assume_abi();
        let row = row_with(0x200, handle(5, 0x2000_0000, PANE));
        assert!(commands.scan(&row, row.at));
        let app_body: usize = 0xA991_0001;
        let window_body: usize = 0x31D0_0002;
        commands.queue(MessageCommand::Reply, 7).unwrap();
        // SAFETY: the handler is the stand-in above; both addresses are live locals.
        let ran = unsafe {
            commands.run_pending(
                std::ptr::addr_of!(window_body) as usize,
                std::ptr::addr_of!(app_body) as usize,
            )
        };
        assert_eq!(ran, 1);
        assert_eq!(APP_WORD.load(Ordering::SeqCst), app_body);
        assert_eq!(WINDOW_WORD.load(Ordering::SeqCst), window_body);
    }

    #[test]
    fn the_queued_commands_call_the_clients_handlers_with_the_clicks_window_and_app() {
        let commands = Commands::default();
        commands.configure(
            stand_in_reply as unsafe extern "C-unwind" fn(_, _, _, _) -> usize as usize,
            stand_in_edit as unsafe extern "C-unwind" fn(_, _, _, _) -> usize as usize,
            PANE,
        );
        commands.assume_abi();
        let row = row_with(0x200, handle(5, 0x2000_0000, PANE));
        assert!(commands.scan(&row, row.at));
        commands.queue(MessageCommand::Edit, 111).unwrap();
        // SAFETY: the handlers are the stand-ins above.
        let ran = unsafe { commands.run_pending(0xaaaa, 0xbbbb) };
        assert_eq!(ran, 1);
        assert_eq!(EDITED.load(Ordering::SeqCst), 1);
        assert_eq!(REPLIED.load(Ordering::SeqCst), 0);
        assert_eq!(WINDOW.load(Ordering::SeqCst), 0xaaaa);
        assert_eq!(APP.load(Ordering::SeqCst), 0xbbbb);
        assert_eq!(ID_SEEN.load(Ordering::SeqCst), 111);
        assert_eq!(TYPE_SEEN.load(Ordering::SeqCst), usize::from(PANE[0]));
        commands.queue(MessageCommand::Reply, 222).unwrap();
        // SAFETY: as above.
        assert_eq!(unsafe { commands.run_pending(1, 2) }, 1);
        assert_eq!(REPLIED.load(Ordering::SeqCst), 1);
        assert_eq!(ID_SEEN.load(Ordering::SeqCst), 222);
        // Nothing left: a second click calls nothing.
        // SAFETY: as above.
        assert_eq!(unsafe { commands.run_pending(1, 2) }, 0);
        assert_eq!(commands.waiting(), 0);
    }
}
