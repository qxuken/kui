//! `Core`'s application menu bar: the declaration, the one open menu the
//! drawn bar keeps, and the two doors a chosen item comes back through.
//!
//! The declaration is data and sticky, the way the window title is: a frame
//! that declares none leaves the last one in force and a frame that
//! declares an empty bar takes it away, so the driver diffs
//! [`Core::menu_bar_revision`] rather than a tree.
//!
//! Where the platform owns a bar the driver hands the declaration over and
//! reports back through [`Core::activate_menu_bar_item`]. Where it does not,
//! [`crate::widgets::menu_bar`] draws it: its titles and its rows are
//! ordinary nodes with ordinary click payloads, and this module *takes
//! those events back* by key — recorded while building, never guessed at
//! from a payload — exactly as `menu_api` does for the open context menu's
//! rows. What reaches the app is one `{kind:"menu", role, item}`, the same
//! event both menus have always posted.

use crate::input::{DeferredInput, UiEvent};
use crate::key::Key;
use crate::menu::{MenuBar, MenuItem};
use crate::runtime::Core;
use crate::tree::OriginId;

// Both an unchanged redeclaration and a replaced bar release IDs and text.
// Return buffers in reverse construction order (children before their
// parent at build time) so most have sufficient capacity on the next pass.
fn recycle_bar(mut bar: MenuBar) {
    fn recycle_items(items: &mut [MenuItem]) {
        for item in items.iter_mut().rev() {
            if let Some(accel) = item.accel.take() {
                crate::menu::recycle_text(accel);
            }
            crate::menu::recycle_text(std::mem::take(&mut item.label));
            if let Some(id) = &mut item.id {
                crate::message::storage::recycle(id);
            }
            if !item.submenu.is_empty() {
                recycle_items(&mut item.submenu);
            }
        }
    }
    if let Some(msg) = &mut bar.on_menu {
        crate::message::storage::recycle(msg);
    }
    for menu in bar.menus.iter_mut().rev() {
        crate::menu::recycle_text(std::mem::take(&mut menu.label));
        recycle_items(&mut menu.items);
    }
}

/// Both owners and title indices can change in a discarded branch.
/// Preserve the open path and the input that opened it. The declaration
/// itself is moved aside only if a build actually replaces it.
pub(super) struct BarBeforeLayout {
    revision: u64,
    context_revision: u64,
    origin: OriginId,
    instance: Option<super::Placement>,
    open: Option<usize>,
    root: Option<Key>,
    frame: Option<u64>,
    sub: super::menu_api::Submenus,
    editor: Option<super::select_api::ControlTarget>,
    focus: Option<super::select_api::ControlTarget>,
}

impl Core {
    pub(super) fn bar_before_layout(&self) -> BarBeforeLayout {
        BarBeforeLayout {
            revision: self.menu_bar_rev,
            context_revision: self.menu_revision,
            origin: self.menu_bar_origin,
            instance: self.menu_bar_instance,
            open: self.menu_bar_open,
            root: self.menu_bar_open_root,
            frame: self.menu_bar_frame,
            sub: self.menu_bar_sub.clone(),
            editor: self.menu_editor,
            focus: self.menu_focus,
        }
    }

    pub(super) fn finish_bar_layout(&mut self, old: BarBeforeLayout) {
        if self.provisional() {
            if let Some(prior) = &mut self.prior_menu_bar {
                std::mem::swap(&mut self.menu_bar, prior);
            }
            self.menu_bar_rev = old.revision;
            self.menu_bar_origin = old.origin;
            self.menu_bar_instance = old.instance;
            self.menu_bar_open = old.open;
            self.menu_bar_open_root = old.root;
            self.menu_bar_frame = old.frame;
            self.menu_bar_sub = old.sub;
            // The context menu shares these targets with the bar. A
            // newly opened menu survives the retry with its own editor.
            if self.menu_revision == old.context_revision {
                self.menu_editor = old.editor;
                self.menu_focus = old.focus;
            }
        }
        if let Some(Some(bar)) = self.prior_menu_bar.take() {
            recycle_bar(bar);
        }
    }

    /// Declares the application menu for this frame.
    ///
    /// Sticky, and diffed: declaring the same bar again costs one
    /// comparison and changes nothing, a different one bumps
    /// [`Self::menu_bar_revision`] for the driver to notice, and an empty
    /// [`MenuBar`] is how an app takes the bar away. A frame that says
    /// nothing leaves the last declaration standing — which is what lets a
    /// palette window declare no menu and leave the document window's bar
    /// alone.
    ///
    /// Every item's accelerator is normalized on the way in: a portable
    /// `"mod+s"` becomes the platform's own spelling (`"⌘S"`, `"Ctrl+S"`),
    /// so the drawn bar and the platform's read the same and the platform's
    /// can bind the key. A spelling kui cannot parse is left exactly as
    /// written and drawn as written — an app's own shortcut is the app's.
    pub fn declare_menu_bar(&mut self, bar: MenuBar) {
        // Replaying nodes cannot reinstall the bar or its on_menu
        // handler after a provisional declaration was discarded.
        self.taint_kept("it declared an application menu");
        let bar = normalize(bar, self.platform);
        // Even with identical rows, a queued native pick must not be
        // delivered to a replacement component.
        self.menu_bar_origin = self.origin();
        let instance = self.current_placement();
        let changed_owner = instance != self.menu_bar_instance;
        if changed_owner {
            self.set_menu_bar_open(None);
        }
        self.menu_bar_instance = instance;
        if self.menu_bar.as_ref() == Some(&bar) {
            self.menu_bar_rev += u64::from(changed_owner);
            recycle_bar(bar);
            return;
        }
        // An open menu describes a bar that may no longer exist. Identity
        // is the label at that index: an item list that changed under an
        // open menu is ordinary (a row enabling, a setting checking), but a
        // *different menu* at that index leaves the open index naming
        // something the user never opened — and the row keys are derived
        // from the index, so the next click would perform the new menu's
        // item at that position.
        let open_moved = self.menu_bar_open.is_some_and(|i| {
            fn label(b: &MenuBar, i: usize) -> Option<&str> {
                b.menus.get(i).map(|m| m.label.as_str())
            }
            self.menu_bar.as_ref().and_then(|old| label(old, i)) != label(&bar, i)
        });
        if open_moved {
            self.menu_bar_open = None;
            self.menu_bar_frame = None;
            self.menu_bar_sub = super::menu_api::Submenus::default();
        }
        let prior = self.menu_bar.replace(bar);
        if self.build_pass == super::BuildPass::First && self.prior_menu_bar.is_none() {
            self.prior_menu_bar = Some(prior);
        } else if let Some(old) = prior {
            recycle_bar(old);
        }
        self.menu_bar_rev += 1;
    }

    /// The declaration in force, if any frame has made one.
    pub fn menu_bar(&self) -> Option<&MenuBar> {
        self.menu_bar.as_ref()
    }

    /// Bumped whenever the declaration or its owner changes. A driver keeps the number
    /// it last applied and touches the platform only when they differ —
    /// the menu-bar analogue of the title diff, and the reason re-declaring
    /// an unchanged bar every frame costs nothing.
    pub fn menu_bar_revision(&self) -> u64 {
        self.menu_bar_rev
    }

    /// Tells the core that the platform owns the menu bar — macOS's, which
    /// is not in any window. The drawn bar then
    /// draws nothing, and the driver is the one that hands the declaration
    /// over and reports what was chosen.
    ///
    /// Off by default, like [`Self::set_native_menus`]: a host that says
    /// nothing draws its own bar, which is what every headless test and
    /// every binding without a runner sees.
    pub fn set_native_menu_bar(&mut self, on: bool) {
        self.native_menu_bar = on;
    }

    /// Whether the platform said the menu bar is its.
    pub fn native_menu_bar(&self) -> bool {
        self.native_menu_bar
    }

    /// Which menu of the drawn bar is open, if any. Retained by the core
    /// because it is the one thing the widget cannot derive from the frame
    /// — and always `None` while the platform draws
    /// the bar, since then the open menu is the platform's.
    pub fn menu_bar_open(&self) -> Option<usize> {
        self.menu_bar_open
    }

    /// The submenus open in the drawn bar's open menu, as
    /// [`Self::menu_submenus`] reads the context menu's (backlog F128).
    pub fn menu_bar_submenus(&self) -> &[usize] {
        &self.menu_bar_sub.open
    }

    /// Opens one of the drawn bar's menus, closes it (`None`), and is what
    /// a press on a title goes through. Public because a keymap is as good
    /// a reason to open the File menu as a click is; out of range closes.
    pub fn set_menu_bar_open(&mut self, menu: Option<usize>) {
        let menu = menu.filter(|i| {
            self.menu_bar
                .as_ref()
                .and_then(|b| b.menus.get(*i))
                .is_some_and(|m| m.enabled && !m.items.is_empty())
        });
        if menu == self.menu_bar_open {
            return;
        }
        // Another menu, or none: whatever submenus were open were the old
        // one's (backlog F128).
        self.menu_bar_sub = super::menu_api::Submenus::default();
        // Which editor the menu is about, remembered as the menu opens for
        // the reason `open_menu` remembers it: the rows are focusable, so
        // by the time Copy runs the field the user was in has lost focus.
        //
        // Only when there *is* one, and never `None` over an answer already
        // recorded: a press on a title has moved focus to the title before
        // this runs (`Core::remember_menu_focus` is where the field was
        // caught), and hovering across to another title runs it again with
        // focus inside the open menu. Either would otherwise erase the
        // field the menu is about and leave Cut with nothing to cut.
        if menu.is_some()
            && let Some(editor) = self.edit.focused()
        {
            self.menu_editor = Some(self.control_target(editor));
        }
        self.menu_bar_frame = menu.map(|_| self.menu_bar_frame.unwrap_or(self.frame_no));
        self.menu_bar_open_root = menu.and(self.menu_bar_root);
        self.menu_bar_open = menu;
    }

    /// The platform's menu bar reports that an item was chosen: the same
    /// path a press on the drawn bar's row takes. The core performs the
    /// standard roles it can, queues what the host must do
    /// (`take_menu_actions`) and returns the events the app hears.
    ///
    /// An index past the end does nothing, which is what a host reporting a
    /// row this build does not have should do.
    pub fn activate_menu_bar_item(&mut self, menu: usize, item: usize) -> Vec<UiEvent> {
        self.activate_menu_bar_path(menu, &[item])
    }

    /// [`Self::activate_menu_bar_item`] for a row inside a submenu of menu
    /// `menu`, by its path ([`crate::menu::MenuBar::item_at`]) — what a
    /// platform bar whose menus nest reports (backlog F128). A row that
    /// opens a submenu, a dead row or one under a dead row or menu, or a
    /// path that names none, does nothing.
    pub fn activate_menu_bar_path(&mut self, menu: usize, path: &[usize]) -> Vec<UiEvent> {
        let mut out = Vec::new();
        let Some(item) = self
            .menu_bar
            .as_ref()
            .and_then(|b| b.menus.get(menu))
            .filter(|m| m.enabled && MenuItem::choosable_at(&m.items, path))
            .and_then(|m| MenuItem::at_path(&m.items, path))
            .cloned()
        else {
            return out;
        };
        // The app's own menu float closes first, as for an accelerator
        // pressed here (backlog C109): the platform's bar took ⌘C as its
        // Copy's key equivalent before the window saw the key, and focus
        // goes back to the field the float took it from.
        self.leave_menu_float(crate::window::DismissReason::Accelerator, &mut out);
        // Nothing displaced focus — the platform's menu bar is not in this
        // window and takes none — so the editor is simply whichever one has
        // it now.
        self.remember_menu_focus();
        let (target, origin) = (self.menu_bar_target(), self.menu_bar_origin);
        self.perform_menu_item(&item, target, origin, true, &mut out);
        // The way out an input's events take, as `activate_menu_path`'s
        // do: stamped with the window and the slot, logged in the
        // devtools, and a message field the data took warned about.
        self.outbound(&mut out);
        out
    }

    /// Where a menu-bar event lands: the bar's own root when one is drawn,
    /// and the frame root when the platform draws it and there is no node.
    fn menu_bar_target(&self) -> Key {
        self.menu_bar_root.unwrap_or(Key::ROOT)
    }

    pub(crate) fn set_native_bar_site(&mut self, root: Key) {
        self.native_bar_site = self.menu_bar_instance.map(|_| root);
    }

    /// The drawn bar reports its root this frame (`widgets::menu_bar`):
    /// where a menu-bar event lands (`menu_bar_target`). Its titles and
    /// rows are known by their origin, not by key.
    pub(crate) fn set_menu_bar_root(&mut self, root: Key) {
        // A same-titled menu in a different subtree is a new control.
        // Close the old dropdown before drawing the replacement.
        if self.menu_bar_open_root.is_some_and(|old| old != root) {
            self.set_menu_bar_open(None);
        }
        self.menu_bar_open_root = self.menu_bar_open.map(|_| root);
        self.menu_bar_root = Some(root);
    }

    /// Filters the events one input produced: anything belonging to the
    /// drawn bar is consumed and acted on — a title opens or closes its
    /// menu, a row performs its item, a dismissal closes what is open — and
    /// what the app hears instead is the item's own payload.
    ///
    /// Runs beside `consume_menu_events` on the way out of `handle_input`,
    /// so a bar the app never declared can leak nothing and an app that
    /// declared one never sees its plumbing.
    pub(crate) fn consume_menu_bar_events(&mut self, out: &mut Vec<UiEvent>) {
        if self.menu_bar_root.is_none() {
            return;
        }
        // A `dismiss` is the bar's own: Escape, or a press outside it while
        // a menu is open (the bar is the modal scope then, so its titles
        // stay live and the app below does not).
        let taken = self.take_surface_events(out, OriginId::MENU_BAR);
        let (title, row, dismissed) = (taken.title, taken.row_path(), taken.dismissed);
        if let Some(i) = title {
            // A press on the open menu's own title closes it, which is
            // what every menu bar does and what makes the title a toggle.
            let next = (self.menu_bar_open != Some(i)).then_some(i);
            self.set_menu_bar_open(next);
            if self.menu_bar_open.is_some()
                && let Some(press) = taken.title_press
            {
                self.menu_bar_frame = Some(press);
            }
        } else if let Some(path) = row {
            let Some(menu) = self.menu_bar_open else {
                return;
            };
            let item = self
                .menu_bar
                .as_ref()
                .and_then(|b| b.item_at(menu, &path))
                .cloned();
            // A row with a submenu opens it, as in the context menu.
            if item.as_ref().is_some_and(MenuItem::has_submenu) {
                let keyboard = self.focus_visible;
                self.open_submenu(super::MenuSurface::Bar, path, keyboard);
                return;
            }
            self.with_menu_gesture(
                self.menu_bar_frame.map(DeferredInput::at),
                out,
                |core, out| {
                    core.set_menu_bar_open(None);
                    if let Some(item) = item {
                        core.perform_menu_item(
                            &item,
                            core.menu_bar_target(),
                            core.menu_bar_origin,
                            true,
                            out,
                        );
                    }
                },
            );
        } else if dismissed {
            self.set_menu_bar_open(None);
        }
    }

    /// A press has landed on a node of the drawn bar: remember the editor
    /// it is about *now*, because the press is what moves focus onto the
    /// title and the menu does not open until the release.
    ///
    /// The truth at press time, `None` included — a menu opened with no
    /// field focused is about no field, and must not inherit the one an
    /// earlier menu was about.
    pub(crate) fn remember_menu_focus(&mut self) {
        self.menu_editor = self.edit.focused().map(|key| self.control_target(key));
        self.menu_focus = self.key_focus().map(|key| self.control_target(key));
    }
}

/// Rewrites every accelerator kui can parse into the platform's own
/// spelling, and leaves the rest exactly as declared. Runs once per
/// changed declaration and not per frame, which is why `declare_menu_bar`
/// compares after normalizing rather than before.
fn normalize(mut bar: MenuBar, platform: crate::rules::Platform) -> MenuBar {
    for menu in &mut bar.menus {
        MenuItem::normalize_accels(&mut menu.items, platform);
    }
    bar
}
