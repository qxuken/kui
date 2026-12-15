//! Menus as data: the rows of a context menu or the application menu bar,
//! what the window has open, and what a host still has to do after a row
//! is chosen.
//!
//! An app meets this module through `Ui::open_menu` / `Core::open_menu`
//! (a [`Menu`] over a node, usually from a `contextmenu` event), through
//! `Core::declare_menu_bar` (a [`MenuBar`] of [`BarMenu`]s), and through
//! the `menu` event a chosen row posts on the node the menu was about. A
//! host that holds the core drains [`MenuAction`]s with
//! `Core::take_menu_actions`: the clipboard work the core cannot do itself.
//! Nothing here draws; the stock renderer builds ordinary nodes into the
//! frame, and a platform that owns menus (the macOS menu bar) gets the
//! same list.
//!
//! ```rust
//! use kui_core::{
//!     Accel, BarMenu, Core, Key, Menu, MenuAction, MenuBar, MenuItem, MenuRole, Vec2,
//! };
//!
//! let bar = MenuBar::new(vec![
//!     BarMenu::new("File", vec![
//!         MenuItem::new("Open...").id("open").accel("mod+o"),
//!         MenuItem::separator(),
//!         MenuItem::new("Quit").id("quit"),
//!     ]),
//!     BarMenu::new("Edit", vec![
//!         MenuItem::role(MenuRole::Cut),
//!         MenuItem::role(MenuRole::Copy),
//!         MenuItem::role(MenuRole::Paste),
//!     ]),
//! ]);
//! let mut core = Core::new();
//! core.declare_menu_bar(bar);
//! assert_eq!(core.menu_bar().map(|b| b.menus.len()), Some(2));
//!
//! // A context menu over a node, at the point the press landed.
//! let items = vec![
//!     MenuItem::new("Inspect").id("inspect"),
//!     MenuItem::new("Delete").id("delete").enabled(false),
//! ];
//! core.open_menu(Menu::new(Key::ROOT, Vec2::new(40.0, 30.0), items));
//!
//! // After a row is chosen, the host finishes what the core cannot.
//! for action in core.take_menu_actions() {
//!     match action {
//!         MenuAction::SetClipboard { text, .. } => println!("copy {text}"),
//!         MenuAction::Paste => println!("read the clipboard"),
//!         other => println!("{other:?}"),
//!     }
//! }
//!
//! // Accelerators are display text; `Accel` parses them for a native bar.
//! let accel = Accel::parse("mod+shift+s").unwrap();
//! assert!(accel.mods.shift);
//! ```

use crate::geom::Vec2;
use crate::key::Key;
use crate::rules::Platform;
use crate::tree::OriginId;
use crate::value::Value;
use std::borrow::Cow;
use std::cell::RefCell;

// The builders precede the choice of Core. Reuse only empty, short string
// buffers from discarded bars. Live bars always own all of their strings.
thread_local! {
    static TEXT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

const MAX_TEXT_BYTES: usize = 256;

pub(crate) fn recycle_text(mut text: String) {
    if (1..=MAX_TEXT_BYTES).contains(&text.capacity()) {
        let _ = TEXT.try_with(|cell| {
            let mut spare = cell.borrow_mut();
            if spare.len() < 192 {
                text.clear();
                spare.push(text);
            }
        });
    }
}

fn menu_text(text: Cow<'_, str>) -> String {
    if let Cow::Borrowed(s) = text
        && (1..=MAX_TEXT_BYTES).contains(&s.len())
        && let Ok(Some(mut buf)) = TEXT.try_with(|cell| cell.borrow_mut().pop())
    {
        buf.push_str(s);
        return buf;
    }
    text.into_owned()
}

/// What an item *means*, as far as anything outside the app is concerned.
///
/// The roles exist for two reasons and neither is decoration. A host with
/// a native menu maps them onto its own standard items, so Copy is the
/// platform's Copy — its wording, its accelerator, its position; and the
/// core acts on the ones it can act on without asking anybody
/// ([`MenuRole::SelectAll`]) or with one round trip through the host (the
/// clipboard three). [`MenuRole::Custom`] is an item the app invented,
/// which only the app can perform.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuRole {
    /// The app's own item: choosing it posts the item's payload and the
    /// core does nothing else.
    #[default]
    Custom,
    /// A divider. Never focusable, never chosen, no payload.
    Separator,
    Cut,
    Copy,
    Paste,
    SelectAll,
    /// Show the platform's definition/Look Up panel for the selection.
    /// The core cannot draw one: with no host to answer it, the item is
    /// not offered.
    LookUp,
    /// The application menu's rows a Mac performs itself (backlog F152):
    /// the standard About panel, hiding the app, hiding the others,
    /// showing them all, and quitting. On a menu bar macOS draws they are
    /// the platform's own items, sent to `NSApplication`
    /// (`orderFrontStandardAboutPanel:`, `hide:`,
    /// `hideOtherApplications:`, `unhideAllApplications:`, `terminate:`),
    /// and post nothing. In a menu the core draws, Hide, Hide Others and
    /// Show All mean nothing and are not offered; About and Quit are drawn
    /// and post their `menu` event like the app's own rows, for the app to
    /// show its about box and close.
    About,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
}

impl MenuRole {
    /// Every role, in wire order: the index a binding that spells roles as
    /// numbers sends (C's `KUI_MENU_*`), pinned there by name. Append-only,
    /// like every list a C enum restates.
    pub const ALL: [MenuRole; 12] = [
        MenuRole::Custom,
        MenuRole::Separator,
        MenuRole::Cut,
        MenuRole::Copy,
        MenuRole::Paste,
        MenuRole::SelectAll,
        MenuRole::LookUp,
        MenuRole::About,
        MenuRole::Hide,
        MenuRole::HideOthers,
        MenuRole::ShowAll,
        MenuRole::Quit,
    ];

    /// The role a wire name spells, for the bindings that take roles as
    /// strings: the inverse of [`Self::name`], so a binding cannot accept
    /// a spelling the event will not report back. `None` for a name that
    /// is no role.
    pub fn from_name(name: &str) -> Option<MenuRole> {
        Self::ALL.into_iter().find(|r| r.name() == name)
    }

    /// The wire name, for the bindings and the report.
    pub fn name(self) -> &'static str {
        match self {
            MenuRole::Custom => "custom",
            MenuRole::Separator => "separator",
            MenuRole::Cut => "cut",
            MenuRole::Copy => "copy",
            MenuRole::Paste => "paste",
            MenuRole::SelectAll => "selectAll",
            MenuRole::LookUp => "lookUp",
            MenuRole::About => "about",
            MenuRole::Hide => "hide",
            MenuRole::HideOthers => "hideOthers",
            MenuRole::ShowAll => "showAll",
            MenuRole::Quit => "quit",
        }
    }

    /// The label the stock renderer draws when the item declares none.
    /// A native renderer ignores this and uses the platform's wording,
    /// which is the point of having a role at all.
    pub fn default_label(self) -> &'static str {
        match self {
            MenuRole::Custom | MenuRole::Separator => "",
            MenuRole::Cut => "Cut",
            MenuRole::Copy => "Copy",
            MenuRole::Paste => "Paste",
            MenuRole::SelectAll => "Select All",
            MenuRole::LookUp => "Look Up",
            MenuRole::About => "About",
            MenuRole::Hide => "Hide",
            MenuRole::HideOthers => "Hide Others",
            MenuRole::ShowAll => "Show All",
            MenuRole::Quit => "Quit",
        }
    }

    /// The shortcut the stock renderer draws beside the row when the item
    /// declares none, spelled the way the platform spells it — Command on
    /// macOS, Control elsewhere, the same split [`KeyMods::primary`] makes
    /// for the key that produces it.
    ///
    /// Display only, like every accelerator here: the core binds nothing,
    /// and the row only names the key the host is already handling. Empty
    /// for the roles with no standard shortcut — `Custom` above all, since
    /// an app's own accelerator is the app's to declare
    /// ([`MenuItem::accel`]) — and empty for `LookUp`, whose shortcut
    /// belongs to the one platform that has the panel and draws its own
    /// menu anyway.
    ///
    /// [`KeyMods::primary`]: crate::input::KeyMods::primary
    pub fn default_accel(self) -> &'static str {
        self.default_accel_on(Platform::current())
    }

    /// [`Self::default_accel`] as `platform` spells it: what a core told it
    /// runs on another platform than the build's draws (backlog F220).
    pub fn default_accel_on(self, platform: Platform) -> &'static str {
        let mac = platform == Platform::MacOs;
        match self {
            MenuRole::Cut if mac => "⌘X",
            MenuRole::Copy if mac => "⌘C",
            MenuRole::Paste if mac => "⌘V",
            MenuRole::SelectAll if mac => "⌘A",
            MenuRole::Hide if mac => "⌘H",
            MenuRole::HideOthers if mac => "⌥⌘H",
            MenuRole::Quit if mac => "⌘Q",
            MenuRole::Cut => "Ctrl+X",
            MenuRole::Copy => "Ctrl+C",
            MenuRole::Paste => "Ctrl+V",
            MenuRole::SelectAll => "Ctrl+A",
            MenuRole::Custom
            | MenuRole::Separator
            | MenuRole::LookUp
            | MenuRole::About
            | MenuRole::Hide
            | MenuRole::HideOthers
            | MenuRole::ShowAll
            | MenuRole::Quit => "",
        }
    }

    /// Whether only a platform's application can perform this: the
    /// application menu's rows (backlog F152).
    pub fn is_app(self) -> bool {
        matches!(
            self,
            MenuRole::About
                | MenuRole::Hide
                | MenuRole::HideOthers
                | MenuRole::ShowAll
                | MenuRole::Quit
        )
    }

    /// Whether a menu the core draws offers the row: not the three that
    /// mean nothing without a Mac's application to hide.
    pub fn drawn(self) -> bool {
        !matches!(
            self,
            MenuRole::Hide | MenuRole::HideOthers | MenuRole::ShowAll
        )
    }

    /// Whether the core performs this itself, or with one hand from the
    /// host. `false` is an item only the app can carry out.
    pub fn is_builtin(self) -> bool {
        !matches!(self, MenuRole::Custom | MenuRole::Separator)
    }
}

/// One row of a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    /// What the row reads. Empty takes the role's default wording.
    pub label: String,
    pub role: MenuRole,
    /// A disabled row is drawn dimmed, is not focusable, and cannot be
    /// chosen — Paste with an empty clipboard, Copy with no selection.
    /// Present rather than absent on purpose: a menu whose rows move
    /// depending on what is possible is a menu nobody builds muscle
    /// memory for.
    pub enabled: bool,
    /// Posted as the event payload when the row is chosen. A `Custom`
    /// item without one posts its label.
    pub id: Option<Value>,
    /// Drawn with a checkmark, and the platform's own check state where a
    /// host renders the menu itself. A setting the row *is* rather than a
    /// command it runs — View ▸ Show Sidebar — and inert for every other
    /// row, which is why it is a flag beside the label and not a role.
    pub checked: bool,
    /// Drawn right-aligned and dimmed; the core binds nothing to it. The
    /// keyboard shortcut is the app's or the platform's, and an
    /// accelerator here only says which one it is. A standard row that
    /// declares none takes its role's ([`MenuRole::default_accel`]), the
    /// way an empty label takes the role's wording.
    pub accel: Option<String>,
    /// The rows of the menu this row opens: empty for an ordinary row. A
    /// row with a submenu is drawn with a chevron and is never chosen
    /// itself — hovering it, clicking it, Enter or the Right arrow opens
    /// its menu beside it, and Left or Escape closes it again — and what
    /// a chosen row inside posts is that row's own `menu` event, on the
    /// node the outermost menu is about (backlog F128). Nests to any
    /// depth. `MenuItem::submenu(label, items)` builds one.
    pub submenu: Vec<MenuItem>,
    /// The row *is* its `accel` (backlog F151): chosen — by the pointer, or
    /// by the key equivalent a platform menu binds — it plays that chord to
    /// wherever the keyboard is, as the standard Edit menu's rows do (ADR
    /// 0030, decision 3), and posts no `menu` event. A field with focus
    /// then undoes, copies or moves its caret through the code its key
    /// takes, and a sink that binds the chord hears it — so a declared
    /// Edit or Format menu needs no rebuilding as focus moves. A row whose
    /// `accel` does not parse is an ordinary row.
    pub replay: bool,
}

impl MenuItem {
    /// A row from plain data: a map with `label`, `role` (a wire name;
    /// absent is `custom`), `enabled` (default true), `checked` (default
    /// false), `id`, `accel` and `items` (a submenu's rows, the same maps).
    /// A custom row needs a label, since the label is what it posts when it
    /// has no `id`. Every binding funnels its rows through here —
    /// `openMenu`'s list and a menu bar's alike — so a row can never mean
    /// two things.
    pub fn from_value(v: &Value) -> Result<Self, String> {
        let Value::Map(_) = v else {
            return Err("each menu item is an object".into());
        };
        let role = match v.get_str("role") {
            None => MenuRole::Custom,
            Some(name) => MenuRole::from_name(name)
                .ok_or_else(|| format!("unknown menu item role {name:?}"))?,
        };
        let label = v.get_str("label").unwrap_or_default().to_string();
        if label.is_empty() && role == MenuRole::Custom {
            return Err("a custom menu item needs a label".into());
        }
        Ok(MenuItem {
            label,
            role,
            enabled: v.get_bool("enabled").unwrap_or(true),
            checked: v.get_bool("checked").unwrap_or(false),
            id: v.get("id").filter(|id| **id != Value::Null).cloned(),
            accel: v.get_str("accel").map(str::to_string),
            replay: v.get_bool("replay").unwrap_or(false),
            submenu: match v.get("items") {
                None | Some(Value::Null) => Vec::new(),
                Some(items) => Self::list_from_value(items)?,
            },
        })
    }

    /// A menu's rows from plain data: a list of [`Self::from_value`] maps.
    pub fn list_from_value(v: &Value) -> Result<Vec<Self>, String> {
        let Value::List(rows) = v else {
            return Err("a menu's items are an array".into());
        };
        rows.iter().map(Self::from_value).collect()
    }

    /// The keys a row map may carry — everything [`Self::from_value`]
    /// reads. A binding that drops the rest of a map on the floor checks
    /// against this first and raises [`crate::diag::unknown_menu_item_key`]
    /// for what it dropped, so `{label, disabled: true}` is not silently a
    /// row that is enabled.
    pub const KEYS: [&'static str; 8] = [
        "label", "role", "enabled", "checked", "id", "accel", "items", "replay",
    ];

    /// The keys of `rows` — a list of row maps, as [`Self::list_from_value`]
    /// takes — that no row reads, a submenu's rows' included: what a binding
    /// raises [`crate::diag::unknown_menu_item_key`] for. A check of the
    /// outer rows alone let `{label, disabled: true}` inside a submenu be
    /// a row that is enabled (backlog RG150).
    pub fn stray_keys(rows: &Value) -> Vec<String> {
        let mut out = Vec::new();
        Self::stray_into(rows, false, &mut out);
        out
    }

    /// [`Self::stray_keys`] for a select's options: `items` and `replay`
    /// are among them, since an option is chosen, posts, and never opens
    /// anything or plays a chord — [`Self::options_from_value`] leaves
    /// both out.
    pub fn stray_option_keys(options: &Value) -> Vec<String> {
        let mut out = Vec::new();
        Self::stray_into(options, true, &mut out);
        out
    }

    fn stray_into(rows: &Value, options: bool, out: &mut Vec<String>) {
        let Value::List(rows) = rows else { return };
        for row in rows {
            let Value::Map(fields) = row else { continue };
            for (k, v) in fields.iter() {
                // An option is chosen and posts: it opens nothing and plays
                // no chord.
                if !Self::KEYS.contains(&k.as_str()) || (options && (k == "items" || k == "replay"))
                {
                    out.push(k.clone());
                } else if k == "items" {
                    Self::stray_into(v, false, out);
                }
            }
        }
    }

    /// The name a binding reports a row's dropped keys under
    /// (`diag::unknown_prop` routes it to `diag::unknown_menu_item_key`):
    /// a row is not an element, so it is not in `schema::ELEMENTS`, and
    /// the spelling is the type's in JSX (`MenuItemInput`).
    pub const NAME: &'static str = "menuItem";

    /// A select's options from plain data (`widgets::select_items` in the
    /// bindings): a list whose entries are strings — an option by its
    /// label, posting it — or [`Self::from_value`] maps, for an option
    /// that posts an `id` of its own or is disabled. An option's `items`
    /// are left out ([`Self::stray_option_keys`] reports them): an option
    /// is chosen, never opened. An empty list is
    /// refused: a select with nothing to choose from is a field that opens
    /// a menu of no rows, which only Escape leaves.
    pub fn options_from_value(v: &Value) -> Result<Vec<Self>, String> {
        let Value::List(rows) = v else {
            return Err("a select's options are an array".into());
        };
        if rows.is_empty() {
            return Err("a select needs at least one option".into());
        }
        rows.iter()
            .map(|row| match row {
                Value::Str(label) if !label.is_empty() => Ok(Self::new(label.as_str())),
                Value::Str(_) => Err("an option needs a label".into()),
                other => Self::from_value(other).map(|mut option| {
                    option.submenu = Vec::new();
                    option.replay = false;
                    option
                }),
            })
            .collect()
    }

    /// An item of the app's own, by label.
    pub fn new<'a>(label: impl Into<Cow<'a, str>>) -> Self {
        Self {
            label: menu_text(label.into()),
            role: MenuRole::Custom,
            enabled: true,
            checked: false,
            id: None,
            accel: None,
            submenu: Vec::new(),
            replay: false,
        }
    }

    /// One of the standard items, with the role's own wording.
    pub fn role(role: MenuRole) -> Self {
        Self {
            label: String::new(),
            role,
            enabled: true,
            checked: false,
            id: None,
            accel: None,
            submenu: Vec::new(),
            replay: false,
        }
    }

    /// A row that opens a menu of `items` beside it: "Move to ▸", "Sort
    /// by ▸". It is chosen through, never itself — see the `submenu`
    /// field — so it needs no `id`, and an `accel` on it is not drawn (the
    /// chevron is where it would go). A submenu with no rows is an ordinary
    /// row ([`Self::has_submenu`]). Its rows want an `id` each: a row
    /// without one posts its label, which a row of the same name in
    /// another submenu posts too.
    ///
    /// ```rust
    /// use kui_core::MenuItem;
    ///
    /// let sort = MenuItem::submenu("Sort by", vec![
    ///     MenuItem::new("Name").id("sort.name").checked(true),
    ///     MenuItem::new("Date modified").id("sort.date"),
    /// ]);
    /// assert!(sort.has_submenu());
    /// ```
    pub fn submenu<'a>(label: impl Into<Cow<'a, str>>, items: Vec<MenuItem>) -> Self {
        Self {
            submenu: items,
            ..Self::new(label)
        }
    }

    /// Whether the row opens a menu rather than being chosen (the
    /// `submenu` field). A row declared with an empty submenu is an
    /// ordinary row.
    pub fn has_submenu(&self) -> bool {
        !self.submenu.is_empty()
    }

    /// The row at `path` in `items`: `[2]` is the third row, `[2, 0]` the
    /// first row of the third row's submenu. `None` past the end of any
    /// level, for an empty path, and through a row with no submenu.
    pub fn at_path<'a>(items: &'a [MenuItem], path: &[usize]) -> Option<&'a MenuItem> {
        let (&last, outer) = path.split_last()?;
        let mut level = items;
        for &i in outer {
            level = &level.get(i)?.submenu;
        }
        level.get(last)
    }

    pub fn separator() -> Self {
        Self::role(MenuRole::Separator)
    }

    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Draws a checkmark beside the row (and sets the platform's check
    /// state where a host renders the menu).
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }

    pub fn id(mut self, id: impl Into<Value>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Makes the row its chord: chosen, it plays its `accel` to wherever
    /// the keyboard is instead of posting a `menu` event (the `replay`
    /// field).
    pub fn replay(mut self) -> Self {
        self.replay = true;
        self
    }

    /// The key press a `replay` row plays: its `accel` as the keyboard
    /// would have sent it — a letter in the case Shift gives it, the
    /// physical key the letter itself. `None` for a row that is not
    /// `replay`, or whose `accel` does not parse.
    pub fn replayed(&self) -> Option<crate::input::KeyPress> {
        use crate::input::{KeyCode, KeyPress};
        if !self.replay {
            return None;
        }
        let a = Accel::parse(self.accel.as_deref()?)?;
        Some(match a.code {
            KeyCode::Char(c) => {
                let lower = c.to_lowercase().next().unwrap_or(c);
                let code = if a.mods.shift {
                    c.to_uppercase().next().unwrap_or(c)
                } else {
                    lower
                };
                KeyPress::new(KeyCode::Char(code), a.mods).with_physical(KeyCode::Char(lower))
            }
            code => KeyPress::new(code, a.mods),
        })
    }

    pub fn accel<'a>(mut self, a: impl Into<Cow<'a, str>>) -> Self {
        self.accel = Some(menu_text(a.into()));
        self
    }

    /// What the row reads: its own label, or the role's.
    pub fn text(&self) -> &str {
        if self.label.is_empty() {
            self.role.default_label()
        } else {
            &self.label
        }
    }

    /// The accelerator the row declares: its own, or the role's. `None` is
    /// a row with neither, which is every `Custom` one the app did not
    /// spell a shortcut for. As declared — [`Self::accel_label`] is what is
    /// drawn.
    pub fn accel_text(&self) -> Option<&str> {
        self.accel_text_on(Platform::current())
    }

    /// [`Self::accel_text`] with a role's default as `platform` spells it
    /// (backlog F220).
    pub fn accel_text_on(&self, platform: Platform) -> Option<&str> {
        match &self.accel {
            Some(accel) => Some(accel),
            None => Some(self.role.default_accel_on(platform)).filter(|a| !a.is_empty()),
        }
    }

    /// What the row draws on its right: [`Self::accel_text`] in the
    /// platform's spelling when kui can parse it (`"mod+shift+n"` reads
    /// `⇧⌘N` on a Mac and `Ctrl+Shift+N` elsewhere), and exactly as
    /// written when it cannot (`"gd"`, an app's own hint). See
    /// [`Accel::label`].
    pub fn accel_label(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.accel_label_on(Platform::current())
    }

    /// [`Self::accel_label`] in `platform`'s spelling: what the drawn menu
    /// writes, by the core's platform (backlog F220).
    pub fn accel_label_on(&self, platform: Platform) -> Option<std::borrow::Cow<'_, str>> {
        self.accel_text_on(platform)
            .map(|a| Accel::label_on(a, platform))
    }

    /// Whether the row takes focus and can be chosen — or, for a row with
    /// a submenu, opened.
    pub fn selectable(&self) -> bool {
        self.enabled && self.role != MenuRole::Separator
    }

    /// Whether the row at `path` can be chosen the way the drawn menu
    /// reaches it: every row on the way enabled, the last one selectable
    /// and opening nothing. A host's report of a row the menu could not
    /// have shown it is refused rather than performed.
    pub(crate) fn choosable_at(items: &[MenuItem], path: &[usize]) -> bool {
        let mut level = items;
        for (n, &i) in path.iter().enumerate() {
            let Some(item) = level.get(i).filter(|item| item.selectable()) else {
                return false;
            };
            if n + 1 == path.len() {
                return !item.has_submenu();
            }
            level = &item.submenu;
        }
        false
    }

    /// Rewrites every accelerator in `items` that kui can parse into the
    /// platform's own spelling ([`Accel::label`]) and leaves the rest
    /// exactly as declared. What `declare_menu_bar` and `open_menu` do on
    /// the way in, so the menu a host reads back (`Core::menu`,
    /// `Core::menu_bar`) is the one the drawn menu shows, and a platform
    /// menu parses the same string into the same key.
    pub(crate) fn normalize_accels(items: &mut [MenuItem], platform: Platform) {
        for item in items {
            if let Some(label) = &mut item.accel
                && let Some(accel) = Accel::parse_on(label, platform)
            {
                label.clear();
                accel.write_display(label, platform);
            }
            Self::normalize_accels(&mut item.submenu, platform);
        }
    }
}

/// The menu a window has open: its items, where it opened, and what it is
/// about. One per window — opening a second closes the first, the way one
/// selection closes the last.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    /// The node the menu was opened over. Chosen items post their event
    /// on it, so an app reads a menu the way it reads a click.
    pub target: Key,
    /// Where it opens, logical viewport px — the press point, which is
    /// where every platform puts a context menu.
    pub at: Vec2,
    /// Who asked for it: the host, or the extension whose node it is
    /// about. Carried onto the events the items post.
    pub origin: OriginId,
    pub items: Vec<MenuItem>,
    /// The largest the app lets the menu's panel be, logical px, and each
    /// of its submenus': a row wider is ellipsized, a menu taller scrolls
    /// (backlog F210). `None` — and an axis that is infinite — is the room
    /// the menu is drawn in, the window or the display less `MENU_EDGE`,
    /// which holds whatever this says.
    pub max_size: Option<crate::geom::Size>,
    /// Drawn in the window whatever the host could do: where a runner
    /// shows a menu that does not fit in a popup window of its own
    /// (`Core::set_menu_popups`), this one stays a float, cut to the
    /// window and scrolling (backlog F210). What a menu wants that must
    /// sit inside the app — one a screenshot or a recording has to hold.
    pub in_window: bool,
}

impl Menu {
    pub fn new(target: Key, at: Vec2, items: Vec<MenuItem>) -> Self {
        Self {
            target,
            at,
            origin: OriginId::HOST,
            items,
            max_size: None,
            in_window: false,
        }
    }

    /// Keeps the menu in the window (see
    /// [`Menu::in_window`](Self#structfield.in_window)).
    pub fn in_window(mut self) -> Self {
        self.in_window = true;
        self
    }

    pub fn origin(mut self, origin: OriginId) -> Self {
        self.origin = origin;
        self
    }

    /// Holds the menu and its submenus to `w` by `h` logical px (see
    /// [`Menu::max_size`](Self#structfield.max_size)); `f32::INFINITY` on
    /// an axis leaves it to the room. A menu of thirty folders kept to
    /// ten rows' height: `.max_size(f32::INFINITY, 320.0)`.
    pub fn max_size(mut self, w: f32, h: f32) -> Self {
        self.max_size = Some(crate::geom::Size::new(w, h));
        self
    }
}

/// What choosing an item leaves for the host to do, drained with
/// [`crate::runtime::Core::take_menu_actions`] the way window and audio
/// commands are.
///
/// The clipboard is the host's in this library — the runner already reads
/// and writes it for Cmd-C/X/V — and nothing here changes that. The core
/// works out *what* to copy, which is the half it is uniquely able to do,
/// and hands over a string.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuAction {
    /// Put this on the system clipboard. Both Copy and Cut produce one;
    /// Cut has already removed the text by the time it arrives.
    ///
    /// `html` is the same selection with the formatting the core knows
    /// about (bold, italic, a span's declared colour), for a host that can
    /// offer a second flavour. It is an addition to `text`, never a
    /// replacement: a clipboard whose only flavour is HTML pastes markup
    /// into every plain-text field on the machine.
    SetClipboard { text: String, html: Option<String> },
    /// Put this secret on the system clipboard the way a password manager
    /// does: the text, marked concealed and transient —
    /// `org.nspasteboard.ConcealedType` and `TransientType` on macOS,
    /// excluded from monitoring, history and the cloud clipboard on
    /// Windows, `x-kde-passwordManagerHint: secret` on Linux — so a
    /// clipboard manager neither shows nor keeps it. Queued by
    /// `Core::set_clipboard_secret`, never by a menu row. Plain text only:
    /// a secret has no formatting to offer.
    SetClipboardSecret { text: String },
    /// Read the clipboard and deliver it as `InputEvent::Paste`: a
    /// focused editor takes it as typing, the way it takes Cmd-V, and a
    /// focused key sink hears it as `text: {text}` in its `on_key`
    /// message — which is how an
    /// app that owns its text gets a paste it asked for with
    /// `Core::request_paste`. The core cannot read a clipboard, so Paste
    /// is the one standard item it can only ask for. The answer carries
    /// the pasteboard's markers ([`crate::input::ClipboardMarks`]), and an
    /// answer that is a bare `InputEvent::Commit` is one that marked
    /// nothing.
    Paste,
    /// Show the platform's definition panel for `text`, anchored at
    /// `rect` (logical viewport px — the word's own box, which is what
    /// macOS's `showDefinitionForAttributedString:atPoint:` wants). Both
    /// the Look Up row and a force click over text produce one; a host
    /// that cannot show a panel drops it, and is never offered the row in
    /// the first place (`Core::set_lookup_available`).
    LookUp {
        text: String,
        /// The **baseline origin of the selection's first line**, logical
        /// viewport px — the point
        /// `showDefinitionForAttributedString:atPoint:` takes and draws
        /// the term back over. Not a box's corner: a box's bottom puts the
        /// term a line low, and a multi-run selection's union puts it
        /// under the last line while the panel shows the first.
        at: crate::geom::Vec2,
    },
    /// Put this picture on the system clipboard: `width` by `height`
    /// straight RGBA, four bytes a pixel, row by row from the top left.
    /// Queued by `Core::set_clipboard_image` and by a driver serving
    /// `Core::capture_to_clipboard`, never by a menu row. Shared, so a
    /// host that copies it out of the queue copies a pointer.
    SetClipboardImage {
        width: u32,
        height: u32,
        rgba: std::sync::Arc<[u8]>,
    },
    /// Show the file at `path` in the system's file manager — selected
    /// in Finder or Explorer, its folder opened elsewhere. Queued by the
    /// devtools' "open folder" under a file the Perf tab saved, never by
    /// a menu row: the core touches no system, so it asks. The runner
    /// applies it with `kui_native::show_in_folder` (backlog F203); a host
    /// that cannot drops it.
    ShowInFolder { path: String },
    /// Put these files on the system clipboard, as the file manager's
    /// Copy does: pasted into Explorer, Finder, a mail or a chat, they are
    /// the files, not their names. Queued by `Core::set_clipboard_files`,
    /// never by a menu row; the paths as the app named them, which the
    /// host makes absolute. The runner applies it as `CF_HDROP` on
    /// Windows, file URLs on macOS and `text/uri-list` on Linux (backlog
    /// F247).
    SetClipboardFiles { paths: Vec<String> },
    /// Open the recording at `path` in kui-perf, the trace inspector (ADR
    /// 0075): queued by the devtools' *open in kui-perf* once the Perf tab
    /// saved the trace there, never by a menu row — the core starts no
    /// process, so it asks. The runner applies it with
    /// `kui_native::open_recording`, `kui perf <path>` (backlog F253), and
    /// shows the file in its folder when no `kui` would start; a host
    /// that cannot drops it.
    OpenRecording { path: String },
}

// -- The application menu bar -----------------------------------------------
// The bar is the same rows one level up: a list of menus, each a label and
// the `MenuItem`s above, so an Edit menu's Copy is the *same item* the
// context menu's Copy is and the core performs it the same way.

/// One menu of the bar: what the bar reads, and what drops out of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BarMenu {
    /// What the bar shows. On macOS the first menu is the application menu
    /// and the platform titles that one with the app's own name, whatever
    /// this says.
    pub label: String,
    pub items: Vec<MenuItem>,
    /// A disabled menu is dimmed and opens nothing.
    pub enabled: bool,
}

impl BarMenu {
    pub fn new<'a>(label: impl Into<Cow<'a, str>>, items: Vec<MenuItem>) -> Self {
        Self {
            label: menu_text(label.into()),
            items,
            enabled: true,
        }
    }

    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
}

/// The application menu: what a frame declares, in order
/// (`Core::declare_menu_bar`).
///
/// Declared and not commanded, like the window title: a frame that declares
/// none leaves the last one in force, and a frame that declares an empty
/// bar takes it away. Where the platform owns a menu bar the driver hands
/// this over (macOS: `NSApp.mainMenu`); everywhere else
/// [`crate::widgets::menu_bar`] draws it, and each of its titles opens the
/// ordinary [`Menu`] machinery — so the dropdown, its keyboard, its
/// dismissal and its access tree are the ones already built for the context
/// menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuBar {
    pub menus: Vec<BarMenu>,
    /// The message a choice from the bar arrives as, with `menu: {role,
    /// item}` in it (ADR 0048), the field a context menu's choice carries.
    /// A bar that declares none posts nothing.
    pub on_menu: Option<Value>,
    /// Keep the platform's standard menus and put these beside them
    /// (ADR 0052): on macOS the application menu the process has, the
    /// standard Edit menu, these menus in order, and the standard Window
    /// menu — so an app adds one menu without declaring the other three,
    /// and its accelerators bind as any declared row's do. None of these
    /// menus is then the application menu. Where there is no platform bar
    /// — the bar drawn in the window, on Windows and Linux or under a core
    /// that draws its own — there are no standard menus to keep, and the
    /// bar is these menus alone.
    pub standard_menus: bool,
}

impl MenuBar {
    pub fn new(menus: Vec<BarMenu>) -> Self {
        Self {
            menus,
            on_menu: None,
            standard_menus: false,
        }
    }

    /// Declares the message a choice from the bar arrives as.
    pub fn on_menu(mut self, message: impl Into<Value>) -> Self {
        self.on_menu = Some(message.into());
        self
    }

    /// Keeps the platform's standard menus around these (see the
    /// `standard_menus` field, ADR 0052).
    pub fn standard_menus(mut self, on: bool) -> Self {
        self.standard_menus = on;
        self
    }

    /// A bar from plain data: a list of `{ label, items, enabled? }`,
    /// whose `items` are the rows `openMenu` takes. A menu with no `items`
    /// is a shape error and not an empty menu: the two read the same on
    /// screen and only one of them was meant.
    pub fn from_value(v: &Value) -> Result<Self, String> {
        let Value::List(menus) = v else {
            return Err("menu is an array of menus".into());
        };
        let mut out = Vec::with_capacity(menus.len());
        for entry in menus {
            let Value::Map(_) = entry else {
                return Err("each menu is an object { label, items }".into());
            };
            let label = entry
                .get_str("label")
                .ok_or("each menu needs a label")?
                .to_string();
            let items = entry
                .get("items")
                .ok_or_else(|| format!("menu entry `{label}` needs `items` (a list of rows)"))?;
            out.push(BarMenu {
                label,
                items: MenuItem::list_from_value(items)?,
                enabled: entry.get_bool("enabled").unwrap_or(true),
            });
        }
        Ok(Self::new(out))
    }

    /// [`MenuItem::stray_keys`] over every menu's rows.
    pub fn stray_keys(v: &Value) -> Vec<String> {
        let Value::List(menus) = v else {
            return Vec::new();
        };
        menus
            .iter()
            .filter_map(|menu| menu.get("items"))
            .flat_map(MenuItem::stray_keys)
            .collect()
    }

    /// Nothing declared: the bar the platform is asked to take away.
    pub fn is_empty(&self) -> bool {
        self.menus.is_empty()
    }

    /// The item at `(menu, item)`, if it is there.
    pub fn item(&self, menu: usize, item: usize) -> Option<&MenuItem> {
        self.menus.get(menu)?.items.get(item)
    }

    /// The item at `path` inside menu `menu`, through its submenus
    /// ([`MenuItem::at_path`]).
    pub fn item_at(&self, menu: usize, path: &[usize]) -> Option<&MenuItem> {
        MenuItem::at_path(&self.menus.get(menu)?.items, path)
    }
}

/// A keyboard shortcut, parsed out of the string an item declares.
///
/// The core binds nothing to it and never has ([`MenuItem::accel`] is
/// display); this exists for the one consumer that needs the parts rather
/// than the words — a platform menu bar, which sets a real key equivalent
/// and then matches it before the window ever sees the key.
///
/// Both spellings parse, because both are written in the field: the
/// portable one (`"mod+shift+s"`, where `mod` is Command on macOS and
/// Control elsewhere) and the platform one a menu is read in (`"⇧⌘S"`,
/// `"Ctrl+Shift+S"`). [`Accel::display`] is the second, which is what
/// `declare_menu_bar` normalizes a declaration into so the drawn bar and
/// the platform's read the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accel {
    pub code: crate::input::KeyCode,
    pub mods: crate::input::KeyMods,
}

impl Accel {
    /// Parses `"mod+s"`, `"ctrl+shift+p"`, `"f5"`, `"⇧⌘S"`. `None` for
    /// anything this vocabulary cannot name — the caller then leaves the
    /// string alone and draws it as written, since a shortcut kui cannot
    /// parse is still a shortcut the app's own keymap runs.
    pub fn parse(s: &str) -> Option<Accel> {
        Self::parse_on(s, Platform::current())
    }

    /// [`Self::parse`] with `mod` read as `platform`'s primary modifier
    /// (backlog F220).
    pub fn parse_on(s: &str, platform: Platform) -> Option<Accel> {
        use crate::input::{KeyCode, KeyMods};
        let mut mods = KeyMods::default();
        let mut rest = s.trim();
        // The glyph spelling has no separators: ⌃⌥⇧⌘ in that order, then
        // the key. Stripped first so `"⌘S"` and `"cmd+s"` land together.
        loop {
            let mut chars = rest.chars();
            match chars.next() {
                Some('\u{2303}') => mods.ctrl = true,
                Some('\u{2325}') => mods.alt = true,
                Some('\u{21e7}') => mods.shift = true,
                Some('\u{2318}') => mods.super_key = true,
                _ => break,
            }
            rest = chars.as_str();
        }
        let mut code = None;
        for part in rest.split('+') {
            let part = part.trim();
            if part.is_empty() {
                return None;
            }
            let is = |name: &str| part.eq_ignore_ascii_case(name);
            if is("mod") || is("cmdorctrl") {
                if platform == Platform::MacOs {
                    mods.super_key = true;
                } else {
                    mods.ctrl = true;
                }
            } else if is("cmd") || is("command") || is("super") || is("meta") || is("win") {
                mods.super_key = true;
            } else if is("ctrl") || is("control") {
                mods.ctrl = true;
            } else if is("alt") || is("option") || is("opt") {
                mods.alt = true;
            } else if is("shift") {
                mods.shift = true;
            } else {
                // The key, and only one of them: "s+s" is a typo.
                if code.is_some() {
                    return None;
                }
                // No named key has a single ASCII letter or symbol for a
                // label. Non-ASCII glyphs like ⌫ must still round trip
                // through display. Shift is a modifier of its own (FZ1).
                code = Some(match KeyCode::parse_name(part, true) {
                    Some(KeyCode::Char(c)) if c.is_ascii() => KeyCode::Char(c.to_ascii_lowercase()),
                    Some(KeyCode::Char(c)) => key_from_label(part).unwrap_or(KeyCode::Char(c)),
                    Some(key) => key,
                    None => key_from_label(part)?,
                });
            }
        }
        let code = code?;
        // A lock key turns a state rather than being a key a shortcut is
        // held against: no menu bar takes `ctrl+capslock`. Nor is a
        // modifier a shortcut's key: `⌘⌘` read as Super held with Super,
        // whose spelling `super+super` reads back as no chord at all
        // (backlog FZ1).
        (code != KeyCode::Unknown && !code.is_modifier()).then_some(Accel { code, mods })
    }

    /// Whether a press is this chord: the modifiers exactly, and the key by
    /// the layout's character first and the physical position second —
    /// case-blind for a character, since Shift is part of the chord and
    /// the layout has already applied it. What the devtools' chords and an
    /// open menu's accelerators (backlog C98) are matched by.
    pub fn matches(&self, press: &crate::input::KeyPress) -> bool {
        use crate::input::KeyCode;
        if press.mods != self.mods {
            return false;
        }
        let same = |code: KeyCode| match (self.code, code) {
            (KeyCode::Char(a), KeyCode::Char(b)) => a.eq_ignore_ascii_case(&b),
            (a, b) => a == b,
        };
        same(press.code) || same(press.physical)
    }

    /// How the platform writes it: the macOS glyph run (`⇧⌘S`, in AppKit's
    /// order, no separators) or the spelled form (`Ctrl+Shift+S`).
    pub fn display(&self) -> String {
        self.display_on(Platform::current())
    }

    /// [`Self::display`] as `platform` writes it: what a core told it runs
    /// on another platform than the build's draws (backlog F220), so a
    /// picture taken on Windows of a Mac's menu reads `⌥⌘8`.
    pub fn display_on(&self, platform: Platform) -> String {
        let mut out = String::new();
        self.write_display(&mut out, platform);
        out
    }

    fn write_display(&self, out: &mut String, platform: Platform) {
        use crate::input::KeyCode;
        use std::fmt::Write;
        let mac = platform == Platform::MacOs;
        if mac {
            for (on, glyph) in [
                (self.mods.ctrl, '\u{2303}'),
                (self.mods.alt, '\u{2325}'),
                (self.mods.shift, '\u{21e7}'),
                (self.mods.super_key, '\u{2318}'),
            ] {
                if on {
                    out.push(glyph);
                }
            }
        } else {
            for (on, name) in [
                (self.mods.ctrl, "Ctrl"),
                (self.mods.super_key, "Super"),
                (self.mods.alt, "Alt"),
                (self.mods.shift, "Shift"),
            ] {
                if on {
                    out.push_str(name);
                    out.push('+');
                }
            }
        }
        match self.code {
            // Full Unicode uppercase can expand a single key (ß → SS).
            KeyCode::Char(c) => out.push(c.to_ascii_uppercase()),
            KeyCode::F(n) => write!(out, "F{n}").unwrap(),
            key => out.push_str(key_label_on(key, mac)),
        }
    }

    /// What a menu draws for the accelerator `spelled`: its
    /// [`Accel::display`] when it parses, and `spelled` itself when it
    /// does not — a shortcut kui cannot name is still one the app's own
    /// keymap runs, and its spelling is the app's (ADR 0018, decision 7).
    /// The drawn menu, the drawn bar and `open_menu` all read an
    /// accelerator through this, so a portable `"mod+shift+n"` never
    /// reaches the screen as written (backlog F127).
    pub fn label(spelled: &str) -> std::borrow::Cow<'_, str> {
        Self::label_on(spelled, Platform::current())
    }

    /// [`Self::label`] in `platform`'s spelling (backlog F220).
    pub fn label_on(spelled: &str, platform: Platform) -> std::borrow::Cow<'_, str> {
        match Accel::parse_on(spelled, platform) {
            Some(a) => std::borrow::Cow::Owned(a.display_on(platform)),
            None => std::borrow::Cow::Borrowed(spelled),
        }
    }

    /// The portable spelling, the one [`Accel::parse`] reads back to the
    /// same chord on every platform: the modifiers held as `ctrl`,
    /// `super`, `alt`, `shift` in that order, then the key by its wire
    /// name (`"ctrl+shift+i"`, `"super+alt+f12"`). What a binding hands
    /// out when it reads a chord back; [`Accel::display`] is what a
    /// person reads.
    pub fn spelling(&self) -> String {
        let mut parts = Vec::new();
        for (on, name) in [
            (self.mods.ctrl, "ctrl"),
            (self.mods.super_key, "super"),
            (self.mods.alt, "alt"),
            (self.mods.shift, "shift"),
        ] {
            if on {
                parts.push(name.to_string());
            }
        }
        parts.push(match self.code {
            crate::input::KeyCode::Char(c) => c.to_ascii_lowercase().to_string(),
            code => code.name(),
        });
        parts.join("+")
    }

    /// The key equivalent an `NSMenuItem` takes: the character, lowercased
    /// (AppKit reads an uppercase one as Shift being held), a function
    /// key's `NSF1FunctionKey`-based character, or `None` for a key AppKit
    /// spells with a function-key code this does not carry.
    pub fn key_equivalent(&self) -> Option<String> {
        match self.code {
            // `NSF1FunctionKey` is U+F704 and F2–F35 follow it.
            crate::input::KeyCode::F(n @ 1..=35) => {
                char::from_u32(0xF704 + u32::from(n) - 1).map(String::from)
            }
            crate::input::KeyCode::Char(c) => Some(c.to_lowercase().to_string()),
            crate::input::KeyCode::Space => Some(" ".into()),
            crate::input::KeyCode::Enter => Some("\r".into()),
            crate::input::KeyCode::Tab => Some("\t".into()),
            crate::input::KeyCode::Backspace => Some("\u{8}".into()),
            crate::input::KeyCode::Delete => Some("\u{7f}".into()),
            crate::input::KeyCode::Escape => Some("\u{1b}".into()),
            _ => None,
        }
    }
}

/// The key [`key_label_on`] writes as `label`, on either platform's
/// spelling: what [`Accel::parse`] reads a displayed accelerator back
/// through.
fn key_from_label(label: &str) -> Option<crate::input::KeyCode> {
    crate::input::KeyCode::named()
        .iter()
        .map(|(k, _)| *k)
        .find(|&k| {
            key_label_on(k, true) == label || key_label_on(k, false).eq_ignore_ascii_case(label)
        })
}

/// What a menu writes a key as: the macOS glyph a user reads a shortcut by
/// (`⇧`, `⌫`, `↩`) when `mac`, and the spelled word otherwise. A key name
/// is wire vocabulary (`"pageup"`); this is the label beside a row.
fn key_label_on(code: crate::input::KeyCode, mac: bool) -> &'static str {
    use crate::input::KeyCode;
    match (code, mac) {
        (KeyCode::Left, true) => "\u{2190}",
        (KeyCode::Right, true) => "\u{2192}",
        (KeyCode::Up, true) => "\u{2191}",
        (KeyCode::Down, true) => "\u{2193}",
        (KeyCode::Home, true) => "\u{2196}",
        (KeyCode::End, true) => "\u{2198}",
        (KeyCode::PageUp, true) => "\u{21de}",
        (KeyCode::PageDown, true) => "\u{21df}",
        (KeyCode::Backspace, true) => "\u{232b}",
        (KeyCode::Delete, true) => "\u{2326}",
        (KeyCode::Enter, true) => "\u{21a9}",
        (KeyCode::Tab, true) => "\u{21e5}",
        (KeyCode::Escape, true) => "\u{238b}",
        (KeyCode::Space, true) => "\u{2423}",
        (KeyCode::Left, _) => "Left",
        (KeyCode::Right, _) => "Right",
        (KeyCode::Up, _) => "Up",
        (KeyCode::Down, _) => "Down",
        (KeyCode::Home, _) => "Home",
        (KeyCode::End, _) => "End",
        (KeyCode::PageUp, _) => "Page Up",
        (KeyCode::PageDown, _) => "Page Down",
        (KeyCode::Backspace, _) => "Backspace",
        (KeyCode::Delete, _) => "Delete",
        (KeyCode::Enter, _) => "Enter",
        (KeyCode::Tab, _) => "Tab",
        (KeyCode::Escape, _) => "Esc",
        (KeyCode::Space, _) => "Space",
        (KeyCode::Insert, _) => "Insert",
        (KeyCode::Clear, true) => "\u{2327}",
        (KeyCode::Shift, true) => "\u{21e7}",
        (KeyCode::Ctrl, true) => "\u{2303}",
        (KeyCode::Alt, true) => "\u{2325}",
        (KeyCode::Super, true) => "\u{2318}",
        (KeyCode::CapsLock, true) => "\u{21ea}",
        (KeyCode::PrintScreen, _) => "Print Screen",
        (KeyCode::Pause, _) => "Pause",
        (KeyCode::Menu, _) => "Menu",
        (KeyCode::Clear, _) => "Clear",
        (KeyCode::Shift, _) => "Shift",
        (KeyCode::Ctrl, _) => "Ctrl",
        (KeyCode::Alt, _) => "Alt",
        (KeyCode::Super, _) => "Super",
        (KeyCode::CapsLock, _) => "Caps Lock",
        (KeyCode::NumLock, _) => "Num Lock",
        (KeyCode::ScrollLock, _) => "Scroll Lock",
        (KeyCode::MediaPlay, _) => "Play",
        (KeyCode::MediaPause, _) => "Pause",
        (KeyCode::MediaPlayPause, _) => "Play/Pause",
        (KeyCode::MediaStop, _) => "Stop",
        (KeyCode::MediaNext, _) => "Next Track",
        (KeyCode::MediaPrev, _) => "Previous Track",
        (KeyCode::MediaRecord, _) => "Record",
        (KeyCode::MediaFastForward, _) => "Fast Forward",
        (KeyCode::MediaRewind, _) => "Rewind",
        (KeyCode::VolumeUp, _) => "Volume Up",
        (KeyCode::VolumeDown, _) => "Volume Down",
        (KeyCode::VolumeMute, _) => "Mute",
        // Neither reachable from a parsed accelerator nor worth a lie.
        (KeyCode::Unknown, _) | (KeyCode::Char(_), _) | (KeyCode::F(_), _) => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyCode, KeyMods};

    /// `ALL` is what C indexes, what Node's generated `MenuItemRole` is
    /// spelled from and what `from_name` searches, so a variant it lacks
    /// is one no binding can say. The match is exhaustive on purpose: a
    /// variant added to the enum fails to compile here until it is placed
    /// in `ALL` too.
    #[test]
    fn all_names_every_role_once() {
        let mut seen = 0;
        for role in MenuRole::ALL {
            match role {
                MenuRole::Custom
                | MenuRole::Separator
                | MenuRole::Cut
                | MenuRole::Copy
                | MenuRole::Paste
                | MenuRole::SelectAll
                | MenuRole::LookUp
                | MenuRole::About
                | MenuRole::Hide
                | MenuRole::HideOthers
                | MenuRole::ShowAll
                | MenuRole::Quit => seen += 1,
            }
            assert_eq!(MenuRole::from_name(role.name()), Some(role));
            assert_eq!(
                MenuRole::ALL.iter().filter(|r| **r == role).count(),
                1,
                "{role:?} is listed more than once"
            );
        }
        assert_eq!(seen, MenuRole::ALL.len());
    }

    #[test]
    fn mod_is_the_platform_primary() {
        let a = Accel::parse("mod+s").unwrap();
        assert_eq!(a.mods.super_key, cfg!(target_os = "macos"));
        assert_eq!(a.mods.ctrl, !cfg!(target_os = "macos"));
        assert_eq!(a.code, KeyCode::Char('s'));
    }

    #[test]
    fn the_glyph_spelling_parses_back() {
        let a = Accel::parse("\u{21e7}\u{2318}S").unwrap();
        assert_eq!(
            a,
            Accel {
                code: KeyCode::Char('s'),
                mods: KeyMods::NONE.with_shift().with_super(),
            }
        );
    }

    /// A letter's case names no other key (backlog FZ1, from the first
    /// fuzz round): `⇧⌘S` was `Char('S')` and its own spelling
    /// `super+shift+s` read back as `Char('s')`, two chords for one.
    #[test]
    fn a_letter_is_one_key_in_either_case() {
        let glyphs = Accel::parse("\u{21e7}\u{2318}S").unwrap();
        assert_eq!(Accel::parse("cmd+shift+s"), Some(glyphs));
        assert_eq!(Accel::parse("Cmd+Shift+S"), Some(glyphs));
        for a in [glyphs, Accel::parse("ctrl+A").unwrap()] {
            assert_eq!(Accel::parse(&a.spelling()), Some(a));
            assert_eq!(Accel::parse(&a.display()), Some(a));
        }
        // Beyond ASCII a character is kept as written, and still reads
        // back: `ß` would uppercase to two letters.
        let sz = Accel::parse("ctrl+\u{df}").unwrap();
        assert_eq!(Accel::parse(&sz.display()), Some(sz));
        // A modifier is no shortcut's key, however it is written.
        assert!(Accel::parse("\u{2318}\u{2318}").is_none());
        assert!(Accel::parse("ctrl+shift").is_none());
        assert!(Accel::parse("alt+\u{21e7}").is_none());
    }

    #[test]
    fn a_named_key_parses_and_reads_back_capitalised() {
        let a = Accel::parse("ctrl+pageup").unwrap();
        assert_eq!(a.code, KeyCode::PageUp);
        let expect = if cfg!(target_os = "macos") {
            "\u{21de}"
        } else {
            "Page Up"
        };
        assert!(a.display().ends_with(expect), "{}", a.display());
    }

    /// `spelling` is the readback a binding hands out, so it must parse
    /// to the chord it came from on every platform — including the one
    /// modifier `parse` names five ways.
    #[test]
    fn the_portable_spelling_parses_back_to_the_same_chord() {
        for s in [
            "ctrl+shift+i",
            "f12",
            "cmd+alt+d",
            "⌃⌥⇧⌘s",
            "mod+pageup",
            "shift+/",
        ] {
            let a = Accel::parse(s).unwrap();
            assert_eq!(
                Accel::parse(&a.spelling()),
                Some(a),
                "{s} -> {}",
                a.spelling()
            );
        }
        assert_eq!(
            Accel::parse("shift+ctrl+I").unwrap().spelling(),
            "ctrl+shift+i"
        );
        assert_eq!(Accel::parse("win+f12").unwrap().spelling(), "super+f12");
    }

    /// What a menu draws parses back to the chord it was drawn from: the
    /// macOS bar binds its key equivalent off the normalized text, and a
    /// `⌘⌫` read as the character `⌫` bound a key no keyboard has.
    #[test]
    fn the_displayed_spelling_parses_back_to_the_same_chord() {
        for (code, _) in KeyCode::named() {
            let mods = KeyMods::NONE.with_shift().with_super();
            let a = Accel { code: *code, mods };
            // A modifier is no shortcut's key, and Play/Pause's pause key
            // is spelled as Pause's: that one reads back as Pause.
            if code.is_modifier() || *code == KeyCode::MediaPause {
                continue;
            }
            assert_eq!(Accel::parse(&a.display()), Some(a), "{}", a.display());
            for mac in [true, false] {
                let label = key_label_on(*code, mac);
                assert_eq!(key_from_label(label), Some(*code), "{label}");
            }
        }
        let trash = Accel::parse(&Accel::label("mod+backspace")).unwrap();
        assert_eq!(trash.code, KeyCode::Backspace);
        assert_eq!(trash.key_equivalent().as_deref(), Some("\u{8}"));
    }

    #[test]
    fn normalization_reuses_the_menu_label_and_preserves_unknown_chords() {
        let mut label = String::with_capacity(48);
        label.push_str("mod+alt+shift+F12");
        let original = label.as_ptr();
        let mut items = [
            MenuItem::new("Action").accel(label),
            MenuItem::new("Other").accel("my chord"),
        ];
        MenuItem::normalize_accels(&mut items, Platform::MacOs);
        assert_eq!(items[0].accel.as_deref(), Some("⌥⇧⌘F12"));
        assert_eq!(items[0].accel.as_ref().unwrap().as_ptr(), original);
        MenuItem::normalize_accels(&mut items, Platform::Windows);
        assert_eq!(items[0].accel.as_deref(), Some("Super+Alt+Shift+F12"));
        assert_eq!(items[1].accel.as_deref(), Some("my chord"));
    }

    #[test]
    fn a_shortcut_kui_cannot_name_is_not_a_shortcut() {
        assert!(Accel::parse("mod+nope").is_none());
        // A lock key is no shortcut's key (backlog RG96).
        assert!(Accel::parse("ctrl+capslock").is_none());
        assert!(Accel::parse("numlock").is_none());
        assert!(Accel::parse("shift+scrolllock").is_none());
        assert!(Accel::parse("s+s").is_none());
        assert!(Accel::parse("").is_none());
    }

    #[test]
    fn a_function_key_is_a_key_equivalent() {
        // A bare F-key binds on a macOS menu row (backlog F187): AppKit's
        // own character for it, which no layout types.
        assert_eq!(
            Accel::parse("f12").unwrap().key_equivalent().as_deref(),
            Some("\u{F70F}")
        );
        assert_eq!(
            Accel::parse("f1").unwrap().key_equivalent().as_deref(),
            Some("\u{F704}")
        );
    }

    #[test]
    fn a_key_equivalent_is_lowercase() {
        // AppKit reads an uppercase key equivalent as Shift being held, so
        // ⌘S must be sent as "s" with the Command flag and nothing else.
        assert_eq!(
            Accel::parse("cmd+S").unwrap().key_equivalent().as_deref(),
            Some("s")
        );
    }
}
